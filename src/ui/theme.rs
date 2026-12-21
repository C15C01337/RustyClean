//! Colors. A dark, calm palette where color always carries meaning:
//! green = safe, amber = review, red = caution, slate = locked, cyan = interactive.

use crate::model::{Category, Safety};
use ratatui::style::Color;

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const BG: Color = rgb(0x16161e);
pub const BAR: Color = rgb(0x1f2335);
pub const PANEL_EDGE: Color = rgb(0x3b4261);
pub const SEL: Color = rgb(0x2d3a5c);
pub const HOVER: Color = rgb(0x232a42);
pub const FG: Color = rgb(0xc0caf5);
pub const BRIGHT: Color = rgb(0xe6ebff);
pub const DIM: Color = rgb(0x8189b3);
pub const FAINT: Color = rgb(0x4a5175);
pub const ACCENT: Color = rgb(0x7dcfff);
pub const ACCENT_HI: Color = rgb(0xb4e6ff);
pub const PURPLE: Color = rgb(0xbb9af7);
pub const SAFE: Color = rgb(0x9ece6a);
pub const REVIEW: Color = rgb(0xe0af68);
pub const CAUTION: Color = rgb(0xf7768e);
pub const LOCKED: Color = rgb(0x6b7394);
pub const BTN: Color = rgb(0x343b58);
pub const BTN_HOVER: Color = rgb(0x4a5480);
pub const ON_COLOR: Color = rgb(0x11131c);

pub fn safety(s: Safety) -> Color {
    match s {
        Safety::Safe => SAFE,
        Safety::Review => REVIEW,
        Safety::Caution => CAUTION,
        Safety::Protected => LOCKED,
    }
}

pub fn category(c: Category) -> Color {
    match c {
        Category::AiAgents => rgb(0xbb9af7),
        Category::Browser => rgb(0x7dcfff),
        Category::Temp => rgb(0x73daca),
        Category::NodeModules => rgb(0x9ece6a),
        Category::VirtualEnvs => rgb(0xe0af68),
        Category::BuildArtifacts => rgb(0xff9e64),
        Category::PackageCaches => rgb(0x7aa2f7),
        Category::Docker => rgb(0x2ac3de),
        Category::MlModels => rgb(0xf7768e),
        Category::AppCaches => rgb(0xa9b1d6),
        Category::System => rgb(0x89ddff),
    }
}

/// Mix `c` into `base` by `t` (0 = base, 1 = c).
pub fn blend(c: Color, base: Color, t: f32) -> Color {
    match (c, base) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let mix = |a: u8, b: u8| (b as f32 + (a as f32 - b as f32) * t).round() as u8;
            Color::Rgb(mix(r1, r2), mix(g1, g2), mix(b1, b2))
        }
        _ => c,
    }
}
