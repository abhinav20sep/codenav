use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Anthropic,
    Openai,
    Openrouter,
    Ollama,
    Custom,
}

impl Default for Provider {
    fn default() -> Self {
        Provider::Openrouter
    }
}

impl std::fmt::Display for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Provider::Anthropic => write!(f, "Anthropic"),
            Provider::Openai => write!(f, "OpenAI"),
            Provider::Openrouter => write!(f, "OpenRouter"),
            Provider::Ollama => write!(f, "Ollama"),
            Provider::Custom => write!(f, "Custom"),
        }
    }
}

impl Provider {
    /// The environment variable name for this provider's API key, if any.
    pub fn env_var_name(&self) -> Option<&'static str> {
        match self {
            Provider::Anthropic => Some("ANTHROPIC_API_KEY"),
            Provider::Openai => Some("OPENAI_API_KEY"),
            Provider::Openrouter => Some("OPENROUTER_API_KEY"),
            Provider::Ollama => None,
            Provider::Custom => None,
        }
    }

    /// All provider variants in order.
    pub fn all() -> &'static [Provider] {
        &[
            Provider::Anthropic,
            Provider::Openai,
            Provider::Openrouter,
            Provider::Ollama,
            Provider::Custom,
        ]
    }

    /// Next provider in the cycle.
    pub fn next(self) -> Provider {
        let all = Self::all();
        let idx = all.iter().position(|&p| p == self).unwrap_or(0);
        all[(idx + 1) % all.len()]
    }

    /// Previous provider in the cycle.
    pub fn prev(self) -> Provider {
        let all = Self::all();
        let idx = all.iter().position(|&p| p == self).unwrap_or(0);
        all[(idx + all.len() - 1) % all.len()]
    }

    /// Default model for this provider.
    pub fn default_model(&self) -> &'static str {
        match self {
            Provider::Anthropic => "claude-sonnet-4-20250514",
            Provider::Openai => "gpt-4o",
            Provider::Openrouter => "minimax/minimax-m2.5",
            Provider::Ollama => "llama3.1",
            Provider::Custom => "default",
        }
    }

    /// Default base URL for this provider.
    pub fn default_base_url(&self) -> &'static str {
        match self {
            Provider::Anthropic => "https://api.anthropic.com",
            Provider::Openai => "https://api.openai.com",
            Provider::Openrouter => "https://openrouter.ai/api",
            Provider::Ollama => "http://localhost:11434",
            Provider::Custom => "http://localhost:8080",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiConfig {
    #[serde(default)]
    pub provider: Provider,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_base_url")]
    pub base_url: String,
}

fn default_model() -> String {
    "minimax/minimax-m2.5".to_string()
}

fn default_base_url() -> String {
    "https://openrouter.ai/api".to_string()
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: Provider::Openrouter,
            api_key: String::new(),
            model: default_model(),
            base_url: default_base_url(),
        }
    }
}

fn is_localhost(url: &str) -> bool {
    url.contains("localhost") || url.contains("127.0.0.1")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub project_path: PathBuf,
    pub theme: String,
    pub no_ai: bool,
    #[serde(default)]
    pub ai: AiConfig,
}

impl Config {
    pub fn load(project_path: &Path) -> Result<Self> {
        let config_path = project_path.join(".codenav").join("config.toml");
        if config_path.exists() {
            let content = std::fs::read_to_string(&config_path)?;
            let mut config: Config = toml::from_str(&content)?;
            config.project_path = project_path.to_path_buf();
            Ok(config)
        } else {
            Ok(Self::default_for(project_path))
        }
    }

    pub fn default_for(project_path: &Path) -> Self {
        Self {
            project_path: project_path.to_path_buf(),
            theme: "default".to_string(),
            no_ai: false,
            ai: AiConfig::default(),
        }
    }

    /// Get the effective API key (config file or per-provider env var).
    pub fn effective_api_key(&self) -> Option<String> {
        // 1. Config file key always takes priority
        if !self.ai.api_key.is_empty() {
            return Some(self.ai.api_key.clone());
        }
        // 2. Per-provider env var
        match self.ai.provider {
            Provider::Anthropic => std::env::var("ANTHROPIC_API_KEY").ok(),
            Provider::Openai => std::env::var("OPENAI_API_KEY").ok(),
            Provider::Openrouter => std::env::var("OPENROUTER_API_KEY").ok(),
            Provider::Ollama => Some(String::new()),
            Provider::Custom => {
                if is_localhost(&self.ai.base_url) {
                    Some(String::new())
                } else {
                    None
                }
            }
        }
    }

    /// Save config to `.codenav/config.toml`.
    pub fn save(&self) -> Result<()> {
        let config_dir = self.project_path.join(".codenav");
        std::fs::create_dir_all(&config_dir)?;
        let config_path = config_dir.join("config.toml");
        let toml_str = toml::to_string_pretty(self)?;
        std::fs::write(&config_path, toml_str)?;
        Ok(())
    }

    /// Check if AI features are available.
    pub fn ai_available(&self) -> bool {
        if self.no_ai {
            return false;
        }
        match self.ai.provider {
            Provider::Ollama => true,
            Provider::Custom if is_localhost(&self.ai.base_url) => true,
            _ => self.effective_api_key().is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = Config::default_for(Path::new("/tmp/test"));
        assert_eq!(config.project_path, PathBuf::from("/tmp/test"));
        assert_eq!(config.theme, "default");
        assert!(!config.no_ai);
        assert_eq!(config.ai.provider, Provider::Openrouter);
        assert_eq!(config.ai.model, "minimax/minimax-m2.5");
        assert_eq!(config.ai.base_url, "https://openrouter.ai/api");
        assert!(config.ai.api_key.is_empty());
    }

    #[test]
    fn test_ai_available_no_key() {
        let had_key = std::env::var("OPENROUTER_API_KEY").ok();
        std::env::remove_var("OPENROUTER_API_KEY");

        let config = Config::default_for(Path::new("/tmp/test"));
        assert!(!config.ai_available());

        if let Some(key) = had_key {
            std::env::set_var("OPENROUTER_API_KEY", key);
        }
    }

    #[test]
    fn test_ai_available_with_config_key() {
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.api_key = "sk-test-key".to_string();
        assert!(config.ai_available());
    }

    #[test]
    fn test_ai_available_with_no_ai_flag() {
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.api_key = "sk-test-key".to_string();
        config.no_ai = true;
        assert!(!config.ai_available());
    }

    #[test]
    fn test_effective_api_key_from_config() {
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.api_key = "sk-from-config".to_string();
        assert_eq!(config.effective_api_key(), Some("sk-from-config".to_string()));
    }

    #[test]
    fn test_effective_api_key_empty_config_no_env() {
        let had_key = std::env::var("OPENROUTER_API_KEY").ok();
        std::env::remove_var("OPENROUTER_API_KEY");

        let config = Config::default_for(Path::new("/tmp/test"));
        assert_eq!(config.effective_api_key(), None);

        if let Some(key) = had_key {
            std::env::set_var("OPENROUTER_API_KEY", key);
        }
    }

    #[test]
    fn test_config_serialization_roundtrip() {
        let config = Config::default_for(Path::new("/tmp/test"));
        let toml_str = toml::to_string(&config).unwrap();
        let deserialized: Config = toml::from_str(&toml_str).unwrap();
        assert_eq!(deserialized.theme, "default");
        assert_eq!(deserialized.ai.model, "minimax/minimax-m2.5");
        assert_eq!(deserialized.ai.provider, Provider::Openrouter);
    }

    #[test]
    fn test_config_load_nonexistent_path() {
        let config = Config::load(Path::new("/tmp/codenav_nonexistent_test_path_xyz"))
            .unwrap();
        assert_eq!(config.theme, "default");
    }

    #[test]
    fn test_provider_default_is_openrouter() {
        assert_eq!(Provider::default(), Provider::Openrouter);
    }

    #[test]
    fn test_provider_serialization_roundtrip() {
        let providers = [
            Provider::Anthropic,
            Provider::Openai,
            Provider::Openrouter,
            Provider::Ollama,
            Provider::Custom,
        ];
        for &p in &providers {
            let mut config = Config::default_for(Path::new("/tmp/test"));
            config.ai.provider = p;
            let toml_str = toml::to_string(&config).unwrap();
            let deserialized: Config = toml::from_str(&toml_str).unwrap();
            assert_eq!(deserialized.ai.provider, p);
        }
    }

    #[test]
    fn test_effective_api_key_per_provider() {
        // Ollama always returns Some (empty key is fine)
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.provider = Provider::Ollama;
        assert_eq!(config.effective_api_key(), Some(String::new()));

        // Custom with localhost returns Some (empty key)
        config.ai.provider = Provider::Custom;
        config.ai.base_url = "http://localhost:1234".to_string();
        assert_eq!(config.effective_api_key(), Some(String::new()));

        // Custom with remote host and no key returns None
        config.ai.base_url = "https://remote.example.com".to_string();
        assert_eq!(config.effective_api_key(), None);
    }

    #[test]
    fn test_ai_available_ollama_no_key() {
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.provider = Provider::Ollama;
        assert!(config.ai_available());
    }

    #[test]
    fn test_ai_available_custom_localhost() {
        let mut config = Config::default_for(Path::new("/tmp/test"));
        config.ai.provider = Provider::Custom;
        config.ai.base_url = "http://localhost:1234".to_string();
        assert!(config.ai_available());
    }

    #[test]
    fn test_provider_display() {
        assert_eq!(format!("{}", Provider::Anthropic), "Anthropic");
        assert_eq!(format!("{}", Provider::Openai), "OpenAI");
        assert_eq!(format!("{}", Provider::Openrouter), "OpenRouter");
        assert_eq!(format!("{}", Provider::Ollama), "Ollama");
        assert_eq!(format!("{}", Provider::Custom), "Custom");
    }

    #[test]
    fn test_provider_env_var_name() {
        assert_eq!(Provider::Anthropic.env_var_name(), Some("ANTHROPIC_API_KEY"));
        assert_eq!(Provider::Openai.env_var_name(), Some("OPENAI_API_KEY"));
        assert_eq!(Provider::Openrouter.env_var_name(), Some("OPENROUTER_API_KEY"));
        assert_eq!(Provider::Ollama.env_var_name(), None);
        assert_eq!(Provider::Custom.env_var_name(), None);
    }

    #[test]
    fn test_provider_cycling() {
        assert_eq!(Provider::Anthropic.next(), Provider::Openai);
        assert_eq!(Provider::Custom.next(), Provider::Anthropic); // wraps
        assert_eq!(Provider::Anthropic.prev(), Provider::Custom); // wraps
        assert_eq!(Provider::Openai.prev(), Provider::Anthropic);

        // Full cycle forward
        let mut p = Provider::Anthropic;
        for _ in 0..5 {
            p = p.next();
        }
        assert_eq!(p, Provider::Anthropic); // back to start
    }

    #[test]
    fn test_provider_all() {
        let all = Provider::all();
        assert_eq!(all.len(), 5);
        assert_eq!(all[0], Provider::Anthropic);
        assert_eq!(all[4], Provider::Custom);
    }

    #[test]
    fn test_config_save_and_reload() {
        let dir = std::env::temp_dir().join("codenav_test_save");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut config = Config::default_for(&dir);
        config.ai.provider = Provider::Openai;
        config.ai.model = "gpt-4o".to_string();
        config.save().unwrap();

        let reloaded = Config::load(&dir).unwrap();
        assert_eq!(reloaded.ai.provider, Provider::Openai);
        assert_eq!(reloaded.ai.model, "gpt-4o");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_backward_compat_no_provider_field() {
        // Simulates an old config.toml without a provider field
        // Missing provider defaults to Provider::default() (Openrouter)
        let toml_str = r#"
            project_path = "/tmp/test"
            theme = "default"
            no_ai = false

            [ai]
            api_key = "sk-test"
            model = "claude-sonnet-4-20250514"
            base_url = "https://api.anthropic.com"
        "#;
        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.ai.provider, Provider::Openrouter);
    }
}
