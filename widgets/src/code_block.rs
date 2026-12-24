// SPDX-License-Identifier: GPL-3.0

//! A read-only block of code with syntax highlighting, that can show a
//! selection just like [`SelectableRich`](crate::SelectableRich).
//!
//! Highlighting and laying out long code is slow, and the code changes with every
//! key typed in the editor. So every line is a text of its own, and only the ones
//! that changed are laid out again. The colors of the lines below a change may
//! change too (think of an opening `/*`), so those are checked a few at a time,
//! on the next redraws.

use std::ops::Range;

use cosmic::iced::advanced::text::Highlighter as _;
use cosmic::iced::advanced::text::{self, Alignment};
use cosmic::iced::advanced::widget::text::{Catalog as TextCatalog, Style, draw as draw_text};
use cosmic::iced::advanced::widget::{Operation, Tree, Widget, tree};
use cosmic::iced::advanced::{Clipboard, Layout, Renderer as _, Shell, layout, mouse, renderer};
use cosmic::iced::highlighter::{Highlighter, Settings, Theme as HighlightTheme};
use cosmic::iced::{Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Size, window};

use crate::selection::Block;
use crate::text_editor::{Catalog, Status};

const PADDING: f32 = 20.0;

/// Lines to highlight at once when the code is shown for the first time. Enough
/// to fill the screen, so that the colors don't appear late.
const FIRST_PASS_LINES: usize = 200;
/// Lines to highlight in each of the following layouts. Fewer lines take longer to
/// update all the colors, but leave more time in each frame for everything else.
const PASS_LINES: usize = 25;

/// Everything except the code that affects how the text looks.
#[derive(Clone, PartialEq)]
struct Appearance {
    /// Language and theme to highlight the code with
    highlight: Option<Settings>,
    size: Pixels,
    font: Font,
}

/// A piece of a line with the same color and font.
type Piece = (Range<usize>, Option<Color>, Font);

struct Line {
    text: String,
    /// Empty until the line is highlighted
    pieces: Vec<Piece>,
    /// `block` doesn't show the current text and pieces yet
    is_outdated: bool,
    block: Block,
}

impl Line {
    fn new(text: &str) -> Self {
        Self {
            text: text.to_string(),
            pieces: Vec::new(),
            is_outdated: true,
            block: Block::default(),
        }
    }

    fn highlight(&mut self, highlighter: &mut Highlighter, base: Font) {
        let pieces: Vec<Piece> = highlighter
            .highlight_line(&self.text)
            .map(|(range, highlight)| {
                let font = highlight.font().map_or(base, |font| Font {
                    weight: font.weight,
                    style: font.style,
                    ..base
                });
                (range, highlight.color(), font)
            })
            .collect();

        if self.pieces != pieces {
            self.pieces = pieces;
            self.is_outdated = true;
        }
    }

    fn layout(&mut self, renderer: &cosmic::Renderer, appearance: &Appearance, bounds: Size) {
        let size = appearance.size;

        if !self.is_outdated
            && self
                .block
                .resize(renderer, bounds, size, Alignment::Default)
        {
            return;
        }

        let span = |text| {
            text::Span::<(), Font>::new(text)
                .size(size)
                .font(appearance.font)
        };
        let spans: Vec<_> = if self.pieces.is_empty() {
            vec![span(self.text.as_str())]
        } else {
            self.pieces
                .iter()
                .map(|(range, color, font)| {
                    span(&self.text[range.clone()])
                        .font(*font)
                        .color_maybe(*color)
                })
                .collect()
        };

        self.block
            .set_spans(renderer, &spans, bounds, size, Alignment::Default);
        self.is_outdated = false;
    }
}

pub struct CodeBlock {
    code: String,
    appearance: Appearance,
}

impl CodeBlock {
    pub fn new(code: impl Into<String>, size: impl Into<Pixels>, font: Font) -> Self {
        Self {
            code: code.into(),
            appearance: Appearance {
                highlight: None,
                size: size.into(),
                font,
            },
        }
    }

    /// Highlights the syntax of the given language.
    pub fn highlight(mut self, language: &str, theme: HighlightTheme) -> Self {
        self.appearance.highlight = Some(Settings {
            theme,
            token: language.to_string(),
        });
        self
    }
}

#[derive(Default)]
struct State {
    code: String,
    appearance: Option<Appearance>,
    lines: Vec<Line>,
    highlighter: Option<Highlighter>,
}

impl State {
    /// Updates the lines to match the given code, keeping the ones that didn't change.
    fn set_code(&mut self, code: &str, appearance: &Appearance) {
        if self.appearance.as_ref() != Some(appearance) {
            *self = Self {
                highlighter: appearance.highlight.as_ref().map(Highlighter::new),
                appearance: Some(appearance.clone()),
                ..Self::default()
            };
        } else if self.code == code {
            return;
        }
        self.code = code.to_string();

        let new: Vec<&str> = code.split('\n').collect();
        let is_same = |(line, text): &(&Line, &&str)| line.text == **text;

        let above = self.lines.iter().zip(&new).take_while(is_same).count();
        let below = self.lines[above..]
            .iter()
            .rev()
            .zip(new[above..].iter().rev())
            .take_while(is_same)
            .count();

        let changed = new[above..new.len() - below].iter().copied();
        let end = self.lines.len() - below;
        self.lines.splice(above..end, changed.map(Line::new));

        if let Some(highlighter) = &mut self.highlighter {
            // This may go back some more lines, to the last state it remembers
            if above < highlighter.current_line() {
                highlighter.change_line(above);
            }
        }
    }

    /// Highlights the next `count` lines, if there are any left.
    fn highlight(&mut self, count: usize, font: Font) {
        if let Some(highlighter) = &mut self.highlighter {
            let next = highlighter.current_line().min(self.lines.len());
            for line in self.lines[next..].iter_mut().take(count) {
                line.highlight(highlighter, font);
            }
        }
    }

    fn is_highlighted(&self) -> bool {
        self.highlighter
            .as_ref()
            .is_none_or(|highlighter| highlighter.current_line() >= self.lines.len())
    }

    /// The texts and where they are.
    fn blocks<'a>(
        &'a mut self,
        layout: Layout<'a>,
    ) -> impl Iterator<Item = (&'a mut Block, Rectangle)> {
        self.lines
            .iter_mut()
            .map(|line| &mut line.block)
            .zip(line_bounds(layout))
    }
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
        let state = tree.state.downcast_mut::<State>();
        let appearance = &self.appearance;

        let pass = if state.lines.is_empty() {
            FIRST_PASS_LINES
        } else {
            PASS_LINES
        };
        state.set_code(&self.code, appearance);
        state.highlight(pass, appearance.font);

        layout::padded(limits, Length::Fill, Length::Shrink, PADDING, |limits| {
            let bounds = limits.max();
            let mut size = Size::ZERO;

            let lines = state
                .lines
                .iter_mut()
                .map(|line| {
                    line.layout(renderer, appearance, bounds);

                    let line_size = line.block.size();
                    let node = layout::Node::new(line_size).move_to(Point::new(0.0, size.height));
                    size.width = size.width.max(line_size.width);
                    size.height += line_size.height;
                    node
                })
                .collect();

            layout::Node::with_children(size, lines)
        })
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &cosmic::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();

        // Every layout highlights some more lines
        if matches!(event, Event::Window(window::Event::RedrawRequested(_)))
            && !state.is_highlighted()
        {
            shell.invalidate_layout();
            shell.request_redraw();
        }
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &cosmic::Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        for (block, bounds) in state.blocks(layout) {
            operation.custom(None, bounds, block);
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
        if !layout.bounds().intersects(viewport) {
            return;
        }

        let style = Catalog::style(theme, &<Theme as Catalog>::default(), Status::Active, true);

        renderer.fill_quad(
            renderer::Quad {
                bounds: layout.bounds(),
                border: style.border,
                ..Default::default()
            },
            style.background,
        );

        let state = tree.state.downcast_ref::<State>();
        for (line, bounds) in state.lines.iter().zip(line_bounds(layout)) {
            if !bounds.intersects(viewport) {
                continue;
            }

            line.block.draw_selection(renderer, bounds);
            draw_text(
                renderer,
                defaults,
                bounds,
                &line.block.paragraph,
                Style {
                    color: Some(style.value),
                    ..Default::default()
                },
                viewport,
            );
        }
    }
}

fn line_bounds(layout: Layout<'_>) -> impl Iterator<Item = Rectangle> {
    layout
        .children()
        .flat_map(|text| text.children())
        .map(|line| line.bounds())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn appearance() -> Appearance {
        Appearance {
            highlight: Some(Settings {
                theme: HighlightTheme::InspiredGitHub,
                token: "rust".to_string(),
            }),
            size: Pixels(16.0),
            font: Font::MONOSPACE,
        }
    }

    /// Highlights everything, and returns how many lines have to be laid out again.
    fn finish(state: &mut State) -> usize {
        while !state.is_highlighted() {
            state.highlight(PASS_LINES, Font::MONOSPACE);
        }
        let outdated = state.lines.iter().filter(|line| line.is_outdated).count();
        for line in &mut state.lines {
            line.is_outdated = false;
        }
        outdated
    }

    #[test]
    fn edits_give_the_same_result_as_starting_over() {
        let mut lines: Vec<String> = (0..180).map(|n| format!("let a{n} = \"{n}\";")).collect();
        let mut state = State::default();
        state.set_code(&lines.join("\n"), &appearance());
        assert_eq!(finish(&mut state), 180);

        type Edit = fn(&mut Vec<String>);
        let edits: [(Edit, usize); 7] = [
            // Only the lines that look different are laid out again
            (|lines| lines[120].push_str(" // b"), 1),
            (|lines| lines.insert(60, "fn b() {}".to_string()), 1),
            (|lines| drop(lines.remove(10)), 0),
            (|lines| lines.push(String::new()), 1),
            // This one changes the color of everything below, and this one restores it
            (|lines| lines[100] = "/*".to_string(), 80),
            (|lines| lines[100] = "*/".to_string(), 80),
            (|lines| lines.truncate(1), 0),
        ];

        for (index, (edit, outdated)) in edits.into_iter().enumerate() {
            edit(&mut lines);
            state.set_code(&lines.join("\n"), &appearance());
            assert_eq!(finish(&mut state), outdated, "edit {index}");

            let mut fresh = State::default();
            fresh.set_code(&lines.join("\n"), &appearance());
            finish(&mut fresh);

            assert_eq!(state.lines.len(), lines.len());
            for (line, fresh) in state.lines.iter().zip(&fresh.lines) {
                assert_eq!(line.text, fresh.text);
                assert_eq!(line.pieces, fresh.pieces, "edit {index}: {}", line.text);
            }
        }
    }
}
