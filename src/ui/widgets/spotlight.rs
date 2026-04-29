/// Spotlight state tracks which lines should be highlighted in the code view.
/// Phase 1: This is a stub — no active spotlight. The data structures and
/// style logic exist for Phase 2 to use.
#[derive(Debug, Default)]
pub struct SpotlightState {
    pub spotlight_lines: Vec<usize>,
    #[allow(dead_code)]
    pub dim_others: bool,
}

impl SpotlightState {
    pub fn new() -> Self {
        Self {
            spotlight_lines: Vec::new(),
            dim_others: false,
        }
    }

    #[allow(dead_code)]
    pub fn set_spotlight(&mut self, lines: Vec<usize>) {
        self.spotlight_lines = lines;
        self.dim_others = !self.spotlight_lines.is_empty();
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.spotlight_lines.clear();
        self.dim_others = false;
    }
}
