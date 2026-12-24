// SPDX-License-Identifier: GPL-3.0

use crate::app::core::utils::Image;
use crate::app::core::utils::scroll::{ScrollOrigin, abs, classify, proportional_y};
use crate::app::{
    AppModel, Message, PreviewState, State, editor_scrollable_id, preview_scrollable_id,
    preview_text_id,
};
use crate::config::BoolState;
use cosmic::iced::advanced::widget::{operate, operation::focusable};
use cosmic::iced::widget::scrollable::{AbsoluteOffset, scroll_by, scroll_to};
use cosmic::iced::widget::{pane_grid, scrollable};
use cosmic::prelude::*;
use cosmic::widget::{self};
use frostmark::UpdateMsg;
use widgets::{SelectionEvent, selection};

impl AppModel {
    pub fn handle_update_mark_state(
        &mut self,
        message: UpdateMsg,
    ) -> Task<cosmic::Action<Message>> {
        if let State::Ready { preview, .. } = &mut self.state {
            preview.markstate.update(message)
        }
        Task::none()
    }

    pub fn handle_preview_selection(
        &mut self,
        event: SelectionEvent,
    ) -> Task<cosmic::Action<Message>> {
        match event {
            SelectionEvent::Focused => self.focus_preview(),
            SelectionEvent::Changed { has_selection } => {
                if let State::Ready { preview, .. } = &mut self.state {
                    preview.has_selection = has_selection;
                }
                Task::none()
            }
            SelectionEvent::AutoScroll(y) => {
                scroll_by(preview_scrollable_id(), AbsoluteOffset { x: 0.0, y })
            }
        }
    }

    /// Only one of the editor and the preview has the focus and a selection at a time,
    /// so it's always clear what Ctrl+C copies.
    fn focus_preview(&mut self) -> Task<cosmic::Action<Message>> {
        if let State::Ready { editor, .. } = &mut self.state {
            editor.content.deselect();
        }

        operate(focusable::focus(preview_text_id()))
    }

    pub fn handle_preview_copy(&mut self) -> Task<cosmic::Action<Message>> {
        operate(selection::selected_text())
            .map(|text| cosmic::action::app(Message::CopyToClipboard(text)))
    }

    pub fn handle_preview_select_all(&mut self) -> Task<cosmic::Action<Message>> {
        let select_all = operate(selection::select_all(preview_text_id()))
            .map(|event| cosmic::action::app(Message::PreviewSelection(event)));

        self.focus_preview().chain(select_all)
    }

    pub fn clear_preview_selection(&mut self) -> Task<cosmic::Action<Message>> {
        operate(selection::clear(preview_text_id()))
            .map(|event| cosmic::action::app(Message::PreviewSelection(event)))
    }

    pub fn handle_image_downloaded(
        &mut self,
        res: Result<Image, anywho::Error>,
    ) -> Task<cosmic::Action<Message>> {
        let State::Ready { preview, .. } = &mut self.state else {
            return Task::none();
        };

        match res {
            Ok(image) => {
                if image.is_svg {
                    preview.insert_svg(image.url, image.bytes);
                } else if let Some(frames) = image.gif {
                    preview.insert_gif(image.url, frames);
                } else {
                    preview.insert_image(image.url, image.bytes);
                }
            }
            Err(err) => {
                eprintln!("Couldn't download image: {err}");
            }
        }

        Task::none()
    }

    pub fn handle_set_preview_state(
        &mut self,
        desired_state: PreviewState,
    ) -> Task<cosmic::Action<Message>> {
        let State::Ready { preview_state, .. } = &mut self.state else {
            return Task::none();
        };

        *preview_state = desired_state;

        Task::none()
    }

    pub fn handle_pane_resized(
        &mut self,
        event: pane_grid::ResizeEvent,
    ) -> Task<cosmic::Action<Message>> {
        let State::Ready { panes, .. } = &mut self.state else {
            return Task::none();
        };

        panes.resize(event.split, event.ratio);
        Task::none()
    }

    pub fn handle_pane_dragged(
        &mut self,
        event: pane_grid::DragEvent,
    ) -> Task<cosmic::Action<Message>> {
        let State::Ready { panes, .. } = &mut self.state else {
            return Task::none();
        };

        if let pane_grid::DragEvent::Dropped { pane, target } = event {
            panes.drop(pane, target);
        }

        Task::none()
    }

    pub fn handle_scroll_changed(
        &mut self,
        source_id: widget::Id,
        viewport: scrollable::Viewport,
    ) -> Task<cosmic::Action<Message>> {
        // Any scroll keeps the editor/preview scrollbars on screen for a moment.
        let activity = self.handle_scroll_activity();
        let sync = self.sync_scroll(source_id, viewport);
        Task::batch([activity, sync])
    }

    /// Mirrors the editor and preview scroll positions when sync is enabled.
    fn sync_scroll(
        &mut self,
        source_id: widget::Id,
        viewport: scrollable::Viewport,
    ) -> Task<cosmic::Action<Message>> {
        let State::Ready { editor, .. } = &mut self.state else {
            return Task::none();
        };

        let sync = self.config.scrollbar_sync == BoolState::Yes;
        let scroll = &mut editor.scroll;
        let new_y = viewport.absolute_offset().y;

        if source_id == editor_scrollable_id() {
            let last_y = scroll.last_editor_viewport.map(|vp| vp.absolute_offset().y);
            let origin = classify(last_y, new_y, &mut scroll.expected_editor_y);
            scroll.last_editor_viewport = Some(viewport);

            // only the user scrolling the editor moves the preview
            if origin != ScrollOrigin::User || !sync {
                return Task::none();
            }
            let Some(preview_vp) = scroll.last_preview_viewport else {
                return Task::none();
            };

            let target_y = proportional_y(viewport, preview_vp);
            scroll.expected_preview_y = Some(target_y);
            return scroll_to(preview_scrollable_id(), abs(target_y)).map(cosmic::action::app);
        }

        if source_id == preview_scrollable_id() {
            let last_y = scroll
                .last_preview_viewport
                .map(|vp| vp.absolute_offset().y);
            let origin = classify(last_y, new_y, &mut scroll.expected_preview_y);
            scroll.last_preview_viewport = Some(viewport);

            // only the user scrolling the preview moves the editor
            if origin != ScrollOrigin::User || !sync {
                return Task::none();
            }
            let Some(editor_vp) = scroll.last_editor_viewport else {
                return Task::none();
            };

            let target_y = proportional_y(viewport, editor_vp);
            scroll.expected_editor_y = Some(target_y);
            return scroll_to(editor_scrollable_id(), abs(target_y)).map(cosmic::action::app);
        }

        Task::none()
    }
}
