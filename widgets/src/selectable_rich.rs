// SPDX-License-Identifier: GPL-3.0

//! Rich text that can show a selection.
//!
//! Adapted from iced's `Rich` widget: https://github.com/iced-rs/iced/blob/master/widget/src/text/rich.rs
//! It only draws the selection. Which part is selected is decided by the
//! [`SelectionArea`](crate::SelectionArea) around it, so that a selection can
//! span several texts.

use cosmic::iced::advanced::text::paragraph::Paragraph as _;
use cosmic::iced::advanced::text::{self, Alignment, LineHeight};
use cosmic::iced::advanced::widget::text::{Catalog, draw as draw_text};
use cosmic::iced::advanced::widget::{Operation, Tree, Widget, tree};
use cosmic::iced::advanced::{
    Clipboard, Layout, Shell, layout, mouse, renderer, text::Renderer as TextRenderer,
};
use cosmic::iced::{Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector};

use crate::selection::{Block, fill};

type Span<'a, Link> = text::Span<'a, Link, Font>;

/// Rich text whose links publish a `Message` when clicked.
pub struct SelectableRich<'a, Message: Clone + 'static> {
    spans: Vec<Span<'a, Message>>,
    width: Length,
    align_x: Alignment,
    hovered_link: Option<usize>,
}

impl<'a, Message: Clone + 'static> SelectableRich<'a, Message> {
    pub fn new(spans: Vec<Span<'a, Message>>) -> Self {
        Self {
            spans,
            width: Length::Shrink,
            align_x: Alignment::Default,
            hovered_link: None,
        }
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    pub fn align_x(mut self, alignment: impl Into<Alignment>) -> Self {
        self.align_x = alignment.into();
        self
    }

    /// The link under the mouse, if any.
    fn link_at(&self, block: &Block, bounds: Rectangle, cursor: mouse::Cursor) -> Option<usize> {
        let position = cursor.position_over(bounds)?;
        let origin = block.origin(bounds);
        let span = block
            .paragraph
            .hit_span(Point::new(position.x - origin.x, position.y - origin.y))?;

        self.spans.get(span)?.link.is_some().then_some(span)
    }
}

struct State<Link> {
    spans: Vec<Span<'static, Link>>,
    span_pressed: Option<usize>,
    block: Block,
}

impl<Message, Theme> Widget<Message, Theme, cosmic::Renderer> for SelectableRich<'_, Message>
where
    Message: Clone + 'static,
    Theme: Catalog,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State<Message>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::<Message> {
            spans: Vec::new(),
            span_pressed: None,
            block: Block::default(),
        })
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &cosmic::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State<Message>>();

        layout::sized(limits, self.width, Length::Shrink, |limits| {
            let bounds = limits.max();
            let size = renderer.default_size();

            let is_same = state.spans == self.spans;
            if !is_same || !state.block.resize(renderer, bounds, size, self.align_x) {
                state
                    .block
                    .set_spans(renderer, &self.spans, bounds, size, self.align_x);
                state.spans = self.spans.iter().cloned().map(Span::to_static).collect();
            }

            state.block.size()
        })
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &cosmic::Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State<Message>>();
        operation.custom(None, layout.bounds(), &mut state.block);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &cosmic::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State<Message>>();

        let hovered_link = self.link_at(&state.block, layout.bounds(), cursor);
        if self.hovered_link != hovered_link {
            self.hovered_link = hovered_link;
            shell.request_redraw();
        }

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if hovered_link.is_some() {
                    state.span_pressed = hovered_link;
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let pressed = state.span_pressed.take();

                if pressed.is_some()
                    && pressed == hovered_link
                    && let Some(link) = pressed.and_then(|span| self.spans[span].link.clone())
                {
                    shell.publish(link);
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &cosmic::Renderer,
    ) -> mouse::Interaction {
        if self.hovered_link.is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut cosmic::Renderer,
        theme: &Theme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }

        let block = &tree.state.downcast_ref::<State<Message>>().block;
        let offset = block.origin(bounds) - Point::ORIGIN;
        let style = theme.style(&Theme::default());

        // Backgrounds of highlighted text (`<mark>`)
        for (index, span) in self.spans.iter().enumerate() {
            if let Some(highlight) = span.highlight {
                for region in block.paragraph.span_bounds(index) {
                    fill(renderer, region + offset, highlight.background);
                }
            }
        }

        block.draw_selection(renderer, bounds);

        // Underlines and strikethroughs
        for (index, span) in self.spans.iter().enumerate() {
            let underline = span.underline || self.hovered_link == Some(index);
            if !underline && !span.strikethrough {
                continue;
            }

            let size = span.size.unwrap_or(block.paragraph.size());
            let color: Color = span.color.or(style.color).unwrap_or(defaults.text_color);
            let baseline = baseline(size, span.line_height.unwrap_or_default());

            for region in block.paragraph.span_bounds(index) {
                let mut line = |y: f32| {
                    let position = region.position() + offset + Vector::new(0.0, y);
                    fill(
                        renderer,
                        Rectangle::new(position, Size::new(region.width, 1.0)),
                        color.into(),
                    );
                };

                if underline {
                    line(baseline - size.0 * 0.08);
                }
                if span.strikethrough {
                    line(baseline - size.0 / 2.0);
                }
            }
        }

        draw_text(
            renderer,
            defaults,
            bounds,
            &block.paragraph,
            style,
            viewport,
        );
    }
}

/// Distance from the top of a line to its baseline.
fn baseline(size: Pixels, line_height: LineHeight) -> f32 {
    size.0 + (line_height.to_absolute(size).0 - size.0) / 2.0
}

impl<'a, Message, Theme> From<SelectableRich<'a, Message>>
    for Element<'a, Message, Theme, cosmic::Renderer>
where
    Message: Clone + 'static,
    Theme: Catalog + 'a,
{
    fn from(text: SelectableRich<'a, Message>) -> Self {
        Element::new(text)
    }
}
