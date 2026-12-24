// SPDX-License-Identifier: GPL-3.0

use crate::{app::Message, fl};
use cosmic::widget::menu::{self, ItemHeight, ItemWidth, KeyBind};
use cosmic::{Apply, Element};
use std::collections::HashMap;
use widgets::CloseMenuOnScroll;

/// Represents a Action that executes after clicking on the application Menu
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuAction {
    /// Open the About [`ContextPage`] of the application
    About,
    /// Open the Settings [`ContextPage`] of the application
    Settings,
    /// Open a FileDialog to pick a new file to open
    OpenFile,
    /// Create a new empty file
    NewFile,
    /// Create a new vault file
    NewVaultFile,
    /// Create a new vault folder
    NewVaultFolder,
    /// Save the current file
    SaveFile,
    /// Toggle the preview for the current file
    TogglePreview,
    /// Undo
    Undo,
    /// Redo
    Redo,
    /// Paste image from clipboard
    PasteImage,
    /// Cut the text selected in the editor
    Cut,
    /// Copy the text selected in the editor
    Copy,
    /// Paste text or an image into the editor
    Paste,
    /// Select all the text of the editor
    SelectAll,
    /// Copy the text selected in the preview
    PreviewCopy,
    /// Select all the text of the preview
    PreviewSelectAll,
    /// Search
    Search,
    /// Close the current open popup dialog
    CloseCurrentDialog,
}

impl menu::action::MenuAction for MenuAction {
    type Message = crate::app::Message;

    fn message(&self) -> Self::Message {
        match self {
            MenuAction::About => Message::MenuAction(MenuAction::About),
            MenuAction::Settings => Message::MenuAction(MenuAction::Settings),
            MenuAction::OpenFile => Message::MenuAction(MenuAction::OpenFile),
            MenuAction::NewFile => Message::MenuAction(MenuAction::NewFile),
            MenuAction::NewVaultFile => Message::MenuAction(MenuAction::NewVaultFile),
            MenuAction::NewVaultFolder => Message::MenuAction(MenuAction::NewVaultFolder),
            MenuAction::SaveFile => Message::MenuAction(MenuAction::SaveFile),
            MenuAction::TogglePreview => Message::MenuAction(MenuAction::TogglePreview),
            MenuAction::Undo => Message::MenuAction(MenuAction::Undo),
            MenuAction::Redo => Message::MenuAction(MenuAction::Redo),
            MenuAction::PasteImage => Message::MenuAction(MenuAction::PasteImage),
            MenuAction::Cut => Message::MenuAction(MenuAction::Cut),
            MenuAction::Copy => Message::MenuAction(MenuAction::Copy),
            MenuAction::Paste => Message::MenuAction(MenuAction::Paste),
            MenuAction::SelectAll => Message::MenuAction(MenuAction::SelectAll),
            MenuAction::PreviewCopy => Message::MenuAction(MenuAction::PreviewCopy),
            MenuAction::PreviewSelectAll => Message::MenuAction(MenuAction::PreviewSelectAll),
            MenuAction::Search => Message::MenuAction(MenuAction::Search),
            MenuAction::CloseCurrentDialog => Message::MenuAction(MenuAction::CloseCurrentDialog),
        }
    }
}

pub fn menu_bar<'a>(key_binds: &HashMap<KeyBind, MenuAction>) -> Element<'a, Message> {
    menu::bar(vec![
        menu::Tree::with_children(
            menu::root(fl!("file")).apply(Element::from),
            menu::items(
                key_binds,
                vec![
                    menu::Item::Button(fl!("new-vault-file"), None, MenuAction::NewVaultFile),
                    menu::Item::Button(fl!("new-folder"), None, MenuAction::NewVaultFolder),
                    menu::Item::Button(fl!("open-file"), None, MenuAction::OpenFile),
                    menu::Item::Button(fl!("save-file"), None, MenuAction::SaveFile),
                    menu::Item::Divider,
                    menu::Item::Button(fl!("new-file"), None, MenuAction::NewFile),
                ],
            ),
        ),
        menu::Tree::with_children(
            menu::root(fl!("edit")).apply(Element::from),
            menu::items(
                key_binds,
                vec![
                    menu::Item::Button(fl!("undo"), None, MenuAction::Undo),
                    menu::Item::Button(fl!("redo"), None, MenuAction::Redo),
                    menu::Item::Button(fl!("paste-image"), None, MenuAction::PasteImage),
                    menu::Item::Button(fl!("search"), None, MenuAction::Search),
                ],
            ),
        ),
        menu::Tree::with_children(
            menu::root(fl!("view")).apply(Element::from),
            menu::items(
                key_binds,
                vec![
                    menu::Item::Button(fl!("about"), None, MenuAction::About),
                    menu::Item::Button(fl!("settings"), None, MenuAction::Settings),
                ],
            ),
        ),
    ])
    .item_height(ItemHeight::Dynamic(40))
    .item_width(ItemWidth::Uniform(270))
    .spacing(4.0)
    .into()
}

/// Adds the right-click menu of the editor to `content`.
pub fn editor_context_menu(
    content: Element<'_, Message>,
    has_selection: bool,
) -> Element<'_, Message> {
    context_menu(
        content,
        vec![
            item(fl!("cut"), MenuAction::Cut, has_selection),
            item(fl!("copy"), MenuAction::Copy, has_selection),
            item(fl!("paste"), MenuAction::Paste, true),
            item(fl!("select-all"), MenuAction::SelectAll, true),
        ],
    )
}

/// Adds the right-click menu of the preview to `content`.
pub fn preview_context_menu(
    content: Element<'_, Message>,
    has_selection: bool,
) -> Element<'_, Message> {
    context_menu(
        content,
        vec![
            item(fl!("copy"), MenuAction::PreviewCopy, has_selection),
            item(fl!("select-all"), MenuAction::PreviewSelectAll, true),
        ],
    )
}

fn context_menu(
    content: Element<'_, Message>,
    items: Vec<menu::Item<MenuAction, String>>,
) -> Element<'_, Message> {
    let menu = cosmic::widget::context_menu(content, Some(menu::items(&HashMap::new(), items)))
        // Lets the menu open as a popup window on Wayland
        .on_surface_action(Message::Surface);

    CloseMenuOnScroll::new(menu).into()
}

/// Items that can't be used are disabled instead of hidden, because menus
/// whose number of items changes can crash the app.
fn item(label: String, action: MenuAction, enabled: bool) -> menu::Item<MenuAction, String> {
    if enabled {
        menu::Item::Button(label, None, action)
    } else {
        menu::Item::ButtonDisabled(label, None, action)
    }
}
