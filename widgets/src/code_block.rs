// SPDX-License-Identifier: GPL-3.0

//! A read-only block of code with syntax highlighting, that can show a
//! selection just like [`SelectableRich`](crate::SelectableRich).

use cosmic::iced::advanced::text::Highlighter as _;
use cosmic::iced::advanced::text::{self, Alignment};
use cosmic::iced::advanced::widget::text::{Catalog as TextCatalog, Style, draw as draw_text};
use cosmic::iced::advanced::widget::{Operation, Tree, Widget, tree};
use cosmic::iced::advanced::{Layout, Renderer as _, layout, mouse, renderer};
use cosmic::iced::highlighter::{Highlighter, Settings, Theme as HighlightTheme};
use cosmic::iced::{Element, Font, Length, Pixels, Rectangle, Size};

use crate::selection::Block;
use crate::text_editor::{Catalog, Status};

const PADDING: f32 = 20.0;

/// Everything that affects how the text looks.
#[derive(Clone, PartialEq)]
struct Source {
    code: String,
    /// Language and theme to highlight the code with
    highlight: Option<Settings>,
    size: Pixels,
    font: Font,
}

impl Source {
    fn spans(&self) -> Vec<text::Span<'_, (), Font>> {
        let span = |text| text::Span::new(text).size(self.size).font(self.font);

        let Some(settings) = &self.highlight else {
            return vec![span(self.code.as_str())];
        };

        let mut highlighter = Highlighter::new(settings);
        let mut spans = Vec::new();

        for (index, line) in self.code.split('\n').enumerate() {
            if index > 0 {
                spans.push(span("\n"));
            }
            for (range, highlight) in highlighter.highlight_line(line) {
                let font = highlight.font().map_or(self.font, |font| Font {
                    weight: font.weight,
                    style: font.style,
                    ..self.font
                });
                spans.push(span(&line[range]).font(font).color_maybe(highlight.color()));
            }
        }

        spans
    }
}

pub struct CodeBlock {
    source: Source,
}

impl CodeBlock {
    pub fn new(code: impl Into<String>, size: impl Into<Pixels>, font: Font) -> Self {
        Self {
            source: Source {
                code: code.into(),
                highlight: None,
                size: size.into(),
                font,
            },
        }
    }

    /// Highlights the syntax of the given language.
    pub fn highlight(mut self, language: &str, theme: HighlightTheme) -> Self {
        self.source.highlight = Some(Settings {
            theme,
            token: language.to_string(),
        });
        self
    }
}

#[derive(Default)]
struct State {
    /// What `block` currently contains
    source: Option<Source>,
    block: Block,
}

impl<Message, Theme> Widget<Message, Theme, cosmic::Renderer> for CodeBlock
where
    Theme: Catalog + TextCatalog,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &cosmic::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let State { source, block } = tree.state.downcast_mut();

        layout::padded(limits, Length::Fill, Length::Shrink, PADDING, |limits| {
            let bounds = limits.max();
            let size = self.source.size;

            // Highlighting is expensive: only do it again if something changed
            let is_same = source.as_ref() == Some(&self.source);
            if !is_same || !block.resize(renderer, bounds, size, Alignment::Default) {
                let spans = self.source.spans();
                block.set_spans(renderer, &spans, bounds, size, Alignment::Default);
                *source = Some(self.source.clone());
            }

            layout::Node::new(block.size())
        })
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &cosmic::Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        operation.custom(None, text_bounds(layout), &mut state.block);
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
        if !layout.bounds().intersects(viewport) {
            return;
        }

        let block = &tree.state.downcast_ref::<State>().block;
        let bounds = text_bounds(layout);
        let style = Catalog::style(theme, &<Theme as Catalog>::default(), Status::Active, true);

        renderer.fill_quad(
            renderer::Quad {
                bounds: layout.bounds(),
                border: style.border,
                ..Default::default()
            },
            style.background,
        );
        block.draw_selection(renderer, bounds);
        draw_text(
            renderer,
            defaults,
            bounds,
            &block.paragraph,
            Style {
                color: Some(style.value),
                ..Default::default()
            },
            viewport,
        );
    }
}

fn text_bounds(layout: Layout<'_>) -> Rectangle {
    layout
        .children()
        .next()
        .map_or(layout.bounds(), |text| text.bounds())
}

impl<'a, Message, Theme> From<CodeBlock> for Element<'a, Message, Theme, cosmic::Renderer>
where
    Message: 'a,
    Theme: Catalog + TextCatalog + 'a,
{
    fn from(block: CodeBlock) -> Self {
        Element::new(block)
    }
}
