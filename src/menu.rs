//! Declarative native application menu bar and system tray menu builders.
//!
//! Menus defined here are pure data descriptions that compile into native OS menus at launch
//! and route clicks into built-in desktop actions (navigating a window to a Laravel route,
//! opening a secondary window, showing/hiding the main window, quitting) as well as dispatching
//! [`MenuItemClicked`](crate::events::MenuItemClicked) on Laravel's event bus.

use std::collections::HashMap;

use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::{AppHandle, Manager};

use crate::error::{Result, TauriError};

/// Built-in action triggered when a native menu item is selected.
///
/// Regardless of action, every custom menu item also dispatches
/// [`MenuItemClicked`](crate::events::MenuItemClicked) on Laravel's event bus.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuAction {
    /// Only dispatch [`MenuItemClicked`](crate::events::MenuItemClicked).
    Event,
    /// Navigate the main window (showing & focusing it) to a Laravel path (for example `"/notes/new"`).
    Navigate(String),
    /// Open (or focus) a secondary window pointed at a Laravel path.
    OpenWindow {
        /// Unique window label.
        label: String,
        /// Window title.
        title: String,
        /// Relative Laravel path.
        path: String,
        /// Initial width in logical pixels.
        width: f64,
        /// Initial height in logical pixels.
        height: f64,
    },
    /// Show and focus the main window.
    ShowMainWindow,
    /// Hide the main window.
    HideMainWindow,
    /// Quit the desktop application gracefully.
    Quit,
}

/// One entry inside a menu or submenu.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuEntry {
    /// Standard clickable item with an ID, label, optional accelerator, and action.
    Item(MenuItemSpec),
    /// Native visual separator line.
    Separator,
    /// Standard OS predefined item (Cut, Copy, Paste, Select All, Minimize, Close Window, Quit, etc.).
    Predefined(PredefinedKind),
    /// Nested submenu.
    Submenu(SubmenuSpec),
}

/// Cross-platform OS predefined menu items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PredefinedKind {
    /// Standard OS About dialog item.
    About,
    /// Undo editing action.
    Undo,
    /// Redo editing action.
    Redo,
    /// Cut selection.
    Cut,
    /// Copy selection.
    Copy,
    /// Paste clipboard.
    Paste,
    /// Select all text.
    SelectAll,
    /// Minimize active window.
    Minimize,
    /// Maximize active window.
    Maximize,
    /// Toggle native fullscreen.
    Fullscreen,
    /// Close active window.
    CloseWindow,
    /// Hide application (macOS).
    Hide,
    /// Hide other applications (macOS).
    HideOthers,
    /// Show all hidden applications (macOS).
    ShowAll,
    /// Quit application.
    Quit,
}

/// Configuration for a single clickable native menu item.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItemSpec {
    /// Unique identifier returned in [`MenuItemClicked`](crate::events::MenuItemClicked).
    pub id: String,
    /// Display text.
    pub label: String,
    /// Optional keyboard accelerator (for example `"CmdOrCtrl+N"`).
    pub accelerator: Option<String>,
    /// Whether the item is initially enabled.
    pub enabled: bool,
    /// Built-in action executed when clicked.
    pub action: MenuAction,
}

impl MenuItemSpec {
    /// Create a menu item that dispatches [`MenuItemClicked`](crate::events::MenuItemClicked).
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            accelerator: None,
            enabled: true,
            action: MenuAction::Event,
        }
    }

    /// Attach a keyboard shortcut accelerator (for example `"CmdOrCtrl+N"`).
    #[must_use]
    pub fn accelerator(mut self, accelerator: impl Into<String>) -> Self {
        self.accelerator = Some(accelerator.into());
        self
    }

    /// Set whether this item starts enabled.
    #[must_use]
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Navigate the main window to a Laravel path when clicked.
    #[must_use]
    pub fn navigate(mut self, path: impl Into<String>) -> Self {
        self.action = MenuAction::Navigate(path.into());
        self
    }

    /// Open (or focus) a secondary window at `path` when clicked.
    #[must_use]
    pub fn open_window(
        mut self,
        label: impl Into<String>,
        title: impl Into<String>,
        path: impl Into<String>,
        width: f64,
        height: f64,
    ) -> Self {
        self.action = MenuAction::OpenWindow {
            label: label.into(),
            title: title.into(),
            path: path.into(),
            width,
            height,
        };
        self
    }

    /// Show and focus the main window when clicked.
    #[must_use]
    pub fn show_main_window(mut self) -> Self {
        self.action = MenuAction::ShowMainWindow;
        self
    }

    /// Hide the main window when clicked.
    #[must_use]
    pub fn hide_main_window(mut self) -> Self {
        self.action = MenuAction::HideMainWindow;
        self
    }

    /// Quit the desktop application when clicked.
    #[must_use]
    pub fn quit(mut self) -> Self {
        self.action = MenuAction::Quit;
        self
    }
}

/// Declarative submenu builder.
#[derive(Debug, Clone, PartialEq)]
pub struct SubmenuSpec {
    /// Submenu title shown in the menu bar.
    pub title: String,
    /// Items inside this submenu.
    pub entries: Vec<MenuEntry>,
}

impl SubmenuSpec {
    /// Create an empty submenu with `title`.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            entries: Vec::new(),
        }
    }

    /// Add a configured [`MenuItemSpec`].
    #[must_use]
    pub fn entry(mut self, item: MenuItemSpec) -> Self {
        self.entries.push(MenuEntry::Item(item));
        self
    }

    /// Add a plain item that dispatches [`MenuItemClicked`](crate::events::MenuItemClicked).
    #[must_use]
    pub fn item(mut self, id: impl Into<String>, label: impl Into<String>) -> Self {
        self.entries.push(MenuEntry::Item(MenuItemSpec::new(id, label)));
        self
    }

    /// Add a clickable item that navigates the main window to a Laravel path.
    #[must_use]
    pub fn route(mut self, id: impl Into<String>, label: impl Into<String>, path: impl Into<String>) -> Self {
        self.entries
            .push(MenuEntry::Item(MenuItemSpec::new(id, label).navigate(path)));
        self
    }

    /// Add a visual separator.
    #[must_use]
    pub fn separator(mut self) -> Self {
        self.entries.push(MenuEntry::Separator);
        self
    }

    /// Add a standard OS predefined menu item.
    #[must_use]
    pub fn predefined(mut self, kind: PredefinedKind) -> Self {
        self.entries.push(MenuEntry::Predefined(kind));
        self
    }

    /// Add a nested submenu.
    #[must_use]
    pub fn submenu(mut self, title: impl Into<String>, build: impl FnOnce(Self) -> Self) -> Self {
        self.entries.push(MenuEntry::Submenu(build(Self::new(title))));
        self
    }
}

/// Declarative top-level menu bar or tray popup menu.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MenuSpec {
    /// Top-level entries (submenus for an application menu bar, or flat items for a tray menu).
    pub entries: Vec<MenuEntry>,
}

impl MenuSpec {
    /// Create an empty menu specification.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a sensible cross-platform default application menu bar (App/File, Edit, Window).
    #[must_use]
    pub fn default_app(app_name: impl Into<String>) -> Self {
        let app_name = app_name.into();
        let mut menu = Self::new();

        #[cfg(target_os = "macos")]
        {
            menu = menu.submenu(app_name.clone(), |sub| {
                sub.predefined(PredefinedKind::About)
                    .separator()
                    .predefined(PredefinedKind::Hide)
                    .predefined(PredefinedKind::HideOthers)
                    .predefined(PredefinedKind::ShowAll)
                    .separator()
                    .predefined(PredefinedKind::Quit)
            });
        }

        let _ = app_name;
        menu.submenu("File", |sub| {
            let sub = sub.predefined(PredefinedKind::CloseWindow);
            #[cfg(not(target_os = "macos"))]
            let sub = sub.separator().predefined(PredefinedKind::Quit);
            sub
        })
        .submenu("Edit", |sub| {
            sub.predefined(PredefinedKind::Undo)
                .predefined(PredefinedKind::Redo)
                .separator()
                .predefined(PredefinedKind::Cut)
                .predefined(PredefinedKind::Copy)
                .predefined(PredefinedKind::Paste)
                .predefined(PredefinedKind::SelectAll)
        })
        .submenu("Window", |sub| {
            sub.predefined(PredefinedKind::Minimize)
                .predefined(PredefinedKind::Maximize)
                .predefined(PredefinedKind::Fullscreen)
        })
    }

    /// Add a top-level submenu.
    #[must_use]
    pub fn submenu(mut self, title: impl Into<String>, build: impl FnOnce(SubmenuSpec) -> SubmenuSpec) -> Self {
        self.entries.push(MenuEntry::Submenu(build(SubmenuSpec::new(title))));
        self
    }

    /// Add a top-level clickable [`MenuItemSpec`] (commonly used in tray menus).
    #[must_use]
    pub fn entry(mut self, item: MenuItemSpec) -> Self {
        self.entries.push(MenuEntry::Item(item));
        self
    }

    /// Add a top-level item that dispatches [`MenuItemClicked`](crate::events::MenuItemClicked).
    #[must_use]
    pub fn item(mut self, id: impl Into<String>, label: impl Into<String>) -> Self {
        self.entries.push(MenuEntry::Item(MenuItemSpec::new(id, label)));
        self
    }

    /// Add a top-level item that navigates the main window to a Laravel path.
    #[must_use]
    pub fn route(mut self, id: impl Into<String>, label: impl Into<String>, path: impl Into<String>) -> Self {
        self.entries
            .push(MenuEntry::Item(MenuItemSpec::new(id, label).navigate(path)));
        self
    }

    /// Add a top-level item that shows and focuses the main window.
    #[must_use]
    pub fn show_main_window(mut self, id: impl Into<String>, label: impl Into<String>) -> Self {
        self.entries
            .push(MenuEntry::Item(MenuItemSpec::new(id, label).show_main_window()));
        self
    }

    /// Add a top-level item that quits the desktop application.
    #[must_use]
    pub fn quit(mut self, id: impl Into<String>, label: impl Into<String>) -> Self {
        self.entries.push(MenuEntry::Item(MenuItemSpec::new(id, label).quit()));
        self
    }

    /// Add a visual separator.
    #[must_use]
    pub fn separator(mut self) -> Self {
        self.entries.push(MenuEntry::Separator);
        self
    }

    /// Add a standard OS predefined item.
    #[must_use]
    pub fn predefined(mut self, kind: PredefinedKind) -> Self {
        self.entries.push(MenuEntry::Predefined(kind));
        self
    }

    /// Collect the mapping of menu item IDs to built-in actions across the entire menu tree.
    pub(crate) fn collect_actions(&self, out: &mut HashMap<String, MenuAction>) {
        collect_entries(&self.entries, out);
    }

    /// Compile this specification into a native Tauri menu.
    pub(crate) fn build_tauri_menu<R: tauri::Runtime>(&self, app: &AppHandle<R>) -> Result<Menu<R>> {
        let mut builder = MenuBuilder::new(app);
        for entry in &self.entries {
            builder = append_menu_entry(app, builder, entry)?;
        }
        builder.build().map_err(TauriError::from)
    }
}

/// Declarative system tray configuration (used when the `tray` feature is enabled).
#[derive(Debug, Clone)]
pub struct TraySpec {
    /// Tray identifier (defaults to `"main"`).
    pub id: String,
    /// Optional tooltip displayed on hover.
    pub tooltip: Option<String>,
    /// Optional text title next to the tray icon (macOS menu bar).
    pub title: Option<String>,
    /// Optional PNG icon bytes (falls back to the application's default window icon).
    pub icon_png: Option<Vec<u8>>,
    /// Whether clicking the tray icon with the left button automatically shows/focuses the main window.
    pub show_main_on_left_click: bool,
    /// Whether clicking the tray icon opens the context menu on left click too.
    pub menu_on_left_click: bool,
    /// Optional popup menu attached to the tray icon.
    pub menu: Option<MenuSpec>,
}

impl Default for TraySpec {
    fn default() -> Self {
        Self {
            id: "main".to_owned(),
            tooltip: None,
            title: None,
            icon_png: None,
            show_main_on_left_click: true,
            menu_on_left_click: false,
            menu: None,
        }
    }
}

impl TraySpec {
    /// Create a default system tray specification (`id = "main"`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Override the tray identifier.
    #[must_use]
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// Set the hover tooltip text.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// Set the menu bar title text (macOS).
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Provide custom PNG bytes for the tray icon. When omitted, the app's default window icon is used.
    #[must_use]
    pub fn icon_png(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.icon_png = Some(bytes.into());
        self
    }

    /// Control whether left-clicking the tray icon shows and focuses the main window (default `true`).
    #[must_use]
    pub const fn show_main_on_left_click(mut self, enabled: bool) -> Self {
        self.show_main_on_left_click = enabled;
        self
    }

    /// Control whether left-clicking opens the tray menu instead of only right-clicking (default `false`).
    #[must_use]
    pub const fn menu_on_left_click(mut self, enabled: bool) -> Self {
        self.menu_on_left_click = enabled;
        self
    }

    /// Attach a popup menu to the system tray icon.
    #[must_use]
    pub fn menu(mut self, build: impl FnOnce(MenuSpec) -> MenuSpec) -> Self {
        self.menu = Some(build(MenuSpec::new()));
        self
    }
}

fn collect_entries(entries: &[MenuEntry], out: &mut HashMap<String, MenuAction>) {
    for entry in entries {
        match entry {
            MenuEntry::Item(item) => {
                out.insert(item.id.clone(), item.action.clone());
            }
            MenuEntry::Submenu(sub) => collect_entries(&sub.entries, out),
            MenuEntry::Separator | MenuEntry::Predefined(_) => {}
        }
    }
}

fn append_menu_entry<'a, R: tauri::Runtime, M: Manager<R>>(
    manager: &'a M,
    builder: MenuBuilder<'a, R, M>,
    entry: &MenuEntry,
) -> Result<MenuBuilder<'a, R, M>> {
    match entry {
        MenuEntry::Item(item) => {
            let mut item_builder = MenuItemBuilder::with_id(&item.id, &item.label).enabled(item.enabled);
            if let Some(accel) = &item.accelerator {
                item_builder = item_builder.accelerator(accel);
            }
            let built = item_builder.build(manager)?;
            Ok(builder.item(&built))
        }
        MenuEntry::Separator => Ok(builder.separator()),
        MenuEntry::Predefined(kind) => {
            let predefined = build_predefined(manager, *kind)?;
            Ok(builder.item(&predefined))
        }
        MenuEntry::Submenu(sub) => {
            let built = build_submenu(manager, sub)?;
            Ok(builder.item(&built))
        }
    }
}

fn build_submenu<R: tauri::Runtime, M: Manager<R>>(manager: &M, spec: &SubmenuSpec) -> Result<tauri::menu::Submenu<R>> {
    let mut builder = SubmenuBuilder::new(manager, &spec.title);
    for entry in &spec.entries {
        builder = match entry {
            MenuEntry::Item(item) => {
                let mut item_builder = MenuItemBuilder::with_id(&item.id, &item.label).enabled(item.enabled);
                if let Some(accel) = &item.accelerator {
                    item_builder = item_builder.accelerator(accel);
                }
                let built = item_builder.build(manager)?;
                builder.item(&built)
            }
            MenuEntry::Separator => builder.separator(),
            MenuEntry::Predefined(kind) => {
                let predefined = build_predefined(manager, *kind)?;
                builder.item(&predefined)
            }
            MenuEntry::Submenu(nested) => {
                let built = build_submenu(manager, nested)?;
                builder.item(&built)
            }
        };
    }
    builder.build().map_err(TauriError::from)
}

fn build_predefined<R: tauri::Runtime, M: Manager<R>>(
    manager: &M,
    kind: PredefinedKind,
) -> Result<PredefinedMenuItem<R>> {
    let item = match kind {
        PredefinedKind::About => PredefinedMenuItem::about(manager, None, None)?,
        PredefinedKind::Undo => PredefinedMenuItem::undo(manager, None)?,
        PredefinedKind::Redo => PredefinedMenuItem::redo(manager, None)?,
        PredefinedKind::Cut => PredefinedMenuItem::cut(manager, None)?,
        PredefinedKind::Copy => PredefinedMenuItem::copy(manager, None)?,
        PredefinedKind::Paste => PredefinedMenuItem::paste(manager, None)?,
        PredefinedKind::SelectAll => PredefinedMenuItem::select_all(manager, None)?,
        PredefinedKind::Minimize => PredefinedMenuItem::minimize(manager, None)?,
        PredefinedKind::Maximize => PredefinedMenuItem::maximize(manager, None)?,
        PredefinedKind::Fullscreen => PredefinedMenuItem::fullscreen(manager, None)?,
        PredefinedKind::CloseWindow => PredefinedMenuItem::close_window(manager, None)?,
        PredefinedKind::Hide => PredefinedMenuItem::hide(manager, None)?,
        PredefinedKind::HideOthers => PredefinedMenuItem::hide_others(manager, None)?,
        PredefinedKind::ShowAll => PredefinedMenuItem::show_all(manager, None)?,
        PredefinedKind::Quit => PredefinedMenuItem::quit(manager, None)?,
    };
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_actions_across_nested_submenus() {
        let menu = MenuSpec::new().submenu("File", |sub| {
            sub.route("new", "New Note", "/notes/new")
                .entry(MenuItemSpec::new("settings", "Settings").open_window(
                    "settings",
                    "Settings",
                    "/settings",
                    600.0,
                    420.0,
                ))
                .separator()
                .entry(MenuItemSpec::new("quit", "Quit").quit())
        });

        let mut actions = HashMap::new();
        menu.collect_actions(&mut actions);

        assert_eq!(actions.get("new"), Some(&MenuAction::Navigate("/notes/new".to_owned())));
        assert_eq!(actions.get("quit"), Some(&MenuAction::Quit));
        assert!(matches!(
            actions.get("settings"),
            Some(MenuAction::OpenWindow { label, path, .. }) if label == "settings" && path == "/settings"
        ));
    }
}
