use std::future::Future;
use std::pin::Pin;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::{Config, Provider};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A message in the LLM conversation format.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
}

/// Trait for LLM completion clients.
pub trait LlmClient: Send + Sync {
    fn complete<'a>(
        &'a self,
        messages: Vec<Message>,
        system: &'a str,
        max_tokens: u32,
    ) -> BoxFuture<'a, Result<String>>;

    fn model(&self) -> &str;
}

// ── Anthropic implementation ──

/// Response content block from Anthropic API.
#[derive(Debug, Deserialize)]
struct AnthropicContentBlock {
    #[serde(rename = "type")]
    _type: String,
    text: Option<String>,
}

/// Anthropic API response structure.
#[derive(Debug, Deserialize)]
struct AnthropicApiResponse {
    content: Vec<AnthropicContentBlock>,
    #[allow(dead_code)]
    model: String,
    #[allow(dead_code)]
    stop_reason: Option<String>,
}

/// Client for the Anthropic Messages API.
pub struct AnthropicClient {
    api_key: String,
    model: String,
    base_url: String,
    http: reqwest::Client,
}

impl LlmClient for AnthropicClient {
    fn complete<'a>(
        &'a self,
        messages: Vec<Message>,
        system: &'a str,
        max_tokens: u32,
    ) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let url = format!("{}/v1/messages", self.base_url);

            let body = serde_json::json!({
                "model": self.model,
                "max_tokens": max_tokens,
                "system": system,
                "messages": messages,
            });

            let response = self
                .http
                .post(&url)
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", "2023-06-01")
                .header("content-type", "application/json")
                .json(&body)
                .send()
                .await
                .context("Failed to send request to Anthropic API")?;

            let status = response.status();
            if !status.is_success() {
                let error_text = response.text().await.unwrap_or_default();
                anyhow::bail!(
                    "Anthropic API returned status {}: {}",
                    status,
                    error_text
                );
            }

            let api_response: AnthropicApiResponse = response
                .json()
                .await
                .context("Failed to parse Anthropic API response")?;

            let text = api_response
                .content
                .iter()
                .filter_map(|block| block.text.as_ref())
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("");

            Ok(text)
        })
    }

    fn model(&self) -> &str {
        &self.model
    }
}

// ── OpenAI-compatible implementation ──

#[derive(Debug, Deserialize)]
struct OaiChoice {
    message: OaiMessage,
}

#[derive(Debug, Deserialize)]
struct OaiMessage {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OaiResponse {
    choices: Vec<OaiChoice>,
}

/// Client for OpenAI-compatible APIs (OpenAI, OpenRouter, Ollama, llama.cpp, LM Studio, vLLM, etc.)
pub struct OpenAiCompatibleClient {
    provider_name: String,
    api_key: String, // can be empty for local providers
    model: String,
    base_url: String,
    http: reqwest::Client,
}

impl LlmClient for OpenAiCompatibleClient {
    fn complete<'a>(
        &'a self,
        messages: Vec<Message>,
        system: &'a str,
        max_tokens: u32,
    ) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let url = format!("{}/v1/chat/completions", self.base_url);

            // Prepend system message
            let mut all_messages = vec![serde_json::json!({
                "role": "system",
                "content": system,
            })];
            for msg in &messages {
                all_messages.push(serde_json::json!({
                    "role": msg.role,
                    "content": msg.content,
                }));
            }

            let body = serde_json::json!({
                "model": self.model,
                "max_tokens": max_tokens,
                "messages": all_messages,
            });

            let mut req = self
                .http
                .post(&url)
                .header("content-type", "application/json");

            if !self.api_key.is_empty() {
                req = req.header("Authorization", format!("Bearer {}", self.api_key));
            }

            let response = req
                .json(&body)
                .send()
                .await
                .context(format!("Failed to send request to {} API", self.provider_name))?;

            let status = response.status();
            if !status.is_success() {
                let error_text = response.text().await.unwrap_or_default();
                anyhow::bail!(
                    "{} API returned status {}: {}",
                    self.provider_name,
                    status,
                    error_text
                );
            }

            let api_response: OaiResponse = response
                .json()
                .await
                .context(format!("Failed to parse {} API response", self.provider_name))?;

            let text = api_response
                .choices
                .first()
                .and_then(|c| c.message.content.as_deref())
                .unwrap_or("")
                .to_string();

            Ok(text)
        })
    }

    fn model(&self) -> &str {
        &self.model
    }
}

// ── Default resolution ──

const ANTHROPIC_DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
const ANTHROPIC_DEFAULT_MODEL: &str = "claude-sonnet-4-20250514";
const OPENROUTER_DEFAULT_BASE_URL: &str = "https://openrouter.ai/api";
const OPENROUTER_DEFAULT_MODEL: &str = "minimax/minimax-m2.5";

/// Check if a base URL is one of the known provider defaults (i.e. the user
/// hasn't customized it and it should be remapped when switching providers).
fn is_default_base_url(url: &str) -> bool {
    url.is_empty()
        || url == ANTHROPIC_DEFAULT_BASE_URL
        || url == OPENROUTER_DEFAULT_BASE_URL
}

/// Check if a model is one of the known provider defaults.
fn is_default_model(model: &str) -> bool {
    model.is_empty()
        || model == ANTHROPIC_DEFAULT_MODEL
        || model == OPENROUTER_DEFAULT_MODEL
}

/// Resolve the effective base URL for a provider. If the user hasn't changed
/// from a known default, return the correct default for the target provider.
pub fn effective_base_url(provider: Provider, configured: &str) -> String {
    if is_default_base_url(configured) {
        provider.default_base_url().to_string()
    } else {
        configured.to_string()
    }
}

/// Resolve the effective model for a provider. If the user hasn't changed
/// from a known default, return the correct default for the target provider.
pub fn effective_model(provider: Provider, configured: &str) -> String {
    if is_default_model(configured) {
        provider.default_model().to_string()
    } else {
        configured.to_string()
    }
}

// ── Factory functions ──

/// Create an LLM client from the full config. Returns None if AI is disabled or no key is available.
pub fn create_client(config: &Config) -> Option<Box<dyn LlmClient>> {
    if config.no_ai {
        return None;
    }

    let api_key = config.effective_api_key()?;
    let provider = config.ai.provider;
    let model = effective_model(provider, &config.ai.model);
    let base_url = effective_base_url(provider, &config.ai.base_url);

    Some(build_client(provider, api_key, model, base_url))
}

/// Create an LLM client from explicit parts (for spawned async tasks).
pub fn create_client_from_parts(
    provider: Provider,
    api_key: String,
    model: String,
    base_url: String,
) -> Box<dyn LlmClient> {
    let model = effective_model(provider, &model);
    let base_url = effective_base_url(provider, &base_url);
    build_client(provider, api_key, model, base_url)
}

fn build_client(
    provider: Provider,
    api_key: String,
    model: String,
    base_url: String,
) -> Box<dyn LlmClient> {
    match provider {
        Provider::Anthropic => Box::new(AnthropicClient {
            api_key,
            model,
            base_url,
            http: reqwest::Client::new(),
        }),
        Provider::Openai | Provider::Openrouter | Provider::Ollama | Provider::Custom => {
            Box::new(OpenAiCompatibleClient {
                provider_name: provider.to_string(),
                api_key,
                model,
                base_url,
                http: reqwest::Client::new(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::path::Path;

    #[test]
    fn test_from_config_no_key() {
        let had_key = std::env::var("OPENROUTER_API_KEY").ok();
        std::env::remove_var("OPENROUTER_API_KEY");

        let config = Config::default_for(Path::new("/tmp/test"));
        assert!(create_client(&config).is_none());

        if let Some(key) = had_key {
            std::env::set_var("OPENROUTER_API_KEY", key);
        }
    }

    #[test]
    fn test_from_config_with_key() {
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.api_key = "sk-test-key-123".to_string();
        let client = create_client(&config);
        assert!(client.is_some());
        let client = client.unwrap();
        assert_eq!(client.model(), "minimax/minimax-m2.5");
    }

    #[test]
    fn test_from_config_no_ai_flag() {
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.api_key = "sk-test-key".to_string();
        config.no_ai = true;
        assert!(create_client(&config).is_none());
    }

    #[test]
    fn test_from_config_custom_model_and_url() {
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.api_key = "sk-key".to_string();
        config.ai.model = "claude-opus-4-20250514".to_string();
        config.ai.base_url = "https://custom-proxy.example.com".to_string();
        let client = create_client(&config).unwrap();
        assert_eq!(client.model(), "claude-opus-4-20250514");
    }

    #[test]
    fn test_from_parts() {
        let client = create_client_from_parts(
            Provider::Anthropic,
            "sk-key".to_string(),
            "claude-haiku-3".to_string(),
            "https://api.example.com".to_string(),
        );
        assert_eq!(client.model(), "claude-haiku-3");
    }

    #[test]
    fn test_message_serialization() {
        let msg = Message {
            role: "user".to_string(),
            content: "Hello, explain this code.".to_string(),
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert!(json.contains("\"role\":\"user\""));
        assert!(json.contains("\"content\":\"Hello, explain this code.\""));

        let deserialized: Message = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.role, "user");
        assert_eq!(deserialized.content, "Hello, explain this code.");
    }

    #[test]
    fn test_anthropic_api_response_parsing() {
        let json = r#"{
            "content": [
                {"type": "text", "text": "Here is the explanation."},
                {"type": "text", "text": " More details."}
            ],
            "model": "claude-sonnet-4-20250514",
            "stop_reason": "end_turn"
        }"#;
        let response: AnthropicApiResponse = serde_json::from_str(json).unwrap();
        assert_eq!(response.content.len(), 2);
        assert_eq!(response.content[0].text, Some("Here is the explanation.".to_string()));
        assert_eq!(response.content[1].text, Some(" More details.".to_string()));

        let text: String = response
            .content
            .iter()
            .filter_map(|block| block.text.as_ref())
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("");
        assert_eq!(text, "Here is the explanation. More details.");
    }

    #[test]
    fn test_anthropic_api_response_empty_content() {
        let json = r#"{
            "content": [],
            "model": "claude-sonnet-4-20250514",
            "stop_reason": "end_turn"
        }"#;
        let response: AnthropicApiResponse = serde_json::from_str(json).unwrap();
        let text: String = response
            .content
            .iter()
            .filter_map(|block| block.text.as_ref())
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("");
        assert_eq!(text, "");
    }

    #[test]
    fn test_anthropic_api_response_no_text_field() {
        let json = r#"{
            "content": [
                {"type": "tool_use", "text": null}
            ],
            "model": "claude-sonnet-4-20250514",
            "stop_reason": null
        }"#;
        let response: AnthropicApiResponse = serde_json::from_str(json).unwrap();
        let text: String = response
            .content
            .iter()
            .filter_map(|block| block.text.as_ref())
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("");
        assert_eq!(text, "");
    }

    #[test]
    fn test_create_client_openai_provider() {
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.provider = Provider::Openai;
        config.ai.api_key = "sk-openai-key".to_string();
        let client = create_client(&config).unwrap();
        assert_eq!(client.model(), "gpt-4o");
    }

    #[test]
    fn test_create_client_ollama_no_key() {
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.provider = Provider::Ollama;
        // No API key set
        let client = create_client(&config).unwrap();
        assert_eq!(client.model(), "llama3.1");
    }

    #[test]
    fn test_create_client_custom_localhost_no_key() {
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.provider = Provider::Custom;
        config.ai.base_url = "http://localhost:1234".to_string();
        config.ai.model = "my-local-model".to_string();
        let client = create_client(&config).unwrap();
        assert_eq!(client.model(), "my-local-model");
    }

    #[test]
    fn test_effective_base_url_defaults() {
        let anthropic_default = ANTHROPIC_DEFAULT_BASE_URL;
        assert_eq!(
            effective_base_url(Provider::Openai, anthropic_default),
            "https://api.openai.com"
        );
        assert_eq!(
            effective_base_url(Provider::Openrouter, anthropic_default),
            "https://openrouter.ai/api"
        );
        assert_eq!(
            effective_base_url(Provider::Ollama, anthropic_default),
            "http://localhost:11434"
        );
        assert_eq!(
            effective_base_url(Provider::Anthropic, anthropic_default),
            anthropic_default
        );
    }

    #[test]
    fn test_effective_base_url_user_override() {
        let custom = "https://my-proxy.example.com";
        assert_eq!(effective_base_url(Provider::Openai, custom), custom);
        assert_eq!(effective_base_url(Provider::Ollama, custom), custom);
        assert_eq!(effective_base_url(Provider::Openrouter, custom), custom);
    }

    #[test]
    fn test_effective_model_defaults() {
        let anthropic_default = ANTHROPIC_DEFAULT_MODEL;
        assert_eq!(effective_model(Provider::Openai, anthropic_default), "gpt-4o");
        assert_eq!(
            effective_model(Provider::Openrouter, anthropic_default),
            "minimax/minimax-m2.5"
        );
        assert_eq!(effective_model(Provider::Ollama, anthropic_default), "llama3.1");
        assert_eq!(
            effective_model(Provider::Anthropic, anthropic_default),
            anthropic_default
        );
    }

    #[test]
    fn test_openai_response_parsing() {
        let json = r#"{
            "choices": [
                {
                    "message": {
                        "role": "assistant",
                        "content": "Hello from OpenAI!"
                    }
                }
            ]
        }"#;
        let response: OaiResponse = serde_json::from_str(json).unwrap();
        assert_eq!(response.choices.len(), 1);
        assert_eq!(
            response.choices[0].message.content,
            Some("Hello from OpenAI!".to_string())
        );
    }

    #[test]
    fn test_openai_response_empty_choices() {
        let json = r#"{"choices": []}"#;
        let response: OaiResponse = serde_json::from_str(json).unwrap();
        let text = response
            .choices
            .first()
            .and_then(|c| c.message.content.as_deref())
            .unwrap_or("")
            .to_string();
        assert_eq!(text, "");
    }
}
