// SPDX-License-Identifier: GPL-3.0

//! Selects text in the editor with simulated mouse events.

use cosmic::iced::advanced::clipboard;
use cosmic::iced::advanced::renderer::Headless;
use cosmic::iced::advanced::widget::Id;
use cosmic::iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_by};
use cosmic::iced::mouse::{self, Button, Cursor, ScrollDelta};
use cosmic::iced::runtime::user_interface::{Cache, UserInterface};
use cosmic::iced::time::{Duration, Instant};
use cosmic::iced::{Event, Font, Length, Pixels, Point, Size, widget, window};
use widgets::TextEditor;
use widgets::text_editor::{Action, Content};

const SIZE: Size = Size::new(400.0, 300.0);

#[derive(Debug, Clone)]
enum Message {
    Edit(Action),
    AutoScroll(f32),
}

struct Editor {
    content: Content,
    renderer: cosmic::Renderer,
    cache: Cache,
    cursor: Point,
    /// How far it was asked to scroll in total
    scrolled: f32,
}

impl Editor {
    async fn new(text: &str) -> Self {
        let renderer = cosmic::Renderer::new(Font::DEFAULT, Pixels(16.0), Some("tiny-skia"));

        Self {
            content: Content::with_text(text),
            renderer: renderer.await.expect("software renderer"),
            cache: Cache::default(),
            cursor: Point::ORIGIN,
            scrolled: 0.0,
        }
    }

    /// Sends an event and reacts to the messages like the app does. Returns how many there were.
    fn send(&mut self, event: Event) -> usize {
        let mut messages = Vec::new();
        let editor = TextEditor::new(&self.content)
            .padding(0)
            .on_action(Message::Edit)
            .on_auto_scroll(Message::AutoScroll);
        let root: cosmic::Element<'_, Message> = widget::scrollable(editor)
            .id(Id::new("scroll"))
            .height(Length::Fill)
            .into();

        let cache = std::mem::take(&mut self.cache);
        let mut ui = UserInterface::build(root, SIZE, cache, &mut self.renderer);
        let _ = ui.update(
            &[event],
            Cursor::Available(self.cursor),
            &mut self.renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        for message in &messages {
            if let Message::AutoScroll(y) = message {
                self.scrolled += y;
                let offset = AbsoluteOffset { x: 0.0, y: *y };
                ui.operate(&self.renderer, &mut scroll_by(Id::new("scroll"), offset));
            }
        }
        self.cache = ui.into_cache();

        let count = messages.len();
        for message in messages {
            if let Message::Edit(action) = message {
                self.content.perform(action);
            }
        }
        count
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

    /// Redraws 60 times per second. Returns how many messages it produced.
    fn wait(&mut self, seconds: f32) -> usize {
        let start = Instant::now();
        (0..(seconds * 60.0) as u32)
            .map(|frame| {
                let now = start + Duration::from_secs(1) * frame / 60;
                self.send(Event::Window(window::Event::RedrawRequested(now)))
            })
            .sum()
    }
}

fn lines() -> String {
    let lines: Vec<String> = (0..100).map(|n| format!("line {n}")).collect();
    lines.join("\n")
}

#[tokio::test]
async fn scrolls_when_dragging_past_the_edges() {
    let mut editor = Editor::new(&lines()).await;

    editor.move_to(Point::new(0.0, 5.0));
    editor.press();
    editor.move_to(Point::new(200.0, SIZE.height - 1.0));
    editor.wait(1.0);
    assert_eq!(editor.scrolled, 0.0);

    // Below the visible area it scrolls to the end, selecting everything
    editor.move_to(Point::new(200.0, SIZE.height + 100.0));
    editor.wait(4.0);
    let height = editor.scrolled;
    assert!(height > SIZE.height);
    assert_eq!(editor.content.selection(), Some(lines()));

    // There it stops, without rebuilding the app on every redraw
    assert_eq!(editor.wait(1.0), 0);

    // Above it, back to the start
    editor.move_to(Point::new(0.0, -100.0));
    editor.wait(4.0);
    assert!(editor.scrolled.abs() < 1.0);
    assert!(editor.content.selection().is_none_or(|s| s.is_empty()));

    // Nor after releasing the button
    editor.move_to(Point::new(200.0, SIZE.height + 100.0));
    editor.release();
    editor.wait(1.0);
    assert!(editor.scrolled.abs() < 1.0);
}

#[tokio::test]
async fn using_the_wheel_while_dragging_extends_the_selection() {
    let mut editor = Editor::new(&lines()).await;

    editor.move_to(Point::new(0.0, 5.0));
    editor.press();
    editor.move_to(Point::new(300.0, SIZE.height - 5.0));
    editor.send(Event::Mouse(mouse::Event::WheelScrolled {
        delta: ScrollDelta::Pixels { x: 0.0, y: -9999.0 },
    }));

    // Without moving the mouse
    editor.wait(0.1);
    assert_eq!(editor.content.selection(), Some(lines()));
}

#[tokio::test]
async fn a_click_selects_nothing() {
    let mut editor = Editor::new(&lines()).await;

    editor.move_to(Point::new(20.0, 50.0));
    editor.press();
    editor.wait(0.1);
    editor.release();
    editor.move_to(Point::new(200.0, SIZE.height + 100.0));
    editor.wait(0.5);
    assert_eq!(editor.content.selection(), None);
    assert_eq!(editor.scrolled, 0.0);
}
