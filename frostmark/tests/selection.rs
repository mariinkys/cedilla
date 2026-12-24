// SPDX-License-Identifier: GPL-3.0

//! Selects text in a rendered document with simulated mouse and keyboard
//! events, and checks what ends up in the clipboard.

use std::any::Any;

use cosmic::iced::advanced::clipboard::{self, Clipboard};
use cosmic::iced::advanced::renderer::Headless;
use cosmic::iced::advanced::widget::{
    Id, Operation,
    operation::focusable,
    operation::scrollable::{self, AbsoluteOffset},
    operation::{self, Outcome},
};
use cosmic::iced::keyboard::{self, Key, Location, Modifiers, key};
use cosmic::iced::mouse::{self, Button, Cursor, ScrollDelta};
use cosmic::iced::runtime::user_interface::{Cache, UserInterface};
use cosmic::iced::time::{Duration, Instant};
use cosmic::iced::{
    Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector, widget, window,
};
use cosmic::widget::menu;
use frostmark::{MarkState, MarkWidget};
use widgets::{CloseMenuOnScroll, SelectionEvent, selection};

const SIZE: Size = Size::new(400.0, 300.0);

#[derive(Debug, Clone, PartialEq)]
enum Message {
    Selection(SelectionEvent),
    MenuCopy,
    Link(String),
    Checkbox(usize, bool),
    CopyCode(String),
}

#[derive(Default)]
struct TestClipboard(Option<String>);

impl Clipboard for TestClipboard {
    fn read(&self, _kind: clipboard::Kind) -> Option<String> {
        self.0.clone()
    }

    fn write(&mut self, _kind: clipboard::Kind, contents: String) {
        self.0 = Some(contents);
    }
}

/// Collects where every selectable text is.
struct Blocks(Vec<Rectangle>);

impl Operation for Blocks {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn custom(&mut self, id: Option<&Id>, bounds: Rectangle, _state: &mut dyn Any) {
        // The selection area is visited too, but it has an id
        if id.is_none() {
            self.0.push(bounds);
        }
    }
}

struct Preview {
    document: MarkState,
    renderer: cosmic::Renderer,
    cache: Cache,
    clipboard: TestClipboard,
    messages: Vec<Message>,
    cursor: Point,
}

impl Preview {
    async fn new(markdown: &str) -> Self {
        let renderer = cosmic::Renderer::new(Font::DEFAULT, Pixels(16.0), Some("tiny-skia"));

        Self {
            document: MarkState::with_html_and_markdown(markdown),
            renderer: renderer.await.expect("software renderer"),
            cache: Cache::default(),
            clipboard: TestClipboard::default(),
            messages: Vec::new(),
            cursor: Point::ORIGIN,
        }
    }

    fn with_ui<T>(
        &mut self,
        f: impl FnOnce(
            &mut UserInterface<'_, Message, cosmic::Theme, cosmic::Renderer>,
            &mut cosmic::Renderer,
            &mut TestClipboard,
            &mut Vec<Message>,
        ) -> T,
    ) -> T {
        let content: Element<'_, Message, cosmic::Theme> = MarkWidget::new(&self.document)
            .on_clicking_link(Message::Link)
            .on_toggling_checkbox(Message::Checkbox)
            .on_copying_code(Message::CopyCode)
            .selectable(Id::new("text"), Message::Selection)
            .into();
        let root = widget::scrollable(content)
            .id(Id::new("scroll"))
            .width(Length::Fill)
            .height(Length::Fill);
        let copy = cosmic::widget::menu::menu_button(vec![widget::text("Copy").into()])
            .on_press(Message::MenuCopy);
        let items = vec![menu::Tree::from(cosmic::Element::from(copy))];
        let root = CloseMenuOnScroll::new(cosmic::widget::context_menu(root, Some(items)));

        let cache = std::mem::take(&mut self.cache);
        let mut ui = UserInterface::build(root, SIZE, cache, &mut self.renderer);
        let result = f(
            &mut ui,
            &mut self.renderer,
            &mut self.clipboard,
            &mut self.messages,
        );
        self.cache = ui.into_cache();
        result
    }

    fn send(&mut self, event: Event) {
        let cursor = Cursor::Available(self.cursor);
        self.with_ui(|ui, renderer, clipboard, messages| {
            let _ = ui.update(&[event], cursor, renderer, clipboard, messages);
        });
    }

    fn move_to(&mut self, position: Point) {
        self.cursor = position;
        self.send(Event::Mouse(mouse::Event::CursorMoved { position }));
    }

    fn press(&mut self) {
        self.send(Event::Mouse(mouse::Event::ButtonPressed(Button::Left)));
    }

    fn release(&mut self) {
        self.send(Event::Mouse(mouse::Event::ButtonReleased(Button::Left)));
    }

    fn drag(&mut self, from: Point, to: Point) {
        self.move_to(from);
        self.press();
        self.move_to(to);
        self.release();
    }

    fn ctrl(&mut self, letter: char, code: key::Code) {
        let key = Key::Character(letter.to_string().into());
        self.send(Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: key::Physical::Code(code),
            location: Location::Standard,
            modifiers: Modifiers::CTRL,
            text: None,
            repeat: false,
        }));
    }

    /// Right-clicks at `position` and returns where the first item of the menu is.
    fn open_menu(&mut self, position: Point) -> Point {
        self.move_to(position);
        for event in [
            mouse::Event::ButtonPressed(Button::Right),
            mouse::Event::ButtonReleased(Button::Right),
        ] {
            self.send(Event::Mouse(event));
        }
        // The menu is set up when it's drawn for the first time
        self.wait(0.1);
        self.messages.clear();

        position + Vector::new(30.0, 20.0)
    }

    /// Presses Ctrl+C and returns what it copied, if anything.
    fn copy(&mut self) -> Option<String> {
        self.clipboard.0 = None;
        self.ctrl('c', key::Code::KeyC);
        self.clipboard.0.take()
    }

    /// Redraws 60 times per second and scrolls when asked to, like the app does.
    /// Returns how far it scrolled in total.
    fn wait(&mut self, seconds: f32) -> f32 {
        let start = Instant::now();
        let mut scrolled = 0.0;

        for frame in 0..(seconds * 60.0) as u32 {
            let now = start + Duration::from_secs(1) * frame / 60;
            self.send(Event::Window(window::Event::RedrawRequested(now)));

            for message in std::mem::take(&mut self.messages) {
                if let Message::Selection(SelectionEvent::AutoScroll(y)) = message {
                    scrolled += y;
                    let offset = AbsoluteOffset { x: 0.0, y };
                    self.operate(&mut scrollable::scroll_by(Id::new("scroll"), offset));
                }
            }
        }

        scrolled
    }

    fn operate(&mut self, operation: &mut dyn Operation) {
        self.with_ui(|ui, renderer, _, _| ui.operate(renderer, operation));
    }

    /// Runs an operation that produces something.
    fn ask<T: 'static>(&mut self, mut operation: impl Operation<T>) -> Option<T> {
        self.operate(&mut operation::black_box(&mut operation));
        match operation.finish() {
            Outcome::Some(value) => Some(value),
            _ => None,
        }
    }

    fn blocks(&mut self) -> Vec<Rectangle> {
        let mut blocks = Blocks(Vec::new());
        self.operate(&mut blocks);
        blocks.0
    }
}

fn start(block: Rectangle) -> Point {
    Point::new(block.x, block.y + 5.0)
}

fn end(block: Rectangle) -> Point {
    Point::new(block.x + block.width + 5.0, block.y + block.height - 5.0)
}

#[tokio::test]
async fn copies_across_blocks_in_both_directions() {
    let mut preview = Preview::new("# Title\n\nSome **bold** text\n\n- item\n\nLast").await;
    let blocks = preview.blocks();
    let expected = Some("Title\nSome bold text\n- item".to_string());

    preview.drag(start(blocks[0]), end(blocks[3]));
    assert_eq!(preview.copy(), expected);

    preview.drag(end(blocks[3]), start(blocks[0]));
    assert_eq!(preview.copy(), expected);
}

#[tokio::test]
async fn keeps_line_breaks_and_joins_table_cells() {
    let mut preview = Preview::new("one<br>two\n\n|a|b|\n|-|-|\n|c|d|").await;

    preview.press();
    preview.release();
    preview.ctrl('a', key::Code::KeyA);
    assert_eq!(preview.copy().as_deref(), Some("one\ntwo\na b\nc d"));
}

#[tokio::test]
async fn selects_part_of_the_second_line() {
    let mut preview = Preview::new("one<br>two\n\nthree").await;
    let block = preview.blocks()[0];

    let y = block.y + block.height - 5.0;
    preview.drag(Point::new(block.x, y), Point::new(block.x + 300.0, y));
    assert_eq!(preview.copy().as_deref(), Some("two"));
}

#[tokio::test]
async fn double_click_selects_a_word() {
    let mut preview = Preview::new("canción final").await;
    let block = preview.blocks()[0];

    preview.move_to(start(block));
    for _ in 0..2 {
        preview.press();
        preview.release();
    }
    assert_eq!(preview.copy().as_deref(), Some("canción"));
}

#[tokio::test]
async fn aligned_text_is_selected_where_it_is_drawn() {
    let mut preview = Preview::new("<p align=\"right\">right</p>\n\nleft").await;
    let block = preview.blocks()[0];

    // Everything before the text, which is on the right side, is empty
    let y = block.y + 5.0;
    preview.drag(Point::new(5.0, y), Point::new(150.0, y));
    assert_eq!(preview.copy(), None);

    preview.drag(Point::new(5.0, y), Point::new(399.0, y));
    assert_eq!(preview.copy().as_deref(), Some("right"));
}

#[tokio::test]
async fn follows_the_scroll_position() {
    let paragraphs: Vec<String> = (0..50).map(|n| format!("p{n}")).collect();
    let mut preview = Preview::new(&paragraphs.join("\n\n")).await;
    let (first, last) = (preview.blocks()[0], preview.blocks()[49]);

    preview.move_to(start(first));
    preview.press();
    preview.send(Event::Mouse(mouse::Event::WheelScrolled {
        delta: ScrollDelta::Pixels { x: 0.0, y: -9999.0 },
    }));
    preview.move_to(Point::new(200.0, SIZE.height - 1.0));
    preview.release();
    assert!(last.y > SIZE.height);
    assert_eq!(preview.copy(), Some(paragraphs.join("\n")));

    // A new drag that starts while scrolled
    let y = SIZE.height - 15.0;
    preview.drag(Point::new(0.0, y), Point::new(200.0, y));
    assert_eq!(preview.copy().as_deref(), Some("p49"));
}

#[tokio::test]
async fn copies_list_markers() {
    let mut preview = Preview::new("3. a\n4. b\n   - c").await;

    preview.press();
    preview.release();
    preview.ctrl('a', key::Code::KeyA);
    assert_eq!(preview.copy().as_deref(), Some("3. a\n4. b\n- c"));
}

#[tokio::test]
async fn list_markers_are_level_with_their_text() {
    // Without and with blank lines between the items
    for markdown in ["1. a\n2. b", "1. a\n\n2. b", "- a\n\n- b"] {
        let blocks = Preview::new(markdown).await.blocks();
        assert_eq!(blocks.len(), 4);

        for item in blocks.chunks(2) {
            assert_eq!(item[0].y, item[1].y, "{markdown:?}");
        }
    }
}

#[tokio::test]
async fn copies_across_code_blocks() {
    let code = "fn main() {\n\n    let ñ = \"a\"; // b\n}";
    // The same code twice, with and without highlighting
    let markdown = format!("before\n\n```rust\n{code}\n```\n\n```\n{code}\n```\n\nafter");
    let mut preview = Preview::new(&markdown).await;
    let blocks = preview.blocks();

    // Each block has 4 lines
    preview.drag(start(blocks[0]), end(blocks[9]));
    assert_eq!(
        preview.copy(),
        Some(format!("before\n{code}\n{code}\nafter"))
    );

    // Selecting inside one of them doesn't affect the other
    preview.drag(start(blocks[1]), end(blocks[4]));
    assert_eq!(preview.copy().as_deref(), Some(code));
}

#[tokio::test]
async fn scrolls_when_dragging_past_the_edges() {
    let paragraphs: Vec<String> = (0..50).map(|n| format!("p{n}")).collect();
    let mut preview = Preview::new(&paragraphs.join("\n\n")).await;
    let first = preview.blocks()[0];

    // Inside the visible area nothing moves
    preview.move_to(start(first));
    preview.press();
    preview.move_to(Point::new(200.0, SIZE.height - 1.0));
    assert_eq!(preview.wait(1.0), 0.0);

    // Below it, the text scrolls to the end and stops there
    preview.move_to(Point::new(200.0, SIZE.height + 100.0));
    let down = preview.wait(3.0);
    assert!(down > SIZE.height);
    assert_eq!(preview.wait(1.0), 0.0);
    assert_eq!(preview.copy(), Some(paragraphs.join("\n")));

    // Above it, back to the start
    preview.move_to(Point::new(0.0, -100.0));
    let up = preview.wait(3.0);
    assert!((down + up).abs() < 1.0);
    assert_eq!(preview.copy(), None);

    // Nor after releasing the button
    preview.move_to(Point::new(200.0, SIZE.height + 100.0));
    preview.release();
    assert_eq!(preview.wait(1.0), 0.0);
}

#[tokio::test]
async fn copy_button_of_code_blocks_still_works() {
    let mut preview = Preview::new("```\ncode\n```").await;
    let block = preview.blocks()[0];

    preview.move_to(Point::new(SIZE.width - 30.0, block.y));
    preview.press();
    assert_eq!(preview.messages, [Message::CopyCode("code\n".to_string())]);
}

#[tokio::test]
async fn links_and_checkboxes_still_work() {
    let mut preview = Preview::new("[link](https://example.com)\n\n- [ ] task").await;
    let blocks = preview.blocks();

    for point in [
        start(blocks[0]) + cosmic::iced::Vector::new(5.0, 5.0),
        Point::new(8.0 + 20.0, blocks[1].center_y()),
    ] {
        preview.move_to(point);
        preview.press();
        preview.release();
    }

    assert_eq!(
        preview.messages,
        [
            Message::Link("https://example.com".to_string()),
            Message::Checkbox(0, true),
        ]
    );
    assert_eq!(preview.copy(), None);
}

#[tokio::test]
async fn selection_ends_with_the_document_or_the_focus() {
    let mut preview = Preview::new("one\n\ntwo").await;
    let blocks = preview.blocks();

    preview.drag(start(blocks[0]), end(blocks[1]));
    assert_eq!(
        preview.messages,
        [
            Message::Selection(SelectionEvent::Focused),
            Message::Selection(SelectionEvent::Changed {
                has_selection: true
            }),
        ]
    );
    assert!(preview.copy().is_some());

    // Something else, like the editor, takes the focus
    preview.operate(&mut focusable::focus(Id::new("editor")));
    assert_eq!(preview.copy(), None);

    // The app gives it back
    preview.operate(&mut focusable::focus(Id::new("text")));
    assert!(preview.copy().is_some());

    // The user edits the document
    preview.document = MarkState::with_html_and_markdown("one\n\nother");
    assert_eq!(preview.copy(), None);
    assert_eq!(
        preview.messages.last(),
        Some(&Message::Selection(SelectionEvent::Changed {
            has_selection: false
        }))
    );
}

#[tokio::test]
async fn the_app_can_control_the_selection() {
    let mut preview = Preview::new("one\n\n- two").await;
    assert_eq!(preview.ask(selection::selected_text()), None);

    preview.ask(selection::select_all(Id::new("other")));
    assert_eq!(preview.ask(selection::selected_text()), None);

    preview.ask(selection::select_all(Id::new("text")));
    let text = preview.ask(selection::selected_text());
    assert_eq!(text.as_deref(), Some("one\n- two"));

    preview.ask(selection::clear(Id::new("text")));
    assert_eq!(preview.ask(selection::selected_text()), None);
}

#[tokio::test]
async fn scrolling_closes_the_context_menu() {
    let mut preview = Preview::new("one\n\ntwo").await;
    let blocks = preview.blocks();
    preview.drag(start(blocks[0]), end(blocks[1]));

    let item = preview.open_menu(start(blocks[1]));
    preview.send(Event::Mouse(mouse::Event::WheelScrolled {
        delta: ScrollDelta::Pixels { x: 0.0, y: -10.0 },
    }));
    preview.wait(0.1);

    // The selection is still there
    let text = preview.ask(selection::selected_text());
    assert_eq!(text.as_deref(), Some("one\ntwo"));

    preview.move_to(item);
    preview.press();
    preview.release();
    assert!(!preview.messages.contains(&Message::MenuCopy));
}

#[tokio::test]
async fn using_the_context_menu_keeps_the_selection() {
    let mut preview = Preview::new("one\n\ntwo").await;
    let blocks = preview.blocks();
    preview.drag(start(blocks[0]), end(blocks[1]));

    let item = preview.open_menu(start(blocks[1]));
    preview.move_to(item);
    preview.press();
    preview.release();
    assert_eq!(preview.messages, [Message::MenuCopy]);
    let text = preview.ask(selection::selected_text());
    assert_eq!(text.as_deref(), Some("one\ntwo"));
}
