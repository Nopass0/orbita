//! Native package catalog and explicit, snapshot-based installation review.
mod android;
mod compat;
pub(crate) mod design;

use super::{AppCx, Request};
use crate::{
    Rect,
    gfx::Paint,
    icons::Icon,
    input::Key,
    shell::{Notice, Status},
    system::{SystemPort, parent_path},
    tokens::text,
    ui::{ButtonKind, ButtonSize, id2},
};
use alloc::{format, string::String, vec::Vec};

/// A fresh Android download confirmation, consumed once by the browser.
/// Only the package window can mint one. Not cloneable or serializable.
pub(crate) struct ConfirmedDownload(orbita_web::Address);

impl ConfirmedDownload {
    pub(crate) fn consume(self) -> orbita_web::Address {
        self.0
    }
}

struct Candidate {
    name: String,
    version: String,
    path: String,
    bytes: Vec<u8>,
}

/// The catalog is refreshed on open and after mutations. A review always
/// refers to the same file contents, even if the source changes on disk.
#[derive(Default)]
pub struct Packages {
    android: android::Android,
    installed: Option<Vec<String>>,
    entries: Vec<(String, bool)>,
    review: Option<Candidate>,
    remove: Option<String>,
    error: Option<String>,
    scroll: f32,
    busy: bool,
}

fn local(path: &str) -> bool {
    (path.starts_with("/home/user/") || path.starts_with("/pkg/"))
        && path[1..]
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.chars().any(char::is_control))
}

fn inspect(path: &str, sys: &mut dyn SystemPort) -> Result<Candidate, String> {
    if !local(path) {
        return Err("Choose a package in /pkg or /home/user".into());
    }
    let entry = sys
        .list_dir(&parent_path(path))?
        .into_iter()
        .find(|e| !e.is_dir && path.rsplit('/').next() == Some(e.name.as_str()))
        .ok_or("File unavailable")?;
    if !(1..=4 * 1024 * 1024).contains(&entry.size) {
        return Err("ORBEXEC · 1 B – 4 MiB".into());
    }
    let bytes = sys.read_file(path)?;
    if bytes.len() as u64 != entry.size {
        return Err("File changed".into());
    }
    let (name, version) = sys.inspect_package(&bytes)?;
    if path.starts_with("/pkg/") && path != format!("/pkg/{name}.orbpkg") {
        return Err("Package ID does not match bundle name".into());
    }
    Ok(Candidate {
        name,
        version,
        path: path.into(),
        bytes,
    })
}

impl Packages {
    pub(crate) fn cancel_web(&mut self, sys: &mut dyn SystemPort) {
        self.android.cancel_web(sys);
    }

    pub(crate) fn poll_web(&mut self, sys: &mut dyn SystemPort) -> bool {
        self.android.poll_web(sys)
    }

    /// Open the catalog or review one literal user-selected file. No code
    /// is executed and no installation starts before confirmation.
    pub fn new(arg: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        let mut app = Self::default();
        app.refresh(sys);
        if let Some(path) = arg {
            app.select(path, sys);
        }
        app
    }
    pub(crate) fn review_program(&mut self, path: &str, sys: &mut dyn SystemPort) -> bool {
        !self.busy && self.review.is_none() && self.remove.is_none() && self.error.is_none()
            && self.android.replace_review(path, sys)
    }

    fn select(&mut self, path: &str, sys: &mut dyn SystemPort) {
        self.review = None;
        self.error = None;
        if self.android.route(path, sys) { return; }
        match inspect(path, sys) {
            Ok(candidate) => self.review = Some(candidate),
            Err(error) => self.error = Some(error),
        }
    }
    pub(crate) fn refresh(&mut self, sys: &mut dyn SystemPort) {
        self.busy = false;
        self.installed = sys.installed_apps();
        self.entries.clear();
        if let Ok(files) = sys.list_dir("/pkg") {
            for e in files.into_iter().filter(|e| !e.is_dir) {
                if let Some(name) = e.name.strip_suffix(".orbpkg") {
                    self.entries.push((name.into(), true));
                }
            }
        }
        for name in self.installed.iter().flatten() {
            if !self.entries.iter().any(|(n, _)| n == name) {
                self.entries.push((name.clone(), false));
            }
        }
        self.entries.sort_unstable();
    }
    fn installed(&self, name: &str) -> bool {
        self.installed
            .as_ref()
            .is_some_and(|names| names.iter().any(|n| n == name))
    }
    // Revalidate on each action. Another window or a terminal may have
    // changed the installed list since it was last painted.
    fn current(&mut self, cx: &mut AppCx, name: &str, expected: bool) -> bool {
        let managed = cx.sys.installed_apps();
        if managed
            .as_ref()
            .is_some_and(|names| names.iter().any(|n| n == name) == expected)
        {
            return true;
        }
        self.refresh(cx.sys);
        self.review = None;
        self.remove = None;
        let lang = cx.settings.language;
        cx.notify(Notice::new(
            lang.text("Приложения", "Packages"),
            lang.text(
                "Список изменился. Выберите пакет заново.",
                "List changed. Select the package again.",
            ),
            Status::Warning,
        ));
        false
    }

    /// Draw the catalog, a review, or an explicit removal confirmation.
    pub fn ui(&mut self, cx: &mut AppCx, body: Rect) {
        let t = cx.ui.theme;
        let lang = cx.settings.language;
        let catalog = self.review.is_none() && self.remove.is_none() && self.error.is_none();
        match self.android.ui(cx, body, catalog) {
            android::Frame::Rendered => return,
            android::Frame::RefreshNative => self.refresh(cx.sys),
            android::Frame::Native => {}
        }
        let area = body.inset(20.);
        let right = area.right();
        let refresh = Rect::new(right - 42., area.y, 42., 40.);
        if !catalog { cx.ui.p.text_in(
            Rect::new(area.x, area.y, area.w - 54., 40.),
            &text::TITLE_LG,
            lang.text("Приложения Orbita", "Orbita packages"),
            t.ink,
            0.,
        ); }
        if !catalog && cx
            .ui
            .icon_button(cx.id("reload"), refresh, Icon::IRestore, false)
            .clicked
        {
            self.review = None;
            self.remove = None;
            self.error = None;
            self.refresh(cx.sys);
        }
        let content = Rect::new(area.x, area.y + 54., area.w, area.h - 54.);
        let cancel = Rect::new(right - 300., content.bottom() - 56., 130., 40.);
        let commit = Rect::new(right - 158., cancel.y, 142., 40.);
        if self.review.is_some() || self.remove.is_some() || self.error.is_some() {
            cx.ui.p.rect(content, 18., Paint::Solid(t.stroke_subtle));
            let line = |i: f32| {
                Rect::new(
                    content.x + 22.,
                    content.y + 18. + i * 34.,
                    content.w - 44.,
                    30.,
                )
            };
            if cx
                .ui
                .button(
                    cx.id("back"),
                    cancel,
                    lang.text("Назад", "Back"),
                    ButtonKind::Neutral,
                    ButtonSize::Md,
                    None,
                )
                .clicked
                || (cx.focused && cx.ui.input.pressed(Key::Escape))
            {
                self.review = None;
                self.remove = None;
                self.error = None;
                return;
            }
            if let Some(error) = &self.error {
                cx.ui.p.text_in(
                    line(0.),
                    &text::TITLE_MD,
                    lang.text("Установка недоступна", "Cannot install"),
                    t.ink,
                    0.,
                );
                cx.ui
                    .p
                    .text_in(line(1.), &text::BODY_SM, error, t.ink_muted, 0.);
                cx.ui.p.text_in(
                    line(2.),
                    &text::BODY_SM,
                    lang.text(
                        "Поддерживаются только пакеты ORBEXEC.",
                        "Only native ORBEXEC packages are supported.",
                    ),
                    t.ink_muted,
                    0.,
                );
            } else if let Some(name) = &self.remove {
                let title = lang.text("Удалить установленный пакет", "Remove installed package");
                cx.ui.p.text_in(
                    line(0.),
                    &text::TITLE_MD,
                    &format!("{title} · {name}?"),
                    t.ink,
                    0.,
                );
                if cx
                    .ui
                    .button(
                        cx.id("remove"),
                        commit,
                        lang.text("Удалить", "Remove"),
                        ButtonKind::Danger,
                        ButtonSize::Md,
                        None,
                    )
                    .clicked
                {
                    // Only the validated managed-ID list supplies removal and run arguments.
                    let name = name.clone();
                    if !self.current(cx, &name, true) {
                        return;
                    }
                    let output = cx.sys.exec(&format!("pkg remove {name}"));
                    cx.requests.push(Request::RefreshPackages);
                    self.remove = None;
                    self.refresh(cx.sys);
                    cx.notify(Notice::new(
                        title,
                        &output.lines.join(" "),
                        if output.status == 0 {
                            Status::Success
                        } else {
                            Status::Danger
                        },
                    ));
                }
            } else if let Some(file) = &self.review {
                let title = if self.installed(&file.name) {
                    lang.text("Заменить", "Replace")
                } else {
                    lang.text("Установить", "Install")
                };
                cx.ui
                    .p
                    .text_in(line(0.), &text::TITLE_LG, &file.name, t.ink, 0.);
                cx.ui.p.text_in(
                    line(1.),
                    &text::BODY_MD,
                    &format!(
                        "ORBEXEC  ·  v{}  ·  {} KiB",
                        file.version,
                        file.bytes.len().div_ceil(1024)
                    ),
                    t.accent_text,
                    0.,
                );
                cx.ui
                    .p
                    .text_in(line(2.), &text::BODY_SM, &file.path, t.ink_muted, 0.);
                cx.ui.p.text_in(
                    line(3.),
                    &text::BODY_SM,
                    lang.text(
                        "Подпись издателя не проверена. Проверьте источник.",
                        "Publisher signature not verified. Check the source.",
                    ),
                    t.ink,
                    0.,
                );
                if self.installed.is_none() {
                    cx.ui.p.text_in(
                        line(4.),
                        &text::BODY_SM,
                        lang.text(
                            "Нет постоянного системного тома",
                            "No persistent system volume",
                        ),
                        t.ink_muted,
                        0.,
                    );
                } else if cx
                    .ui
                    .button(
                        cx.id("install"),
                        commit,
                        title,
                        ButtonKind::Primary,
                        ButtonSize::Md,
                        Some(Icon::IDownload),
                    )
                    .clicked
                {
                    let Some(file) = self.review.take() else {
                        return;
                    };
                    if !self.current(cx, &file.name, self.installed(&file.name)) {
                        return;
                    }
                    match cx.sys.install_file(file.bytes) {
                        Ok(name) => {
                            self.busy = true;
                            cx.requests.push(Request::Installing(cx.wid, name));
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
            }
            return;
        }
        let hint = if self.busy {
            lang.text(
                "Установка · прогресс в центре уведомлений",
                "Installing · see notifications for progress",
            )
        } else {
            lang.text(
                "Пакеты из /pkg и установленные приложения",
                "Bundles in /pkg and installed apps",
            )
        };
        cx.ui.p.text_in(
            Rect::new(content.x, content.y, content.w, 24.),
            &text::BODY_SM,
            hint,
            t.ink_muted,
            0.,
        );
        let list = Rect::new(content.x, content.y + 34., content.w, content.h - 34.);
        let offset = cx.ui.scroll(
            cx.id("list"),
            list,
            self.entries.len() as f32 * 68.,
            &mut self.scroll,
        );
        cx.ui.push_clip(list, 0.);
        let mut choose = None;
        let mut run = None;
        for (index, (name, bundled)) in self.entries.iter().enumerate() {
            let r = Rect::new(
                list.x,
                list.y + index as f32 * 68. - offset,
                list.w - 12.,
                62.,
            );
            if r.intersect(&list).is_empty() {
                continue;
            }
            let key = id2(cx.id("package"), index as u64);
            let installed = self.installed(name);
            cx.ui.p.rect(r, 12., Paint::Solid(t.stroke_subtle));
            cx.ui.icon(
                Icon::IArchive,
                Rect::new(r.x + 14., r.y + 17., 28., 28.),
                if installed {
                    t.accent_text
                } else {
                    t.ink_muted
                },
            );
            let label = Rect::new(r.x + 54., r.y + 6., r.w - 270., 25.);
            cx.ui.p.text_in(label, &text::TITLE_SM, name, t.ink, 0.);
            cx.ui.p.text_in(
                Rect {
                    y: label.y + 22.,
                    ..label
                },
                &text::BODY_SM,
                if installed {
                    lang.text("Установлено", "Installed")
                } else {
                    "ORBEXEC"
                },
                t.ink_muted,
                0.,
            );
            let mut x = r.right() - 10.;
            if installed {
                x -= 36.;
                if cx
                    .ui
                    .icon_button(
                        id2(key, 1),
                        Rect::new(x, r.y + 13., 36., 36.),
                        Icon::ITrash,
                        true,
                    )
                    .clicked
                {
                    self.remove = Some(name.clone());
                }
                x -= 87.;
                if cx
                    .ui
                    .button(
                        id2(key, 2),
                        Rect::new(x, r.y + 13., 84., 36.),
                        lang.text("Запуск", "Run"),
                        ButtonKind::Ghost,
                        ButtonSize::Sm,
                        None,
                    )
                    .clicked
                {
                    run = Some(name.clone());
                }
            }
            if *bundled {
                let w = if installed { 76. } else { 124. };
                let title = if installed {
                    lang.text("Версия", "Version")
                } else {
                    lang.text("Просмотр", "Review")
                };
                if cx
                    .ui
                    .button(
                        id2(key, 3),
                        Rect::new(x - w - 4., r.y + 13., w, 36.),
                        title,
                        ButtonKind::Neutral,
                        ButtonSize::Sm,
                        None,
                    )
                    .clicked
                {
                    choose = Some(format!("/pkg/{name}.orbpkg"));
                }
            }
        }
        cx.ui.pop_clip();
        if let Some(path) = choose {
            self.select(&path, cx.sys);
        }
        if let Some(name) = run {
            if self.current(cx, &name, true) {
                let result = cx.sys.exec(&format!("bg {name}"));
                if result.status != 0 {
                    cx.notify(Notice::new(&name, &result.lines.join(" "), Status::Danger));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{apps::AppKind, system::DemoSystem};
    #[test]
    fn review_only_accepts_literal_local_paths_and_never_runs_a_file() {
        assert!(local("/home/user/Загрузки/Orbita-1.bin"));
        assert!(local("/pkg/calculator.orbpkg"));
        for bad in [
            "/home/user/../etc/key",
            "/etc/key",
            "/pkg/",
            "/home/user/a\nb",
            "https://example.com",
            "/home/user2/a",
        ] {
            assert!(!local(bad));
        }
        let mut sys = DemoSystem::boxed();
        let app = Packages::new(Some("/home/user/unknown.orbpkg"), sys.as_mut());
        assert!(app.error.is_some() && app.review.is_none());
        assert_eq!(AppKind::document("A.EXE"), AppKind::Packages);
        assert_eq!(AppKind::document("A.OrbImg"), AppKind::Packages);
        assert_ne!(AppKind::document("A.ELF"), AppKind::Packages);
        assert_eq!(AppKind::document("a.bin"), AppKind::Packages);
        assert_eq!(AppKind::document("a.avi"), AppKind::Video);
        assert_eq!(AppKind::document("home.HTML"), AppKind::Browser);
    }
}
