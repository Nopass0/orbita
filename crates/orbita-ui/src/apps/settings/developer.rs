//! Developer tools are explicit local actions. USB is a separate,
//! privileged, one-session diagnostics output and never a command shell.
use super::*;
use crate::apps::AppKind;
use crate::system::DebugUsb;

pub(super) fn height(design: Design) -> f32 {
    let n = design.developer.iter().len() as f32;
    94. + n * (design.touch + 44. + design.spacing)
}

fn icon(ui: &mut Ui, r: Rect, symbol: Icon, color: Color) {
    ui.lens(r, r.w * 0.28, color.with_alpha(0.95));
    ui.icon_w(symbol, r.inset(r.w * 0.22), Color::WHITE, 1.15);
}

pub(super) fn page(cx: &mut AppCx, area: Rect) {
    let t = cx.ui.theme;
    let design = cx.ui.settings_design;
    let lang = cx.settings.language;
    let page = Section::Developer;
    let title = cx.ui.locale.section(page.key(), page.title(lang));
    let (head, body) = area.split_top(48.);
    let header = cx.ui.p.ellipsize(&text::TITLE_LG, title, head.w);
    cx.ui.p.text_in(head, &text::TITLE_LG, &header, t.ink, 0.);
    let enabled = cx.ui.developer.enabled;
    let usb = cx.ui.developer.usb;
    let active = cx.ui.developer.session;
    let h = design.touch + 44.;
    let narrow = area.w < 372.;
    let mut y = body.y + 6.;
    for name in design.developer.iter() {
        let rect = Rect::new(area.x, y, area.w, h);
        y = rect.bottom() + design.spacing;
        let id = id2(cx.id("developer"), crate::ui::id(name));
        let mut chosen = None;
        let unknown = usb == DebugUsb::Missing;
        let allowed = cx.ui.can_administer();
        let (glyph, tint, title, detail, on, can) = match name {
            "mode" => (
                Icon::ICode,
                t.accent,
                lang.text("Режим разработчика", "Developer mode"),
                if enabled {
                    lang.text("Включён для этого профиля", "Enabled for this profile")
                } else {
                    lang.text(
                        "Открывает инструменты разработки",
                        "Enable development tools",
                    )
                },
                enabled,
                true,
            ),
            "terminal" => (
                Icon::ITerminal,
                Color::rgb_hex(0x273854),
                lang.text("Терминал", "Terminal"),
                if !enabled {
                    lang.text("Включите режим разработчика", "Enable developer mode")
                } else if cx.ui.root_active() {
                    lang.text("Сеанс root", "Root session")
                } else {
                    lang.text("Открыть командную строку", "Open a command line")
                },
                false,
                enabled,
            ),
            "usb" => {
                let status = if !allowed {
                    lang.text("Для администратора", "Administrator only")
                } else if !enabled {
                    lang.text("Включите режим разработчика", "Enable developer mode")
                } else {
                    match usb {
                        DebugUsb::Missing => lang.text("Нет USB-адаптера", "No USB adapter"),
                        DebugUsb::Off => {
                            lang.text("До следующей блокировки", "Until the next lock")
                        }
                        DebugUsb::Connecting => lang.text("Подключение…", "Connecting…"),
                        DebugUsb::Online(_) => {
                            lang.text("Передача статистики", "Sending frame statistics")
                        }
                        DebugUsb::Denied => lang.text("Нет доступа", "Access denied"),
                        DebugUsb::Disconnected => {
                            lang.text("Адаптер отключён", "Adapter disconnected")
                        }
                        DebugUsb::Failed => {
                            lang.text("Не удалось подключиться", "Could not connect")
                        }
                    }
                };
                (
                    Icon::ILink,
                    Color::rgb_hex(0x139b8d),
                    lang.text("Отладка по USB", "USB debugging"),
                    status,
                    active,
                    enabled && allowed && !unknown,
                )
            }
            "modules" => (
                Icon::ICode,
                Color::rgb_hex(0x087c91),
                lang.text("Модули WebAssembly", "WebAssembly modules"),
                if enabled {
                    lang.text("Открыть пример в редакторе", "Edit the sample module")
                } else {
                    lang.text("Включите режим разработчика", "Enable developer mode")
                },
                false,
                enabled,
            ),
            "animations" => (
                Icon::IMotion,
                Color::rgb_hex(0x0a9c90),
                lang.text("Анимации", "Animations"),
                lang.text("Окна, переходы и меню", "Windows, transitions and menus"),
                cx.settings.look.animations,
                true,
            ),
            "performance" => (
                Icon::ISpeed,
                Color::rgb_hex(0x855dde),
                lang.text("Монитор системы", "System Monitor"),
                lang.text(
                    "Нагрузка, память и частота кадров",
                    "Load, memory and frame rate",
                ),
                false,
                true,
            ),
            _ => continue,
        };
        group(cx.ui, rect);
        let toggled = matches!(name, "mode" | "usb" | "animations");
        let inset = rect.inset_xy(if narrow { 10. } else { 16. }, 0.);
        let (mut label, right) = inset.split_right(if toggled { 54. } else { 30. });
        if !narrow {
            let (mark, rest) = label.split_left(56.);
            icon(
                cx.ui,
                Rect::new(mark.x, mark.center().y - 21., 42., 42.),
                glyph,
                tint,
            );
            label = rest;
        }
        let title_font = if narrow {
            &text::LABEL_MD
        } else {
            &text::TITLE_SM
        };
        let main = cx.ui.p.ellipsize(title_font, title, label.w - 4.);
        let message = if name == "usb"
            && let DebugUsb::Online(n) = usb
        {
            format!("{detail} · {n}")
        } else {
            detail.into()
        };
        let secondary = cx.ui.p.ellipsize(&text::BODY_SM, &message, label.w - 4.);
        let center = label.center().y;
        cx.ui.p.text_in(
            Rect::new(label.x, center - 25., label.w, 23.),
            title_font,
            &main,
            if can { t.ink } else { t.ink_muted },
            0.,
        );
        cx.ui.p.text_in(
            Rect::new(label.x, center + 2., label.w, 22.),
            &text::BODY_SM,
            &secondary,
            t.ink_muted,
            0.,
        );
        let mut activated = false;
        if toggled {
            let mut value = on;
            let dial = right.center_box(44., 26.);
            let held = (!can).then(|| cx.ui.hold_input());
            if !can {
                cx.ui.p.push_opacity(0.48);
            }
            let hit = cx.ui.toggle(id2(id, 1), dial, &mut value);
            if let Some(saved) = held {
                cx.ui.p.pop_opacity();
                cx.ui.resume_input(saved);
            }
            activated = hit.clicked;
        } else {
            cx.ui.icon(
                Icon::IChevR,
                right.center_box(19., 19.),
                if can { t.ink_muted } else { t.ink_faint },
            );
        }
        if can {
            let target = if toggled {
                rect.split_right(64.).0
            } else {
                rect
            };
            let hit = cx.ui.interact(id, target);
            if hit.hovered {
                cx.ui.cursor = CursorKind::Hand;
            }
            let press = cx.ui.hover_t(id, hit.down);
            cx.ui.p.rect(
                rect,
                design.radius,
                Paint::Solid(t.accent.fade(0.09 * press)),
            );
            if (hit.clicked || activated) && !cx.ui.panning() {
                match name {
                    "mode" => chosen = Some(if enabled { "off" } else { "on" }),
                    "terminal" => chosen = Some("terminal"),
                    "usb" => chosen = Some(if active { "usb off" } else { "usb on" }),
                    "animations" => cx.settings.look.animations = !on,
                    "performance" => cx.requests.push(Request::Open(AppKind::Monitor, None)),
                    "modules" => cx.requests.push(Request::Module(None, "sample".into())),
                    _ => {}
                }
            }
        }
        if let Some(action) = chosen {
            cx.requests.push(Request::Developer(None, action.into()));
        }
    }
    if design.developer.iter().any(|key| key == "usb") {
        let note = lang.text(
            "USB передаёт только FPS и время кадра",
            "USB sends only frame timing and FPS",
        );
        let line = cx.ui.p.ellipsize(&text::BODY_SM, note, area.w);
        cx.ui.p.text_in(
            Rect::new(area.x, y, area.w, 28.),
            &text::BODY_SM,
            &line,
            t.ink_muted,
            0.5,
        );
    }
}
