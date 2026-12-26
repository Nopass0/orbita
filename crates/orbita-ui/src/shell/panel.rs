//! Compiled system menus. Markup selects titles and registered actions.
//! A selection retains the original target window and never runs arbitrary text.
use super::{AppKind, Desktop, Language, ThemeMode, design::label};
use crate::geom::Vec2;
use crate::icons::Icon;
use crate::input::{Key, KeyEvent, Modifiers};
use crate::ui::{Id, MenuItem, id, id2};
use alloc::{string::String, vec::Vec};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Action {
    NewWindow,
    Save,
    ShowFiles,
    ShowTerminal,
    ShowEditor,
    Close,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Find,
    Address,
    ClearConsole,
    Refresh,
    Details,
    Reader,
    History,
    Bookmarks,
    Developer,
    ChangeTheme,
    AppearanceSettings,
    LanguageSettings,
    Maximize,
    Minimize,
    Switch,
    ShowAll,
    Preferences,
    NetSettings,
    ScreenSettings,
    Notifications,
    SystemInfo,
    Restore,
    Focus(u64),
    Submenu(usize),
    Divider,
}

impl Action {
    fn parse(key: &str) -> Option<Self> {
        Some(match key {
            "new-window" => Self::NewWindow,
            "save" => Self::Save,
            "show-files" => Self::ShowFiles,
            "show-terminal" => Self::ShowTerminal,
            "show-editor" => Self::ShowEditor,
            "close" => Self::Close,
            "cut" => Self::Cut,
            "copy" => Self::Copy,
            "paste" => Self::Paste,
            "select-all" => Self::SelectAll,
            "find" => Self::Find,
            "address" => Self::Address,
            "clear-console" => Self::ClearConsole,
            "refresh" => Self::Refresh,
            "details" => Self::Details,
            "reader" => Self::Reader,
            "history" => Self::History,
            "bookmarks" => Self::Bookmarks,
            "developer" => Self::Developer,
            "change-theme" => Self::ChangeTheme,
            "appearance-settings" => Self::AppearanceSettings,
            "language-settings" => Self::LanguageSettings,
            "maximize" => Self::Maximize,
            "minimize" => Self::Minimize,
            "switch" => Self::Switch,
            "show-all" => Self::ShowAll,
            "preferences" => Self::Preferences,
            "net-settings" => Self::NetSettings,
            "screen-settings" => Self::ScreenSettings,
            "notifications" => Self::Notifications,
            "system-info" => Self::SystemInfo,
            "restore" => Self::Restore,
            _ => return None,
        })
    }

    fn icon(self) -> Option<Icon> {
        use Action::*;
        Some(match self {
            NewWindow => Icon::IPlus,
            Save => Icon::IDownload,
            ShowFiles => Icon::IFolder,
            ShowTerminal => Icon::ITerminal,
            ShowEditor => Icon::IPencil,
            Close => Icon::IClose,
            Cut => Icon::IScissors,
            Copy => Icon::ICopy,
            Paste => Icon::IFile,
            SelectAll | ShowAll => Icon::IGrid,
            Find => Icon::ISearch,
            Address => Icon::ILink,
            ClearConsole => Icon::ITrash,
            Refresh | Switch => Icon::IRepeat,
            Details | Reader => Icon::IList,
            History => Icon::IHistory,
            Bookmarks => Icon::IStar,
            Developer => Icon::ICode,
            ChangeTheme | AppearanceSettings => Icon::IPalette,
            LanguageSettings | NetSettings => Icon::IGlobe,
            Maximize => Icon::IMax,
            Restore => Icon::IRestore,
            Minimize => Icon::IMinus,
            Preferences => Icon::ITune,
            ScreenSettings => Icon::IDisplay,
            Notifications => Icon::IBell,
            SystemInfo => Icon::Logo,
            Focus(_) | Submenu(_) | Divider => return None,
        })
    }

    fn shortcut(self) -> Option<&'static str> {
        use Action::*;
        Some(match self {
            Save => "Ctrl S",
            ShowFiles => "Ctrl Shift N",
            ShowTerminal => "Ctrl Alt T",
            Close => "Ctrl W",
            Cut => "Ctrl X",
            Copy => "Ctrl C",
            Paste => "Ctrl V",
            SelectAll => "Ctrl A",
            Find => "Ctrl F",
            Address | ClearConsole => "Ctrl L",
            Refresh => "F5",
            Details => "Ctrl I",
            Reader => "F9",
            History => "Ctrl H",
            Bookmarks => "Ctrl B",
            Developer => "F12",
            Maximize | Restore => "F11",
            Switch => "Alt Tab",
            _ => return None,
        })
    }

    fn supported(self, d: &Desktop) -> bool {
        use Action::*;
        use AppKind::*;
        let w = d.focused_index().map(|i| &d.windows[i]);
        let kind = w.map(|w| w.kind());
        match self {
            NewWindow | Close | Minimize => w.is_some(),
            Save | Cut | Copy => kind == Some(Editor),
            Paste => matches!(kind, Some(Editor | Terminal)),
            SelectAll => matches!(kind, Some(Editor | Files | Terminal)),
            Refresh => matches!(kind, Some(Browser | Files)),
            Details => kind == Some(Files),
            Find => matches!(kind, Some(Browser | Terminal)),
            Address | Reader | History | Bookmarks | Developer => kind == Some(Browser),
            ClearConsole => kind == Some(Terminal),
            Maximize => w.is_some_and(|w| !w.maximized),
            Restore => w.is_some_and(|w| w.maximized),
            Switch | ShowAll => d.windows.iter().any(|w| !w.closing),
            Focus(target) => d.windows.iter().any(|w| w.id == target && !w.closing),
            _ => true,
        }
    }

    fn enabled(self, d: &Desktop) -> bool {
        use Action::*;
        if !self.supported(d) {
            return false;
        }
        match self {
            NewWindow => d
                .focused_index()
                .is_some_and(|i| d.windows[i].kind() != AppKind::Native),
            Maximize | Restore => d.focused_index().is_some_and(|i| d.windows[i].resizable()),
            Switch => d
                .windows
                .iter()
                .any(|w| !w.closing && Some(w.id) != d.focused),
            ShowAll => d.windows.iter().any(|w| !w.closing && w.minimized),
            Divider => false,
            _ => true,
        }
    }
}

struct Entry {
    action: Action,
    en: String,
    ru: String,
}

pub(super) struct Menu {
    name: &'static str,
    en: String,
    ru: String,
    rows: Vec<Entry>,
}

impl Menu {
    pub(super) fn title(&self, lang: Language) -> &str {
        if lang == Language::English {
            &self.en
        } else {
            &self.ru
        }
    }
    pub(super) fn visible(&self, d: &Desktop) -> bool {
        self.rows
            .iter()
            .any(|r| r.action != Action::Divider && r.action.supported(d))
    }
}

pub(super) fn parse<'a>(lines: &mut impl Iterator<Item = &'a str>) -> Option<Vec<Menu>> {
    let mut menus = Vec::<Menu>::new();
    for _ in 0..=5 {
        let line = lines.next()?;
        if line == "</header>" {
            return Some(menus);
        }
        let (name, rest) = line
            .strip_prefix("<menu id=\"")?
            .split_once("\" data-en=\"")?;
        let name = ["file", "edit", "view", "window", "system"]
            .into_iter()
            .find(|s| *s == name)?;
        if menus.iter().any(|m| m.name == name) {
            return None;
        }
        let (en, ru) = rest.strip_suffix("\">")?.split_once("\" data-ru=\"")?;
        let mut menu = Menu {
            name,
            en: label(en)?.into(),
            ru: label(ru)?.into(),
            rows: Vec::new(),
        };
        loop {
            let line = lines.next()?;
            if line == "</menu>" {
                break;
            }
            if menu.rows.len() == 20 {
                return None;
            }
            if line == "<hr>" {
                if menu.rows.last().is_none_or(|r| r.action == Action::Divider) {
                    return None;
                }
                menu.rows.push(Entry {
                    action: Action::Divider,
                    en: String::new(),
                    ru: String::new(),
                });
                continue;
            }
            let (action, rest) = line
                .strip_prefix("<button data-action=\"")?
                .split_once("\" data-en=\"")?;
            let action = Action::parse(action)?;
            if menu.rows.iter().any(|v| v.action == action) {
                return None;
            }
            let (en, ru) = rest.strip_suffix("</button>")?.split_once("\">")?;
            menu.rows.push(Entry {
                action,
                en: label(en)?.into(),
                ru: label(ru)?.into(),
            });
        }
        if menu.rows.last()?.action == Action::Divider {
            return None;
        }
        menus.push(menu);
    }
    None
}

/// A popup only owns the actions that were displayed when it opened.
pub(super) struct Pending {
    owner: Id,
    window: Option<u64>,
    actions: Vec<Action>,
}

pub(super) fn key(i: usize) -> Id {
    id2(id("tb-menu"), i as u64)
}

fn items(d: &Desktop, index: Option<usize>) -> (Vec<Action>, Vec<MenuItem>) {
    let mut items = Vec::new();
    let mut actions = Vec::new();
    let mut divider = false;
    let en = d.settings.language == Language::English;
    for (i, menu) in d.design.menus.iter().enumerate() {
        if index.is_some_and(|n| n != i) || !menu.visible(d) {
            continue;
        }
        if index.is_none() {
            items.push(MenuItem::new(
                menu.title(d.settings.language),
                Some(Icon::IChevR),
            ));
            actions.push(Action::Submenu(i));
            continue;
        }
        for entry in &menu.rows {
            let a = entry.action;
            if a == Action::Divider {
                divider = true;
                continue;
            }
            if !a.supported(d) {
                continue;
            }
            if divider && !items.is_empty() {
                items.push(MenuItem::sep());
                actions.push(Action::Divider);
            }
            divider = false;
            let mut item = MenuItem::new(if en { &entry.en } else { &entry.ru }, a.icon());
            item.disabled = !a.enabled(d);
            item.kbd = a.shortcut();
            items.push(item);
            actions.push(a);
        }
        if menu.name == "window" && index.is_some() {
            for (n, w) in d
                .windows
                .iter()
                .rev()
                .filter(|w| !w.closing)
                .take(8)
                .enumerate()
            {
                if n == 0 {
                    items.push(MenuItem::sep());
                    actions.push(Action::Divider);
                }
                let title = w.app.title_in(d.settings.language);
                items.push(
                    MenuItem::new(&title, Some(w.kind().glyph())).checked(d.focused == Some(w.id)),
                );
                actions.push(Action::Focus(w.id));
            }
        }
        divider = true;
    }
    (actions, items)
}

pub(super) fn open(d: &mut Desktop, index: Option<usize>, point: Vec2) {
    let owner = key(index.unwrap_or(5));
    let (actions, rows) = items(d, index);
    if rows.is_empty() {
        return;
    }
    d.center_open = false;
    d.calendar = false;
    d.launcher.open = false;
    d.panel_choice = Some(Pending {
        owner,
        actions,
        window: d.focused,
    });
    d.topbar_menu = index;
    d.ui.open_keyboard_popup(owner, point, d.design.menu_width, rows);
}

pub(super) fn cancel(d: &mut Desktop) {
    if let Some(p) = d.panel_choice.take() {
        if d.ui.popup_open_for(p.owner) {
            d.ui.popup = None;
        }
        let _ = d.ui.take_popup_result(p.owner);
    }
    d.topbar_menu = None;
}

pub(super) fn dispatch(d: &mut Desktop) {
    let shortcut = |ev: &KeyEvent| ev.key == Key::F(10) && ev.mods == Modifiers::default();
    if d.ui.input.keys.iter().any(|ev| ev.down && shortcut(ev))
        && d.ui.popup.is_none()
        && !d.launcher.open
    {
        // The keyboard entry point remains available on narrow displays,
        // with a bottom taskbar and when a custom layout hides the panel.
        d.ui.input.keys.retain(|ev| !shortcut(ev));
        open(d, None, Vec2::new(48., d.work_area().y + 4.));
        return;
    }
    let Some(p) = &d.panel_choice else { return };
    let Some(index) = d.ui.take_popup_result(p.owner) else {
        if !d.ui.popup_open_for(p.owner) {
            cancel(d);
        }
        return;
    };
    let action = p.actions.get(index).copied();
    let matches = p.window == d.focused;
    cancel(d);
    if let Some(action) = action
        && matches
        && action.enabled(d)
    {
        activate(d, action);
    }
}

fn activate(d: &mut Desktop, a: Action) {
    use Action::*;
    match a {
        Submenu(i) => open(d, Some(i), Vec2::new(48., d.work_area().y + 4.)),
        NewWindow => {
            if let Some(i) = d.focused_index() {
                d.launch(d.windows[i].kind(), None);
            }
        }
        ShowFiles => d.launch(AppKind::Files, None),
        ShowTerminal => d.launch(AppKind::Terminal, None),
        ShowEditor => d.launch(AppKind::Editor, None),
        Close => {
            if let Some(w) = d.focused {
                d.close(w);
            }
        }
        Maximize | Restore => {
            if let Some(w) = d.focused {
                d.toggle_maximize(w);
            }
        }
        Minimize => {
            if let Some(w) = d.focused {
                d.set_minimized(w, true);
            }
        }
        Focus(w) => d.set_minimized(w, false),
        Switch => {
            if let Some(w) = d
                .windows
                .iter()
                .find(|w| !w.closing && Some(w.id) != d.focused)
            {
                d.set_minimized(w.id, false);
            }
        }
        ShowAll => {
            let ids: Vec<_> = d
                .windows
                .iter()
                .filter(|w| w.minimized && !w.closing)
                .map(|w| w.id)
                .collect();
            for wid in ids {
                d.set_minimized(wid, false);
            }
        }
        Preferences => d.launch(AppKind::Settings, None),
        NetSettings => d.launch(AppKind::Settings, Some("network")),
        ScreenSettings => d.launch(AppKind::Settings, Some("display")),
        Notifications => d.launch(AppKind::Settings, Some("notifications")),
        SystemInfo => d.launch(AppKind::Settings, Some("about")),
        LanguageSettings => d.launch(AppKind::Settings, Some("language")),
        AppearanceSettings => d.launch(AppKind::Settings, Some("appearance")),
        ChangeTheme => {
            d.settings.mode = if d.settings.mode == ThemeMode::Dark {
                ThemeMode::Light
            } else {
                ThemeMode::Dark
            }
        }
        _ => {
            // Deliver to this frame's focused application via the same path as
            // hardware shortcuts. Enter and arrow keys were already consumed.
            let key = match a {
                Cut => Key::Char('x'),
                Copy => Key::Char('c'),
                Paste => Key::Char('v'),
                SelectAll => Key::Char('a'),
                Save => Key::Char('s'),
                Find => Key::Char('f'),
                Address | ClearConsole => Key::Char('l'),
                Details => Key::Char('i'),
                History => Key::Char('h'),
                Bookmarks => Key::Char('b'),
                Developer => Key::F(12),
                Refresh => Key::F(5),
                Reader => Key::F(9),
                _ => return,
            };
            let mods = Modifiers {
                ctrl: matches!(key, Key::Char(_)),
                ..Default::default()
            };
            d.ui.keys_taken = false;
            d.ui.input.mods = mods;
            d.ui.input.keys.push(KeyEvent {
                key,
                down: true,
                mods,
            });
        }
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::{FrameInput, system::DemoSystem};

    fn desk() -> Desktop {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.settings.look.animations = false;
        d
    }

    fn send(d: &mut Desktop, key: Option<Key>, text: &str) {
        let time = d.ui.now + 0.15;
        d.frame(&FrameInput {
            width: 820,
            height: 680,
            scale: 1.,
            time,
            text: text.into(),
            keys: key
                .into_iter()
                .flat_map(|key| {
                    [true, false].map(|down| KeyEvent {
                        key,
                        down,
                        mods: Modifiers::default(),
                    })
                })
                .collect(),
            ..Default::default()
        });
    }

    fn menu(d: &Desktop, name: &str) -> usize {
        d.design.menus.iter().position(|m| m.name == name).unwrap()
    }

    fn select(d: &mut Desktop, name: &str, action: Action) {
        let idx = menu(d, name);
        open(d, Some(idx), Vec2::new(100., 50.));
        let (actions, rows) = items(d, Some(idx));
        let pos = actions.iter().position(|a| *a == action).unwrap();
        assert!(!rows[pos].disabled);
        let start = rows
            .iter()
            .position(|r| r.checked && !r.disabled)
            .or_else(|| rows.iter().position(|r| !r.disabled && !r.separator))
            .unwrap();
        for i in (start..rows.len())
            .chain(0..start)
            .take_while(|i| *i != pos)
        {
            if !rows[i].disabled && !rows[i].separator {
                send(d, Some(Key::Down), "");
            }
        }
        send(d, Some(Key::Enter), "");
    }

    #[test]
    fn file_and_window_menus_follow_registered_launch_and_size_policy() {
        let mut d = desk();
        d.open_native("custom-app");
        let (actions, rows) = items(&d, Some(menu(&d, "file")));
        assert_eq!(actions[0], Action::NewWindow);
        assert!(rows[0].disabled);
        assert!(Action::Close.enabled(&d));
        assert!(!actions.contains(&Action::Save));
        d.open_native("calculator");
        assert!(Action::NewWindow.enabled(&d));
        let (actions, rows) = items(&d, Some(menu(&d, "window")));
        let idx = actions.iter().position(|a| *a == Action::Maximize).unwrap();
        assert!(rows[idx].disabled);
        assert!(!actions.contains(&Action::Restore));
        send(&mut d, Some(Key::F(11)), "");
        assert!(!d.windows.last().unwrap().maximized);
    }

    #[test]
    fn keyboard_opens_submenus_and_activates_a_command_even_on_bottom_taskbars() {
        for bottom in [false, true] {
            let mut d = desk();
            d.settings.bottom = bottom;
            let first = d.open(AppKind::Editor, None);
            send(&mut d, Some(Key::F(10)), "");
            assert!(d.ui.popup_open_for(key(5)));
            send(&mut d, Some(Key::Enter), "");
            assert!(d.ui.popup_open_for(key(menu(&d, "file"))));
            send(&mut d, Some(Key::Enter), "");
            assert!(d.panel_choice.is_none());
            assert_eq!(d.windows.len(), 2);
            assert_ne!(d.focused, Some(first));
            assert_eq!(d.windows.last().unwrap().kind(), AppKind::Editor);
        }
    }

    #[test]
    fn editor_commands_act_on_the_original_selection_without_typing_menu_navigation() {
        let mut d = desk();
        d.open(AppKind::Editor, None);
        send(&mut d, None, "Текст 42");
        select(&mut d, "edit", Action::SelectAll);
        select(&mut d, "edit", Action::Copy);
        assert_eq!(d.ui.clipboard.text(), "Текст 42");
        assert_eq!(d.windows.len(), 1);
    }

    #[test]
    fn changing_focus_invalidates_a_pending_command_without_applying_it_to_another_window() {
        let mut d = desk();
        let first = d.open(AppKind::Editor, None);
        let edit = menu(&d, "window");
        open(&mut d, Some(edit), Vec2::new(100., 50.));
        let second = d.open(AppKind::Terminal, None);
        send(&mut d, Some(Key::Enter), "");
        assert!(d.panel_choice.is_none());
        assert_eq!(d.focused, Some(second));
        assert!(!d.windows.iter().any(|w| w.maximized));
        d.set_minimized(first, true);
        select(&mut d, "window", Action::Focus(first));
        assert_eq!(d.focused, Some(first));
        assert!(!d.windows.last().unwrap().minimized);
        select(&mut d, "window", Action::Maximize);
        assert!(d.windows.last().unwrap().maximized);
        select(&mut d, "window", Action::Restore);
        assert!(!d.windows.last().unwrap().maximized);
    }

    #[test]
    fn browser_commands_are_localized_and_never_shown_for_the_desktop() {
        let mut d = desk();
        let view = menu(&d, "view");
        assert!(!items(&d, Some(view)).0.contains(&Action::Developer));
        d.open(AppKind::Browser, None);
        d.settings.language = Language::English;
        let (actions, rows) = items(&d, Some(view));
        let n = actions
            .iter()
            .position(|a| *a == Action::Developer)
            .unwrap();
        assert_eq!(rows[n].label, "Developer tools");
        assert_eq!(rows[n].kbd, Some("F12"));
        assert!(rows[n].icon.is_some());
        assert!(!actions.contains(&Action::Details));
    }
}
