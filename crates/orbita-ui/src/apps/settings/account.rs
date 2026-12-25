//! Local profiles and authentication settings. The controller decides
//! which actions are authorized, even when an interface file was edited.
use super::*;
use crate::{
    apps::{AppKind, ShellDesign},
    shell::accounts::{Action, MAX_USERS, Panel, TIMEOUTS, avatar},
    system::format_size,
    tokens::TextStyle,
};

fn heading(p: &Panel) -> f32 {
    46. + if p.selected.is_none() && p.available {
        154.
    } else {
        102.
    }
}

fn option_height(p: &Panel, slot: usize, width: f32) -> f32 {
    let admin = p.current().is_some_and(|c| c.admin);
    let can_add = admin && p.people.len() < MAX_USERS;
    let row = p.design.row;
    let narrow = width < 408.;
    match slot {
        0 if p.selected.is_some() => row * 2.,
        2 if p.selected.is_some() => row,
        1 if p.people.len() > 1 => row,
        3 if admin => row + if narrow { 48. } else { 0. },
        4 if p.selected.is_some() => {
            let mut h = if can_add { 58. } else { 40. };
            for index in 0..p.people.len() {
                h += row;
                if narrow && p.can_manage(index) {
                    h += 48.;
                }
            }
            h
        }
        5 if admin => row,
        6 if p.selected == Some(0) && p.people.len() == 1 => row,
        7 => row + 19.,
        8 => row,
        9 => row + 52.,
        _ => 0.,
    }
}

pub(super) fn height(ui: &Ui, width: f32) -> f32 {
    let p = &ui.accounts;
    p.design.options().fold(heading(p) + 12., |sum, slot| {
        let h = option_height(p, slot, width);
        if h > 0. { sum + h + p.design.gap } else { sum }
    })
}

fn request(ui: &mut Ui, action: Action) {
    ui.accounts.pending = Some(action);
    ui.anims.mark_active();
}

fn caption(ui: &mut Ui, r: Rect, font: &TextStyle, title: &str, ink: Color) {
    let value = ui.p.ellipsize(font, title, r.w.max(1.));
    ui.p.text_in(r, font, &value, ink, 0.);
}

fn lines(ui: &mut Ui, r: Rect, title: &str, detail: &str, alert: bool) {
    let t = ui.theme;
    let top = r.center().y - 21.;
    let label = Rect::new(r.x, top, r.w, 22.);
    caption(
        ui,
        label,
        &text::TITLE_SM,
        title,
        if alert { t.danger } else { t.ink },
    );
    caption(
        ui,
        label.translate(Vec2::new(0., 21.)),
        &text::BODY_SM,
        detail,
        t.ink_muted,
    );
}

fn intro(cx: &mut AppCx, a: Rect) {
    let l = cx.settings.language;
    let t = cx.ui.theme;
    let page_name = cx
        .ui
        .locale
        .section(Section::Account.key(), Section::Account.title(l));
    cx.ui
        .p
        .text_in(Rect { h: 34., ..a }, &text::TITLE_LG, page_name, t.ink, 0.);
    let p = &cx.ui.accounts;
    let r = Rect::new(a.x, a.y + 46., a.w, heading(p) - 46.);
    let top = Rect { h: 102., ..r };
    let setup = p.selected.is_none() && p.available;
    let current = p.current().cloned();
    let name = current.as_ref().map_or("", |c| c.name.as_str());
    let title = if name.is_empty() {
        l.text("Локальный вход", "Local sign-in")
    } else {
        name
    };
    let sub = match current.as_ref() {
        None if setup => l.text("Сейчас без пароля", "No password required"),
        None => l.text("Нужен диск OrbitaFS", "Requires an OrbitaFS disk"),
        Some(_) if cx.ui.root_active() => l.text("Временные права root", "Temporary root access"),
        Some(_) if p.selected == Some(0) => l.text("Владелец устройства", "Device owner"),
        Some(person) if person.admin => l.text("Администратор", "Administrator"),
        Some(_) => l.text("Пользователь", "Standard user"),
    };
    let style = p.design;
    let hero = style.surface(t).mix(t.accent, 0.1);
    cx.ui.p.rect(
        r,
        cx.ui.settings_design.radius,
        Paint::linear(145., hero, style.surface(t)),
    );
    let av = Rect::new(r.x + 17., top.center().y - 30., 60., 60.);
    avatar(cx.ui, av, name);
    let info = Rect::new(
        av.right() + 17.,
        r.y + 23.,
        r.right() - av.right() - 28.,
        30.,
    );
    caption(cx.ui, info, &text::TITLE_MD, title, t.ink);
    caption(
        cx.ui,
        info.translate(Vec2::new(0., 24.)),
        &text::BODY_SM,
        sub,
        t.ink_muted,
    );
    if setup {
        let button = Rect::new(r.x + 14., r.bottom() - 56., r.w - 28., 43.);
        let label = l.text("Настроить вход", "Set up sign-in");
        if cx
            .ui
            .button(
                cx.id("account-setup"),
                button,
                label,
                ButtonKind::Primary,
                ButtonSize::Md,
                Some(Icon::ILock),
            )
            .clicked
        {
            request(cx.ui, Action::Setup);
        }
    }
}

fn symbol(ui: &mut Ui, r: Rect, icon: Icon, tint: Color) -> f32 {
    let box_ = Rect::new(r.x + 13., r.center().y - 17., 34., 34.);
    ui.p.rect(box_, 11., Paint::Solid(tint.with_alpha(0.13)));
    ui.icon_w(icon, box_.inset(7.), tint, 1.12);
    box_.right() + 12.
}

struct Item<'a> {
    icon: Icon,
    title: &'a str,
    hint: &'a str,
    action: Option<Action>,
}

fn option(cx: &mut AppCx, slot: usize, r: Rect, item: Item<'_>) {
    let t = cx.ui.theme;
    let id = id2(cx.id("accounts-option"), slot as u64);
    let hit = cx.ui.interact(id, r);
    let hovered = cx.ui.hover_t(id, hit.hovered);
    let alert = matches!(item.action, Some(Action::Disable | Action::Drop));
    let tint = if alert { t.danger } else { t.accent_text };
    if hovered > 0. {
        cx.ui.p.rect(
            r,
            cx.ui.settings_design.radius,
            Paint::Solid(tint.with_alpha(hovered * if hit.down { 0.17 } else { 0.072 })),
        );
    }
    let x = symbol(cx.ui, r, item.icon, tint);
    let text = Rect::new(x, r.y, r.right() - x - 36., r.h);
    lines(cx.ui, text, item.title, item.hint, alert);
    cx.ui.icon_w(
        Icon::IChevR,
        Rect::new(r.right() - 29., r.center().y - 9., 18., 18.),
        t.ink_faint,
        1.12,
    );
    if hit.hovered {
        cx.ui.cursor = CursorKind::Hand;
    }
    if hit.clicked {
        if let Some(action) = item.action {
            request(cx.ui, action);
        } else {
            cx.requests
                .push(Request::Open(AppKind::Files, Some("/home/user".into())));
        }
    }
}

fn timeout(cx: &mut AppCx, r: Rect) {
    let lang = cx.settings.language;
    let t = cx.ui.theme;
    let narrow = r.w < 408.;
    let top = Rect {
        h: cx.ui.accounts.design.row,
        ..r
    };
    let width = if narrow { r.w - 24. } else { 148. };
    let field = Rect::new(
        r.right() - 12. - width,
        if narrow {
            top.bottom() - 1.
        } else {
            top.center().y - 19.
        },
        width,
        38.,
    );
    let x = symbol(cx.ui, top, Icon::IClock, t.accent_text);
    let text = Rect::new(
        x,
        top.y,
        (if narrow { top.right() } else { field.x }) - x - 9.,
        top.h,
    );
    lines(
        cx.ui,
        text,
        lang.text("Автоблокировка", "Auto-lock"),
        lang.text("После бездействия", "When idle"),
        false,
    );
    let labels = if lang == Language::Russian {
        ["Никогда", "1 минута", "5 минут", "15 минут", "30 минут"]
    } else {
        ["Never", "1 minute", "5 minutes", "15 minutes", "30 minutes"]
    };
    let index = TIMEOUTS
        .iter()
        .position(|t| *t == cx.ui.accounts.minutes)
        .unwrap_or(2);
    if let Some(choice) = cx
        .ui
        .select(cx.id("account-timeout"), field, &labels, index)
        && choice != index
    {
        request(cx.ui, Action::Timeout(TIMEOUTS[choice]));
    }
}

fn people(cx: &mut AppCx, area: Rect) {
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let n = cx.ui.accounts.people.len();
    let add = cx.ui.can_administer() && n < MAX_USERS;
    let heading = Rect {
        h: if add { 58. } else { 40. },
        ..area
    };
    caption(
        cx.ui,
        heading.inset_xy(15., 0.),
        &text::TITLE_SM,
        l.text("Пользователи", "Users"),
        t.ink,
    );
    if add {
        let r = Rect::new(heading.right() - 126., heading.y + 9., 114., 40.);
        if cx
            .ui
            .button(
                cx.id("account-add"),
                r,
                l.text("Добавить", "Add"),
                ButtonKind::Neutral,
                ButtonSize::Md,
                Some(Icon::IPlus),
            )
            .clicked
        {
            request(cx.ui, Action::Add);
        }
    }
    let mut y = heading.bottom();
    for i in 0..n {
        let person = cx.ui.accounts.people[i].clone();
        let manage = cx.ui.accounts.can_manage(i);
        let assign = manage && cx.ui.accounts.selected == Some(0);
        let narrow = area.w < 408.;
        let height = cx.ui.accounts.design.row;
        let r = Rect::new(area.x, y, area.w, height);
        divider(cx.ui, area, y);
        let role = if i == 0 {
            l.text("Владелец", "Owner")
        } else if person.admin {
            l.text("Администратор", "Administrator")
        } else {
            l.text("Пользователь", "Standard user")
        };
        let name = if Some(i) == cx.ui.accounts.selected {
            format!("{} · {}", person.name, l.text("вы", "you"))
        } else {
            person.name.clone()
        };
        let av = Rect::new(r.x + 14., r.center().y - 17., 34., 34.);
        avatar(cx.ui, av, &person.name);
        let x = av.right() + 14.;
        let reserve = if !manage || narrow {
            0.
        } else if assign {
            181.
        } else {
            46.
        };
        lines(
            cx.ui,
            Rect::new(x, y, r.right() - x - reserve - 13., height),
            &name,
            role,
            false,
        );
        y = r.bottom();
        if !manage {
            continue;
        }
        let base = if narrow { y - 2. } else { r.center().y - 20. };
        if narrow {
            y += 48.;
        }
        let remove = Rect::new(r.right() - 55., base, 42., 42.);
        if cx
            .ui
            .icon_button(
                id2(cx.id("account-remove"), i as u64),
                remove,
                Icon::ITrash,
                true,
            )
            .clicked
        {
            request(cx.ui, Action::Remove(i));
        }
        if assign {
            let grant = if person.admin {
                l.text("Снять права", "Demote")
            } else {
                l.text("Дать права", "Promote")
            };
            let role = Rect::new(remove.x - 133., base, 126., 40.);
            if cx
                .ui
                .button(
                    id2(cx.id("account-role"), i as u64),
                    role,
                    grant,
                    ButtonKind::Neutral,
                    ButtonSize::Md,
                    Some(Icon::IShield),
                )
                .clicked
            {
                request(cx.ui, Action::Role(i, !person.admin));
            }
        }
    }
}

fn storage(cx: &mut AppCx, r: Rect) {
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let (used, total) = cx.sys.disk_usage();
    let cap = format!(
        "{} {} {}",
        format_size(used),
        l.text("из", "of"),
        format_size(total)
    );
    let label = if total == 0 {
        l.text("Нет данных", "Unavailable")
    } else {
        &cap
    };
    let title = Rect {
        h: cx.ui.accounts.design.row,
        ..r
    };
    let x = symbol(cx.ui, title, Icon::IFolder, t.accent_text);
    lines(
        cx.ui,
        Rect::new(x, r.y, r.right() - x - 12., title.h),
        l.text("Хранилище", "Storage"),
        label,
        false,
    );
    let track = Rect::new(r.x + 16., r.bottom() - 20., r.w - 32., 7.);
    cx.ui.p.rect(track, 4., Paint::Solid(t.stroke_default));
    if total > 0 && used > 0 {
        let fraction = used.min(total) as f32 / total as f32;
        cx.ui.p.rect(
            Rect {
                w: (track.w * fraction).max(3.),
                ..track
            },
            4.,
            Paint::Solid(t.accent),
        );
    }
}

fn appearance(cx: &mut AppCx, r: Rect) {
    let l = cx.settings.language;
    let t = cx.ui.theme;
    let title = Rect {
        h: cx.ui.accounts.design.row,
        ..r
    };
    let x = symbol(cx.ui, title, Icon::ICode, t.accent_text);
    lines(
        cx.ui,
        Rect::new(x, r.y, r.right() - x - 12., title.h),
        l.text("Экран входа", "Sign-in screen"),
        "HTML / CSS · v1",
        false,
    );
    let actions = [
        (ShellDesign::Edit, l.text("Открыть", "Edit")),
        (ShellDesign::Reload, l.text("Применить", "Apply")),
        (ShellDesign::Reset, l.text("Сброс", "Reset")),
    ];
    let w = (r.w - 36.) / 3.;
    for (index, (op, label)) in actions.into_iter().enumerate() {
        let button = Rect::new(
            r.x + 12. + index as f32 * (w + 6.),
            r.bottom() - 51.,
            w,
            39.,
        );
        let size = if r.w < 368. {
            ButtonSize::Sm
        } else {
            ButtonSize::Md
        };
        if cx
            .ui
            .button(
                id2(cx.id("account-design"), index as u64),
                button,
                label,
                ButtonKind::Neutral,
                size,
                None,
            )
            .clicked
        {
            request(cx.ui, Action::Design(op));
        }
    }
}

pub(super) fn page(cx: &mut AppCx, a: Rect) {
    let l = cx.settings.language;
    let mut y = a.y + heading(&cx.ui.accounts);
    intro(cx, a);
    let style = cx.ui.accounts.design;
    for slot in style.options() {
        let h = option_height(&cx.ui.accounts, slot, a.w);
        if h == 0. {
            continue;
        }
        let r = Rect::new(a.x, y + style.gap, a.w, h);
        y = r.bottom();
        group(cx.ui, r);
        let r = if slot == 0 {
            let (top, lower) = r.split_top(style.row);
            let ink = cx.ui.theme.accent_text;
            let x = symbol(cx.ui, lower, Icon::IVolume, ink);
            let (caption, toggle) = lower.inset_xy(12.,0.).split_right(48.);
            let caption = Rect::new(x, caption.y, caption.right()-x-6., caption.h);
            let mut on = cx.ui.accounts.lock_media;
            lines(cx.ui,caption,l.text("Плеер на блокировке", "Lock screen player"),
                if cx.settings.redact {
                    l.text("Содержимое скрыто","Previews hidden")
                } else {
                    l.text("Звук, обложка и название","Audio, cover and title")
                },false);
            let key = cx.id("account-lock-media");
            if cx.ui.toggle(key,toggle.center_box(46.,32.),&mut on).clicked {
                request(cx.ui,Action::LockMedia(on));
            }
            top
        } else { r };
        let elevated = cx.ui.root_active();
        let pin = cx.ui.accounts.current().is_some_and(|c| c.pin);
        let (icon, title, hint, action) = match slot {
            0 => (
                Icon::ILock,
                l.text("Заблокировать", "Lock screen"),
                l.text("Оставить окна открытыми", "Keep apps open"),
                Some(Action::Lock),
            ),
            1 => (
                Icon::IUser,
                l.text("Сменить пользователя", "Switch users"),
                l.text("Сначала закройте приложения", "Close your apps first"),
                Some(Action::Switch),
            ),
            2 => (
                Icon::IKeypad,
                l.text("Изменить способ входа", "Change sign-in"),
                if pin {
                    l.text("Сейчас по коду", "Passcode")
                } else {
                    l.text("Сейчас по паролю", "Password")
                },
                Some(Action::Change),
            ),
            3 => {
                timeout(cx, r);
                continue;
            }
            4 => {
                people(cx, r);
                continue;
            }
            5 if elevated => (
                Icon::IShield,
                l.text("Отозвать права root", "Drop root access"),
                l.text("Завершить досрочно", "End access now"),
                Some(Action::Drop),
            ),
            5 => (
                Icon::IShield,
                l.text("Права root", "Root access"),
                l.text("На 5 минут с подтверждением", "Confirm for 5 minutes"),
                Some(Action::Root),
            ),
            6 => (
                Icon::ILock,
                l.text("Отключить вход", "Disable sign-in"),
                l.text("Открывать без пароля", "Open without a password"),
                Some(Action::Disable),
            ),
            7 => {
                storage(cx, r);
                continue;
            }
            8 => (
                Icon::IHome,
                l.text("Домашняя папка", "Home folder"),
                "/home/user",
                None,
            ),
            9 => {
                appearance(cx, r);
                continue;
            }
            _ => continue,
        };
        option(
            cx,
            slot,
            r,
            Item {
                icon,
                title,
                hint,
                action,
            },
        );
    }
}
