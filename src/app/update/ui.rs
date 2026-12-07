// SPDX-License-Identifier: GPL-3.0

use crate::app::context_page::ContextPage;
use crate::app::core::utils::CedillaToast;
use crate::app::{
    AppModel, Message, NAVBAR_MAX_WIDTH, NAVBAR_MIN_WIDTH, SCROLLBAR_FADE_AMOUNT,
    SCROLLBAR_FADE_STEP, SCROLLBAR_HIDE_DELAY, SCROLLBAR_WIDTH, SidebarResize,
};
use crate::fl;
use cosmic::iced::core::keyboard::{Key, Modifiers};
use cosmic::widget::ToastId;
use cosmic::{iced, prelude::*, surface};

impl AppModel {
    pub fn handle_sidebar_resize_start(&mut self) -> Task<cosmic::Action<Message>> {
        let start_width = f32::from(self.config.navbar_width)
            .clamp(f32::from(NAVBAR_MIN_WIDTH), f32::from(NAVBAR_MAX_WIDTH));

        self.sidebar_resize = Some(SidebarResize {
            origin: None,
            start_width,
            current_width: start_width.round() as u16,
            moved: false,
        });
        Task::none()
    }

    pub fn handle_sidebar_cursor_moved(&mut self, x: f32) -> Task<cosmic::Action<Message>> {
        let Some(resize) = self.sidebar_resize.as_mut() else {
            return Task::none();
        };

        // The press itself carries no coordinates, so anchor the drag to the
        // first cursor move.
        let Some(origin) = resize.origin else {
            resize.origin = Some(x);
            return Task::none();
        };

        let delta = x - origin;
        if delta.abs() >= 3.0 {
            resize.moved = true;
        }

        let width = (resize.start_width + delta)
            .clamp(f32::from(NAVBAR_MIN_WIDTH), f32::from(NAVBAR_MAX_WIDTH));
        resize.current_width = width.round() as u16;

        Task::none()
    }

    pub fn handle_sidebar_resize_end(&mut self) -> Task<cosmic::Action<Message>> {
        let Some(resize) = self.sidebar_resize.take() else {
            return Task::none();
        };

        if resize.moved {
            if let Some(handler) = &self.config_handler {
                if let Err(err) = self.config.set_navbar_width(handler, resize.current_width) {
                    eprintln!("{err}");
                }
            } else {
                self.config.navbar_width = resize.current_width;
            }
        } else {
            // A plain click on the edge toggles the sidebar
            self.sidebar_handle_hovered = false;
            self.core.nav_bar_toggle();
        }

        Task::none()
    }

    pub fn handle_sidebar_handle_hovered(&mut self, hovered: bool) -> Task<cosmic::Action<Message>> {
        self.sidebar_handle_hovered = hovered;
        Task::none()
    }

    /// Shows the editor/preview scrollbars and restarts their idle timer.
    pub fn handle_scroll_activity(&mut self) -> Task<cosmic::Action<Message>> {
        let scrollbars = &mut self.scrollbars;
        scrollbars.generation = scrollbars.generation.wrapping_add(1);
        scrollbars.width = SCROLLBAR_WIDTH;
        scrollbars.fading = false;
        let generation = scrollbars.generation;

        Task::perform(
            async move {
                tokio::time::sleep(SCROLLBAR_HIDE_DELAY).await;
                generation
            },
            |generation| cosmic::action::app(Message::ScrollbarIdle(generation)),
        )
    }

    /// Starts fading the scrollbars out once the idle delay has elapsed.
    pub fn handle_scrollbar_idle(&mut self, generation: u64) -> Task<cosmic::Action<Message>> {
        if generation != self.scrollbars.generation || self.scrollbars.width <= 0.0 {
            return Task::none();
        }

        self.scrollbars.fading = true;
        self.scrollbar_fade_step(generation)
    }

    /// Advances the scrollbar fade-out by one frame.
    pub fn handle_scrollbar_fade(&mut self, generation: u64) -> Task<cosmic::Action<Message>> {
        self.scrollbar_fade_step(generation)
    }

    fn scrollbar_fade_step(&mut self, generation: u64) -> Task<cosmic::Action<Message>> {
        let scrollbars = &mut self.scrollbars;
        if !scrollbars.fading || generation != scrollbars.generation {
            return Task::none();
        }

        scrollbars.width = (scrollbars.width - SCROLLBAR_FADE_AMOUNT).max(0.0);
        if scrollbars.width <= 0.0 {
            scrollbars.fading = false;
            return Task::none();
        }

        Task::perform(
            async move {
                tokio::time::sleep(SCROLLBAR_FADE_STEP).await;
                generation
            },
            |generation| cosmic::action::app(Message::ScrollbarFade(generation)),
        )
    }

    pub fn handle_close_toast(&mut self, id: ToastId) -> Task<cosmic::Action<Message>> {
        self.toasts.remove(id);
        Task::none()
    }

    pub fn handle_add_toast(&mut self, toast: CedillaToast) -> Task<cosmic::Action<Message>> {
        self.toasts.push(toast.into()).map(cosmic::action::app)
    }

    pub fn handle_launch_url(&mut self, url: String) -> Task<cosmic::Action<Message>> {
        match open::that_detached(&url) {
            Ok(()) => Task::none(),
            Err(err) => {
                eprintln!("failed to open {url:?}: {err}");
                Task::none()
            }
        }
    }

    pub fn handle_copy_to_clipboard(&mut self, content: String) -> Task<cosmic::Action<Message>> {
        iced::clipboard::write(content)
            .chain(self.handle_add_toast(CedillaToast::new(fl!("copied-to-clipboard"))))
    }

    pub fn handle_toggle_context_page(
        &mut self,
        page: ContextPage,
    ) -> Task<cosmic::Action<Message>> {
        page.toggle_context_page(self)
    }

    pub fn handle_surface(&mut self, a: surface::Action<Message>) -> Task<cosmic::Action<Message>> {
        cosmic::task::message(cosmic::Action::Surface(a))
    }

    pub fn handle_key(&mut self, modifiers: Modifiers, key: Key) -> Task<cosmic::Action<Message>> {
        for (key_bind, action) in self.key_binds.iter() {
            if key_bind.matches(modifiers, &key, None) {
                return self.handle_menu_action(*action);
            }
        }
        Task::none()
    }

    pub fn handle_modifiers(&mut self, modifiers: Modifiers) -> Task<cosmic::Action<Message>> {
        self.modifiers = modifiers;
        Task::none()
    }
}
