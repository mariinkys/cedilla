// SPDX-License-Identifier: GPL-3.0

use crate::app::app_menu::{MenuAction, editor_context_menu, preview_context_menu};
use crate::app::context_page::ContextPage;
use crate::app::core::editor::EditorState;
use crate::app::core::preview::{MarkdownPreview, PreviewImage};
use crate::app::core::project::{ProjectNode, canonical};
use crate::app::core::utils::clipboard::{ClipboardContent, PasteMode};
use crate::app::core::utils::search::SearchAction;
use crate::app::core::utils::{self, CedillaToast, Image};
use crate::app::dialogs::{DialogPage, DialogState};
use crate::config::{AppTheme, BoolState, CONFIG_VERSION, CedillaConfig, ConfigInput, ShowState};
use crate::key_binds::key_binds;
use crate::{fl, icons};
use cosmic::cosmic_config::Update;
use cosmic::cosmic_theme::{self, ThemeMode};
use cosmic::iced::core::keyboard::{Key, Modifiers};
use cosmic::iced::core::window;
use cosmic::iced::widget::{center, column, row, scrollable, tooltip};
use cosmic::iced::{Alignment, Color, Event, Font, Length, Padding, Subscription, highlighter};
use cosmic::widget::space::horizontal;
use cosmic::widget::{self, about::About, menu};
use cosmic::widget::{
    ToastId, Toasts, button, container, nav_bar, pane_grid, responsive, segmented_button, text,
    text_input, toaster,
};
use cosmic::{cosmic_config, prelude::*, surface, theme};
use frostmark::{MarkWidget, UpdateMsg};
use std::any::TypeId;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use widgets::{SelectionEvent, TextEditor, text_editor};

pub mod app_menu;
mod context_page;
mod core;
mod dialogs;
mod update;

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// Limits for the width of the file sidebar, in points
const NAVBAR_MIN_WIDTH: u16 = 180;
const NAVBAR_MAX_WIDTH: u16 = 480;

/// Width of the editor and preview scrollbars while they are visible.
const SCROLLBAR_WIDTH: f32 = 8.0;
/// How long the scrollbars stay visible after the last scroll.
const SCROLLBAR_HIDE_DELAY: std::time::Duration = std::time::Duration::from_millis(1200);
/// Interval between the frames of the scrollbar hide animation.
const SCROLLBAR_FADE_STEP: std::time::Duration = std::time::Duration::from_millis(16);
/// How many points narrower the scrollbar gets on each hide-animation frame
/// (it shrinks to nothing rather than fading in opacity).
const SCROLLBAR_FADE_AMOUNT: f32 = 0.5;

/// The application model stores app-specific state used to describe its interface and
/// drive its logic.
pub struct AppModel {
    /// Application toasts
    toasts: Toasts<Message>,
    /// Application state which is managed by the COSMIC runtime.
    core: cosmic::Core,
    /// Application navbar
    nav_model: segmented_button::SingleSelectModel,
    /// Path of the navbar item that was last right clicked (fallback for the context menu actions)
    nav_context_path: Option<PathBuf>,
    /// Dialog Pages of the Application
    dialog_pages: VecDeque<DialogPage>,
    /// Holds the state of the application dialogs
    dialog_state: DialogState,
    /// Display a context drawer with the designated page if defined.
    context_page: ContextPage,
    /// The about page for this app.
    about: About,
    /// Key bindings for the application's menu bar.
    key_binds: HashMap<menu::KeyBind, MenuAction>,
    /// Application Keyboard Modifiers
    modifiers: Modifiers,
    /// Application configuration handler
    config_handler: Option<cosmic::cosmic_config::Config>,
    /// Configuration data that persists between application runs.
    config: CedillaConfig,
    // Application Themes
    app_themes: Vec<String>,
    // Fonts available in the system
    system_fonts: Vec<String>,
    /// Editor and preview fonts
    cedilla_font: Font,
    // Syntax Highlighting Themes
    highlighter_themes: Vec<String>,
    /// Currently selected path on the navbar (i need these for accurate file creadtion deletion...)
    selected_nav_path: Option<PathBuf>,
    /// Folders expanded in the navbar (canonical paths, the vault root included)
    expanded_folders: HashSet<PathBuf>,
    /// Active drag on the sidebar edge, if any
    sidebar_resize: Option<SidebarResize>,
    /// Whether the mouse is over the sidebar edge
    sidebar_handle_hovered: bool,
    /// Auto-hiding scrollbars shared by the editor and the preview
    scrollbars: Scrollbars,
    /// Bumped on every debounced preview refresh request; only the latest one re-renders
    preview_generation: u64,
    /// Application State
    state: State,
}

/// State for a drag on the sidebar edge
struct SidebarResize {
    /// Cursor x at the start of the drag (set on the first cursor move)
    origin: Option<f32>,
    /// Sidebar width when the drag started
    start_width: f32,
    /// Sidebar width during the drag
    current_width: u16,
    /// Whether the cursor moved enough for this to be a resize instead of a click
    moved: bool,
}

/// Auto-hide state for the editor and preview scrollbars.
struct Scrollbars {
    /// Scrollbar thumb width: [`SCROLLBAR_WIDTH`] when shown, `0.0` when hidden
    width: f32,
    /// Bumped on every interaction so hide-animation frames from older
    /// interactions do nothing
    generation: u64,
    /// Whether the hide animation (the thumb shrinking away) is running
    fading: bool,
    /// When the editor/preview was last scrolled or hovered
    last_activity: std::time::Instant,
    /// Whether an idle timer is already pending, so scrolling doesn't start a
    /// new one on every event
    timer_running: bool,
}

impl Scrollbars {
    fn new(auto_hide: bool) -> Self {
        Self {
            // With auto-hide on, hidden until the pointer enters the
            // editor/preview or they scroll.
            width: if auto_hide { 0.0 } else { SCROLLBAR_WIDTH },
            generation: 0,
            fading: false,
            last_activity: std::time::Instant::now(),
            timer_running: false,
        }
    }
}

/// Represents the Application State
#[allow(clippy::large_enum_variant)]
enum State {
    Loading,
    Ready {
        /// Holds the state for editor related fields
        editor: EditorState,
        /// Holds the state for preview related fields
        preview: MarkdownPreview,
        /// Pane grid state
        panes: pane_grid::State<PaneContent>,
        /// Controls if the preview is hidden or not
        preview_state: PreviewState,
    },
}

/// Content type for each pane
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaneContent {
    Editor,
    Preview,
}

/// State of the markdown preview in the app
#[derive(Debug, Clone)]
pub enum PreviewState {
    Hidden,
    Shown,
}

/// Possible actions after asking to discard changes in the warning [`DialogPage`]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscardChangesAction {
    CloseApp,
    OpenFile(PathBuf),
}

/// Messages emitted by the application and its widgets.
#[derive(Debug, Clone)]
pub enum Message {
    /// Callback for closing a toast
    CloseToast(ToastId),
    /// Ask to add new toast
    AddToast(CedillaToast),
    /// Opens the given URL in the browser
    LaunchUrl(String),
    /// Copies some data to the system clipboard
    CopyToClipboard(String),
    /// Opens (or closes if already open) the given [`ContextPage`]
    ToggleContextPage(ContextPage),
    /// Needed for responsive menu bar
    Surface(surface::Action<Message>),
    /// Executes the appropiate cosmic binding on keyboard shortcut
    Key(Modifiers, Key),
    /// Updates the current state of keyboard modifiers
    Modifiers(Modifiers),

    /// Callback after clicking something in the app menu
    MenuAction(app_menu::MenuAction),

    /// Asks to execute various actions related to the application dialogs
    DialogAction(dialogs::DialogAction),
    /// Right click on a NavBar Item
    NavBarContext(segmented_button::Entity),
    /// Fired when a menu item is chosen
    NavMenuAction(NavMenuAction),

    /// Startup Message, checks config and set's the state as needed
    Startup(Option<PathBuf>),
    /// Creates a new empty file (no path)
    NewFile,
    /// Creates a new markdown file in the vault
    NewVaultFile(String),
    /// Creates a new folder in the vault
    NewVaultFolder(String),
    /// Save the current file
    SaveFile,
    /// Callback after opening a new file
    OpenFile(Result<(PathBuf, Arc<String>), anywho::Error>),
    /// Callback after saving the current file
    FileSaved(Option<Result<PathBuf, anywho::Error>>),
    /// Callback after asking to close a file discarding changes
    DiscardChanges(DiscardChangesAction),
    /// Fired when the watcher detects an external change to the open file
    ExternalFileChanged(PathBuf),

    /// Deletes the given vault folder or file
    DeleteNode(PathBuf),
    /// Renames the given vault folder or file
    RenameNode(PathBuf, String),
    /// Moves the given vault folder or file into the target folder
    MoveNode(PathBuf, PathBuf),
    /// Ask to move the main vault to another path
    MoveVault,
    /// Callback after asking to move the vault
    VaultMoved(Result<PathBuf, anywho::Error>),

    /// Callback after some action is performed on the text editor
    Edit(text_editor::Action),
    /// Scroll the editor by some distance, while selecting text past its edges
    EditorAutoScroll(f32),
    /// Apply formatting to selected text
    ApplyFormatting(utils::SelectionAction),
    /// Undo requested
    Undo,
    /// Redo requested
    Redo,
    /// Scroll the editor to the cursor (sent after edits, once the text is laid out)
    EnsureCursorVisible,
    /// Debounced preview re-render (carries the generation it was scheduled for)
    RefreshPreview(u64),
    /// Search related action requested
    Search(SearchAction),
    /// Smart paste (pastes images as Markdown or standard text)
    SmartPaste,
    /// Typed clipboard contents (image / file list / text) read for a paste
    ClipboardData(PasteMode, Option<ClipboardContent>),
    /// Plain text clipboard contents, fallback when no typed data could be read
    ClipboardText(PasteMode, Option<String>),
    /// A checkbox in the preview was clicked (index in the document, new value)
    ToggleCheckbox(usize, bool),
    /// Something happened while selecting text in the preview
    PreviewSelection(SelectionEvent),

    /// Mouse pressed on the sidebar edge
    SidebarResizeStart,
    /// Cursor moved while dragging the sidebar edge
    SidebarCursorMoved(f32),
    /// Mouse released after a click/drag on the sidebar edge
    SidebarResizeEnd,
    /// The mouse entered or left the sidebar edge
    SidebarHandleHovered(bool),

    /// The editor or preview was scrolled/hovered: show the scrollbars again
    ScrollActivity,
    /// The idle timer elapsed: hide the scrollbars if nothing happened since
    ScrollbarIdle,
    /// One frame of the scrollbar hide animation (stale generations are ignored)
    ScrollbarFade(u64),

    /// Update the HTML renderer state
    UpdateMarkState(UpdateMsg),
    /// Callback after a Markdown image has been downloaded
    ImageDownloaded(Result<Image, anywho::Error>),
    /// Set's the preview to the desired state
    SetPreviewState(PreviewState),
    /// Pane grid resized callback
    PaneResized(pane_grid::ResizeEvent),
    /// Pane grid dragged callback
    PaneDragged(pane_grid::DragEvent),
    /// Scrollable position changed
    ScrollChanged(widget::Id, scrollable::Viewport),

    /// Callback after input on the Config [`ContextPage`]
    ConfigInput(ConfigInput),

    /// Open the given path in the default file explorer
    OpenInFileExplorer(PathBuf),

    /// Export current document to PDF
    ExportPDF,
    /// Callback after using asks to close the app
    AppCloseRequested,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[allow(clippy::enum_variant_names)]
pub enum NavMenuAction {
    DeleteNode(segmented_button::Entity),
    RenameNode(segmented_button::Entity),
    MoveNode(segmented_button::Entity),
    OpenNodeFileManager(segmented_button::Entity),
    OpenFolderCreationDialog(segmented_button::Entity),
    OpenVaultFileCreationDialog(segmented_button::Entity),
}

impl cosmic::widget::menu::Action for NavMenuAction {
    type Message = cosmic::Action<Message>;
    fn message(&self) -> Self::Message {
        cosmic::Action::App(Message::NavMenuAction(*self))
    }
}

/// Create a COSMIC application from the app model
impl cosmic::Application for AppModel {
    /// The async executor that will be used to run your application's commands.
    type Executor = cosmic::executor::Default;

    /// Data that your application receives to its init method.
    type Flags = crate::flags::Flags;

    /// Messages which the application and its widgets will emit.
    type Message = Message;

    /// Unique identifier in RDNN (reverse domain name notation) format.
    const APP_ID: &'static str = "dev.mariinkys.Cedilla";

    fn core(&self) -> &cosmic::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::Core {
        &mut self.core
    }

    /// Initializes the application with any given flags and startup commands.
    fn init(core: cosmic::Core, flags: Self::Flags) -> (Self, Task<cosmic::Action<Self::Message>>) {
        // Create the about widget
        let about = About::default()
            .name("Cedilla")
            .icon(widget::icon::from_name(Self::APP_ID))
            .version(env!("CARGO_PKG_VERSION"))
            .links([
                (fl!("repository"), REPOSITORY),
                (fl!("support"), &format!("{}/issues", REPOSITORY)),
                (fl!("donations"), "https://buymeacoffee.com/mariinkys"),
            ])
            .license(env!("CARGO_PKG_LICENSE"))
            .author("mariinkys")
            .developers([("mariinkys", "kysdev.owjga@aleeas.com")])
            .comments("\"Pop Icons\" by System76 is licensed under CC-SA-4.0");

        let auto_hide_scrollbars = flags.config.auto_hide_scrollbars == BoolState::Yes;

        let font = if let Some(ref name) = flags.config.selected_font_family {
            let static_name: &'static str = Box::leak(name.clone().into_boxed_str());
            Font {
                family: cosmic::iced::font::Family::Name(static_name),
                weight: cosmic::iced::font::Weight::Normal,
                stretch: cosmic::iced::font::Stretch::Normal,
                style: cosmic::iced::font::Style::Normal,
            }
        } else {
            Font::DEFAULT
        };

        let mut font_options = vec![fl!("default-font")];
        font_options.extend(flags.system_fonts.iter().cloned());

        // Construct the app model with the runtime's core.
        let mut app = AppModel {
            toasts: Toasts::new(Message::CloseToast),
            core,
            nav_model: nav_bar::Model::builder().build(),
            nav_context_path: None,
            context_page: ContextPage::default(),
            dialog_pages: VecDeque::default(),
            dialog_state: DialogState::default(),
            about,
            key_binds: key_binds(),
            modifiers: Modifiers::empty(),
            config_handler: flags.config_handler,
            config: flags.config,
            app_themes: vec![fl!("match-desktop"), fl!("dark"), fl!("light")],
            system_fonts: font_options,
            cedilla_font: font,
            highlighter_themes: highlighter::Theme::ALL
                .iter()
                .map(|t| t.to_string())
                .collect(),
            selected_nav_path: None,
            expanded_folders: HashSet::new(),
            sidebar_resize: None,
            sidebar_handle_hovered: false,
            scrollbars: Scrollbars::new(auto_hide_scrollbars),
            preview_generation: 0,
            state: State::Loading,
        };

        // restore last navbar app state
        match app.config.last_navbar_showstate {
            ShowState::Show => app.core.nav_bar_set_toggled(true),
            ShowState::Hide => app.core.nav_bar_set_toggled(false),
        }

        // load vault
        let vault_path = PathBuf::from(&app.config.vault_path);
        if !(vault_path.exists() && vault_path.is_dir()) {
            eprintln!("Vault not found, trying to fallback to default path");
            let default_vault_path = PathBuf::from(CedillaConfig::default().vault_path);

            #[allow(clippy::collapsible_if)]
            if let Some(handler) = &app.config_handler {
                if let Err(err) = app
                    .config
                    .set_vault_path(handler, default_vault_path.to_string_lossy().to_string())
                {
                    eprintln!("{err}");
                }
            }

            app.config.vault_path = default_vault_path.to_string_lossy().to_string();
        }

        let vault_path = canonical(&app.config.vault_path());
        app.expanded_folders.insert(vault_path);
        app.rebuild_nav();

        // Startup tasks.
        let tasks = vec![
            app.update_title(),
            cosmic::command::set_theme(app.config.app_theme.theme()),
            Task::done(cosmic::action::app(Message::Startup(flags.open_with_file))),
        ];

        (app, Task::batch(tasks))
    }

    /// Elements to pack at the start of the header bar.
    fn header_start(&self) -> Vec<Element<'_, Self::Message>> {
        vec![app_menu::menu_bar(&self.key_binds)]
    }

    /// Elements to pack at the end of the header bar.
    fn header_end(&self) -> Vec<Element<'_, Self::Message>> {
        let State::Ready { preview_state, .. } = &self.state else {
            return vec![];
        };

        let preview_button = match preview_state {
            PreviewState::Hidden => tooltip(
                widget::button::icon(icons::get_handle("show-symbolic", 18))
                    .on_press(Message::MenuAction(MenuAction::TogglePreview))
                    .class(theme::Button::Icon),
                container(text("Ctrl+H"))
                    .class(cosmic::theme::Container::Background)
                    .padding(8.),
                tooltip::Position::Bottom,
            ),
            PreviewState::Shown => tooltip(
                widget::button::icon(icons::get_handle("hide-symbolic", 18))
                    .on_press(Message::MenuAction(MenuAction::TogglePreview))
                    .class(theme::Button::Icon),
                container(text("Ctrl+H"))
                    .class(cosmic::theme::Container::Background)
                    .padding(8.),
                tooltip::Position::Bottom,
            ),
        };

        vec![container(preview_button).into()]
    }

    fn nav_bar(&self) -> Element<'_, cosmic::action::Action<Message>> {
        // if no valid items exist, render nothing
        let Some(nav_model) = self.nav_model().filter(|m| m.iter().next().is_some()) else {
            return widget::space().into();
        };

        let cosmic::cosmic_theme::Spacing {
            space_none,
            space_s,
            space_xxxs,
            ..
        } = self.core().system_theme().cosmic().spacing;

        let mut nav = segmented_button::vertical(nav_model)
            .button_height(space_xxxs + 20 /* line height */ + space_xxxs)
            .button_padding([space_s, space_xxxs, space_s, space_xxxs])
            .button_spacing(space_xxxs)
            .on_activate(|entity| cosmic::action::cosmic(cosmic::app::Action::NavBar(entity)))
            .on_context(|entity| cosmic::Action::App(Message::NavBarContext(entity)))
            .context_menu(self.nav_context_menu())
            .spacing(space_none)
            .style(theme::SegmentedButton::FileNav)
            .apply(widget::container)
            .padding(space_s)
            .width(Length::Shrink);

        if !self.core().is_condensed() {
            let navbar_width = self
                .sidebar_resize
                .as_ref()
                .map_or(self.config.navbar_width, |resize| resize.current_width);
            let width = f32::from(navbar_width.clamp(NAVBAR_MIN_WIDTH, NAVBAR_MAX_WIDTH));
            nav = nav.max_width(width);
            nav = nav.width(Length::Fixed(width)); // remove if it ever get's fixed (needed right now in iced-rebase branch)
        }

        nav.apply(widget::scrollable)
            .apply(widget::container)
            .height(Length::Fill)
            .class(theme::Container::custom(nav_bar::nav_bar_style))
            .into()
    }

    fn nav_model(&self) -> Option<&nav_bar::Model> {
        Some(&self.nav_model)
    }

    fn nav_context_menu(&self) -> Option<Vec<widget::menu::Tree<cosmic::Action<Message>>>> {
        // All of the weird code with the ButtonDisabled stuff is because there seems to be many issues
        // with menu_inner crashing the app if there are more items in some context menus so all menus
        // must have the same number of items
        Some(cosmic::widget::menu::nav_context(
            &std::collections::HashMap::new(),
            self.nav_model
                .iter()
                .map(|e| {
                    // only one entry for root node
                    if self.nav_model.indent(e).unwrap_or(0) == 0 {
                        vec![
                            cosmic::widget::menu::Item::ButtonDisabled(
                                fl!("delete"),
                                None,
                                NavMenuAction::DeleteNode(e),
                            ),
                            cosmic::widget::menu::Item::ButtonDisabled(
                                fl!("rename"),
                                None,
                                NavMenuAction::RenameNode(e),
                            ),
                            cosmic::widget::menu::Item::ButtonDisabled(
                                fl!("move-to"),
                                None,
                                NavMenuAction::MoveNode(e),
                            ),
                            cosmic::widget::menu::Item::Button(
                                fl!("open-file-manager"),
                                None,
                                NavMenuAction::OpenNodeFileManager(e),
                            ),
                            cosmic::widget::menu::Item::Button(
                                fl!("new-folder"),
                                None,
                                NavMenuAction::OpenFolderCreationDialog(e),
                            ),
                            cosmic::widget::menu::Item::Button(
                                fl!("new-vault-file"),
                                None,
                                NavMenuAction::OpenVaultFileCreationDialog(e),
                            ),
                        ]
                    } else {
                        // no need to use this for now as we don't have different context menu options for files and folders
                        // let node = self.nav_model.data::<ProjectNode>(e)?;
                        vec![
                            cosmic::widget::menu::Item::Button(
                                fl!("delete"),
                                None,
                                NavMenuAction::DeleteNode(e),
                            ),
                            cosmic::widget::menu::Item::Button(
                                fl!("rename"),
                                None,
                                NavMenuAction::RenameNode(e),
                            ),
                            cosmic::widget::menu::Item::Button(
                                fl!("move-to"),
                                None,
                                NavMenuAction::MoveNode(e),
                            ),
                            cosmic::widget::menu::Item::Button(
                                fl!("open-file-manager"),
                                None,
                                NavMenuAction::OpenNodeFileManager(e),
                            ),
                            // If the entity is a file both creation dialogs will store the new folder/file in the parent folder
                            cosmic::widget::menu::Item::Button(
                                fl!("new-folder"),
                                None,
                                NavMenuAction::OpenFolderCreationDialog(e),
                            ),
                            cosmic::widget::menu::Item::Button(
                                fl!("new-vault-file"),
                                None,
                                NavMenuAction::OpenVaultFileCreationDialog(e),
                            ),
                        ]
                    }
                })
                .collect(),
        ))
    }

    fn on_nav_select(&mut self, id: nav_bar::Id) -> Task<cosmic::Action<Message>> {
        let Some(node) = self.nav_model.data::<ProjectNode>(id).cloned() else {
            return Task::none();
        };

        match node {
            ProjectNode::Folder { path, open, .. } => {
                if open {
                    self.expanded_folders.remove(&path);
                } else {
                    self.expanded_folders.insert(path.clone());
                }

                // new files / folders from the menu go into the last clicked folder
                self.selected_nav_path = Some(path);
                self.rebuild_nav();
                Task::none()
            }
            ProjectNode::File { path, .. } => {
                let State::Ready { editor, .. } = &self.state else {
                    return Task::none();
                };

                // the highlight only moves once the file is actually opened (see handle_open_file),
                // so cancelling the "discard changes" dialog leaves it on the current file
                if editor.path.as_ref() == Some(&path) {
                    return Task::none();
                }

                if editor.is_dirty && editor.needs_confirmation() {
                    Task::done(cosmic::action::app(Message::DialogAction(
                        dialogs::DialogAction::OpenConfirmCloseFileDialog(
                            DiscardChangesAction::OpenFile(path),
                        ),
                    )))
                } else {
                    Task::perform(utils::files::load_file(path), |res| {
                        cosmic::action::app(Message::OpenFile(res))
                    })
                }
            }
        }
    }

    /// Display a dialog if requested.
    fn dialog(&self) -> Option<Element<'_, Message>> {
        let dialog_page = self.dialog_pages.front()?;
        dialog_page.display(&self.dialog_state)
    }

    /// Display the requested context page in the context drawer.
    fn context_drawer(&self) -> widget::ContextDrawer<'_, Self::Message> {
        self.context_page.display(self)
    }

    /// Describes the interface based on the current state of the application model.
    ///
    /// Application events will be processed through the view. Any messages emitted by
    /// events received by widgets will be passed to the update method.
    fn view(&self) -> Element<'_, Self::Message> {
        let content: Element<_> = match &self.state {
            State::Loading => center(text(fl!("loading"))).into(),
            State::Ready {
                editor,
                preview,
                panes,
                preview_state,
                ..
            } => cedilla_main_view(
                &self.config,
                editor,
                preview,
                panes,
                preview_state,
                self.cedilla_font,
                self.scrollbars.width,
            ),
        };

        // The sidebar edge is only available while the sidebar is actually visible
        let content: Element<_> = if self.core.nav_bar_active() && !self.core.is_condensed() {
            row![self.sidebar_resize_handle(), content]
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        } else {
            content
        };

        toaster(&self.toasts, container(content).center(Length::Fill))
    }

    /// Register subscriptions for this application.
    ///
    /// Subscriptions are long-running async tasks running in the background which
    /// emit messages to the application through a channel. They can be dynamically
    /// stopped and started conditionally based on application state, or persist
    /// indefinitely.
    fn subscription(&self) -> Subscription<Self::Message> {
        struct ConfigSubscription;
        struct ThemeSubscription;

        let watched_path = match &self.state {
            State::Ready { editor, .. } => editor.path.clone(),
            _ => None,
        };

        // Add subscriptions which are always active.
        let mut subscriptions = vec![
            // Watch for key_bind inputs
            cosmic::iced::event::listen_with(|event, status, _| match event {
                Event::Keyboard(cosmic::iced::keyboard::Event::KeyPressed {
                    key,
                    modifiers,
                    ..
                }) => match status {
                    cosmic::iced::event::Status::Ignored => Some(Message::Key(modifiers, key)),
                    cosmic::iced::event::Status::Captured => None,
                },
                Event::Keyboard(cosmic::iced::keyboard::Event::ModifiersChanged(modifiers)) => {
                    Some(Message::Modifiers(modifiers))
                }
                Event::Window(window::Event::CloseRequested) => Some(Message::AppCloseRequested),
                _ => None,
            }),
            cosmic_config::config_subscription(
                TypeId::of::<ConfigSubscription>(),
                Self::APP_ID.into(),
                CONFIG_VERSION,
            )
            .map(|update: Update<ThemeMode>| {
                if !update.errors.is_empty() {
                    eprintln!(
                        "errors loading config {:?}: {:?}",
                        update.keys, update.errors
                    );
                }
                Message::ConfigInput(ConfigInput::SystemThemeModeChange)
            }),
            cosmic_config::config_subscription::<_, cosmic_theme::ThemeMode>(
                TypeId::of::<ThemeSubscription>(),
                cosmic_theme::THEME_MODE_ID.into(),
                cosmic_theme::ThemeMode::version(),
            )
            .map(|update: Update<ThemeMode>| {
                if !update.errors.is_empty() {
                    eprintln!(
                        "errors loading theme mode {:?}: {:?}",
                        update.keys, update.errors
                    );
                }
                Message::ConfigInput(ConfigInput::SystemThemeModeChange)
            }),
            // Watch for external file changes
            file_watch_subscription(watched_path),
        ];

        // While dragging the sidebar edge, keep following the cursor even when it
        // leaves the (narrow) handle.
        if self.sidebar_resize.is_some() {
            subscriptions.push(cosmic::iced::event::listen_with(
                |event, _status, _| match event {
                    Event::Mouse(cosmic::iced::core::mouse::Event::CursorMoved { position }) => {
                        Some(Message::SidebarCursorMoved(position.x))
                    }
                    Event::Mouse(cosmic::iced::core::mouse::Event::ButtonReleased(
                        cosmic::iced::core::mouse::Button::Left,
                    )) => Some(Message::SidebarResizeEnd),
                    _ => None,
                },
            ));
        }

        Subscription::batch(subscriptions)
    }

    fn on_app_exit(&mut self) -> Option<Self::Message> {
        Some(Message::AppCloseRequested)
    }

    /// Handles messages emitted by the application and its widgets.
    ///
    /// Tasks may be returned for asynchronous execution of code in the background
    /// on the application's async runtime.
    fn update(&mut self, message: Self::Message) -> Task<cosmic::Action<Self::Message>> {
        match message {
            // UI
            Message::CloseToast(id) => self.handle_close_toast(id),
            Message::AddToast(toast) => self.handle_add_toast(toast),
            Message::LaunchUrl(url) => self.handle_launch_url(url),
            Message::CopyToClipboard(content) => self.handle_copy_to_clipboard(content),
            Message::ToggleContextPage(page) => self.handle_toggle_context_page(page),
            Message::Surface(a) => self.handle_surface(a),
            Message::Key(modifiers, key) => self.handle_key(modifiers, key),
            Message::Modifiers(modifiers) => self.handle_modifiers(modifiers),

            // Menu
            Message::MenuAction(action) => self.handle_menu_action(action),

            // Dialog & NavBar
            Message::DialogAction(action) => self.handle_dialog_action(action),
            Message::NavBarContext(entity) => self.handle_nav_bar_context(entity),
            Message::NavMenuAction(action) => self.handle_nav_menu_action(action),

            // File
            Message::Startup(open_with_file) => self.handle_startup(open_with_file),
            Message::NewFile => self.handle_new_file(),
            Message::NewVaultFile(name) => self.handle_new_vault_file(name),
            Message::NewVaultFolder(name) => self.handle_new_vault_folder(name),
            Message::SaveFile => self.handle_save_file(),
            Message::OpenFile(result) => self.handle_open_file(result),
            Message::FileSaved(result) => self.handle_file_saved(result),
            Message::DiscardChanges(action) => self.handle_discard_changes(action),
            Message::ExternalFileChanged(path) => self.handle_external_file_changed(path),

            // Vault / Node
            Message::DeleteNode(path) => self.handle_delete_node(path),
            Message::RenameNode(path, name) => self.handle_rename_node(path, name),
            Message::MoveNode(path, target) => self.handle_move_node(path, target),
            Message::MoveVault => self.handle_move_vault(),
            Message::VaultMoved(result) => self.handle_vault_moved(result),

            // Editor
            Message::Edit(action) => self.handle_edit(action),
            Message::EditorAutoScroll(distance) => self.handle_editor_auto_scroll(distance),
            Message::ApplyFormatting(action) => self.handle_apply_formatting(action),
            Message::Undo => self.handle_undo(),
            Message::Redo => self.handle_redo(),
            Message::EnsureCursorVisible => self.handle_ensure_cursor_visible(),
            Message::PreviewSelection(event) => self.handle_preview_selection(event),
            Message::RefreshPreview(generation) => self.handle_refresh_preview(generation),

            Message::Search(action) => self.handle_search(action),
            Message::SmartPaste => self.handle_smart_paste(),
            Message::ClipboardData(mode, content) => self.handle_clipboard_data(mode, content),
            Message::ClipboardText(mode, text) => self.handle_clipboard_text(mode, text),
            Message::ToggleCheckbox(index, value) => self.handle_toggle_checkbox(index, value),

            // Preview / Pane
            Message::UpdateMarkState(msg) => self.handle_update_mark_state(msg),
            Message::ImageDownloaded(result) => self.handle_image_downloaded(result),
            Message::SetPreviewState(state) => self.handle_set_preview_state(state),
            Message::PaneResized(event) => self.handle_pane_resized(event),
            Message::PaneDragged(event) => self.handle_pane_dragged(event),
            Message::ScrollChanged(id, viewport) => self.handle_scroll_changed(id, viewport),

            // Sidebar
            Message::SidebarResizeStart => self.handle_sidebar_resize_start(),
            Message::SidebarCursorMoved(x) => self.handle_sidebar_cursor_moved(x),
            Message::SidebarResizeEnd => self.handle_sidebar_resize_end(),
            Message::SidebarHandleHovered(hovered) => self.handle_sidebar_handle_hovered(hovered),

            // Auto-hiding scrollbars
            Message::ScrollActivity => self.handle_scroll_activity(),
            Message::ScrollbarIdle => self.handle_scrollbar_idle(),
            Message::ScrollbarFade(generation) => self.handle_scrollbar_fade(generation),

            // Config
            Message::ConfigInput(input) => self.handle_config_input(input),

            // Others
            Message::OpenInFileExplorer(path) => self.handle_open_in_file_explorer(&path),
            Message::ExportPDF => self.handle_export_pdf(),
            Message::AppCloseRequested => self.handle_app_close_requested(),
        }
    }
}

impl AppModel {
    /// Updates the header and window titles.
    pub fn update_title(&mut self) -> Task<cosmic::Action<Message>> {
        let window_title = String::from("Cedilla");

        if let Some(id) = self.core.main_window_id() {
            self.set_window_title(window_title, id)
        } else {
            Task::none()
        }
    }

    /// A thin draggable edge between the file sidebar and the main content.
    ///
    /// Dragging it resizes the sidebar, a plain click toggles it.
    fn sidebar_resize_handle(&self) -> Element<'_, Message> {
        let highlighted = self.sidebar_handle_hovered || self.sidebar_resize.is_some();

        let line = container(horizontal().width(2.).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .class(theme::Container::custom(move |theme| {
                let cosmic = theme.cosmic();
                cosmic::iced::widget::container::Style {
                    background: highlighted.then(|| {
                        cosmic::iced::Background::Color(cosmic::iced::Color::from(
                            cosmic.bg_component_color(),
                        ))
                    }),
                    ..Default::default()
                }
            }));

        // Keep the handle at a fixed, small width: sizing it as Fill would make
        // it share the row with the editor and open a huge gap.
        let hit_area = container(line)
            .width(Length::Fixed(7.))
            .height(Length::Fill);

        cosmic::widget::mouse_area(hit_area)
            .interaction(cosmic::iced::core::mouse::Interaction::ResizingHorizontally)
            .on_press(Message::SidebarResizeStart)
            // Ends a quick click even if the release came before the global
            // listener in `subscription()` was set up. Ending twice is harmless.
            .on_release(Message::SidebarResizeEnd)
            .on_enter(Message::SidebarHandleHovered(true))
            .on_exit(Message::SidebarHandleHovered(false))
            .into()
    }

    /// Settings context page
    pub fn settings(&self) -> Element<'_, Message> {
        let app_theme_selected = match self.config.app_theme {
            AppTheme::Dark => 1,
            AppTheme::Light => 2,
            AppTheme::System => 0,
        };

        let light_theme_selected = highlighter::Theme::ALL
            .iter()
            .position(|t| *t == self.config.light_highlighter_theme.0);

        let dark_theme_selected = highlighter::Theme::ALL
            .iter()
            .position(|t| *t == self.config.dark_highlighter_theme.0);

        let location_label = if let (Ok(vault), Ok(data_dir)) = (
            self.config.vault_path().canonicalize(),
            dirs::data_dir().unwrap().canonicalize(),
        ) {
            if vault.starts_with(data_dir) {
                fl!("vault-default-location")
            } else {
                self.config.vault_path.to_string()
            }
        } else {
            self.config.vault_path.to_string()
        };

        let font_selected = self
            .config
            .selected_font_family
            .as_ref()
            .and_then(|name| self.system_fonts.iter().skip(1).position(|f| f == name))
            .map(|i| i + 1) // re-add the "Default font" entry that skip(1) dropped
            .unwrap_or(0);

        widget::settings::view_column(vec![
            widget::settings::section()
                .title(fl!("appearance"))
                .add(
                    widget::settings::item::builder(fl!("theme")).control(widget::dropdown(
                        &self.app_themes,
                        Some(app_theme_selected),
                        |t| Message::ConfigInput(ConfigInput::UpdateTheme(t)),
                    )),
                )
                .add(
                    widget::settings::item::builder(fl!("light-highlighter")).control(
                        widget::dropdown(&self.highlighter_themes, light_theme_selected, |index| {
                            Message::ConfigInput(ConfigInput::UpdateLightHighlighterTheme(index))
                        }),
                    ),
                )
                .add(
                    widget::settings::item::builder(fl!("dark-highlighter")).control(
                        widget::dropdown(&self.highlighter_themes, dark_theme_selected, |index| {
                            Message::ConfigInput(ConfigInput::UpdateDarkHighlighterTheme(index))
                        }),
                    ),
                )
                .add(
                    widget::settings::item::builder(fl!("text-size"))
                        .description(format!("{}px", self.config.text_size))
                        .control(
                            widget::slider(6..=30, self.config.text_size as u16, |v| {
                                Message::ConfigInput(ConfigInput::UpdateTextSize(v))
                            })
                            .step(1u16),
                        ),
                )
                .add(
                    widget::settings::item::builder(fl!("selected-font")).control(
                        row![
                            widget::dropdown(&self.system_fonts, Some(font_selected), |index| {
                                if index == 0 {
                                    Message::ConfigInput(ConfigInput::ResetFont)
                                } else {
                                    Message::ConfigInput(ConfigInput::UpdateFont(index))
                                }
                            }),
                            widget::tooltip(
                                widget::icon(icons::get_handle("dialog-information-symbolic", 18)),
                                container(text(fl!("font-selection-info")))
                                    .padding(6.)
                                    .max_width(250.),
                                tooltip::Position::Left
                            ),
                        ]
                        .align_y(Alignment::Center)
                        .spacing(cosmic::theme::spacing().space_xxs),
                    ),
                )
                .into(),
            widget::settings::section()
                .title(fl!("general"))
                .add(
                    cosmic::widget::column::with_children(vec![
                        row![
                            text::body(fl!("move-vault")),
                            horizontal(),
                            widget::tooltip(
                                widget::icon(icons::get_handle("dialog-information-symbolic", 18)),
                                container(
                                    column![
                                        text(fl!("flatpak-permissions")),
                                        text(fl!("flatpak-permissions-note"))
                                    ]
                                    .spacing(10.)
                                )
                                .padding(6.)
                                .max_width(250.),
                                tooltip::Position::Left
                            ),
                        ]
                        .align_y(Alignment::Center)
                        .into(),
                        row![
                            column![
                                text::body(fl!("current-location")),
                                button::custom(
                                    text(location_label)
                                        .wrapping(cosmic::iced::core::text::Wrapping::Glyph)
                                        .width(Length::Fill)
                                )
                                .on_press(Message::OpenInFileExplorer(PathBuf::from(
                                    self.config.vault_path.clone()
                                )))
                                .class(theme::Button::Link)
                            ]
                            .width(Length::FillPortion(1)),
                            widget::button::destructive(fl!("move-vault"))
                                .on_press(Message::MoveVault)
                                .width(Length::Shrink)
                        ]
                        .align_y(Alignment::Center)
                        .into(),
                    ])
                    .spacing(cosmic::theme::spacing().space_xxs),
                )
                .add(
                    widget::settings::item::builder(fl!("last-file")).control(widget::dropdown(
                        BoolState::all_labels(),
                        Some(self.config.open_last_file.to_index()),
                        |index| {
                            Message::ConfigInput(ConfigInput::OpenLastFile(BoolState::from_index(
                                index,
                            )))
                        },
                    )),
                )
                .add(
                    widget::settings::item::builder(fl!("scrollbar-sync")).control(
                        widget::dropdown(
                            BoolState::all_labels(),
                            Some(self.config.scrollbar_sync.to_index()),
                            |index| {
                                Message::ConfigInput(ConfigInput::ScrollbarSync(
                                    BoolState::from_index(index),
                                ))
                            },
                        ),
                    ),
                )
                .add(
                    widget::settings::item::builder(fl!("auto-hide-scrollbars")).control(
                        widget::dropdown(
                            BoolState::all_labels(),
                            Some(self.config.auto_hide_scrollbars.to_index()),
                            |index| {
                                Message::ConfigInput(ConfigInput::AutoHideScrollbars(
                                    BoolState::from_index(index),
                                ))
                            },
                        ),
                    ),
                )
                .into(),
            widget::settings::section()
                .title(fl!("view"))
                .add(
                    widget::settings::item::builder(fl!("help-bar")).control(widget::dropdown(
                        ShowState::all_labels(),
                        Some(self.config.show_helper_header_bar.to_index()),
                        |index| {
                            Message::ConfigInput(ConfigInput::HelperHeaderBarShowState(
                                ShowState::from_index(index),
                            ))
                        },
                    )),
                )
                .add(
                    widget::settings::item::builder(fl!("status-bar")).control(widget::dropdown(
                        ShowState::all_labels(),
                        Some(self.config.show_status_bar.to_index()),
                        |index| {
                            Message::ConfigInput(ConfigInput::StatusBarShowState(
                                ShowState::from_index(index),
                            ))
                        },
                    )),
                )
                .into(),
        ])
        .into()
    }
}

//
// VIEWS
//

/// A vertical scrollbar whose width can be animated to fade it out.
fn fading_scrollbar(width: f32) -> scrollable::Direction {
    let width = width.clamp(0.0, SCROLLBAR_WIDTH);

    scrollable::Direction::Vertical(
        scrollable::Scrollbar::new()
            .width(width)
            .scroller_width(width)
            .padding(8.0),
    )
}

/// Wakes the scrollbars while the pointer moves over the editor or preview.
///
/// While they are hidden (or fading) pointer movement brings them back. Once
/// they are fully visible, movement is ignored so the widget tree is not
/// rebuilt for every pixel of motion.
fn scroll_activity_area<'a>(
    content: Element<'a, Message>,
    scrollbars_hidden: bool,
) -> Element<'a, Message> {
    let mut area = cosmic::widget::mouse_area(content).on_enter(Message::ScrollActivity);

    if scrollbars_hidden {
        area = area.on_move(|_| Message::ScrollActivity);
    }

    area.into()
}

/// View of the header of this screen
fn cedilla_main_view<'a>(
    app_config: &'a CedillaConfig,
    editor: &'a EditorState,
    preview: &'a MarkdownPreview,
    panes: &'a pane_grid::State<PaneContent>,
    preview_state: &'a PreviewState,
    font: Font,
    scrollbar_width: f32,
) -> Element<'a, Message> {
    let spacing = theme::active().cosmic().spacing;
    let selection_color = Color {
        a: 0.4,
        ..theme::active().cosmic().accent_color().into()
    };

    let create_editor = move || {
        container(responsive(move |size| {
            let highlighter_theme: highlighter::Theme = match app_config.app_theme {
                AppTheme::Dark => app_config.dark_highlighter_theme.into(),
                AppTheme::Light => app_config.light_highlighter_theme.into(),
                AppTheme::System => {
                    if theme::is_dark() {
                        app_config.dark_highlighter_theme.into()
                    } else {
                        app_config.light_highlighter_theme.into()
                    }
                }
            };

            scrollable(
                TextEditor::new(&editor.content)
                    .id(text_editor_id())
                    .highlight_with::<highlighter::Highlighter>(
                        highlighter::Settings {
                            theme: highlighter_theme,
                            token: editor
                                .path
                                .as_ref()
                                .and_then(|path| path.extension()?.to_str())
                                .unwrap_or("md")
                                .to_string(),
                        },
                        |highlight, _theme| highlight.to_format(),
                    )
                    .key_binding(text_editor_key_bindings)
                    .size(app_config.text_size)
                    .font(font)
                    .padding(0)
                    .retain_focus_on_external_click(!editor.search.show_search_box)
                    .on_action(Message::Edit)
                    .on_auto_scroll(Message::EditorAutoScroll),
            )
            .id(editor_scrollable_id())
            .direction(fading_scrollbar(scrollbar_width))
            .class(theme::style::iced::Scrollable::Minimal)
            .on_scroll(|vp| Message::ScrollChanged(editor_scrollable_id(), vp))
            .height(Length::Fixed(size.height - 5.)) // This is a bit of a workaround but it works,
            .into()
        }))
        .padding([5, spacing.space_xxs])
        .width(Length::Fill)
        .height(Length::Fill)
    };

    let create_title = |icon_name: &str, title: String| {
        row![
            icons::get_icon_owned(icon_name.to_string(), 18).size(16),
            text(title.to_uppercase()).font(Font::MONOSPACE).size(14),
        ]
        .spacing(spacing.space_xxs)
        .padding([5, spacing.space_xxs])
        .align_y(Alignment::Center)
    };

    let editor_has_selection = editor.content.cursor().selection.is_some();

    let main_content: Element<'a, Message> = if matches!(preview_state, PreviewState::Hidden) {
        // Editor only view
        container(column![
            container(create_title("edit-symbolic", fl!("editor")))
                .padding(3.)
                .width(Length::Fill)
                .class(theme::Container::Card),
            editor_context_menu(
                scroll_activity_area(create_editor().into(), scrollbar_width < SCROLLBAR_WIDTH),
                editor_has_selection,
            )
        ])
        .width(Length::Fill)
        .height(Length::Fill)
        .class(theme::Container::Card)
        .into()
    } else {
        // Pane grid with editor and preview
        pane_grid::PaneGrid::new(panes, |_pane, content, _is_focused| {
            let (title, icon_name) = match content {
                PaneContent::Editor => (fl!("editor"), "edit-symbolic"),
                PaneContent::Preview => (fl!("preview"), "show-symbolic"),
            };

            let highlighter_theme: highlighter::Theme = match app_config.app_theme {
                AppTheme::Dark => app_config.dark_highlighter_theme.into(),
                AppTheme::Light => app_config.light_highlighter_theme.into(),
                AppTheme::System => {
                    if theme::is_dark() {
                        app_config.dark_highlighter_theme.into()
                    } else {
                        app_config.light_highlighter_theme.into()
                    }
                }
            };

            let pane_content: Element<'a, Message> = match content {
                PaneContent::Editor => create_editor().into(),
                PaneContent::Preview => container(
                    scrollable(
                        MarkWidget::new(&preview.markstate)
                            .on_updating_state(Message::UpdateMarkState)
                            .on_clicking_link(Message::LaunchUrl)
                            .on_copying_code(Message::CopyToClipboard)
                            .on_toggling_checkbox(Message::ToggleCheckbox)
                            .selectable(preview_text_id(), Message::PreviewSelection)
                            .style(frostmark::Style {
                                selection_color: Some(selection_color),
                                ..Default::default()
                            })
                            .font(font)
                            .text_size(app_config.text_size)
                            .code_highlight_theme(highlighter_theme)
                            .on_drawing_image(|info| {
                                if let Some(PreviewImage::Still(image)) =
                                    preview.images.get(info.url).cloned()
                                {
                                    let mut img = widget::image(image);
                                    if let Some(w) = info.width {
                                        img = img.width(w);
                                    }
                                    if let Some(h) = info.height {
                                        img = img.height(h);
                                    }
                                    img.into()
                                } else if let Some(PreviewImage::Animated(frames)) =
                                    preview.images.get(info.url)
                                {
                                    let mut gif = widgets::gif::Gif::new(frames.clone());
                                    if let Some(w) = info.width {
                                        gif = gif.width(w);
                                    }
                                    if let Some(h) = info.height {
                                        gif = gif.height(h);
                                    }
                                    gif.into()
                                } else if let Some(svg_f) = preview.svgs.get(info.url).cloned() {
                                    let mut svg = widget::svg(svg_f);
                                    if let Some(w) = info.width {
                                        svg = svg.width(w);
                                    }
                                    if let Some(h) = info.height {
                                        svg = svg.height(h);
                                    }
                                    svg.into()
                                } else {
                                    text(fl!("loading-image")).into()
                                }
                            }),
                    )
                    .id(preview_scrollable_id())
                    .direction(fading_scrollbar(scrollbar_width))
                    .class(theme::style::iced::Scrollable::Minimal)
                    .on_scroll(|vp| Message::ScrollChanged(preview_scrollable_id(), vp))
                    .width(Length::Fill),
                )
                .padding(spacing.space_xxs)
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            };

            // Bring the scrollbars back while the pointer moves over the pane.
            let pane_content =
                scroll_activity_area(pane_content, scrollbar_width < SCROLLBAR_WIDTH);

            let pane_content = match content {
                PaneContent::Editor => editor_context_menu(pane_content, editor_has_selection),
                PaneContent::Preview => preview_context_menu(pane_content, preview.has_selection),
            };

            pane_grid::Content::new(pane_content)
                .title_bar(pane_grid::TitleBar::new(create_title(icon_name, title)).padding(3.))
                .class(theme::Container::Card)
        })
        .on_drag(Message::PaneDragged)
        .on_resize(10, Message::PaneResized)
        .spacing(spacing.space_xxs)
        .into()
    };

    let status_bar: Element<Message> = {
        let file_path = match editor.path.as_deref().and_then(Path::to_str) {
            Some(path) => {
                if path.starts_with(&app_config.vault_path) {
                    let relative = path
                        .trim_start_matches(&*app_config.vault_path)
                        .trim_start_matches('/');
                    text(format!("Cedilla Vault/{relative}")).size(12)
                } else {
                    text(path).size(12)
                }
            }
            None => text(fl!("new-file")).size(12),
        };

        let dirty_indicator = if editor.is_dirty {
            text("•").size(12)
        } else {
            text("").size(12)
        };

        let position = {
            let cursor = editor.content.cursor();
            text(format!(
                "{}:{}",
                cursor.position.line + 1,
                cursor.position.column + 1
            ))
            .size(12)
        };

        container(
            row![file_path, dirty_indicator, horizontal(), position]
                .padding(spacing.space_xxs)
                .spacing(spacing.space_xxs),
        )
        .width(Length::Fill)
        .class(theme::Container::Card)
        .into()
    };

    let helper_header_bar = {
        container(
            row![
                button::icon(icons::get_handle("helperbar/bold-symbolic", 18))
                    .on_press(Message::ApplyFormatting(utils::SelectionAction::Bold)),
                button::icon(icons::get_handle("helperbar/italic-symbolic", 18))
                    .on_press(Message::ApplyFormatting(utils::SelectionAction::Italic)),
                horizontal().width(18.),
                button::icon(icons::get_handle("helperbar/link-symbolic", 18))
                    .on_press(Message::ApplyFormatting(utils::SelectionAction::Hyperlink)),
                button::icon(icons::get_handle("helperbar/code-symbolic", 18))
                    .on_press(Message::ApplyFormatting(utils::SelectionAction::Code)),
                button::icon(icons::get_handle("helperbar/math-symbolic", 18))
                    .on_press(Message::ApplyFormatting(utils::SelectionAction::Math)),
                button::icon(icons::get_handle("helperbar/image-symbolic", 18))
                    .on_press(Message::ApplyFormatting(utils::SelectionAction::Image)),
                horizontal().width(18.),
                button::icon(icons::get_handle("helperbar/bulleted-list-symbolic", 18)).on_press(
                    Message::ApplyFormatting(utils::SelectionAction::BulletedList)
                ),
                button::icon(icons::get_handle("helperbar/numbered-list-symbolic", 18)).on_press(
                    Message::ApplyFormatting(utils::SelectionAction::NumberedList)
                ),
                button::icon(icons::get_handle("helperbar/checked-list-symbolic", 18)).on_press(
                    Message::ApplyFormatting(utils::SelectionAction::CheckboxList)
                ),
                button::icon(icons::get_handle("helperbar/heading-symbolic", 18))
                    .on_press(Message::ApplyFormatting(utils::SelectionAction::Heading1)),
                button::icon(icons::get_handle("helperbar/rule-symbolic", 18))
                    .on_press(Message::ApplyFormatting(utils::SelectionAction::Rule)),
                horizontal(),
                button::icon(icons::get_handle("helperbar/pdf-symbolic", 18))
                    .on_press(Message::ExportPDF)
            ]
            .padding(spacing.space_xxs)
            .spacing(spacing.space_xxs),
        )
        .width(Length::Fill)
        .class(theme::Container::Card)
    };

    let content_column = match app_config.show_helper_header_bar {
        ShowState::Show => column![helper_header_bar, main_content],
        ShowState::Hide => column![main_content],
    }
    .spacing(spacing.space_xxxs);

    let content_column = if let ShowState::Show = &app_config.show_status_bar {
        content_column.extend([status_bar])
    } else {
        content_column
    };

    let base: Element<Message> = container(content_column)
        .padding(
            Padding::new(spacing.space_xxs as f32)
                .left(0.)
                .right(0.)
                .top(0.),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

    if !editor.search.show_search_box {
        base
    } else {
        let match_status: String = match editor.search.current_match_index {
            _ if editor.search.regex_error.is_some() => editor.search.regex_error.clone().unwrap(),
            Some(i) => format!("{}/{}", i + 1, editor.search.matches.len()),
            None if editor.search.search_value.is_empty() => String::new(),
            None => fl!("no-results"),
        };

        let search_box = container(
            row![
                text_input(fl!("search"), &editor.search.search_value)
                    .id(search_input_id())
                    .on_focus(Message::Search(SearchAction::FocusSearchField))
                    .on_input(|v| Message::Search(SearchAction::UpdateSearchValue(v)))
                    .on_submit(|_v| Message::Search(SearchAction::NextResult))
                    .width(Length::Fixed(200.)),
                button::icon(icons::get_handle("go-up-symbolic", 16))
                    .on_press(Message::Search(SearchAction::PrevResult))
                    .class(theme::Button::Icon),
                button::icon(icons::get_handle("go-down-symbolic", 16))
                    .on_press(Message::Search(SearchAction::NextResult))
                    .class(theme::Button::Icon),
                button::icon(icons::get_handle("regex-symbolic", 18))
                    .on_press(Message::Search(SearchAction::ToggleRegex))
                    .class(if editor.search.use_regex {
                        theme::Button::Suggested
                    } else {
                        theme::Button::Standard
                    }),
                text(match_status).size(12),
                button::icon(icons::get_handle("window-close-symbolic", 16))
                    .on_press(Message::Search(SearchAction::ToggleSearch))
                    .class(theme::Button::Icon),
            ]
            .spacing(spacing.space_xxs)
            .align_y(Alignment::Center)
            .padding(spacing.space_xs),
        )
        .class(theme::Container::Background)
        .width(Length::Shrink);

        let overlay = container(search_box)
            .align_right(Length::Fill)
            .align_top(Length::Fill)
            .padding(
                Padding::new(0.)
                    .top(spacing.space_xs as f32)
                    .right(spacing.space_s as f32),
            );

        cosmic::iced::widget::stack!(base, overlay).into()
    }
}

// Watches for external changes on the currently open file
fn file_watch_subscription(path: Option<PathBuf>) -> Subscription<Message> {
    use cosmic::iced::futures::SinkExt;
    use cosmic::iced::futures::channel::mpsc as iced_mpsc;
    use notify::{EventKind, RecursiveMode, Watcher, recommended_watcher};

    let Some(path) = path else {
        return Subscription::none();
    };

    Subscription::run_with(path, |path| {
        let path_owned = path.clone();

        cosmic::iced::stream::channel(
            16,
            move |mut output: iced_mpsc::Sender<Message>| async move {
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<PathBuf>();

                let mut watcher =
                    match recommended_watcher(move |res: notify::Result<notify::Event>| {
                        if let Ok(event) = res {
                            let is_relevant =
                                matches!(event.kind, EventKind::Modify(_) | EventKind::Create(_));
                            if is_relevant {
                                for p in event.paths {
                                    let _ = tx.send(p);
                                }
                            }
                        }
                    }) {
                        Ok(w) => w,
                        Err(e) => {
                            eprintln!("file_watcher: failed to create watcher: {e}");
                            return;
                        }
                    };

                if let Err(e) = watcher.watch(&path_owned, RecursiveMode::NonRecursive) {
                    eprintln!("file_watcher: failed to watch {path_owned:?}: {e}");
                    return;
                }

                // keep the watcher alive
                let _watcher = watcher;

                loop {
                    let changed_path = match rx.recv().await {
                        Some(p) => p,
                        None => return, // channel closed, exit the stream
                    };

                    if changed_path == path_owned {
                        let _ = output
                            .send(Message::ExternalFileChanged(changed_path.clone()))
                            .await;

                        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                        while rx.try_recv().is_ok() {}
                    }
                }
            },
        )
    })
}

/// Custom Text Editor Key Bindings
fn text_editor_key_bindings(
    key_press: text_editor::KeyPress,
) -> Option<text_editor::Binding<Message>> {
    use cosmic::iced::keyboard::{Key, key::Named};
    use text_editor::{Binding, Motion, Status};

    let text_editor::KeyPress {
        key,
        modified_key,
        physical_key,
        modifiers,
        status,
        ..
    } = &key_press;

    // from_key_press() bails out unless focused we better do the same here
    if !matches!(status, Status::Focused { .. }) {
        return None;
    }

    // Ctrl+P paste image
    if modifiers.command() && matches!(key.to_latin(*physical_key), Some('p')) {
        return Some(Binding::Custom(Message::MenuAction(MenuAction::PasteImage)));
    }

    // Ctrl+V smart paste (image detection or text)
    if modifiers.command() && !modifiers.alt() && matches!(key.to_latin(*physical_key), Some('v')) {
        return Some(Binding::Custom(Message::SmartPaste));
    }

    // Ctrl+Backspace delete the previous word.
    // Ctrl+Shift+Backspace delete the line
    if matches!(modified_key, Key::Named(Named::Backspace)) && modifiers.jump() {
        let motion = if modifiers.shift() {
            Motion::Home
        } else {
            Motion::Left.widen()
        };

        return Some(Binding::Sequence(vec![
            Binding::Select(motion),
            Binding::Backspace,
        ]));
    }

    // everything else we fall back to the default handling
    Binding::from_key_press(key_press)
}

/// Returns the text editor scrollable Id
fn editor_scrollable_id() -> widget::Id {
    widget::Id::new("editor_scroll")
}

/// Returns the Id of the selectable text of the preview
fn preview_text_id() -> widget::Id {
    widget::Id::new("preview_text")
}

/// Returns the cotnent preview scrollable Id
fn preview_scrollable_id() -> widget::Id {
    widget::Id::new("preview_scroll")
}

/// Returns the text editor id
fn text_editor_id() -> widgets::text_editor::Id {
    widgets::text_editor::Id::from(widget::Id::new("text_editor"))
}

/// Returns the search input id
pub fn search_input_id() -> widget::Id {
    widget::Id::new("search_input")
}

/// Creates the default panes for the app
fn create_default_panes() -> pane_grid::State<PaneContent> {
    let (mut panes, first_pane) = pane_grid::State::new(PaneContent::Editor);
    panes.split(pane_grid::Axis::Vertical, first_pane, PaneContent::Preview);
    panes
}
