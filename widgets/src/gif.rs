// SPDX-License-Identifier: GPL-3.0

//! An animated GIF that plays itself: it picks the frame for the current time
//! on each redraw and asks for the next redraw when that frame ends, so the
//! app's `view` is never rebuilt just to animate it.

use std::sync::Arc;

use cosmic::iced::core::clipboard::Clipboard;
use cosmic::iced::core::image::{self, FilterMethod};
use cosmic::iced::core::layout::{self, Layout};
use cosmic::iced::core::renderer;
use cosmic::iced::core::widget::{Widget, tree};
use cosmic::iced::core::{ContentFit, Element, Length, Rectangle, Rotation, Shell, Size, border};
use cosmic::iced::event::Event;
use cosmic::iced::mouse;
use cosmic::iced::time::{Duration, Instant};
use cosmic::iced::widget::image as image_widget;
use cosmic::iced::window;

/// The decoded frames of an animated GIF.
#[derive(Debug)]
pub struct Frames {
    /// Each frame with how long it is shown
    frames: Vec<(image::Handle, Duration)>,
    /// Length of one loop
    total: Duration,
}

impl Frames {
    /// Returns `None` if `frames` is empty.
    pub fn new(frames: Vec<(image::Handle, Duration)>) -> Option<Self> {
        let total = frames.iter().map(|(_, delay)| *delay).sum();
        (!frames.is_empty()).then_some(Self { frames, total })
    }

    /// The frame shown `elapsed` after the start, and how long until the next one.
    fn at(&self, elapsed: Duration) -> (usize, Duration) {
        if self.total.is_zero() {
            return (0, Duration::MAX);
        }

        let nanos = elapsed.as_nanos() % self.total.as_nanos();
        let mut t = Duration::from_nanos(nanos as u64);
        for (index, (_, delay)) in self.frames.iter().enumerate() {
            if t < *delay {
                return (index, *delay - t);
            }
            t -= *delay;
        }
        (0, self.frames[0].1)
    }
}

/// Plays [`Frames`] in a loop.
pub struct Gif {
    frames: Arc<Frames>,
    width: Length,
    height: Length,
}

impl Gif {
    pub fn new(frames: Arc<Frames>) -> Self {
        Self {
            frames,
            width: Length::Shrink,
            height: Length::Shrink,
        }
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }
}

#[derive(Debug, Default)]
struct State {
    /// When the first frame was shown
    start: Option<Instant>,
    /// Frame currently drawn
    index: usize,
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Gif
where
    Renderer: image::Renderer<Handle = image::Handle>,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, self.height)
    }

    fn layout(
        &mut self,
        _tree: &mut tree::Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        // All frames have the size of the GIF's canvas, so the first one will do.
        image_widget::layout(
            renderer,
            limits,
            &self.frames.frames[0].0,
            self.width,
            self.height,
            None,
            ContentFit::Contain,
            Rotation::default(),
            false,
            [0.0; 4],
        )
    }

    fn update(
        &mut self,
        tree: &mut tree::Tree,
        event: &Event,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return;
        };

        // Paused while scrolled out of view; scrolling back redraws and resumes it.
        if !layout.bounds().intersects(viewport) {
            return;
        }

        let state = tree.state.downcast_mut::<State>();
        let start = *state.start.get_or_insert(*now);
        let (index, remaining) = self.frames.at(now.saturating_duration_since(start));
        state.index = index;

        if remaining != Duration::MAX {
            shell.request_redraw_at(*now + remaining);
        }
    }

    fn draw(
        &self,
        tree: &tree::Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let index = tree.state.downcast_ref::<State>().index;
        let handle = &self.frames.frames[index.min(self.frames.frames.len() - 1)].0;

        image_widget::draw(
            renderer,
            layout,
            handle,
            None,
            border::Radius::default(),
            ContentFit::Contain,
            FilterMethod::Linear,
            Rotation::default(),
            1.0,
            1.0,
        );
    }
}

impl<'a, Message, Theme, Renderer> From<Gif> for Element<'a, Message, Theme, Renderer>
where
    Renderer: image::Renderer<Handle = image::Handle> + 'a,
{
    fn from(gif: Gif) -> Self {
        Element::new(gif)
    }
}
