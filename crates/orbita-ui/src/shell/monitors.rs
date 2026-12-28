//! Display changes cross a frame boundary. The kernel must acknowledge a
//! mode before it can be kept, and only a kept mode goes into the profile.
use super::*;
use crate::ui::{ButtonKind, ButtonSize};
use orbita_video::outputs::{
    Aspect, Driver, Invalid, Layout, PROFILE_LIMIT, Profile, Role, Screen, Sink,
};

const PATH: &str = "/home/user/.orbita-displays";
const SECONDS: f64 = 15.;

struct Trial {
    // Retain the last accepted layout until the driver actually restores
    // it. A hotplug can arrive before the queued rollback is consumed.
    original: Layout,
    phase: TrialPhase,
}

#[derive(Clone, Copy)]
enum TrialPhase {
    Preview { deadline: f64 },
    Restoring { retry: bool },
    // Keep and Revert still work, but never spin on a failing driver.
    RestoreFailed,
}

#[derive(Default)]
pub(crate) struct Displays {
    pub(crate) sinks: Vec<Sink>,
    pub(crate) active: Layout,
    pub(crate) revision: u64,
    pub(crate) identify_until: f64,
    previous: Option<(Layout, f32)>,
    profile: Option<Profile>,
    trial: Option<Trial>,
    request: Option<Layout>,
    sensor_rotation: Option<u16>,
}

impl Displays {
    pub(super) fn previewing(&self) -> bool {
        self.request.is_some() || self.trial.is_some()
    }

    fn restoring(&self) -> bool {
        matches!(
            self.trial.as_ref().map(|t| t.phase),
            Some(TrialPhase::Restoring { .. })
        )
    }

    fn prompt(&self) -> Option<TrialPhase> {
        self.trial
            .as_ref()
            .map(|t| t.phase)
            .filter(|phase| !matches!(phase, TrialPhase::Restoring { .. }))
    }
}

fn scaled(screen: Screen, scale: f32) -> Rect {
    let r = screen.rect();
    Rect::new(
        r.x as f32 / scale,
        r.y as f32 / scale,
        r.width as f32 / scale,
        r.height as f32 / scale,
    )
}

fn nearest(l: &Layout, scale: f32, p: Vec2) -> Option<(u8, Rect, Vec2)> {
    let mut best = None;
    let mut distance = f32::MAX;
    for s in l.extended() {
        let r = scaled(s, scale);
        if r.contains(p) {
            return Some((s.id, r, p));
        }
        let pt = Vec2::new(
            p.x.clamp(r.x, r.right() - 1.),
            p.y.clamp(r.y, r.bottom() - 1.),
        );
        let v = pt.sub(p);
        let cost = v.x * v.x + v.y * v.y;
        if cost < distance {
            best = Some((s.id, r, pt));
            distance = cost;
        }
    }
    best
}

impl Ui {
    /// The monitor carrying the dock, desktop files and global controls.
    pub fn primary_screen(&self) -> Rect {
        let l = &self.displays.active;
        l.screen(l.primary)
            .map_or(self.screen(), |s| scaled(s, self.p.scale))
    }

    /// Screen containing a logical point, or its closest reachable neighbor.
    pub fn monitor_at(&self, p: Vec2) -> Rect {
        nearest(&self.displays.active, self.p.scale, p).map_or(self.screen(), |(_, r, _)| r)
    }

    pub(crate) fn constrain_pointer(&self, p: Vec2, scale: f32) -> Vec2 {
        if self.displays.active.screens.len() < 2 {
            return p;
        }
        nearest(&self.displays.active, scale, p).map_or(p, |(_, _, point)| point)
    }

    pub(crate) fn trial_displays(&mut self, next: Layout) -> Result<(), Invalid> {
        if self.touch {
            return Err(Invalid::Mode);
        }
        let d = &mut self.displays;
        next.validate(&d.sinks)?;
        if d.restoring() || d.request.is_some() {
            return Err(Invalid::Placement);
        }
        if next != d.active {
            d.request = Some(next);
            self.anims.mark_active();
        }
        Ok(())
    }
}

impl Desktop {
    /// Choose a saved plan for exactly these outputs. During hotplug the
    /// last confirmed modes on surviving outputs take precedence over defaults.
    pub fn preferred_displays(&mut self, sinks: &[Sink]) -> Option<Layout> {
        let state = &mut self.ui.displays;
        if state.profile.is_none() {
            let saved = self
                .sys
                .read_optional(PATH, PROFILE_LIMIT)
                .ok()
                .flatten()
                .and_then(|bytes| Profile::decode(&bytes));
            state.profile = Some(saved.unwrap_or_default());
        }
        if let Some(saved) = state.profile.as_ref()?.restore(sinks) {
            return Some(saved);
        }
        let old = state.trial.as_ref().map_or(&state.active, |t| &t.original);
        old.reconnect(&state.sinks, sinks).ok()
    }

    /// Publish a layout the driver has successfully installed at boot or on
    /// hotplug. Drop any trial tied to the previous set of connectors.
    pub fn attach_displays(&mut self, sinks: Vec<Sink>, layout: Layout) {
        if layout.validate(&sinks).is_err() {
            return;
        }
        let state = &mut self.ui.displays;
        state.sinks = sinks;
        state.sensor_rotation = None;
        state.trial = None;
        state.request = None;
        self.activate_displays(layout);
    }

    /// Publish a single viewport whose mode is owned by firmware or a GPU.
    pub fn fixed_display(&mut self, width: u32, height: u32, accelerated: bool) {
        let (label, driver) = if accelerated {
            ("VirtIO GPU", Driver::Accelerated)
        } else {
            ("UEFI GOP", Driver::Firmware)
        };
        self.single_display(label, driver, width, height);
    }

    /// Direct VM modes follow the host window. Do not expose a list of
    /// firmware resolutions or a disconnected VirtIO monitor.
    pub fn vm_display(&mut self, width: u32, height: u32) {
        self.single_display("Orbita VM", Driver::Firmware, width, height);
    }

    fn single_display(&mut self, label: &str, driver: Driver, width: u32, height: u32) {
        let sinks = alloc::vec![Sink::fixed(label, driver, width, height)];
        if let Ok(layout) = Layout::initial(&sinks) {
            self.attach_displays(sinks, layout)
        } else {
            self.ui.displays = Displays::default();
        }
    }

    // The internal panel never changes mode, storage, driver or resolution.
    // Its orientation is ephemeral and cannot create a desktop profile.
    pub(super) fn request_phone_rotation(&mut self, degrees: u16) {
        let state = &mut self.ui.displays;
        if self.phone.is_none() || state.previewing() {
            return;
        }
        let [panel] = state.sinks.as_slice() else {
            return;
        };
        if panel.driver != Driver::Virtio
            || state
                .active
                .screen(panel.id)
                .is_none_or(|s| s.rotation == degrees)
        {
            return;
        }
        if let Ok(next) = state
            .active
            .edit(&state.sinks, panel.id, |s| s.rotation = degrees)
        {
            state.sensor_rotation = Some(degrees);
            state.request = Some(next);
            self.ui.anims.mark_active();
        }
    }

    /// Retrieve a validated, single-use setting request between raster jobs.
    pub fn take_display_request(&mut self) -> Option<Layout> {
        self.ui.displays.request.take()
    }

    /// Report a successful modeset. Further adjustments during a trial keep
    /// the original rollback state rather than nesting confirmation prompts.
    pub fn display_applied(&mut self, layout: Layout, time: f64) {
        let state = &mut self.ui.displays;
        if layout.validate(&state.sinks).is_err() {
            self.display_failed();
            return;
        }
        if state.sensor_rotation.take().is_some() {
            self.activate_displays(layout);
            return;
        }
        if state.trial.as_ref().is_some_and(|t| t.original == layout) {
            state.trial = None;
        } else {
            let original = state
                .trial
                .take()
                .map_or_else(|| state.active.clone(), |t| t.original);
            state.trial = Some(Trial {
                original,
                phase: TrialPhase::Preview {
                    deadline: time + SECONDS,
                },
            });
        }
        self.activate_displays(layout);
    }

    /// Report a rejected request without pretending the new settings took effect.
    pub fn display_failed(&mut self) {
        let state = &mut self.ui.displays;
        state.request = None;
        if let Some(rotation) = state.sensor_rotation.take() {
            self.rotation_failed(rotation);
            return;
        }
        if let Some(t) = &mut state.trial
            && let TrialPhase::Restoring { retry } = t.phase
        {
            if retry {
                // Try once at the next safe frame boundary. A second
                // refusal needs a fresh user action, even past the deadline.
                t.phase = TrialPhase::Restoring { retry: false };
                state.request = Some(t.original.clone());
            } else {
                t.phase = TrialPhase::RestoreFailed;
            }
            self.ui.anims.mark_active();
            return;
        }
        let l = self.settings.language;
        self.notify(Notice::new(
            l.text("Экраны", "Displays"),
            l.text(
                "Не удалось применить режим. Проверьте разрешение и доступную память.",
                "Couldn't apply this mode. Check resolution and free memory.",
            ),
            Status::Warning,
        ));
    }

    fn activate_displays(&mut self, layout: Layout) {
        let d = &mut self.ui.displays;
        let old = core::mem::replace(&mut d.active, layout);
        if !old.screens.is_empty() && old != d.active && self.ui.p.scale > 0. {
            d.previous = Some((old, self.ui.p.scale));
        }
        d.revision = d.revision.wrapping_add(1);
        d.identify_until = 0.;
        self.scale_trial = None;
        self.ui.popup = None;
        self.ui.active = None;
        self.ui.anims.mark_active();
    }

    fn confirm_displays(&mut self, keep: bool) {
        let d = &mut self.ui.displays;
        if d.restoring() || d.request.is_some() {
            return;
        }
        let Some(trial) = &mut d.trial else { return };
        if !keep {
            trial.phase = TrialPhase::Restoring { retry: true };
            d.request = Some(trial.original.clone());
            self.ui.anims.mark_active();
            return;
        }
        d.trial = None;
        // Re-read at confirmation. An I/O error, symlink or oversized file
        // must never be mistaken for an absent profile to overwrite.
        let saved = match self.sys.read_optional(PATH, PROFILE_LIMIT) {
            Ok(Some(data)) => Profile::decode(&data),
            Ok(None) => Some(Profile::default()),
            Err(_) => None,
        };
        let l = self.settings.language;
        if let Some(mut profile) = saved
            && profile.remember(&d.sinks, &d.active).is_ok()
            && self.sys.write_file(PATH, &profile.encode()).is_ok()
        {
            d.profile = Some(profile);
            self.notify(Notice::new(
                l.text("Экраны", "Displays"),
                l.text("Настройки сохранены", "Settings saved"),
                Status::Success,
            ));
        } else {
            self.notify(Notice::new(
                l.text("Экраны", "Displays"),
                l.text(
                    "Профиль не записан. Изменения действуют до выхода.",
                    "Could not save this profile. Changes apply to this session.",
                ),
                Status::Warning,
            ));
        }
    }

    pub(super) fn update_displays(&mut self) {
        let d = &mut self.ui.displays;
        if let Some((old, scale)) = d.previous.take() {
            let current = self.ui.p.scale;
            for w in &mut self.windows {
                let point = Vec2::new(w.rect.center().x, w.rect.y + 20.);
                let Some((id, before, _)) = nearest(&old, scale, point) else {
                    continue;
                };
                let panel = d
                    .active
                    .screen(id)
                    .filter(|s| s.role == Role::Extend)
                    .or_else(|| d.active.screen(d.active.primary))
                    .unwrap();
                let after = scaled(panel, current);
                let mut work = after;
                if panel.id == d.active.primary {
                    work.h -= TOPBAR_H;
                    if !self.settings.bottom {
                        work.y += TOPBAR_H;
                    }
                }
                let center = w.rect.center();
                let nx = after.x + (center.x - before.x) * after.w / before.w;
                let ny = after.y + (center.y - before.y) * after.h / before.h;
                w.rect.w = w.rect.w.min(work.w);
                w.rect.h = w.rect.h.min(work.h);
                w.rect.x =
                    (nx - w.rect.w * 0.5).clamp(work.x, (work.right() - w.rect.w).max(work.x));
                w.rect.y =
                    (ny - w.rect.h * 0.5).clamp(work.y, (work.bottom() - w.rect.h).max(work.y));
            }
        }
        if let Some(phase) = d.prompt() {
            let expired =
                matches!(phase, TrialPhase::Preview { deadline } if self.ui.now >= deadline);
            let cancel = expired || self.ui.input.pressed(Key::Escape);
            let keep = self
                .ui
                .input
                .keys
                .iter()
                .any(|k| k.down && k.mods.ctrl && k.key == Key::Enter);
            if cancel || keep {
                self.ui
                    .input
                    .keys
                    .retain(|k| k.key != Key::Escape && !(k.mods.ctrl && k.key == Key::Enter));
                self.confirm_displays(!cancel);
            }
        }
    }
}

impl Desktop {
    pub(super) fn confirmation_rect(&self) -> Option<Rect> {
        let area = self.ui.primary_screen();
        if self.ui.displays.prompt().is_some() {
            let w = (area.w - 24.).min(556.);
            return Some(Rect::new(
                area.center().x - w / 2.,
                area.y + 52.,
                w,
                if w < 490. { 110. } else { 68. },
            ));
        }
        self.scale_trial
            .as_ref()
            .map(|_| Rect::new(area.center().x - 260., area.y + 54., 520., 68.))
    }

    pub(super) fn display_banner(&mut self) {
        let now = self.ui.now;
        let t = self.ui.theme;
        if self.ui.displays.identify_until > now {
            for s in self.ui.displays.active.extended() {
                let area = scaled(s, self.ui.p.scale);
                let r = Rect::new(area.x + 24., area.y + 64., 96., 80.);
                self.ui.p.rect(r, 20., Paint::Solid(t.accent));
                self.ui.p.text_in(
                    r,
                    &text::TITLE_LG,
                    &format!("{}", s.id + 1),
                    t.on_accent,
                    0.5,
                );
            }
        }
        let Some(phase) = self.ui.displays.prompt() else {
            return;
        };
        let r = self.confirmation_rect().unwrap();
        let compact = r.w < 490.;
        let lang = self.settings.language;
        self.ui.layer(87_001, r);
        self.ui.p.rect_ex(
            r,
            crate::geom::Radii::all(16.),
            Paint::Solid(t.surface_raised),
            1.,
            t.accent_line,
        );
        let question = match phase {
            TrialPhase::Preview { deadline } => {
                let seconds = libm::ceil((deadline - now).max(0.)) as u32;
                let label = lang.text("Оставить режим?", "Keep this layout?");
                format!("{label}  ·  {seconds}")
            }
            TrialPhase::RestoreFailed => lang.text("Сбой возврата", "Restore failed").into(),
            TrialPhase::Restoring { .. } => return,
        };
        let line = Rect::new(
            r.x + 16.,
            r.y + 4.,
            if compact { r.w - 32. } else { r.w - 284. },
            if compact { 46. } else { 60. },
        );
        self.ui.p.text_in(
            line,
            &text::TITLE_SM,
            &question,
            t.ink,
            if compact { 0.5 } else { 0. },
        );
        let start = if compact {
            r.center().x - 122.
        } else {
            r.right() - 258.
        };
        let no = self.ui.button(
            id("mode-revert"),
            Rect::new(start, r.bottom() - 52., 114., 36.),
            lang.text("Вернуть", "Revert"),
            ButtonKind::Neutral,
            ButtonSize::Md,
            None,
        );
        let yes = self.ui.button(
            id("mode-confirm"),
            Rect::new(start + 122., r.bottom() - 52., 122., 36.),
            lang.text("Оставить", "Keep"),
            ButtonKind::Primary,
            ButtonSize::Md,
            None,
        );
        if yes.clicked || no.clicked {
            self.confirm_displays(yes.clicked);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum DisplayError {
    Invalid(Invalid),
    MirrorScale(u8),
}

impl From<Invalid> for DisplayError {
    fn from(error: Invalid) -> Self {
        Self::Invalid(error)
    }
}

fn proposal(l: &Layout, sinks: &[Sink], words: &[&str]) -> Result<Layout, DisplayError> {
    if words == ["reset"] {
        return Layout::initial(sinks).map_err(Into::into);
    }
    let id = words
        .first()
        .and_then(|s| s.parse::<u8>().ok())
        .and_then(|n| n.checked_sub(1))
        .ok_or(Invalid::Connector)?;
    let monitor = sinks
        .iter()
        .find(|s| s.id == id)
        .ok_or(Invalid::Connector)?;
    if !monitor.driver.configurable() {
        return Err(Invalid::Mode.into());
    }
    let screen = l.screen(id).ok_or(Invalid::Connector)?;
    match &words[1..] {
        ["main"] => l
            .edit(sinks, id, |s| s.role = Role::Extend)?
            .with_primary(sinks, id),
        ["extend"] => l.edit(sinks, id, |s| s.role = Role::Extend),
        ["mirror"] => l.edit(sinks, id, |s| s.role = Role::Mirror),
        ["off"] => l.edit(sinks, id, |s| s.role = Role::Off),
        ["left" | "right" | "above" | "below"] if id != l.primary => {
            let p = l.source(l.primary).ok_or(Invalid::Placement)?;
            let r = screen.rect();
            let (x, y) = (p.x as i32, p.y as i32);
            let pos = match words[1] {
                "left" => (x - r.width as i32, y),
                "right" => (p.right() as i32, y),
                "above" => (x, y - r.height as i32),
                _ => (x, p.bottom() as i32),
            };
            l.moved(sinks, id, pos.0, pos.1)
        }
        ["at", x, y] => l.moved(
            sinks,
            id,
            x.parse().map_err(|_| Invalid::Placement)?,
            y.parse().map_err(|_| Invalid::Placement)?,
        ),
        ["aspect", arg] if monitor.driver == Driver::Gop => {
            let aspect = match *arg {
                "auto" => monitor.aspect,
                "off" | "native" => Aspect::Native,
                ratio => Aspect::CHOICES
                    .into_iter()
                    .find(|a| a.label(false) == ratio)
                    .ok_or(Invalid::Mode)?,
            };
            l.edit(sinks, id, |s| s.aspect = aspect)
        }
        ["fps", arg] => {
            let value = if *arg == "auto" {
                0
            } else {
                arg.parse().map_err(|_| Invalid::Mode)?
            };
            l.edit(sinks, id, |s| s.fps = value)
        }
        ["scale", _] if screen.role == Role::Mirror => return Err(DisplayError::MirrorScale(id)),
        ["scale", arg] | ["rotate", arg] => {
            let value = arg.parse().map_err(|_| Invalid::Mode)?;
            l.edit(sinks, id, |s| {
                if words[1] == "scale" {
                    s.scale = value
                } else {
                    s.rotation = value
                }
            })
        }
        ["hdr", "on" | "off"] => l.edit(sinks, id, |s| s.hdr = words[2] == "on"),
        ["mode", arg] => {
            let mode = if *arg == "native" {
                monitor.native
            } else {
                let (w, h) = arg.split_once('x').ok_or(Invalid::Mode)?;
                let size = (
                    w.parse().map_err(|_| Invalid::Mode)?,
                    h.parse().map_err(|_| Invalid::Mode)?,
                );
                *monitor
                    .modes
                    .iter()
                    .find(|m| (m.width, m.height) == size)
                    .ok_or(Invalid::Mode)?
            };
            l.edit(sinks, id, |s| s.mode = mode)
        }
        _ => Err(Invalid::Mode),
    }
    .map_err(Into::into)
}

impl Desktop {
    pub(super) fn display_command(&mut self, owner: Option<u64>, args: &str) {
        let words: Vec<_> = args.split_whitespace().collect();
        let mut ok = true;
        let response = match words.as_slice() {
            [] | ["list"] => {
                let d = &self.ui.displays;
                d.active
                    .screens
                    .iter()
                    .map(|s| {
                        let name = d
                            .sinks
                            .iter()
                            .find(|m| m.id == s.id)
                            .map_or("", |m| m.name.as_str());
                        let label = if d.active.primary == s.id { "*" } else { " " };
                        let scale = if s.role == Role::Mirror {
                            self.settings
                                .language
                                .text("по главному", "match primary")
                                .into()
                        } else {
                            format!("{}%", s.scale)
                        };
                        format!(
                            "{label}{} {name} {:?} {}x{} @{},{} {scale} {}° {} FPS{}",
                            s.id + 1,
                            s.role,
                            s.mode.width,
                            s.mode.height,
                            s.x,
                            s.y,
                            s.rotation,
                            s.limit(),
                            if s.aspect == Aspect::Native {
                                String::new()
                            } else {
                                format!(" panel {}", s.aspect.label(false))
                            }
                        )
                    })
                    .collect()
            }
            ["help"] => alloc::vec![
                "display list | identify | reset | keep | cancel".into(),
                "display N main | extend | mirror | off | left | right | above | below | at X Y"
                    .into(),
                "display N mode WxH | fps auto | scale 125 | rotate 90 | hdr on".into(),
                "display N aspect auto | off | 16:9 | 16:10 | 21:9 | 32:9 | 32:10 | 4:3".into(),
            ],
            ["identify"] => {
                self.ui.displays.identify_until = self.ui.now + 3.;
                Vec::new()
            }
            ["keep" | "cancel"] => {
                if self.ui.displays.prompt().is_none() || self.ui.displays.request.is_some() {
                    ok = false;
                    alloc::vec!["No display preview".into()]
                } else {
                    self.confirm_displays(words[0] == "keep");
                    Vec::new()
                }
            }
            _ => {
                let d = &self.ui.displays;
                match proposal(&d.active, &d.sinks, &words)
                    .and_then(|next| self.ui.trial_displays(next).map_err(Into::into))
                {
                    Ok(()) => Vec::new(),
                    Err(DisplayError::MirrorScale(id)) => {
                        ok = false;
                        let message = self.settings.language.text(
                            "При дублировании масштаб задаёт главный экран. Для отдельного масштаба выполните",
                            "A mirrored display follows the primary scale. For a separate scale, run",
                        );
                        alloc::vec![format!("{message} display {} extend", id + 1)]
                    }
                    Err(DisplayError::Invalid(error)) => {
                        ok = false;
                        alloc::vec![format!("display: {error:?} · display help")]
                    }
                }
            }
        };
        if let Some(w) = self
            .windows
            .iter_mut()
            .find(|w| Some(win_key(w.id, 0)) == owner)
            && let App::Terminal(t) = &mut w.app
        {
            for line in response {
                t.command_result(line, ok);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyEvent, Modifiers};
    use crate::system::DemoSystem;
    use alloc::vec;

    fn pair() -> Vec<Sink> {
        vec![
            Sink::virtio(0, 1280, 800, None).unwrap(),
            Sink::virtio(1, 1024, 768, None).unwrap(),
        ]
    }

    fn desktop() -> Desktop {
        let mut d = Desktop::new(DemoSystem::boxed());
        let sinks = pair();
        let l = Layout::initial(&sinks).unwrap();
        d.attach_displays(sinks, l);
        d
    }

    fn frame(d: &mut Desktop, time: f64, key: Option<Key>) {
        let (width, height) = d.ui.displays.active.size();
        let mut input = FrameInput {
            width,
            height,
            scale: 1.,
            time,
            ..Default::default()
        };
        if let Some(key) = key {
            input.keys.push(KeyEvent {
                key,
                down: true,
                mods: Modifiers {
                    ctrl: key == Key::Enter,
                    ..Default::default()
                },
            });
        }
        d.frame(&input);
    }

    fn apply(d: &mut Desktop, cmd: &str, time: f64) {
        d.display_command(None, cmd);
        let next = d.take_display_request().expect(cmd);
        assert!(d.take_display_request().is_none());
        assert_ne!(next, d.ui.displays.active);
        d.display_applied(next, time);
        frame(d, time + 0.1, None);
    }

    #[test]
    fn cancelled_primary_rotation_and_scale_cannot_leak_across_a_hotplug() {
        for key in [Some(Key::Escape), None] {
            let mut d = desktop();
            frame(&mut d, 0., None);
            let original = d.ui.displays.active.clone();
            apply(&mut d, "2 main", 1.);
            apply(&mut d, "2 scale 125", 2.);
            apply(&mut d, "2 rotate 90", 3.);
            frame(&mut d, if key.is_some() { 4. } else { 18. }, key);
            // The driver checks for hotplug before taking a queued rollback.
            let mut live = pair();
            live[1] = Sink::virtio(1, 1600, 900, None).unwrap();
            let expected = original.reconnect(&pair(), &live).unwrap();
            let next = d.preferred_displays(&live).unwrap();
            assert_eq!(next, expected);
            d.attach_displays(live, next);
            assert!(d.take_display_request().is_none());
            assert!(!d.ui.displays.previewing());
        }
    }

    #[test]
    fn rollback_retries_once_then_waits_for_an_explicit_cancel() {
        let mut d = desktop();
        frame(&mut d, 0., None);
        let original = d.ui.displays.active.clone();
        apply(&mut d, "2 left", 1.);
        apply(&mut d, "2 main", 2.);
        let shown = d.ui.displays.active.clone();
        d.display_command(None, "cancel");
        for _ in 0..2 {
            assert!(d.confirmation_rect().is_none());
            assert_eq!(d.take_display_request().as_ref(), Some(&original));
            assert!(d.take_display_request().is_none());
            assert_eq!(d.preferred_displays(&pair()).as_ref(), Some(&original));
            d.display_command(None, "keep");
            d.display_failed();
            assert_eq!(d.ui.displays.active, shown);
        }
        let prompt = d
            .confirmation_rect()
            .expect("manual recovery remains available");
        frame(&mut d, 600., None);
        assert_eq!(d.confirmation_rect(), Some(prompt));
        assert!(d.take_display_request().is_none());
        assert_eq!(d.preferred_displays(&pair()).as_ref(), Some(&original));
        d.display_command(None, "cancel");
        let retry = d.take_display_request().unwrap();
        assert_eq!(retry, original);
        d.display_applied(retry, 602.);
        assert_eq!(d.ui.displays.active, original);
        assert!(!d.ui.displays.previewing());
        assert!(d.take_display_request().is_none());
    }

    #[test]
    fn rejected_rollback_keeps_its_anchor_for_new_edits_and_escape() {
        let mut d = desktop();
        frame(&mut d, 0., None);
        let original = d.ui.displays.active.clone();
        apply(&mut d, "2 main", 1.);
        frame(&mut d, 16., None);
        for _ in 0..2 {
            assert_eq!(d.take_display_request().as_ref(), Some(&original));
            d.display_failed();
        }
        apply(&mut d, "2 fps 24", 17.);
        frame(&mut d, 18., Some(Key::Escape));
        assert_eq!(d.take_display_request(), Some(original));
    }

    #[test]
    fn transient_rejection_does_not_auto_save_a_preview_or_repeat_after_success() {
        let mut d = desktop();
        frame(&mut d, 0., None);
        let original = d.ui.displays.active.clone();
        apply(&mut d, "2 main", 1.);
        apply(&mut d, "1 rotate 90", 2.);
        frame(&mut d, 3., Some(Key::Escape));
        assert_eq!(d.take_display_request().as_ref(), Some(&original));
        d.display_failed();
        let retry = d.take_display_request().expect("second attempt");
        assert_eq!(retry, original);
        d.display_applied(retry, 4.);
        frame(&mut d, 40., None);
        assert!(!d.ui.displays.previewing());
        assert!(d.take_display_request().is_none());
        assert_eq!(d.ui.displays.active, original);
    }

    #[test]
    fn failed_restore_can_be_retried_from_the_banner_on_both_widths() {
        for width in [480, 1024] {
            let mut live = pair();
            live[1] = Sink::virtio(1, width, 800, None).unwrap();
            let original = Layout::initial(&live).unwrap();
            let mut d = Desktop::new(DemoSystem::boxed());
            d.attach_displays(live, original.clone());
            frame(&mut d, 0., None);
            apply(&mut d, "2 main", 1.);
            frame(&mut d, 16., None);
            for _ in 0..2 {
                assert_eq!(d.take_display_request().as_ref(), Some(&original));
                d.display_failed();
            }
            let r = d.confirmation_rect().unwrap();
            let x = if r.w < 490. {
                r.center().x - 122.
            } else {
                r.right() - 258.
            };
            let (width, height) = d.ui.displays.active.size();
            for (time, down) in [(17., false), (17.1, true), (17.2, false)] {
                d.frame(&FrameInput {
                    time,
                    width,
                    height,
                    scale: 1.,
                    mouse: Some(Vec2::new(x + 57., r.bottom() - 34.)),
                    buttons: crate::input::MouseButtons(u8::from(down)),
                    ..Default::default()
                });
            }
            assert!(d.confirmation_rect().is_none());
            assert_eq!(d.take_display_request(), Some(original));
        }
    }

    #[cfg(feature = "system")]
    #[test]
    fn failing_restore_preserves_the_disk_profile_until_a_deliberate_keep() {
        let mut d = Desktop::new(Box::new(crate::system::ShellPort::demo("QEMU", "VirtIO")));
        let sinks = pair();
        let initial = d.preferred_displays(&sinks).unwrap();
        d.attach_displays(sinks.clone(), initial);
        frame(&mut d, 0., None);
        apply(&mut d, "2 fps 24", 1.);
        d.display_command(None, "keep");
        let bytes = d.sys.read_file(PATH).unwrap();
        let original = d.ui.displays.active.clone();
        apply(&mut d, "2 main", 2.);
        d.display_command(None, "cancel");
        for _ in 0..2 {
            assert_eq!(d.take_display_request().as_ref(), Some(&original));
            d.display_command(None, "keep");
            d.display_failed();
        }
        frame(&mut d, 500., None);
        assert_eq!(d.sys.read_file(PATH).unwrap(), bytes);
        assert!(d.take_display_request().is_none());
        frame(&mut d, 501., Some(Key::Enter));
        let saved = Profile::decode(&d.sys.read_file(PATH).unwrap()).unwrap();
        assert_eq!(saved.restore(&sinks), Some(d.ui.displays.active.clone()));
        assert!(!d.ui.displays.previewing());
    }

    #[test]
    fn main_enables_a_connected_mirror_or_disabled_screen_in_one_preview() {
        for role in ["2 mirror", "2 off"] {
            let mut d = desktop();
            frame(&mut d, 0., None);
            apply(&mut d, role, 1.);
            d.display_command(None, "keep");
            let before = d.ui.displays.active.clone();
            d.display_command(None, "2 main");
            let next = d.take_display_request().unwrap();
            assert_eq!(next.primary, 1);
            assert_eq!(next.screen(1).unwrap().role, Role::Extend);
            assert_eq!(d.ui.displays.active, before);
            d.display_failed();
            assert_eq!(d.ui.displays.active, before);
            apply(&mut d, "2 main", 2.);
            assert_eq!(d.ui.displays.active, next);
            frame(&mut d, 3., Some(Key::Escape));
            assert_eq!(d.take_display_request(), Some(before));
        }
    }

    #[test]
    fn main_rejects_a_missing_connector_and_unusable_saved_geometry() {
        let sinks = pair();
        let off = Layout::initial(&sinks)
            .unwrap()
            .edit(&sinks, 1, |s| s.role = Role::Off)
            .unwrap();
        let main = ["2", "main"];
        assert_eq!(
            proposal(&off, &sinks[..1], &main),
            Err(DisplayError::Invalid(Invalid::Connector))
        );
        // 1024×768 at 200% is too short for an independent desktop.
        let small = off.edit(&sinks, 1, |s| s.scale = 200).unwrap();
        assert_eq!(
            proposal(&small, &sinks, &main),
            Err(DisplayError::Invalid(Invalid::Mode))
        );
        let large = off
            .edit(&sinks, 1, |s| {
                s.mode = *sinks[1].modes.iter().find(|m| m.width == 3840).unwrap();
            })
            .unwrap();
        assert_eq!(
            proposal(&large, &sinks, &main),
            Err(DisplayError::Invalid(Invalid::Budget))
        );
    }

    #[test]
    fn mirror_scale_is_explained_in_the_terminal_without_changing_the_saved_scale() {
        let mut d = desktop();
        frame(&mut d, 0., None);
        apply(&mut d, "2 scale 125", 1.);
        apply(&mut d, "2 mirror", 2.);
        let owner = Some(win_key(d.open(AppKind::Terminal, None), 0));
        for (language, label, explanation) in [
            (Language::Russian, "по главному", "При дублировании"),
            (Language::English, "match primary", "A mirrored display"),
        ] {
            d.settings.language = language;
            d.display_command(owner, "list");
            d.display_command(owner, "2 scale 150");
            assert!(d.take_display_request().is_none());
            let App::Terminal(term) = &d.windows[0].app else {
                panic!()
            };
            let mut lines = term.lines.iter().rev();
            let error = lines.next().unwrap();
            assert_eq!(error.tone, crate::apps::terminal::Tone::Error);
            assert!(error.text.contains(explanation));
            assert!(error.text.contains("display 2 extend"));
            let listed = &lines.next().unwrap().text;
            assert!(listed.contains(label) && !listed.contains("125%"));
        }
        apply(&mut d, "2 rotate 90", 3.);
        apply(&mut d, "2 extend", 4.);
        assert_eq!(d.ui.displays.active.screen(1).unwrap().scale, 125);
    }

    #[test]
    fn gop_aspect_trial_keeps_physical_timing_and_can_return_to_the_driver_hint() {
        let mut d = desktop();
        frame(&mut d, 0., None);
        d.display_command(None, "1 aspect 32:9");
        assert!(d.take_display_request().is_none());
        let mut panel = Sink::gop(0, 1920, 1080, None).unwrap();
        panel.aspect = Aspect::Super;
        let sinks = vec![panel];
        let initial = Layout::initial(&sinks).unwrap();
        d.attach_displays(sinks, initial.clone());
        frame(&mut d, 1., None);
        assert_eq!(d.ui.displays.active.size(), (2560, 720));
        d.display_command(None, "1 aspect 1000000:1");
        assert!(d.take_display_request().is_none());
        apply(&mut d, "1 aspect off", 2.);
        assert_eq!(d.ui.displays.active.size(), (1920, 1080));
        apply(&mut d, "1 aspect 21:9", 3.);
        let screen = d.ui.displays.active.screen(0).unwrap();
        assert_eq!(screen.mode, initial.screen(0).unwrap().mode);
        assert_eq!(screen.rect().height, 804);
        apply(&mut d, "1 aspect auto", 4.);
        assert_eq!(d.ui.displays.active, initial);
    }

    #[test]
    fn one_unconfirmed_series_reverts_to_original_and_escape_is_consumed() {
        let mut d = desktop();
        frame(&mut d, 0., None);
        let original = d.ui.displays.active.clone();
        apply(&mut d, "2 left", 1.);
        apply(&mut d, "2 main", 3.);
        apply(&mut d, "2 mode 1280x720", 4.);
        assert_eq!(d.ui.primary_screen(), Rect::new(0., 0., 1280., 720.));
        frame(&mut d, 18.9, None);
        assert_eq!(d.take_display_request(), None);
        frame(&mut d, 19., None);
        let back = d.take_display_request().unwrap();
        assert_eq!(back, original);
        d.display_applied(back, 20.);
        assert!(d.ui.displays.trial.is_none());
        apply(&mut d, "1 rotate 90", 21.);
        assert_eq!(d.ui.primary_screen(), Rect::new(0., 0., 800., 1280.));
        frame(&mut d, 22., Some(Key::Escape));
        assert!(!d.ui.input.pressed(Key::Escape));
        assert_eq!(d.take_display_request(), Some(original));
    }

    #[test]
    fn overlays_and_new_windows_follow_main_and_survive_unplug() {
        let mut d = desktop();
        frame(&mut d, 1., None);
        let original = d.open(AppKind::Files, None);
        apply(&mut d, "2 main", 2.);
        let other = d.open(AppKind::Settings, Some("display"));
        let window = |d: &Desktop, id| d.windows.iter().find(|w| w.id == id).unwrap().rect;
        assert!(window(&d, original).right() < 1280.);
        assert!(window(&d, other).x >= 1280.);
        assert_eq!(d.work_area().x, 1280.);
        assert_eq!(
            d.ui.monitor_at(Vec2::new(1700., 790.)),
            d.ui.primary_screen()
        );
        assert!(d.ui.constrain_pointer(Vec2::new(1590., 790.), 1.).y < 768.);
        let one = vec![pair().remove(0)];
        let next = d.preferred_displays(&one).unwrap();
        d.attach_displays(one, next);
        frame(&mut d, 4., None);
        assert!(d.ui.displays.trial.is_none());
        assert_eq!(d.work_area().x, 0.);
        assert!(window(&d, other).right() <= 1280.);
        assert!(!d.ui.fits_all(1280, 800, 150));
    }

    #[test]
    fn firmware_and_unavailable_capabilities_reject_switches() {
        let mut d = desktop();
        for cmd in [
            "2 hdr on",
            "3 main",
            "0 main",
            "2 rotate 5",
            "2 mode 1280x729",
            "2 at X Y",
            "2 fps 240",
        ] {
            d.display_command(None, cmd);
            assert_eq!(d.take_display_request(), None);
        }
        d.display_command(None, "2 fps 24");
        d.take_display_request().unwrap();
        d.display_failed();
        assert_eq!(d.ui.displays.active.screen(1).unwrap().fps, 0);
        d.fixed_display(1280, 720, true);
        d.display_command(None, "1 mode 1024x768");
        assert!(d.take_display_request().is_none());
        assert_eq!(d.ui.displays.active.size(), (1280, 720));
    }

    #[test]
    fn toasts_clear_both_confirmation_panels_including_on_offset_desktops() {
        let mut d = desktop();
        frame(&mut d, 1., None);
        assert!(d.confirmation_rect().is_none());
        d.preview_scale(100);
        assert!(chrome::toast_start(&d, 400.) > d.confirmation_rect().unwrap().bottom());
        apply(&mut d, "2 main", 2.);
        let prompt = d.confirmation_rect().unwrap();
        assert!(prompt.x > 1280.);
        assert!(chrome::toast_start(&d, 400.) > prompt.bottom());
        assert!(chrome::toast_start(&d, 140.) < prompt.bottom());
    }

    #[test]
    fn display_and_shell_scale_never_compete_for_confirmation() {
        let mut d = desktop();
        frame(&mut d, 1., None);
        d.preview_scale(100);
        assert!(d.scale_trial.is_some());
        apply(&mut d, "2 left", 2.);
        assert!(d.scale_trial.is_none());
        d.preview_scale(100);
        assert!(d.scale_trial.is_none());
        d.display_command(None, " keep ");
        d.preview_scale(100);
        assert!(d.scale_trial.is_some());
    }

    #[cfg(feature = "system")]
    #[test]
    fn preview_does_not_destroy_an_unreadable_or_unrecognized_profile() {
        let mut d = Desktop::new(Box::new(crate::system::ShellPort::demo("QEMU", "VirtIO")));
        let sinks = pair();
        let initial = d.preferred_displays(&sinks).unwrap();
        d.attach_displays(sinks, initial);
        frame(&mut d, 1., None);
        for (i, len) in [16, PROFILE_LIMIT + 1].into_iter().enumerate() {
            let bytes = vec![0x47; len];
            d.sys.write_file(PATH, &bytes).unwrap();
            let time = 2. + i as f64 * 2.;
            apply(&mut d, if i == 0 { "2 left" } else { "2 right" }, time);
            frame(&mut d, time + 1., Some(Key::Enter));
            assert_eq!(d.sys.read_file(PATH).unwrap(), bytes);
        }
    }

    #[cfg(feature = "system")]
    #[test]
    fn hidden_profile_round_trips_after_recreating_desktop() {
        let mut d = Desktop::new(Box::new(crate::system::ShellPort::demo("QEMU", "VirtIO")));
        let sinks = pair();
        let initial = d.preferred_displays(&sinks).unwrap();
        d.attach_displays(sinks.clone(), initial);
        frame(&mut d, 1., None);
        apply(&mut d, "2 left", 2.);
        apply(&mut d, "2 fps 24", 3.);
        apply(&mut d, "2 main", 4.);
        assert!(d.sys.read_limited(PATH, PROFILE_LIMIT).is_none());
        frame(&mut d, 5., Some(Key::Enter));
        let expected = d.ui.displays.active.clone();
        let bytes = d.sys.read_limited(PATH, PROFILE_LIMIT).unwrap();
        assert_eq!(
            Profile::decode(&bytes).unwrap().restore(&sinks),
            Some(expected.clone())
        );
        let mut cold = Desktop::new(d.sys);
        assert_eq!(cold.preferred_displays(&sinks), Some(expected));
    }
}
