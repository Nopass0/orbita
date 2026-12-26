//! Security → VPN. Profiles are inspected by the host only on selection.
//! Keys never enter the UI, command history, controls or notification text.
mod editor;
#[cfg(test)]
mod tests;

use super::*;
use crate::{
    apps::AppKind,
    system::vpn::{Access, Connection, DIRECTORY, Problem, Profile, Service, State, Summary},
    ui::MenuItem,
};
use alloc::{string::String, vec::Vec};

#[derive(Default)]
pub(super) struct Panel {
    profile: Option<Profile>,
    active: Option<Connection>,
    error: Option<Problem>,
    options: Vec<String>,
    checked: bool,
    admin: bool,
    refresh: f64,
    expanded: bool,
    editor: editor::Editor,
}

fn localized(l: Language, problem: Problem) -> &'static str {
    match problem {
        Problem::Access => l.text("Нужен администратор", "Administrator required"),
        Problem::Changed => l.text(
            "Файл изменён. Выберите заново",
            "File changed. Select it again",
        ),
        Problem::File => l.text(
            "Проверьте файл в папке VPN",
            "Check the file in the VPN folder",
        ),
        Problem::Large => l.text("До 8 КБ и 32 маршрутов", "Up to 8 KB and 32 routes"),
        Problem::Unsupported => l.text("Один узел, без команд", "One peer, no shell commands"),
        Problem::Invalid => l.text(
            "Проверьте формат WireGuard",
            "Check the WireGuard configuration",
        ),
        Problem::Key => l.text("Проверьте ключи профиля", "Check the profile keys"),
        Problem::Dns => l.text(
            "Нужен DNS внутри туннеля",
            "Choose a DNS server in the tunnel",
        ),
        Problem::Endpoint => l.text("Укажите IPv4 и порт узла", "Use an IPv4 address and port"),
        Problem::Rules => l.text(
            "Проверьте адрес и повторы",
            "Check the address and duplicates",
        ),
        Problem::Routes => l.text("Проверьте сети AllowedIPs", "Check the AllowedIPs networks"),
        Problem::Mtu => l.text("Проверьте MTU (576–1420)", "Check the MTU (576–1420)"),
        Problem::Clock => l.text("Проверьте дату и время", "Check the clock and date"),
        Problem::Random => l.text(
            "Нет защищённого генератора",
            "Secure randomness unavailable",
        ),
        Problem::Busy => l.text("Сначала отключите VPN", "Disconnect the active VPN first"),
        Problem::Offline => l.text("Нет маршрута к серверу", "No route to the server"),
        Problem::Port => l.text("Локальный порт занят", "Local port in use"),
    }
}

fn state_title(l: Language, state: Option<State>) -> (&'static str, Status) {
    match state {
        None => (l.text("Выключен", "Off"), Status::Info),
        Some(State::Connected) => (l.text("Подключён", "Connected"), Status::Success),
        Some(State::Waiting) => (l.text("Ожидание", "Waiting"), Status::Warning),
        Some(State::Connecting) => (l.text("Подключение", "Connecting"), Status::Info),
        Some(State::Blocked) => (l.text("Блокировка", "Blocked"), Status::Warning),
    }
}

impl Panel {
    fn rescan(&mut self, svc: &dyn Service) {
        self.checked = true;
        self.options.clear();
        self.profile = None;
        self.error = None;
        self.expanded = false;
        self.editor = editor::Editor::default();
        match svc.profiles() {
            Ok(files) => self.options = files,
            Err(e) => self.error = Some(e),
        }
    }

    pub(super) fn update(&mut self, cx: &mut AppCx) {
        let Some(service) = cx.sys.vpn(Access(())) else {
            *self = Self::default();
            return;
        };
        self.sample(service, cx.ui.now);
    }

    fn sample(&mut self, service: &dyn Service, now: f64) {
        if !service.admin() {
            *self = Self::default();
            return;
        }
        self.admin = true;
        if now >= self.refresh || !self.checked {
            self.active = service.current();
            self.refresh = now + 0.4;
            if !self.checked {
                self.rescan(service);
            }
        }
    }

    fn policy(&self) -> Option<&Summary> {
        self.active
            .as_ref()
            .map(|item| &item.policy)
            .or_else(|| self.profile.as_ref().map(|p| &p.policy))
    }

    pub(super) fn height(&self) -> f32 {
        if !self.admin {
            return 80.;
        }
        let details = if let Some(policy) = self.policy() {
            let extra = if self.expanded {
                policy.routes.len() as f32 * 28.
            } else {
                0.
            };
            206. + extra
                + self.editor.height(policy, self.active.is_some())
                + if self.active.is_some() { 32. } else { 0. }
        } else {
            0.
        };
        166. + details
    }

    fn preview(&mut self, service: &dyn Service, i: usize) {
        let Some(name) = self.options.get(i) else {
            return;
        };
        self.error = None;
        self.profile = None;
        self.expanded = false;
        self.editor = editor::Editor::default();
        match service.preview(name) {
            Ok(profile) => self.profile = Some(profile),
            Err(e) => self.error = Some(e),
        }
    }

    fn activate(&mut self, service: &mut dyn Service) {
        let result = if self.active.is_some() {
            service.disconnect()
        } else if let Some(p) = &self.profile {
            service.connect(p)
        } else {
            return;
        };
        self.error = result.err();
        if self.error == Some(Problem::Changed) {
            self.profile = None;
        }
        self.active = service.current();
        self.refresh = 0.;
    }

    /// One light status query on the network page, no disk operations.
    pub(super) fn shortcut(cx: &mut AppCx, r: Rect) -> bool {
        let l = cx.settings.language;
        let Some(port) = cx.sys.vpn(Access(())) else {
            return false;
        };
        let label = state_title(l, port.state()).0;
        group(cx.ui, r);
        let rect = r.inset(14.);
        let response = cx.ui.interact(cx.id("vpn-settings"), r);
        let t = cx.ui.theme;
        let hover = cx.ui.hover_t(cx.id("vpn-entry"), response.hovered);
        cx.ui
            .p
            .rect(r, radius::LG, Paint::Solid(t.accent_soft.fade(hover)));
        cx.ui.icon(
            Icon::IShield,
            Rect::new(rect.x, rect.y + 10., 24., 24.),
            t.accent_text,
        );
        let (_, rest) = r.split_left(34.);
        row_label(cx.ui, rest, r.y + 5., "VPN", Some(label));
        cx.ui.icon(
            Icon::IChevR,
            Rect::new(r.right() - 34., r.y + 26., 18., 18.),
            t.ink_muted,
        );
        response.clicked
    }

    pub(super) fn draw(&mut self, cx: &mut AppCx, r: Rect) {
        let l = cx.settings.language;
        let t = cx.ui.theme;
        group(cx.ui, r);
        let x = r.x + 16.;
        let w = r.w - 32.;
        let state = self.active.as_ref().map(|item| item.state);
        let (label, status) = state_title(l, state);
        let tint = if state.is_none() {
            t.accent_text
        } else {
            status_color(&t, status)
        };
        let tile = Rect::new(x, r.y + 17., 40., 40.);
        if state == Some(State::Connecting) && cx.ui.look.animations {
            let pulse = 0.5 + 0.5 * libm::sinf(cx.ui.now as f32 * 4.);
            cx.ui.p.rect(
                tile.inset(-pulse * 5.),
                16.,
                Paint::Solid(tint.fade(0.14 * (1. - pulse))),
            );
            cx.ui.anims.mark_active();
        }
        cx.ui.p.rect(tile, 12., Paint::Solid(tint.fade(0.15)));
        cx.ui.icon(Icon::IShield, tile.inset(8.), tint);
        let text_x = x + 52.;
        let title = Rect::new(text_x, r.y + 15., w - 52., 22.);
        cx.ui.p.text_in(title, &text::LABEL_MD, "VPN", t.ink, 0.);
        if self.admin {
            status_word(cx.ui, title, status, label);
        }
        let subtitle = if self.admin {
            "WireGuard · IPv4"
        } else {
            localized(l, Problem::Access)
        };
        cx.ui.p.text_in(
            Rect {
                y: title.y + 22.,
                ..title
            },
            &text::BODY_SM,
            subtitle,
            t.ink_muted,
            0.,
        );
        if !self.admin {
            return;
        }

        let select = Rect::new(x, r.y + 74., w, 44.);
        let mut change_folder = false;
        if let Some(active) = &self.active {
            cx.ui
                .p
                .rect(select, radius::MD, Paint::Solid(t.stroke_subtle));
            cx.ui.p.text_in(
                select.inset_xy(12., 0.),
                &text::LABEL_MD,
                &active.name,
                t.ink,
                0.,
            );
        } else {
            let (pick, actions) =
                select.split_right(if self.options.is_empty() { 50. } else { 100. });
            if self.options.is_empty() {
                change_folder = cx
                    .ui
                    .button(
                        cx.id("vpn-folder-large"),
                        pick,
                        l.text("Папка VPN", "VPN folder"),
                        ButtonKind::Neutral,
                        ButtonSize::Md,
                        Some(Icon::IFolder),
                    )
                    .clicked;
            } else {
                let label = self.profile.as_ref().map_or(
                    l.text("Выбрать профиль", "Select profile"),
                    |p| p.name.as_str(),
                );
                if let Some(index) =
                    cx.ui
                        .select_generated(cx.id("vpn-profiles"), pick, label, false, |_| {
                            self.options
                                .iter()
                                .map(|file| MenuItem::new(file, None).checked(file == label))
                                .collect()
                        })
                    && let Some(service) = cx.sys.vpn(Access(()))
                {
                    self.preview(service, index);
                }
            }
            if !self.options.is_empty() {
                let op = Rect::new(actions.x + 4., actions.y, 44., 44.);
                let response = cx
                    .ui
                    .icon_button(cx.id("vpn-folder"), op, Icon::IFolder, false);
                change_folder = response.clicked;
                if response.hovered {
                    cx.ui.show_tooltip(l.text("Папка VPN", "VPN folder"), op);
                }
            }
            let refresh = Rect::new(actions.right() - 44., actions.y, 44., 44.);
            let response = cx
                .ui
                .icon_button(cx.id("vpn-refresh"), refresh, Icon::IRefresh, false);
            if response.hovered {
                cx.ui
                    .show_tooltip(l.text("Обновить список", "Reload profiles"), refresh);
            }
            if response.clicked
                && let Some(service) = cx.sys.vpn(Access(()))
            {
                self.rescan(service);
            }
        }
        if change_folder && let Some(service) = cx.sys.vpn(Access(())) {
            match service.create_folder() {
                Ok(()) => {
                    self.checked = false;
                    cx.requests
                        .push(Request::Open(AppKind::Files, Some(DIRECTORY.into())));
                }
                Err(e) => self.error = Some(e),
            }
        }
        let hint = if let Some(error) = self.error {
            localized(l, error)
        } else if matches!(state, Some(State::Blocked | State::Waiting)) {
            l.text(
                "Маршруты остаются закрыты",
                "Protected routes remain closed",
            )
        } else if let Some(policy) = self.policy() {
            if policy.full {
                l.text("Весь IPv4 · IPv6 заблокирован", "All IPv4 · IPv6 blocked")
            } else {
                l.text("Только выбранные сети", "Selected networks only")
            }
        } else if self.options.is_empty() {
            l.text(
                "Добавьте .conf и обновите список",
                "Add a .conf file, then refresh",
            )
        } else {
            l.text(
                "Проверьте сеть перед подключением",
                "Review the routes before connecting",
            )
        };
        let hint_area = Rect::new(x, r.y + 124., w, 28.);
        cx.ui.p.text_in(
            hint_area,
            &text::BODY_SM,
            hint,
            if self.error.is_some() {
                status_color(&t, Status::Warning)
            } else {
                t.ink_muted
            },
            0.,
        );
        if self.policy().is_some() && r.h >= 372. {
            self.details(cx, r);
        }
    }

    fn details(&mut self, cx: &mut AppCx, g: Rect) {
        let Some(policy) = self.policy() else { return };
        let l = cx.settings.language;
        let t = cx.ui.theme;
        let x = g.x + 16.;
        let width = g.w - 32.;
        let mut y = g.y + 160.;
        divider(cx.ui, g, y - 3.);
        let dns = policy
            .dns
            .as_deref()
            .unwrap_or(l.text("Системный", "System"));
        for (key, value) in [
            (l.text("Сервер", "Server"), policy.endpoint.as_str()),
            (l.text("Адрес", "Address"), policy.address.as_str()),
            ("DNS", dns),
        ] {
            let line = Rect::new(x, y, width, 32.);
            let (left, right) = line.split_left(86.);
            cx.ui.p.text_in(left, &text::BODY_SM, key, t.ink_muted, 0.);
            cx.ui.p.text_in(right, &text::MONO_SM, value, t.ink, 1.);
            y += 32.;
        }
        let row = Rect::new(x, y, width, 46.);
        let title = format!("{} · {}", l.text("Маршруты", "Routes"), policy.routes.len());
        let arrow = if self.expanded {
            Icon::IChevD
        } else {
            Icon::IChevR
        };
        let toggle = cx
            .ui
            .button(
                cx.id("vpn-routes"),
                row,
                &title,
                ButtonKind::Ghost,
                ButtonSize::Md,
                Some(arrow),
            )
            .clicked;
        y += 46.;
        if self.expanded {
            for route in &policy.routes {
                cx.ui.p.text_in(
                    Rect::new(x, y, width, 28.),
                    &text::MONO_SM,
                    route,
                    t.ink,
                    0.5,
                );
                y += 28.;
            }
        }
        if let Some(active) = &self.active {
            use crate::system::format_size;
            let traffic = format!(
                "↓ {}      ↑ {}",
                format_size(active.received),
                format_size(active.sent)
            );
            cx.ui.p.text_in(
                Rect::new(x, y, width, 32.),
                &text::BODY_SM,
                &traffic,
                t.ink_muted,
                0.5,
            );
            y += 32.;
        }
        if toggle {
            self.expanded = !self.expanded;
        }
        let (label, kind) = if self.active.is_some() {
            (l.text("Отключить", "Disconnect"), ButtonKind::Neutral)
        } else {
            (l.text("Подключить", "Connect"), ButtonKind::Primary)
        };
        if cx
            .ui
            .button(
                cx.id("vpn-connect"),
                Rect::new(x, y + 6., width, 44.),
                label,
                kind,
                ButtonSize::Lg,
                None,
            )
            .clicked
            && let Some(svc) = cx.sys.vpn(Access(()))
        {
            self.activate(svc);
            if cx.ui.focus == Some(id2(cx.id("vpn-policy"), 2)) {
                cx.ui.focus = None;
            }
            cx.ui.hide_keyboard = true;
            return;
        }
        if g.bottom() >= y + 105. {
            self.rule_controls(cx, Rect::new(x, y + 60., width, g.bottom() - y - 60.));
        }
    }
}
