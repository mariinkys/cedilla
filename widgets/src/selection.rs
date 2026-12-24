// SPDX-License-Identifier: GPL-3.0

//! Mouse selection across every [`SelectableRich`](crate::SelectableRich) and
//! [`CodeBlock`](crate::CodeBlock) inside a [`SelectionArea`].
//!
//! The area handles the events and knows what is selected. It reaches the texts
//! with widget operations, which visit them in document order, and gives each
//! one its part of the selection to draw. All of this stays inside the widget
//! tree, so dragging only redraws: the app's `view` is never rebuilt for it.

use std::any::Any;
use std::ops::Range;

use cosmic::iced::advanced::graphics::text::cosmic_text;
use cosmic::iced::advanced::text::paragraph::Paragraph as _;
use cosmic::iced::advanced::text::{
    Alignment, Ellipsize, LineHeight, Renderer as _, Shaping, Text, Wrapping,
};
use cosmic::iced::advanced::widget::operation::{Focusable, Outcome};
use cosmic::iced::advanced::widget::{Id, Operation, Tree, Widget, tree};
use cosmic::iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, clipboard, layout, mouse, overlay, renderer, text,
};
use cosmic::iced::keyboard;
use cosmic::iced::time::{Duration, Instant};
use cosmic::iced::{
    Background, Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector,
    alignment, window,
};

/// Auto-scroll speed: points per second for each point the mouse is outside the
/// visible area, so moving it further away scrolls faster.
const AUTO_SCROLL_SPEED: f32 = 10.0;
/// Time between two auto-scroll steps.
const AUTO_SCROLL_INTERVAL: Duration = Duration::from_millis(16);

type Paragraph = <cosmic::Renderer as text::Renderer>::Paragraph;

/// A position inside one text. Lines are the ones in the source: wrapping
/// doesn't create new ones, but a line break does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct TextPosition {
    line: usize,
    byte: usize,
}

/// A position in the whole area. The order of the fields makes positions
/// compare in reading order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Position {
    /// Index of the text, in document order
    block: usize,
    text: TextPosition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Selection {
    /// Where the selection started
    anchor: Position,
    /// Where the mouse is now, which may be before `anchor`
    head: Position,
}

impl Selection {
    /// The part of the block at `index` that is selected, if any.
    /// `end` is the position after the block's last character.
    fn range_in(&self, index: usize, end: TextPosition) -> Option<Range<TextPosition>> {
        let first = self.anchor.min(self.head);
        let last = self.anchor.max(self.head);

        if index < first.block || index > last.block {
            return None;
        }

        let from = if index == first.block {
            first.text
        } else {
            TextPosition { line: 0, byte: 0 }
        };
        let to = if index == last.block { last.text } else { end };

        (from < to).then_some(from..to)
    }
}

/// The part of a selectable text that the [`SelectionArea`] works with.
#[derive(Default)]
pub(crate) struct Block {
    pub(crate) paragraph: Paragraph,
    /// Selected part and the color to draw it with
    selected: Option<(Range<TextPosition>, Color)>,
}

impl Block {
    /// Where the paragraph is drawn inside `bounds`, which depends on its alignment.
    pub(crate) fn origin(&self, bounds: Rectangle) -> Point {
        bounds.anchor(
            self.paragraph.min_bounds(),
            self.paragraph.align_x(),
            self.paragraph.align_y(),
        )
    }

    pub(crate) fn size(&self) -> Size {
        self.paragraph.min_bounds()
    }

    /// Replaces the text. Shaping it is expensive, so when the text is still
    /// the same use [`Self::resize`] instead.
    pub(crate) fn set_spans<Link>(
        &mut self,
        renderer: &cosmic::Renderer,
        spans: &[text::Span<'_, Link, Font>],
        bounds: Size,
        size: Pixels,
        align_x: Alignment,
    ) {
        let settings = settings(renderer, bounds, size, align_x);
        self.paragraph = Paragraph::with_spans(settings.with_content(spans));
    }

    /// Adapts the text to new bounds, if they changed. Returns `false` if that
    /// isn't enough and the text has to be set again (e.g. new fonts were loaded).
    pub(crate) fn resize(
        &mut self,
        renderer: &cosmic::Renderer,
        bounds: Size,
        size: Pixels,
        align_x: Alignment,
    ) -> bool {
        let settings = settings(renderer, bounds, size, align_x);
        match self.paragraph.compare(settings) {
            text::Difference::None => true,
            text::Difference::Bounds => {
                self.paragraph.resize(bounds);
                true
            }
            text::Difference::Shape => false,
        }
    }

    /// Draws the background of the selected text.
    pub(crate) fn draw_selection(&self, renderer: &mut cosmic::Renderer, bounds: Rectangle) {
        let Some((Range { start, end }, color)) = &self.selected else {
            return;
        };
        let offset = self.origin(bounds) - Point::ORIGIN;
        let from = cosmic_text::Cursor::new(start.line, start.byte);
        let to = cosmic_text::Cursor::new(end.line, end.byte);

        for run in self.paragraph.buffer().layout_runs() {
            if !(start.line..=end.line).contains(&run.line_i) {
                continue;
            }
            for (x, width) in run.highlight(from, to) {
                let region = Rectangle {
                    x,
                    y: run.line_top,
                    width,
                    height: run.line_height,
                };
                fill(renderer, region + offset, (*color).into());
            }
        }
    }

    fn selected_text(&self) -> Option<String> {
        let (Range { start, end }, _) = self.selected.as_ref()?;
        let last_line = end.line.min(self.end().line);

        let lines: Vec<&str> = (start.line..=last_line)
            .filter_map(|index| {
                let line = self.line(index);
                let from = if index == start.line { start.byte } else { 0 };
                let to = if index == end.line {
                    end.byte
                } else {
                    line.len()
                };
                line.get(from..to)
            })
            .collect();

        Some(lines.join("\n"))
    }

    fn line(&self, index: usize) -> &str {
        self.paragraph
            .buffer()
            .lines
            .get(index)
            .map_or("", |line| line.text())
    }

    fn end(&self) -> TextPosition {
        let line = self.paragraph.buffer().lines.len().saturating_sub(1);
        TextPosition {
            line,
            byte: self.line(line).len(),
        }
    }

    /// The text position closest to `point`.
    fn hit(&self, bounds: Rectangle, point: Point) -> TextPosition {
        let origin = self.origin(bounds);

        // `Paragraph::hit_test` doesn't say which line was hit, the buffer does
        self.paragraph
            .buffer()
            .hit(point.x - origin.x, point.y - origin.y)
            .map_or(TextPosition { line: 0, byte: 0 }, |cursor| TextPosition {
                line: cursor.line,
                byte: cursor.index,
            })
    }
}

/// How every selectable text is laid out.
fn settings(
    renderer: &cosmic::Renderer,
    bounds: Size,
    size: Pixels,
    align_x: Alignment,
) -> Text<(), Font> {
    Text {
        content: (),
        bounds,
        size,
        line_height: LineHeight::default(),
        font: renderer.default_font(),
        align_x,
        align_y: alignment::Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::WordOrGlyph,
        ellipsize: Ellipsize::default(),
    }
}

/// Fills a rectangle with a flat background.
pub(crate) fn fill(renderer: &mut cosmic::Renderer, bounds: Rectangle, background: Background) {
    renderer.fill_quad(
        renderer::Quad {
            bounds,
            ..Default::default()
        },
        background,
    );
}

/// Calls a function with every [`Block`] in document order.
struct ForEachBlock<F> {
    index: usize,
    f: F,
}

impl<F: FnMut(usize, Rectangle, &mut Block) + Send> Operation for ForEachBlock<F> {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn custom(&mut self, _id: Option<&Id>, bounds: Rectangle, state: &mut dyn Any) {
        if let Some(block) = state.downcast_mut::<Block>() {
            (self.f)(self.index, bounds, block);
            self.index += 1;
        }
    }
}

/// What happens in a [`SelectionArea`], for the app to react to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SelectionEvent {
    /// The area was clicked. The app should focus it, so that other widgets
    /// stop reacting to the keyboard.
    Focused,
    /// There is some text selected now, or there isn't any more.
    Changed { has_selection: bool },
    /// A selection is being dragged past the top or bottom edge of the visible
    /// area. The app should scroll by this distance.
    AutoScroll(f32),
}

/// Something an operation asks the [`SelectionArea`] to do.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Request {
    SelectAll,
    Clear,
}

/// Selects all the text of the [`SelectionArea`] with the given id.
pub fn select_all(id: Id) -> impl Operation<SelectionEvent> {
    SendRequest {
        id,
        request: Request::SelectAll,
    }
}

/// Clears the selection of the [`SelectionArea`] with the given id.
pub fn clear(id: Id) -> impl Operation<SelectionEvent> {
    SendRequest {
        id,
        request: Request::Clear,
    }
}

struct SendRequest {
    id: Id,
    request: Request,
}

impl Operation<SelectionEvent> for SendRequest {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<SelectionEvent>)) {
        operate(self);
    }

    fn custom(&mut self, id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Any) {
        if id == Some(&self.id)
            && let Some(state) = state.downcast_mut::<State>()
        {
            state.request = Some(self.request);
        }
    }

    fn finish(&self) -> Outcome<SelectionEvent> {
        Outcome::Some(SelectionEvent::Changed {
            has_selection: self.request == Request::SelectAll,
        })
    }
}

/// Produces the selected text, or nothing if there isn't any.
pub fn selected_text() -> impl Operation<String> {
    SelectedText::default()
}

/// Joins the selected text of every block: one line per block, except for
/// blocks that are side by side (e.g. table cells), which are separated by a space.
#[derive(Default)]
struct SelectedText {
    text: String,
    previous: Option<Rectangle>,
}

impl SelectedText {
    fn push(&mut self, bounds: Rectangle, block: &Block) {
        let Some(text) = block.selected_text() else {
            return;
        };

        if let Some(previous) = self.previous.replace(bounds) {
            let same_row =
                bounds.y < previous.y + previous.height && previous.y < bounds.y + bounds.height;
            if !same_row {
                self.text.push('\n');
            } else if !self.text.ends_with(' ') {
                // List markers already end with a space
                self.text.push(' ');
            }
        }
        self.text.push_str(&text);
    }
}

impl Operation<String> for SelectedText {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<String>)) {
        operate(self);
    }

    fn custom(&mut self, _id: Option<&Id>, bounds: Rectangle, state: &mut dyn Any) {
        if let Some(block) = state.downcast_ref::<Block>() {
            self.push(bounds, block);
        }
    }

    fn finish(&self) -> Outcome<String> {
        if self.text.is_empty() {
            Outcome::None
        } else {
            Outcome::Some(self.text.clone())
        }
    }
}

/// Lets the user select and copy the [`SelectableRich`](crate::SelectableRich)
/// texts and [`CodeBlock`](crate::CodeBlock)s inside `content`.
pub struct SelectionArea<'a, Message, Theme> {
    id: Id,
    content: Element<'a, Message, Theme>,
    version: u64,
    color: Color,
    on_event: Box<dyn Fn(SelectionEvent) -> Message + 'a>,
}

impl<'a, Message, Theme> SelectionArea<'a, Message, Theme> {
    /// - `version` identifies the document shown: the selection is dropped when it changes.
    /// - `on_event` is called with every [`SelectionEvent`].
    pub fn new(
        id: Id,
        content: impl Into<Element<'a, Message, Theme>>,
        version: u64,
        color: Color,
        on_event: impl Fn(SelectionEvent) -> Message + 'a,
    ) -> Self {
        Self {
            id,
            content: content.into(),
            version,
            color,
            on_event: Box::new(on_event),
        }
    }

    fn for_each_block(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        f: impl FnMut(usize, Rectangle, &mut Block) + Send,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout,
            renderer,
            &mut ForEachBlock { index: 0, f },
        );
    }

    /// The text position closest to `point`, or `None` if there is no text.
    fn position_at(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        point: Point,
    ) -> Option<Position> {
        let mut closest: Option<((f32, f32), Position)> = None;

        self.for_each_block(tree, layout, renderer, |index, bounds, block| {
            // Height first, so that pointing past the end of a short line picks that line
            let distance = (
                distance_outside(point.y, bounds.y, bounds.height).abs(),
                distance_outside(point.x, bounds.x, bounds.width).abs(),
            );

            if closest.is_none_or(|(best, _)| distance < best) {
                let text = block.hit(bounds, point);
                closest = Some((distance, Position { block: index, text }));
            }
        });

        closest.map(|(_, position)| position)
    }

    /// Changes the selection and tells every text which part of it to draw.
    /// Returns whether it was different.
    fn apply(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        selection: Option<Selection>,
    ) -> bool {
        let state = tree.state.downcast_mut::<State>();
        if state.selection == selection {
            return false;
        }
        state.selection = selection;

        let color = self.color;
        self.for_each_block(tree, layout, renderer, |index, _, block| {
            block.selected = selection
                .and_then(|selection| selection.range_in(index, block.end()))
                .map(|range| (range, color));
        });
        true
    }

    /// Changes the selection, redraws it and lets the app know.
    fn select(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        shell: &mut Shell<'_, Message>,
        selection: Option<Selection>,
    ) {
        let had_selection = tree.state.downcast_ref::<State>().has_selection();
        if !self.apply(tree, layout, renderer, selection) {
            return;
        }
        shell.request_redraw();

        let has_selection = tree.state.downcast_ref::<State>().has_selection();
        if has_selection != had_selection {
            shell.publish((self.on_event)(SelectionEvent::Changed { has_selection }));
        }
    }

    /// Extends the selection to the mouse, if it's being dragged.
    fn drag(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &cosmic::Renderer,
        shell: &mut Shell<'_, Message>,
    ) {
        let state = tree.state.downcast_ref::<State>();

        // Not the event's position: that one ignores how far we are scrolled
        if state.is_dragging
            && let Some(selection) = state.selection
            && let Some(point) = cursor.land().position()
            && let Some(head) = self.position_at(tree, layout, renderer, point)
        {
            let selection = Selection { head, ..selection };
            self.select(tree, layout, renderer, shell, Some(selection));
        }
    }

    /// Scrolls one step if a selection is being dragged outside the visible
    /// area, and asks for another redraw to take the next one.
    fn auto_scroll(
        &self,
        state: &mut State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        now: Instant,
        shell: &mut Shell<'_, Message>,
    ) {
        let last_step = state.last_auto_scroll.take();

        if !state.is_dragging {
            return;
        }
        let Some(point) = cursor.land().position() else {
            return;
        };

        let outside = distance_outside(point.y, viewport.y, viewport.height);
        // How much is left to scroll in each direction
        let up = (viewport.y - bounds.y).max(0.0);
        let down = (bounds.y + bounds.height - viewport.y - viewport.height).max(0.0);
        if (outside <= 0.0 || down < 1.0) && (outside >= 0.0 || up < 1.0) {
            return;
        }

        // A late redraw shouldn't make the text jump
        let elapsed = last_step.map_or(AUTO_SCROLL_INTERVAL, |last| {
            now.saturating_duration_since(last)
                .min(AUTO_SCROLL_INTERVAL * 3)
        });
        let step = outside * AUTO_SCROLL_SPEED * elapsed.as_secs_f32();

        state.last_auto_scroll = Some(now);
        let step = step.clamp(-up, down);
        shell.publish((self.on_event)(SelectionEvent::AutoScroll(step)));
        shell.request_redraw_at(now + AUTO_SCROLL_INTERVAL);
    }

    /// A selection with all the text, or `None` if there isn't any.
    fn everything(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
    ) -> Option<Selection> {
        let mut end = None;
        self.for_each_block(tree, layout, renderer, |block, _, state| {
            end = Some(Position {
                block,
                text: state.end(),
            });
        });

        end.map(|head| Selection {
            anchor: Position {
                block: 0,
                text: TextPosition { line: 0, byte: 0 },
            },
            head,
        })
    }

    /// Selects the word around `position`.
    fn select_word(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        shell: &mut Shell<'_, Message>,
        position: Position,
    ) {
        let TextPosition { line, byte } = position.text;
        let mut word = byte..byte;
        self.for_each_block(tree, layout, renderer, |index, _, block| {
            if index == position.block {
                word = word_at(block.line(line), byte);
            }
        });

        let at = |byte| Position {
            text: TextPosition { line, byte },
            ..position
        };
        let selection = Selection {
            anchor: at(word.start),
            head: at(word.end),
        };
        self.select(tree, layout, renderer, shell, Some(selection));
    }
}

#[derive(Default)]
struct State {
    version: u64,
    selection: Option<Selection>,
    is_dragging: bool,
    is_focused: bool,
    last_click: Option<mouse::Click>,
    last_auto_scroll: Option<Instant>,
    request: Option<Request>,
}

impl State {
    fn has_selection(&self) -> bool {
        self.selection
            .is_some_and(|selection| selection.anchor != selection.head)
    }
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.is_focused
    }

    fn focus(&mut self) {
        self.is_focused = true;
    }

    fn unfocus(&mut self) {
        self.is_focused = false;
    }
}

impl<Message: Clone, Theme> Widget<Message, Theme, cosmic::Renderer>
    for SelectionArea<'_, Message, Theme>
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            version: self.version,
            ..State::default()
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_mut(&mut self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &cosmic::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        operation.focusable(Some(&self.id), layout.bounds(), state);
        operation.custom(Some(&self.id), layout.bounds(), state);

        match state.request.take() {
            Some(Request::SelectAll) => {
                let all = self.everything(tree, layout, renderer);
                self.apply(tree, layout, renderer, all);
            }
            Some(Request::Clear) => {
                self.apply(tree, layout, renderer, None);
            }
            None => {}
        }

        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &cosmic::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        // The document changed, so the old positions mean nothing now
        let state = tree.state.downcast_mut::<State>();
        if state.version != self.version {
            state.version = self.version;
            state.is_dragging = false;
            self.select(tree, layout, renderer, shell, None);
        }

        // Links and checkboxes go first
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                self.select(tree, layout, renderer, shell, None);

                let point = cursor
                    .position_over(layout.bounds())
                    .filter(|_| !shell.is_event_captured());

                let state = tree.state.downcast_mut::<State>();
                state.is_dragging = false;
                let Some(point) = point else {
                    state.is_focused = false;
                    return;
                };

                state.is_focused = true;
                shell.publish((self.on_event)(SelectionEvent::Focused));

                let click = mouse::Click::new(point, mouse::Button::Left, state.last_click);
                state.last_click = Some(click);
                shell.capture_event();

                let Some(position) = self.position_at(tree, layout, renderer, point) else {
                    return;
                };

                if click.kind() == mouse::click::Kind::Double {
                    self.select_word(tree, layout, renderer, shell, position);
                } else {
                    tree.state.downcast_mut::<State>().is_dragging = true;
                    let selection = Selection {
                        anchor: position,
                        head: position,
                    };
                    self.select(tree, layout, renderer, shell, Some(selection));
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                self.drag(tree, layout, cursor, renderer, shell);

                // Auto-scroll starts on a redraw, even if the selection didn't change
                if tree.state.downcast_ref::<State>().is_dragging {
                    shell.request_redraw();
                }
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                // The text may have scrolled under a mouse that isn't moving
                self.drag(tree, layout, cursor, renderer, shell);

                let state = tree.state.downcast_mut::<State>();
                self.auto_scroll(state, layout.bounds(), cursor, viewport, *now, shell);
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                tree.state.downcast_mut::<State>().is_dragging = false;
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            }) if modifiers.command()
                && !shell.is_event_captured()
                && tree.state.downcast_ref::<State>().is_focused =>
            {
                match key.to_latin(*physical_key) {
                    Some('c') => {
                        let mut selected = SelectedText::default();
                        self.for_each_block(tree, layout, renderer, |_, bounds, block| {
                            selected.push(bounds, block);
                        });
                        if !selected.text.is_empty() {
                            clipboard.write(clipboard::Kind::Standard, selected.text);
                            shell.capture_event();
                        }
                    }
                    Some('a') => {
                        let all = self.everything(tree, layout, renderer);
                        self.select(tree, layout, renderer, shell, all);
                        shell.capture_event();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &cosmic::Renderer,
    ) -> mouse::Interaction {
        let interaction = self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        );

        if interaction == mouse::Interaction::None && cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            interaction
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut cosmic::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &cosmic::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, cosmic::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme> From<SelectionArea<'a, Message, Theme>> for Element<'a, Message, Theme>
where
    Message: Clone + 'a,
    Theme: 'a,
{
    fn from(area: SelectionArea<'a, Message, Theme>) -> Self {
        Element::new(area)
    }
}

/// How far `value` is from the segment that starts at `start`: negative before
/// it, positive after it and 0 inside.
fn distance_outside(value: f32, start: f32, length: f32) -> f32 {
    (value - start).min(0.0) + (value - start - length).max(0.0)
}

/// Bytes of the word in `line` that contains or touches the position `byte`.
fn word_at(line: &str, byte: usize) -> Range<usize> {
    let is_word = |c: &char| c.is_alphanumeric() || *c == '_';
    let (before, after) = line.split_at_checked(byte).unwrap_or((line, ""));

    let left: usize = before
        .chars()
        .rev()
        .take_while(is_word)
        .map(char::len_utf8)
        .sum();
    let right: usize = after.chars().take_while(is_word).map(char::len_utf8).sum();

    before.len() - left..before.len() + right
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(block: usize, line: usize, byte: usize) -> Position {
        Position {
            block,
            text: TextPosition { line, byte },
        }
    }

    #[test]
    fn selection_is_split_between_blocks() {
        let end = TextPosition { line: 0, byte: 9 };
        let start = TextPosition { line: 0, byte: 0 };
        let (a, b) = (at(1, 0, 4), at(3, 0, 2));

        // The direction of the drag makes no difference
        for (anchor, head) in [(a, b), (b, a)] {
            let selection = Selection { anchor, head };

            assert_eq!(selection.range_in(0, end), None);
            assert_eq!(selection.range_in(1, end), Some(a.text..end));
            assert_eq!(selection.range_in(2, end), Some(start..end));
            assert_eq!(selection.range_in(3, end), Some(start..b.text));
            assert_eq!(selection.range_in(4, end), None);
        }
    }

    #[test]
    fn click_selects_nothing() {
        let selection = Selection {
            anchor: at(1, 0, 4),
            head: at(1, 0, 4),
        };
        let end = TextPosition { line: 0, byte: 9 };
        assert_eq!(selection.range_in(1, end), None);
    }

    #[test]
    fn finds_words() {
        assert_eq!(word_at("una canción, dos", 6), 4..12);
        assert_eq!(word_at("una canción, dos", 12), 4..12);
        assert_eq!(word_at("a  b", 2), 2..2);
        assert_eq!(word_at("", 0), 0..0);
    }
}
