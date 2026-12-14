//
// Original code by: Mrmayman <navneetkrishna22@gmail.com>
// https://github.com/Mrmayman/frostmark
//

#![allow(clippy::collapsible_if)]

mod pdf;
mod renderer;
mod state;
mod structs;
mod style;
mod typst_world;
mod widgets;

pub use state::MarkState;
pub use structs::{ImageInfo, MarkWidget, RubyMode, UpdateMsg};
pub use style::Style;

// PDF export (used by cedilla's src/app/core/utils/pdf.rs)
pub use pdf::{render_typst_pdf, typst_compiles};
pub use renderer::mermaid::render_mermaid_svg;
pub use renderer::strong_direction;
pub use renderer::typst::render_typst_png;
