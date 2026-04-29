use ratatui::style::{Color, Style};

#[derive(Debug, Clone)]
pub struct Theme {
    pub bg: Color,
    pub fg: Color,
    pub accent: Color,
    pub spotlight: Color,
    pub dim: Color,
    pub border: Color,
    pub concept_done: Color,
    pub concept_current: Color,
    pub concept_pending: Color,
    pub selected_bg: Color,
    pub status_bg: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            bg: Color::Rgb(30, 30, 46),       // Dark background (catppuccin-mocha base)
            fg: Color::Rgb(205, 214, 244),     // Light foreground
            accent: Color::Rgb(137, 180, 250), // Blue accent
            spotlight: Color::Rgb(249, 226, 175), // Yellow spotlight
            dim: Color::Rgb(88, 91, 112),      // Dimmed text
            border: Color::Rgb(69, 71, 90),    // Subtle borders
            concept_done: Color::Rgb(166, 227, 161),    // Green
            concept_current: Color::Rgb(249, 226, 175), // Yellow
            concept_pending: Color::Rgb(88, 91, 112),   // Gray
            selected_bg: Color::Rgb(49, 50, 68),        // Selection background
            status_bg: Color::Rgb(24, 24, 37),           // Status bar bg
        }
    }
}

impl Theme {
    pub fn base_style(&self) -> Style {
        Style::default().fg(self.fg).bg(self.bg)
    }

    pub fn border_style(&self) -> Style {
        Style::default().fg(self.border)
    }

    pub fn accent_style(&self) -> Style {
        Style::default().fg(self.accent)
    }

    pub fn dim_style(&self) -> Style {
        Style::default().fg(self.dim)
    }

    pub fn selected_style(&self) -> Style {
        Style::default().fg(self.fg).bg(self.selected_bg)
    }

    pub fn spotlight_style(&self) -> Style {
        Style::default().fg(self.spotlight)
    }
}
