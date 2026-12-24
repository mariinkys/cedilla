use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cosmic::widget::{image, svg};
use frostmark::MarkState;
use widgets::gif::Frames;

/// An image in the Markdown preview
#[derive(Clone)]
pub enum PreviewImage {
    Still(image::Handle),
    /// An animated GIF, already decoded into frames
    Animated(Arc<Frames>),
}

pub struct MarkdownPreview {
    /// Markdown Preview state
    pub markstate: MarkState,
    /// Images in the Markdown preview
    pub images: HashMap<String, PreviewImage>,
    /// SVGs in the Markdown preview
    pub svgs: HashMap<String, svg::Handle>,
    /// Keep track of images in progress/downloading
    pub images_in_progress: HashSet<String>,
    /// Whether some text of the preview is selected
    pub has_selection: bool,
}

impl MarkdownPreview {
    pub fn update_content(&mut self, text: &str) {
        self.markstate = MarkState::with_html_and_markdown(text);
    }

    pub fn insert_image(&mut self, url: String, bytes: Vec<u8>) {
        self.images
            .insert(url, PreviewImage::Still(image::Handle::from_bytes(bytes)));
    }
    pub fn insert_gif(&mut self, url: String, frames: Arc<Frames>) {
        self.images.insert(url, PreviewImage::Animated(frames));
    }
    pub fn insert_svg(&mut self, url: String, bytes: Vec<u8>) {
        self.svgs.insert(url, svg::Handle::from_memory(bytes));
    }
}
