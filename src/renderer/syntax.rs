use ratatui::style::{Color, Modifier, Style};
use syntect::highlighting::{FontStyle, ThemeSet};
use syntect::parsing::SyntaxSet;

/// A line of highlighted text: Vec of (Style, text) spans.
pub type HighlightedLine = Vec<(Style, String)>;

/// Highlight source code and return styled lines suitable for ratatui rendering.
pub fn highlight_code(code: &str, file_ext: &str) -> Vec<HighlightedLine> {
    let ss = SyntaxSet::load_defaults_newlines();
    let ts = ThemeSet::load_defaults();
    let theme = &ts.themes["base16-ocean.dark"];

    let syntax = ss
        .find_syntax_by_extension(file_ext)
        .unwrap_or_else(|| ss.find_syntax_plain_text());

    let mut highlighter = syntect::easy::HighlightLines::new(syntax, theme);

    code.lines()
        .map(|line| {
            let ranges = highlighter
                .highlight_line(line, &ss)
                .unwrap_or_default();
            ranges
                .into_iter()
                .map(|(style, text)| {
                    let ratatui_style = syntect_to_ratatui_style(&style);
                    (ratatui_style, text.to_string())
                })
                .collect()
        })
        .collect()
}

fn syntect_to_ratatui_style(style: &syntect::highlighting::Style) -> Style {
    let fg = Color::Rgb(
        style.foreground.r,
        style.foreground.g,
        style.foreground.b,
    );

    let mut ratatui_style = Style::default().fg(fg);

    if style.font_style.contains(FontStyle::BOLD) {
        ratatui_style = ratatui_style.add_modifier(Modifier::BOLD);
    }
    if style.font_style.contains(FontStyle::ITALIC) {
        ratatui_style = ratatui_style.add_modifier(Modifier::ITALIC);
    }
    if style.font_style.contains(FontStyle::UNDERLINE) {
        ratatui_style = ratatui_style.add_modifier(Modifier::UNDERLINED);
    }

    ratatui_style
}
