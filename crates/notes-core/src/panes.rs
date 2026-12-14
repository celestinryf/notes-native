#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Sidebar,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneLimits {
    pub min: i32,
    pub max: i32,
    pub default: i32,
}

pub const EDITOR_MIN: i32 = 320;

impl Pane {
    pub fn limits(self) -> PaneLimits {
        match self {
            Self::Sidebar => PaneLimits { min: 160, max: 420, default: 232 },
            Self::List => PaneLimits { min: 220, max: 560, default: 300 },
        }
    }

    pub fn clamp(self, value: f64) -> i32 {
        let lim = self.limits();
        if !value.is_finite() {
            return lim.default;
        }
        (value + 0.5).floor().clamp(f64::from(lim.min), f64::from(lim.max)) as i32
    }
}
