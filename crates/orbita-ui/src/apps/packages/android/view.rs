//! Catalog, permission summary and explicit approval controls. All text
//! coming from an APK is bounded plain text, never markup or a shell path.
use super::*;

pub(super) fn text_line(
    ui: &mut Ui,
    rect: Rect,
    font: &TextStyle,
    value: &str,
    color: Color,
    align: f32,
) {
    let text = ui.p.ellipsize(font, value, rect.w.max(1.));
    ui.p.text_in(rect, font, &text, color, align);
}

fn symbol(ui: &mut Ui, r: Rect, icon: Icon, tint: Color) {
    let radius = (r.w * 0.27).min(16.);
    ui.p.rect(
        r,
        radius,
        Paint::linear(150., tint.fade(0.21), tint.fade(0.07)),
    );
    ui.icon_w(icon, r.inset(r.w * 0.22), tint, 1.16);
}

pub(super) fn tabs(cx: &mut AppCx, r: Rect, active: usize) -> Option<Event> {
    let t = cx.ui.theme;
    let s = cx.ui.views.packages;
    let mut event = None;
    let n = s.tools.iter().count().min(if r.w < 310. {
        1
    } else if r.w < 345. {
        2
    } else {
        3
    });
    let width = (r.w - 44. * n as f32 - 12.).clamp(142., 258.);
    let row = Rect { w: width, ..r };
    cx.ui.p.rect(row, 15., Paint::Solid(t.stroke_subtle));
    let cell_width = (width - 6.) / s.tabs.iter().len() as f32;
    for (i, tab) in s.tabs.iter().enumerate() {
        let cell = Rect::new(
            row.x + 3. + i as f32 * cell_width,
            row.y + 3.,
            cell_width,
            row.h - 6.,
        );
        let label = match tab {
            0 => "Orbita",
            1 => "Android",
            _ => cx.settings.language.text("ПК", "PC"),
        };
        let selected = tab == active;
        let key = id2(cx.id("package-tab"), tab as u64);
        let hit = cx.ui.interact(key, cell);
        let hover = cx.ui.hover_t(key, hit.hovered);
        let ink = if selected { t.accent_text } else { t.ink_muted };
        if selected {
            cx.ui.p.rect(cell, 12., Paint::Solid(s.sheet(t)))
        } else if hover > 0. {
            cx.ui
                .p
                .rect(cell, 12., Paint::Solid(t.accent.fade(0.09 * hover)))
        }
        if cell_width < 66. && tab == 1 {
            cx.ui.icon(Icon::IPhone, cell.center_box(19., 19.), ink)
        } else {
            text_line(cx.ui, cell, &text::TITLE_SM, label, ink, 0.5)
        }
        if hit.clicked && !selected {
            event = Some(match tab {
                1 => Event::Catalog,
                2 => Event::PcList,
                _ => Event::Native,
            })
        }
    }
    let mut x = r.right() - 44. * n as f32;
    let compact = s.tools.iter().count() > n;
    let mut count = 0;
    for action in s.tools.iter() {
        if compact && (action == 0 || (n == 1 && action != 2)) {
            continue;
        }
        if count == n {
            break;
        }
        let at = Rect::new(x, r.y, 42., 42.);
        let icon = match action {
            0 => Icon::IFolder,
            1 => Icon::IPalette,
            _ => Icon::IRestore,
        };
        if cx
            .ui
            .icon_button(id2(cx.id("package-tools"), action as u64), at, icon, false)
            .clicked
        {
            event = Some(match action {
                0 => Event::Files,
                1 => Event::Edit,
                _ if active == 2 => Event::PcList,
                _ if active == 1 => Event::Catalog,
                _ => Event::RefreshNative,
            })
        }
        x += 44.;
        count += 1;
    }
    event
}

pub(super) fn title(cx: &mut AppCx, r: Rect, page: &Page) -> bool {
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let title = match page {
        Page::Running {
            label, activity, ..
        } => activity.window_title(label),
        Page::Message { label, .. } => label.as_str(),
        Page::TextShare(_) => l.text("Отправка текста", "Share text"),
        Page::Review { deleting: true, .. } => l.text("Удаление", "Remove app"),
        Page::Review {
            installed: true, ..
        } => l.text("Приложение", "Installed app"),
        Page::Console(compat::Panel::Prompt(_)) => l.text("Окно программы", "Application window"),
        Page::Console(compat::Panel::Done(_)) => l.text("Результат", "Result"),
        Page::Console(compat::Panel::Input(_)) => l.text("Ввод программы", "File input"),
        Page::Console(compat::Panel::Confirm(_)) => l.text("Подтверждение", "Confirmation"),
        Page::Console(_) => l.text("Программа", "Program"),
        Page::Metadata { .. } => l.text("Состав APK", "APK contents"),
        Page::Failed(_) => l.text("Проверка APK", "APK review"),
        _ => l.text("Установка", "Installation"),
    };
    let back = cx.ui.icon_button(
        cx.id("android-back"),
        Rect { w: 42., ..r },
        Icon::IChevL,
        false,
    );
    let mark = Rect::new(r.right() - 111., r.center().y - 15., 111., 30.);
    cx.ui.p.rect(mark, 15., Paint::Solid(t.accent.fade(0.10)));
    cx.ui.icon_w(
        Icon::IShield,
        Rect::new(mark.x + 12., mark.y + 6., 18., 18.),
        t.accent_text,
        1.16,
    );
    text_line(
        cx.ui,
        Rect::new(mark.x + 36., mark.y, 75., mark.h),
        &text::LABEL_MD,
        if let Page::Console(panel) = page {
            panel.badge()
        } else {
            "Android"
        },
        t.accent_text,
        0.,
    );
    text_line(
        cx.ui,
        Rect::new(r.x + 47., r.y, r.w - 164., r.h),
        &text::TITLE_MD,
        title,
        t.ink,
        0.,
    );
    back.clicked
}

pub(super) fn loading(cx: &mut AppCx, r: Rect) {
    let t = cx.ui.theme;
    let l = cx.settings.language;
    cx.ui.activity(
        r.center_box(32., 32.).translate(Vec2::new(0., -20.)),
        t.accent,
    );
    let line = Rect::new(r.x, r.center().y + 12., r.w, 28.);
    text_line(
        cx.ui,
        line,
        &text::LABEL_MD,
        l.text("Проверяем APK…", "Checking APK…"),
        t.ink_muted,
        0.5,
    );
}

pub(super) fn failure(cx: &mut AppCx, r: Rect, e: Error) -> Option<Event> {
    let t = cx.ui.theme;
    let l = cx.settings.language;
    let card = r.center_box(r.w.min(450.), r.h.min(250.));
    cx.ui.p.rect(
        card,
        cx.ui.views.packages.radius,
        Paint::Solid(cx.ui.views.packages.sheet(t)),
    );
    symbol(
        cx.ui,
        card.center_box(48., 48.).translate(Vec2::new(0., -69.)),
        Icon::IInfo,
        t.danger,
    );
    let heading = Rect::new(card.x + 12., card.center().y - 32., card.w - 24., 28.);
    text_line(
        cx.ui,
        heading,
        &text::TITLE_MD,
        l.text("Действие недоступно", "Action unavailable"),
        t.ink,
        0.5,
    );
    text_line(
        cx.ui,
        heading.translate(Vec2::new(0., 30.)),
        &text::BODY_MD,
        e.describe(l == Language::Russian),
        t.ink_muted,
        0.5,
    );
    let action = card
        .center_box((card.w - 24.).min(224.), 44.)
        .translate(Vec2::new(0., 66.));
    cx.ui
        .button(
            cx.id("android-return"),
            action,
            l.text("Назад", "Back"),
            ButtonKind::Neutral,
            ButtonSize::Md,
            None,
        )
        .clicked
        .then_some(Event::Back)
}

pub(super) fn list(
    cx: &mut AppCx,
    r: Rect,
    entries: &[Entry],
    scroll: &mut f32,
    selected: &mut Option<usize>,
    pc: bool,
) -> Option<Event> {
    let t = cx.ui.theme;
    let s = cx.ui.views.packages;
    let l = cx.settings.language;
    if entries.is_empty() {
        symbol(
            cx.ui,
            r.center_box(66., 66.).translate(Vec2::new(0., -84.)),
            Icon::IArchive,
            t.accent_text,
        );
        let title = Rect::new(r.x, r.center().y - 36., r.w, 32.);
        text_line(
            cx.ui,
            title,
            &text::TITLE_MD,
            if pc {
                "Windows · Linux · Java"
            } else {
                l.text("Приложения Android", "Android apps")
            },
            t.ink,
            0.5,
        );
        text_line(
            cx.ui,
            title.translate(Vec2::new(0., 32.)),
            &text::BODY_MD,
            if pc {
                l.text(
                    "Откройте файл EXE, ORBIMG, JAR или CLASS",
                    "Open an EXE, ORBIMG, JAR or CLASS file",
                )
            } else {
                l.text("Откройте файл APK в Проводнике", "Open an APK in Files")
            },
            t.ink_muted,
            0.5,
        );
        let button = r
            .center_box(r.w.min(212.), 46.)
            .translate(Vec2::new(0., 75.));
        return cx
            .ui
            .button(
                cx.id("android-files"),
                button,
                l.text("Загрузки", "Downloads"),
                ButtonKind::Primary,
                ButtonSize::Md,
                Some(Icon::IFolder),
            )
            .clicked
            .then_some(Event::Files);
    }
    let groups = if entries.first()?.installed != entries.last()?.installed {
        2.
    } else {
        1.
    };
    if cx.focused && cx.ui.input.mods == Default::default() {
        let up = cx.ui.input.pressed(Key::Up);
        let down = cx.ui.input.pressed(Key::Down);
        if up || down {
            let last = entries.len() - 1;
            let i = match (*selected, up) {
                (None, true) => last,
                (None, false) => 0,
                (Some(i), true) => i.saturating_sub(1),
                (Some(i), false) => (i + 1).min(last),
            };
            let group = if entries[i].installed { 1. } else { groups };
            let top = group * 43. + i as f32 * (s.row + s.gap);
            *scroll = (*scroll).min(top).max(top + s.row - r.h);
            *selected = Some(i)
        }
        if cx.ui.input.pressed(Key::Enter)
            && let Some(item) = selected.and_then(|i| entries.get(i))
        {
            return Some(Event::Select(item.path.clone()));
        }
    }
    let offset = cx.ui.scroll(
        cx.id("android-catalog"),
        r,
        groups * 43. + entries.len() as f32 * (s.row + s.gap),
        scroll,
    );
    let mut y = r.y - offset;
    let mut previous = None;
    let mut event = None;
    for (index, entry) in entries.iter().enumerate() {
        if previous != Some(entry.installed) {
            let label = if entry.installed {
                l.text("Установлены в этом профиле", "Installed in this profile")
            } else if pc {
                l.text("Файлы программ", "Program files")
            } else {
                l.text("Файлы APK", "APK files")
            };
            text_line(
                cx.ui,
                Rect::new(r.x + 4., y, r.w - 16., 39.),
                &text::TITLE_SM,
                label,
                t.ink_muted,
                0.,
            );
            previous = Some(entry.installed);
            y += 43.;
        }
        let row = Rect::new(r.x, y, r.w - 10., s.row);
        y += s.row + s.gap;
        if row.intersect(&r).is_empty() {
            continue;
        }
        let key = id2(cx.id("android-item"), index as u64);
        let hit = cx.ui.interact(key, row);
        let hover = cx.ui.hover_t(key, hit.hovered || *selected == Some(index));
        cx.ui.p.rect(
            row,
            s.radius,
            Paint::Solid(s.sheet(t).mix(t.accent, hover * 0.10)),
        );
        let side = (s.row - 16.).min(s.icon);
        let at = Rect::new(row.x + 11., row.center().y - side / 2., side, side);
        symbol(
            cx.ui,
            at,
            if pc {
                Icon::ITerminal
            } else if entry.installed {
                Icon::IPhone
            } else {
                Icon::IArchive
            },
            if entry.installed {
                t.success
            } else {
                t.accent_text
            },
        );
        let origin = if pc && entry.installed {
            // Catalog entries are constrained by the runtime and are
            // checked again from the selected bytes before execution.
            entry.name.rsplit_once('.').map(|(_, ext)| {
                if ext.eq_ignore_ascii_case("exe") {
                    "Windows"
                } else {
                    "Linux"
                }
            })
        } else {
            None
        };
        let badge_width = if let Some(title) = origin {
            let width = if title == "Windows" { 84. } else { 58. };
            let badge = Rect::new(row.right() - 38. - width, row.center().y - 13., width, 26.);
            let tint = if title == "Windows" {
                t.accent_text
            } else {
                t.success
            };
            cx.ui.p.rect(badge, 13., Paint::Solid(tint.fade(0.10)));
            text_line(cx.ui, badge, &text::BODY_SM, title, tint, 0.5);
            width + 4.
        } else {
            0.
        };
        let first = Rect::new(
            at.right() + 12.,
            row.center().y - 21.,
            row.right() - at.right() - 51. - badge_width,
            22.,
        );
        text_line(cx.ui, first, &text::TITLE_SM, &entry.name, t.ink, 0.);
        let hint = if entry.installed {
            l.text("Открыть или удалить", "Open or remove")
        } else {
            entry.path.as_str()
        };
        text_line(
            cx.ui,
            first.translate(Vec2::new(0., 21.)),
            &text::BODY_SM,
            hint,
            t.ink_muted,
            0.,
        );
        cx.ui.icon(
            Icon::IChevR,
            Rect::new(row.right() - 30., row.center().y - 10., 20., 20.),
            t.ink_muted,
        );
        if hit.clicked {
            event = Some(Event::Select(entry.path.clone()))
        }
    }
    event
}

pub(super) enum Sheet<'a> {
    Package {
        package: &'a Package,
        source: &'a str,
        logo: Option<&'a icon_pack::Tile>,
        installed: bool,
        deleting: bool,
    },
    Manifest {
        #[cfg(feature = "stream-launch")]
        stream: Option<stream::Status<'a>>,
        preview: &'a orbita_apk::Preview,
        logo: Option<&'a icon_pack::Tile>,
        source: &'a str,
    },
}

// Manifest facts apply to both a metadata-only preview and a package review.
// The button below still uses the reviewed Package's own dispatch checks.
pub(super) fn activity_fact(info: &orbita_apk::Info) -> (&'static str, &str) {
    let role = match (info.launcher.is_some(), info.text_entry().is_some()) {
        (false, true) => "SEND · text/plain",
        (true, true) => "MAIN + SEND",
        _ => "Activity",
    };
    let class = info
        .entry_activity()
        .and_then(|v| v.rsplit('.').next())
        .unwrap_or("—");
    (role, class)
}

pub(super) fn hex_bytes(hash: [u8; 32]) -> [u8; 64] {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut digits = [0; 64];
    for (pair, byte) in digits.chunks_exact_mut(2).zip(hash) {
        pair[0] = HEX[usize::from(byte >> 4)];
        pair[1] = HEX[usize::from(byte & 15)];
    }
    digits
}

fn draw_hash(
    ui: &mut Ui,
    row: &mut Rect,
    content: Rect,
    step: f32,
    columns: usize,
    hash: [u8; 32],
    ink: Color,
) {
    let digits = hex_bytes(hash);
    for line in digits.chunks(columns) {
        if !row.intersect(&content).is_empty() {
            let line = core::str::from_utf8(line).unwrap_or_default();
            text_line(ui, *row, &text::MONO_SM, line, ink, 0.);
        }
        row.y += step;
    }
}

pub(super) fn review(
    cx: &mut AppCx,
    r: Rect,
    sheet: Sheet<'_>,
    scroll: &mut f32,
    sequence: u64,
) -> Option<Event> {
    let t = cx.ui.theme;
    let s = cx.ui.views.packages;
    let l = cx.settings.language;
    use orbita_apk::Signature;
    let share_only = matches!(&sheet, Sheet::Package { package, .. } if package.share_only());
    let (signature, previous, preview) = match &sheet {
        Sheet::Package { package, .. } => (Some(package.signature()), package.update_from(), None),
        Sheet::Manifest { preview, .. } => (preview.signature(), None, Some(*preview)),
    };
    #[cfg(feature = "stream-launch")]
    let stream = match &sheet {
        Sheet::Manifest { stream, .. } => *stream,
        _ => None,
    };
    let (info, size, installed, deleting, unsupported, source, logo, metadata) = match sheet {
        Sheet::Package {
            package,
            source,
            logo,
            installed,
            deleting,
        } => (
            package.info(),
            package.size(),
            installed,
            deleting,
            package.installable().err(),
            source,
            logo,
            false,
        ),
        Sheet::Manifest {
            preview,
            source,
            logo,
            ..
        } => (
            &preview.info,
            preview.size(),
            false,
            false,
            Some(Error::Limit),
            source,
            logo,
            true,
        ),
    };
    let controls = Rect::new(r.x, r.bottom() - s.control, r.w, s.control);
    #[cfg(feature = "stream-launch")]
    let (installed, deleting, unsupported) = stream.map_or(
        (installed, deleting, unsupported),
        |status| (status.registered, status.deleting, None),
    );
    let note = Rect::new(r.x, controls.y - 67., r.w, 58.);
    let content = Rect::new(r.x, r.y, r.w, (note.y - r.y - s.gap).max(1.));
    let count = info.permissions.len();
    // Never abbreviate an identity to a short prefix. Wrap the 64 hex
    // digits on both narrow phones and a resized desktop window.
    let digit = cx.ui.p.measure(&text::MONO_SM, "0").max(1.);
    // Only fingerprints use fixed-length groups. A diagnostic may use the
    // whole text row, including the area normally left after 32 digits.
    let line_columns = (((content.w - 42.) / digit) as usize).max(1);
    let columns = line_columns.min(s.certificate_columns);
    let signature_rows = match signature {
        Some(Signature::V2(_)) => 1 + 64usize.div_ceil(columns),
        Some(_) => 1,
        None => 0,
    };
    let extras = 1
        + signature_rows
        + usize::from(previous.is_some())
        + usize::from(s.facts.contains(3) && info.launcher_alias.is_some())
        + if metadata {
            2 + 64usize.div_ceil(columns)
        } else {
            0
        }
        + if unsupported.is_some() || metadata {
            1 + info.diagnostics.len()
                + info.abis.len()
                + info.activities.len()
                + info.components.len()
        } else {
            0
        };
    #[cfg(feature = "stream-launch")]
    let details = stream.map(|s| s.details(line_columns)).unwrap_or_default();
    #[cfg(feature = "stream-launch")]
    let extras = extras + details.len();
    let n = s.facts.iter().count() + count + extras;
    let h = s.icon + 34. + s.gap + s.fact * n as f32 + 18.;
    let offset = cx.ui.scroll(cx.id("android-sheet"), content, h, scroll);
    cx.ui.push_clip(content, 0.);
    let width = content.w - if h > content.h { 12. } else { 0. };
    let card = Rect::new(r.x, r.y - offset, width, s.icon + 34.);
    cx.ui.p.rect(
        card,
        s.radius,
        Paint::linear(125., s.sheet(t).mix(t.accent, 0.09), s.sheet(t)),
    );
    let mark = Rect::new(card.x + 15., card.y + 17., s.icon, s.icon);
    if let Some(tile) = logo.filter(|_| s.apk_icon) {
        icon_pack::custom(cx.ui, mark, tile.clone());
    } else {
        symbol(cx.ui, mark, Icon::IArchive, t.accent_text);
    }
    let title = Rect::new(
        mark.right() + 13.,
        card.center().y - 26.,
        card.right() - mark.right() - 26.,
        28.,
    );
    text_line(cx.ui, title, &text::TITLE_MD, &info.label, t.ink, 0.);
    text_line(
        cx.ui,
        title.translate(Vec2::new(0., 25.)),
        &text::BODY_SM,
        &info.id,
        t.ink_muted,
        0.,
    );
    let panel = Rect::new(
        card.x,
        card.bottom() + s.gap,
        width,
        s.fact * n as f32 + 16.,
    );
    cx.ui.p.rect(panel, s.radius, Paint::Solid(s.sheet(t)));
    let mut row = Rect::new(panel.x + 14., panel.y + 8., panel.w - 28., s.fact);
    let level = |v: Option<u32>| v.map_or_else(|| String::from("—"), |n| format!("{n}"));
    if metadata {
        let heading = l.text("Превышен лимит установки", "Exceeds install limits");
        #[cfg(feature = "stream-launch")]
        let heading = if signature.is_none() {
            l.text("Проверка APK…", "Checking APK…")
        } else {
            stream.map_or(heading, |s| s.heading(l))
        };
        text_line(cx.ui, row, &text::LABEL_MD, heading, t.ink, 0.);
        row.y += s.fact;
        #[cfg(feature = "stream-launch")]
        for detail in details {
            if !row.intersect(&content).is_empty() {
                text_line(cx.ui, row, &text::MONO_SM, &detail, t.danger, 0.);
            }
            row.y += s.fact;
        }
    }
    for origin in s.origin.iter() {
        match origin {
            0 => {
                let source = format!("{} · {source}", l.text("Файл", "File"));
                text_line(cx.ui, row, &text::MONO_SM, &source, t.ink_muted, 0.);
                row.y += s.fact;
            }
            1 => {
                if let Some(old) = previous {
                    let versions = format!(
                        "{} · {old} → {}",
                        l.text("Обновление", "Update"),
                        info.long_version_code()
                    );
                    text_line(cx.ui, row, &text::LABEL_MD, &versions, t.accent_text, 0.);
                    row.y += s.fact;
                }
            }
            _ => {
                if let Some(status) = signature {
                    let (label, ink) = match status {
                        Signature::V2(_) => (
                            l.text(
                                "APK v2 · SHA-256 сертификата",
                                "APK v2 · Certificate SHA-256",
                            ),
                            t.ink,
                        ),
                        Signature::NoV2 => (
                            l.text("Нет подписи APK v2", "No APK v2 signature"),
                            t.danger,
                        ),
                        Signature::RsaSize(_) => (
                            l.text("Нужен RSA 2048–4096", "Requires RSA 2048–4096"),
                            t.danger,
                        ),
                        Signature::Unsupported => (
                            l.text("Неподдерживаемая подпись", "Unsupported signature"),
                            t.danger,
                        ),
                        Signature::Invalid => (
                            l.text("Подпись APK v2 неверна", "Invalid APK v2 signature"),
                            t.danger,
                        ),
                    };
                    text_line(cx.ui, row, &text::LABEL_MD, label, ink, 0.);
                    row.y += s.fact;
                    if let Signature::V2(hash) = status {
                        draw_hash(cx.ui, &mut row, content, s.fact, columns, hash, t.ink_muted);
                    }
                }
            }
        }
    }
    let mut hash_clicked = false;
    if let Some(preview) = preview {
        let heading = l.text("SHA-256 файла", "File SHA-256");
        if let Some(hash) = preview.file_sha256() {
            let copy = Rect::new(row.right() - 42., row.y, 42., row.h);
            let name = Rect {
                w: row.w - copy.w,
                ..row
            };
            text_line(cx.ui, name, &text::LABEL_MD, heading, t.ink, 0.);
            if copy.y >= content.y && copy.bottom() <= content.bottom() {
                hash_clicked = cx
                    .ui
                    .icon_button(
                        id2(cx.id("apk-file-digest"), sequence),
                        copy,
                        Icon::ICopy,
                        false,
                    )
                    .clicked;
            }
            row.y += s.fact;
            draw_hash(cx.ui, &mut row, content, s.fact, columns, hash, t.ink_muted);
        } else {
            let percent = preview.percent();
            let label = format!("{heading} · {percent}%");
            text_line(cx.ui, row, &text::LABEL_MD, &label, t.accent_text, 0.);
            row.y += s.fact;
            let track = Rect::new(row.x, row.y + 6., row.w, 4.);
            cx.ui
                .p
                .rect(track, 2., Paint::Solid(t.ink_muted.with_alpha(0.18)));
            let fill = Rect {
                w: row.w * percent as f32 / 100.,
                ..track
            };
            if fill.w > 0. {
                cx.ui.p.rect(fill, 2., Paint::Solid(t.accent));
            }
            row.y += s.fact * 64usize.div_ceil(columns) as f32;
        }
    }
    let mut permissions = 0;
    for fact in s.facts.iter() {
        let (key, value) = match fact {
            0 => (
                l.text("Версия", "Version"),
                format!(
                    "{} · {}",
                    info.version,
                    crate::system::format_size(size as u64)
                ),
            ),
            1 => (
                "Android API",
                format!("{} → {}", level(info.min_sdk), level(info.target_sdk)),
            ),
            2 => (
                "DEX / ABI",
                format!(
                    "{} · {}",
                    info.dex_files,
                    if info.abis.is_empty() {
                        String::from("Dalvik")
                    } else {
                        info.abis.join(", ")
                    }
                ),
            ),
            3 => {
                let (role, class) = activity_fact(info);
                (role, String::from(class))
            }
            _ => {
                permissions = count;
                (
                    l.text("Разрешения", "Permissions"),
                    if count == 0 {
                        String::from(l.text("Нет", "None"))
                    } else {
                        format!("{} · {count}", l.text("Запрошено", "Requested"))
                    },
                )
            }
        };
        let key_width = (row.w * 0.44).min(156.);
        text_line(
            cx.ui,
            Rect {
                w: key_width,
                ..row
            },
            &text::BODY_SM,
            key,
            t.ink_muted,
            0.,
        );
        text_line(
            cx.ui,
            Rect::new(row.x + key_width + 4., row.y, row.w - key_width - 4., row.h),
            &text::LABEL_MD,
            &value,
            t.ink,
            1.,
        );
        row.y += s.fact;
        if fact == 3
            && let Some(alias) = &info.launcher_alias
        {
            let label = l.text("Ярлык", "Alias");
            let short = alias.rsplit('.').next().unwrap_or(alias);
            text_line(
                cx.ui,
                row,
                &text::BODY_SM,
                &format!("{label} · {short}"),
                t.ink_muted,
                0.,
            );
            row.y += s.fact;
        }
        if fact == 2 && (unsupported.is_some() || metadata) {
            text_line(
                cx.ui,
                row,
                &text::LABEL_MD,
                l.text("Ограничения совместимости", "Compatibility limits"),
                t.ink,
                0.,
            );
            row.y += s.fact;
            for diagnostic in &info.diagnostics {
                if !row.intersect(&content).is_empty() {
                    let value = diagnostic.text(l == Language::Russian);
                    text_line(cx.ui, row, &text::MONO_SM, &value, t.ink_muted, 0.);
                }
                row.y += s.fact;
            }
            let details = info
                .abis
                .iter()
                .map(|s| ("ABI", s))
                .chain(info.activities.iter().map(|s| ("Activity", s)))
                .chain(info.components.iter().map(|(kind, name)| (*kind, name)));
            for (kind, name) in details {
                if !row.intersect(&content).is_empty() {
                    let key = Rect {
                        w: (row.w * 0.32).min(118.),
                        ..row
                    };
                    text_line(cx.ui, key, &text::LABEL_MD, kind, t.ink_muted, 0.);
                    let value = Rect::new(key.right() + 4., row.y, row.w - key.w - 4., row.h);
                    let short = name.rsplit('.').next().unwrap_or(name);
                    text_line(cx.ui, value, &text::MONO_SM, short, t.ink, 1.);
                }
                row.y += s.fact;
            }
        }
        for permission in info.permissions.iter().take(permissions) {
            if !row.intersect(&content).is_empty() {
                let label = permission
                    .strip_prefix("android.permission.")
                    .unwrap_or(permission);
                text_line(cx.ui, row, &text::MONO_SM, label, t.ink_muted, 0.);
            }
            row.y += s.fact;
        }
        permissions = 0;
    }
    cx.ui.pop_clip();

    let reason;
    let (label, sub, ink) = if deleting {
        (
            l.text("Удалить приложение?", "Remove application?"),
            l.text(
                "Удалится локальная копия APK",
                "The local APK copy will be deleted",
            ),
            t.danger,
        )
    } else if metadata {
        let message = match signature {
            Some(Signature::RsaSize(bits)) => {
                let needs = l.text("требуется", "requires");
                reason = format!("RSA {bits} · {needs} 2048–4096");
                reason.as_str()
            }
            Some(Signature::V2(_)) => l.text(
                "APK v2 подтверждена · код не запускался",
                "APK v2 verified · code not run",
            ),
            Some(Signature::Invalid) => {
                l.text("Подпись APK v2 неверна", "Invalid APK v2 signature")
            }
            Some(Signature::Unsupported) => {
                l.text("Подпись не поддерживается", "Unsupported signature")
            }
            Some(Signature::NoV2) => l.text("Нет подписи APK v2", "No APK v2 signature"),
            None => l.text("Проверка подписи APK v2…", "Checking APK v2 signature…"),
        };
        (l.text("Только просмотр", "View only"), message, t.ink)
    } else if let Some(e) = unsupported {
        (
            l.text("Запуск недоступен", "Cannot run"),
            e.describe(l == Language::Russian),
            t.danger,
        )
    } else if previous.is_some() {
        (
            l.text("Сертификат совпадает", "Matching certificate"),
            l.text("Данные приложения сохранятся", "App data will be preserved"),
            t.ink,
        )
    } else {
        (
            l.text("Подпись APK v2 верна", "Valid APK v2 signature"),
            if info
                .permissions
                .iter()
                .any(|s| s == "android.permission.INTERNET")
            {
                l.text("Сайт только с разрешения", "Web access requires approval")
            } else {
                l.text("Без доступа к файлам и сети", "No file or network access")
            },
            t.ink,
        )
    };
    #[cfg(feature = "stream-launch")]
    let (label, sub, ink) = stream.map_or((label, sub, ink), |s| s.note(l, t.ink, t.danger));
    let icon = Rect::new(note.x + 3., note.center().y - 13., 26., 26.);
    cx.ui.icon_w(Icon::IShield, icon, ink, 1.1);
    let label_box = Rect::new(icon.right() + 10., note.center().y - 22., note.w - 40., 22.);
    text_line(cx.ui, label_box, &text::TITLE_SM, label, ink, 0.);
    text_line(
        cx.ui,
        label_box.translate(Vec2::new(0., 21.)),
        &text::BODY_SM,
        sub,
        t.ink_muted,
        0.,
    );

    let trash = installed && !deleting;
    let primary = deleting || unsupported.is_none();
    let gap = 8.;
    let back_width = if primary {
        (controls.w * 0.31).clamp(70., 145.)
    } else if trash {
        controls.w - 48. - gap
    } else {
        controls.w
    };
    let mut x = controls.x;
    let mut event = hash_clicked.then_some(Event::CopyHash);
    for action in s.review.iter() {
        match action {
            0 => {
                let button = Rect {
                    x,
                    w: back_width,
                    ..controls
                };
                if cx
                    .ui
                    .button(
                        id2(cx.id("apk-cancel"), sequence),
                        button,
                        l.text("Назад", "Back"),
                        ButtonKind::Neutral,
                        ButtonSize::Md,
                        None,
                    )
                    .clicked
                {
                    event = Some(Event::Back)
                }
                x += button.w + gap;
            }
            1 if trash => {
                let button = Rect {
                    x,
                    w: 48.,
                    ..controls
                };
                if cx
                    .ui
                    .icon_button(
                        id2(cx.id("apk-remove"), sequence),
                        button,
                        Icon::ITrash,
                        true,
                    )
                    .clicked
                {
                    event = Some(Event::Remove)
                }
                x += button.w + gap;
            }
            2 if primary => {
                let w = controls.w - back_width - gap - if trash { 48. + gap } else { 0. };
                let button = Rect { x, w, ..controls };
                let (kind, label) = if deleting {
                    (ButtonKind::Danger, l.text("Удалить", "Remove"))
                } else if installed && share_only {
                    (ButtonKind::Primary, l.text("Поделиться…", "Share…"))
                } else if installed {
                    (ButtonKind::Primary, l.text("Открыть", "Open"))
                } else if previous.is_some() {
                    (ButtonKind::Primary, l.text("Обновить", "Update"))
                } else {
                    (ButtonKind::Primary, l.text("Установить", "Install"))
                };
                if cx
                    .ui
                    .button(
                        id2(cx.id("apk-confirm"), sequence),
                        button,
                        label,
                        kind,
                        ButtonSize::Md,
                        None,
                    )
                    .clicked
                {
                    event = Some(Event::Confirm)
                }
                x += w + gap;
            }
            _ => {}
        }
    }
    event
}
