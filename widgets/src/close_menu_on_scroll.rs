// SPDX-License-Identifier: GPL-3.0

//! Closes the context menu of its content when the mouse wheel is used.
//!
//! libcosmic's `ContextMenu` stays open at the same place while the content
//! scrolls below it, and has no way to close it from the outside. It does close
//! when a mouse button is pressed though, so this pretends that happened.

use cosmic::iced::advanced::clipboard::DndDestinationRectangles;
use cosmic::iced::advanced::widget::{Operation, Tree, Widget, tree};
use cosmic::iced::advanced::{Clipboard, Layout, Shell, layout, mouse, overlay, renderer};
use cosmic::iced::{Element, Event, Length, Rectangle, Size, Vector};

/// Wraps a `ContextMenu`. Its state is the one of the content.
pub struct CloseMenuOnScroll<'a, Message, Theme> {
    menu: Element<'a, Message, Theme>,
}

impl<'a, Message, Theme> CloseMenuOnScroll<'a, Message, Theme> {
    pub fn new(menu: impl Into<Element<'a, Message, Theme>>) -> Self {
        Self { menu: menu.into() }
    }
}

impl<Message, Theme> Widget<Message, Theme, cosmic::Renderer>
    for CloseMenuOnScroll<'_, Message, Theme>
{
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
        let menu = self.menu.as_widget_mut();
        menu.update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );

        if matches!(event, Event::Mouse(mouse::Event::WheelScrolled { .. })) {
            // The right button, because the texts inside only react to the left one.
            // Opening the menu needs a release, so this can only close it.
            let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right));
            menu.update(
                tree, &press, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    // Everything else is left to the menu

    fn tag(&self) -> tree::Tag {
        self.menu.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.menu.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.menu.as_widget().children()
    }

    fn diff(&mut self, tree: &mut Tree) {
        self.menu.as_widget_mut().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.menu.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &cosmic::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.menu.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.menu
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &cosmic::Renderer,
    ) -> mouse::Interaction {
        self.menu
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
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
        self.menu
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &cosmic::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, cosmic::Renderer>> {
        self.menu
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }

    fn drag_destinations(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        rectangles: &mut DndDestinationRectangles,
    ) {
        self.menu
            .as_widget()
            .drag_destinations(tree, layout, renderer, rectangles);
    }
}

impl<'a, Message: 'a, Theme: 'a> From<CloseMenuOnScroll<'a, Message, Theme>>
    for Element<'a, Message, Theme>
{
    fn from(widget: CloseMenuOnScroll<'a, Message, Theme>) -> Self {
        Element::new(widget)
    }
}
