//! End-to-end through the regular compositor and command interpreter. A
//! private, deterministic test disk stands in for KernelPort. No credentials
//! or account files are created outside this test's own memory.
use super::*;
use crate::{
    FrameInput,
    input::{Key, KeyEvent, Modifiers, MouseButtons},
    system::{DirEntry, ExecOutput, ShellPort, SysInfo, WallClock},
};
use alloc::{rc::Rc, vec};
use core::{cell::RefCell, task::Poll};

#[derive(Default)]
struct Medium {
    bytes: Option<Vec<u8>>,
    writes: usize,
    entropy: u8,
    entropy_down: bool,
    write_fault: bool,
    unavailable: bool,
    blocked: bool,
    busy_jobs: u8,
    async_job: bool,
    jobs: u32,
    photo_offsets: Vec<usize>,
    telegram: Option<crate::system::DesktopProgram>,
    telegram_events: Vec<(u64, bool)>,
    terminal_events: Vec<(u64, bool)>,
    settings_events: Vec<(u64, &'static str)>,
    downloads: u64,
    cancelled: Vec<u64>,
}

type Disk = Rc<RefCell<Medium>>;

struct Backend {
    port: ShellPort,
    disk: Disk,
}

struct Ticket(Option<Task>, bool);

impl ThumbnailTicket<Answer> for Ticket {
    fn poll(&mut self) -> Poll<Option<Answer>> {
        if !self.1 {
            self.1 = true;
            return Poll::Pending;
        }
        Poll::Ready(self.0.take().and_then(Task::run))
    }
}

impl SystemPort for Backend {
    fn desktop_program(&self, name: &str) -> crate::system::DesktopProgram {
        match (name, self.disk.borrow().telegram) {
            ("telegram", Some(program)) => program,
            _ => crate::system::DesktopProgram::Missing,
        }
    }

    fn start_window(&mut self, name: &str, arg: Option<&str>, reserved: u64) -> Option<Result<u32, String>> {
        if (name, arg) != ("telegram", None) { return None; }
        self.disk.borrow_mut().telegram_events.push((reserved, false));
        Some(Ok(310))
    }

    fn start_telegram_online(&mut self, reserved: u64) -> Option<Result<u32, String>> {
        self.disk.borrow_mut().telegram_events.push((reserved, true));
        Some(Ok(311))
    }

    fn terminal_window(&mut self, id: u64, attached: bool) {
        self.disk.borrow_mut().terminal_events.push((id, attached));
    }

    fn settings_opened(&mut self, id: u64, section: &'static str) {
        self.disk.borrow_mut().settings_events.push((id, section));
    }

    fn read_optional(&mut self, path: &str, limit: usize) -> Result<Option<Vec<u8>>, String> {
        self.port.read_optional(path, limit)
    }
    fn http_start(&mut self, _: &str) -> Result<u64, String> {
        let mut disk = self.disk.borrow_mut();
        disk.downloads += 1;
        Ok(disk.downloads)
    }
    fn http_poll(&mut self, _: u64) -> Result<crate::system::HttpProgress, String> {
        Ok(crate::system::HttpProgress::Receiving {
            received: 12,
            total: Some(24),
        })
    }
    fn http_cancel(&mut self, ticket: u64) {
        self.disk.borrow_mut().cancelled.push(ticket);
    }

    fn account_store(&mut self, _: Authority) -> Storage {
        self.port.env.enable_account_controls();
        let disk = self.disk.borrow();
        if disk.unavailable {
            Storage::Unavailable
        } else if let Some(bytes) = &disk.bytes {
            Storage::Saved(bytes.clone())
        } else {
            Storage::Empty
        }
    }

    fn account_commit(&mut self, _: Authority, bytes: &[u8]) -> bool {
        let mut disk = self.disk.borrow_mut();
        if disk.write_fault {
            return false;
        }
        disk.bytes = Some(bytes.to_vec());
        disk.writes += 1;
        true
    }

    fn account_identity(&mut self, _: Authority, identity: Identity<'_>) -> bool {
        let fs = &mut self.port.fs;
        let env = &mut self.port.env;
        match identity {
            Identity::Login {
                uid,
                login,
                admin,
                home,
                listing,
            } => {
                fs.select_desktop_home(uid, home, false).unwrap();
                env.enter_account(login, uid, admin, listing);
            }
            Identity::Elevate(grant) => {
                if !env.elevate_account(grant) {
                    return false;
                }
                fs.desktop_elevation(grant).unwrap();
            }
            Identity::Automatic => {
                fs.leave_desktop_home();
                env.leave_account();
            }
        }
        true
    }

    fn account_switch_allowed(&self) -> bool {
        !self.disk.borrow().blocked
    }
    fn account_request(&mut self) -> Option<String> {
        self.port.account_request()
    }
    fn account_job(&mut self, task: Task) -> ThumbnailRequest<Answer> {
        let mut disk = self.disk.borrow_mut();
        if disk.busy_jobs != 0 {
            disk.busy_jobs -= 1;
            return ThumbnailRequest::Busy;
        }
        disk.jobs += 1;
        if disk.async_job {
            ThumbnailRequest::Pending(Box::new(Ticket(Some(task), false)))
        } else {
            ThumbnailRequest::Ready(task.run())
        }
    }

    fn random_bytes(&self, bytes: &mut [u8]) -> bool {
        let mut disk = self.disk.borrow_mut();
        if disk.entropy_down {
            return false;
        }
        // Distinct known test salts only. Production ports use getrandom.
        disk.entropy += 1;
        bytes.fill(disk.entropy);
        true
    }

    fn info(&self) -> SysInfo {
        self.port.info()
    }
    fn exec(&mut self, line: &str) -> ExecOutput {
        self.port.exec(line)
    }
    fn exec_at(&mut self, cwd: &mut String, line: &str) -> ExecOutput {
        self.port.exec_at(cwd, line)
    }
    fn cwd(&self) -> String {
        self.port.cwd()
    }
    fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, String> {
        self.port.list_dir(path)
    }
    fn file_snapshot(&self, path: &str) -> Option<crate::system::FileSnapshot> {
        self.port.file_snapshot(path)
    }
    fn copy_file_chunk(
        &self,
        path: &str,
        plan: crate::system::FileSnapshot,
        dest: &mut Vec<u8>,
        maximum: usize,
    ) -> bool {
        if path == "/home/user/large.ppm" {
            self.disk.borrow_mut().photo_offsets.push(dest.len());
        }
        self.port.copy_file_chunk(path, plan, dest, maximum)
    }
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
        self.port.read_file(path)
    }
    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        self.port.write_file(path, data)
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        self.port.remove(path)
    }
    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        self.port.mkdir(path)
    }
    fn disk_usage(&mut self) -> (u64, u64) {
        self.port.disk_usage()
    }
    fn network(&self) -> String {
        self.port.network()
    }
    fn clock(&self) -> Option<WallClock> {
        Some(WallClock {
            year: 2026,
            month: 10,
            day: 20,
            weekday: 1,
            hour: 9,
            minute: 41,
            second: 0,
        })
    }
}

struct Rig {
    desktop: Desktop,
    disk: Disk,
    input: FrameInput,
}

impl Rig {
    fn new(phone: bool) -> Self {
        Self::boot(Disk::default(), phone)
    }

    fn boot(disk: Disk, phone: bool) -> Self {
        let port = ShellPort::demo("Orbita", "Software");
        let mut desktop = Desktop::new(Box::new(Backend {
            port,
            disk: disk.clone(),
        }));
        if phone {
            desktop.enable_phone();
        }
        let (width, height) = if phone { (390, 844) } else { (1080, 732) };
        let input = FrameInput {
            width,
            height,
            time: 1.,
            scale: 1.,
            ..Default::default()
        };
        let mut rig = Self {
            desktop,
            disk,
            input,
        };
        rig.tick();
        rig.wait(0.5);
        rig
    }

    fn wait(&mut self, delta: f64) {
        self.input.time += delta;
        self.desktop.frame(&self.input);
        self.input.clear_sign_in_input();
    }

    fn tick(&mut self) {
        self.wait(0.04);
    }
    fn gate(&self) -> &Gate {
        self.desktop.accounts.gate.as_ref().unwrap()
    }
    fn done(&mut self) {
        for _ in 0..10 {
            self.tick();
            if self.desktop.accounts.job.is_none() {
                break;
            }
        }
        assert!(self.gate().page == Page::Done);
        self.wait(0.65);
        assert!(!self.desktop.sign_in_active());
    }
    fn key(&mut self, key: Key) {
        self.mod_key(key, Modifiers::default());
    }
    fn mod_key(&mut self, key: Key, mods: Modifiers) {
        self.input.keys.push(KeyEvent {
            key,
            down: true,
            mods,
        });
        self.tick();
    }
    fn enter(&mut self, value: &str) {
        self.input.text = value.into();
        self.key(Key::Enter);
        assert!(self.desktop.ui.input.text.is_empty());
        assert!(self.desktop.ui.input.keys.is_empty());
    }
    fn click(&mut self, x: f32, y: f32) {
        self.drag(x, y, y);
    }
    fn drag(&mut self, x: f32, from: f32, to: f32) {
        self.input.mouse = Some(Vec2::new(x, from));
        self.input.buttons = MouseButtons(MouseButtons::LEFT);
        self.tick();
        self.input.mouse = Some(Vec2::new(x, to));
        self.tick();
        self.input.buttons = MouseButtons(0);
        self.tick();
    }
    fn action(&mut self, action: Action) {
        self.desktop.ui.accounts.pending = Some(action);
        self.tick();
    }
    fn command(&mut self, line: &str) {
        let result = self.desktop.sys.exec(line);
        assert_eq!(result.status, 0, "{line}: {:?}", result.lines);
        self.tick();
    }
    fn create(&mut self, name: &str, secret: &str) {
        self.command("account setup");
        assert!(self.gate().page == Page::Name);
        self.enter(name);
        assert!(self.gate().page == Page::First);
        self.enter(secret);
        assert!(self.gate().page == Page::Confirm);
        self.enter(secret);
        self.done();
    }
}

fn find_telegram_action(r: &mut Rig, query: &str) -> Option<Vec2> {
    r.desktop.toggle_launcher();
    r.tick();
    r.wait(0.65);
    r.input.text = query.into();
    r.tick();
    r.wait(0.65);
    assert!(r.desktop.launcher.open);
    assert_eq!(r.desktop.launcher.query, query.to_lowercase());
    assert!(r.disk.borrow().telegram_events.is_empty());
    let width = r.desktop.design.online_width;
    let frame = r.desktop.ui.p.frame();
    frame.instances.iter().find_map(|i| {
        let [x, y, w, h] = i.rect;
        ((width - w).abs() < 0.1 && (36. - h).abs() < 0.1)
            .then_some(Vec2::new(x + w * 0.5, y + h * 0.5))
    })
}

#[test]
fn telegram_network_action_is_one_explicit_click_bound_to_the_new_window() {
    use crate::system::DesktopProgram;
    for list in [false, true] {
        let mut r = Rig::new(false);
        r.disk.borrow_mut().telegram = Some(DesktopProgram::Ready);
        r.desktop.settings.list_launcher = list;
        let button = find_telegram_action(&mut r, "TeleGram").unwrap();
        let reserved = r.desktop.next_id;
        r.input.mouse = Some(button);
        r.input.buttons = MouseButtons(MouseButtons::LEFT);
        r.tick();
        assert_eq!(r.desktop.ui.active, Some(crate::ui::id("launcher-telegram-network")));
        assert!(r.disk.borrow().telegram_events.is_empty());
        r.input.buttons = MouseButtons(0);
        r.tick();
        assert!(!r.desktop.launcher.open);
        assert_eq!(r.disk.borrow().telegram_events, [(reserved, true)]);
        let window = r.desktop.windows.last().unwrap();
        assert_eq!((window.id, window.owner), (reserved, Some(311)));
        r.wait(0.65);
        r.disk.borrow_mut().telegram_events.clear();
        // Simulate exit before another launch. No state in the design or
        // search history may turn a normal Enter into a new network grant.
        find_telegram_action(&mut r, "telegram").unwrap();
        r.key(Key::Enter);
        assert_eq!(r.disk.borrow().telegram_events, [(reserved + 1, false)]);
        assert_eq!(r.desktop.windows.last().unwrap().owner, Some(310));
    }
}

#[test]
fn telegram_network_action_rejects_stale_press_and_nonregistered_matches() {
    use crate::system::DesktopProgram;
    for (status, query) in [
        (DesktopProgram::Ready, "teleg"),
        (DesktopProgram::Missing, "telegram"),
        (DesktopProgram::Running(310), "telegram"),
        (DesktopProgram::Ready, "telegram --tcp"),
    ] {
        let mut r = Rig::new(false);
        r.disk.borrow_mut().telegram = Some(status);
        assert!(find_telegram_action(&mut r, query).is_none());
    }
    let mut r = Rig::new(false);
    r.disk.borrow_mut().telegram = Some(DesktopProgram::Ready);
    let button = find_telegram_action(&mut r, "telegram").unwrap();
    r.input.mouse = Some(button);
    r.input.buttons = MouseButtons(MouseButtons::LEFT);
    r.tick();
    r.disk.borrow_mut().telegram = Some(DesktopProgram::Running(311));
    r.input.buttons = MouseButtons(0);
    r.tick();
    assert!(r.disk.borrow().telegram_events.is_empty());
}

#[test]
fn lock_cancels_terminal_transfers_without_late_writes() {
    let mut r = Rig::new(false);
    r.create("Мира", "Только дома!");
    r.desktop.settings.look.animations = false;
    r.desktop.open(AppKind::Terminal, None);
    r.wait(0.5);
    r.tick();
    r.input.text = "download https://example.org/data test.bin".into();
    r.key(Key::Enter);
    r.tick();
    assert_eq!(r.disk.borrow().downloads, 1);
    assert!(r.disk.borrow().cancelled.is_empty());
    assert!(r.desktop.lock_session());
    r.tick();
    assert!(r.desktop.sign_in_active());
    r.tick();
    assert_eq!(r.disk.borrow().cancelled, [1]);
    r.enter("Только дома!");
    r.done();
    assert_eq!(r.disk.borrow().downloads, 1);
    assert_eq!(r.disk.borrow().cancelled, [1]);
    assert!(r.desktop.sys.read_file("/home/user/Загрузки/test.bin").is_err());
    assert!(r.desktop.notices.iter().all(|n| n.transfer.is_none()));
}

#[test]
fn enrollment_locks_at_boot_and_consumes_shortcuts_before_windows() {
    let mut first = Rig::new(false);
    assert!(!first.desktop.sign_in_active());
    assert!(!first.desktop.lock_session());
    first.create("Мира", "Только дома!");
    assert_eq!(first.desktop.sys.exec("whoami").lines, vec!["Мира"]);
    assert_eq!(first.disk.borrow().writes, 1);
    let disk = first.disk.clone();
    drop(first);
    let mut r = Rig::boot(disk, false);
    assert!(r.gate().page == Page::Cover);
    let modifiers = Modifiers {
        ctrl: true,
        alt: true,
        ..Default::default()
    };
    r.mod_key(Key::Char('t'), modifiers);
    assert!(r.desktop.windows.is_empty());
    r.key(Key::Enter);
    r.enter("wrong password");
    r.tick();
    assert!(matches!(r.gate().problem, Some((Problem::Wrong, _))));
    assert!(r.desktop.accounts.current.is_none());
    r.enter("Только дома!");
    r.done();
    assert_eq!(r.desktop.sys.exec("whoami").lines, vec!["Мира"]);
    r.desktop.open(AppKind::Editor, None);
    r.mod_key(
        Key::Char('l'),
        Modifiers {
            logo: true,
            ..Default::default()
        },
    );
    assert!(r.gate().page == Page::Cover);
    r.key(Key::Escape);
    assert!(r.desktop.sign_in_active());
    r.enter("Только дома!");
    r.done();
    assert_eq!(r.desktop.windows.len(), 1);
    assert_eq!(r.disk.borrow().writes, 1);
}

#[test]
fn unlock_frame_does_not_forward_the_last_protected_input() {
    let mut r = Rig::new(true);
    r.create("vera", "123456");
    let mode = r.desktop.settings.mode;
    let chord = Modifiers {
        ctrl: true,
        alt: true,
        ..Default::default()
    };
    let shortcut = KeyEvent {
        key: Key::Char('m'),
        down: true,
        mods: chord,
    };
    r.action(Action::Lock);
    r.mod_key(shortcut.key, chord);
    assert_eq!(r.desktop.settings.mode, mode);
    r.enter("123456");
    r.tick();
    assert!(r.gate().page == Page::Done);
    r.input.keys.push(shortcut);
    r.input.keys.push(KeyEvent {
        key: Key::Char('7'),
        down: true,
        mods: Default::default(),
    });
    r.input.text.push('7');
    r.input.mods = chord;
    let position = Vec2::new(47., 65.);
    r.input.mouse = Some(position);
    r.input.touches.push(crate::Touch {
        id: 1,
        position,
        phase: crate::TouchPhase::Start,
    });
    r.input.buttons = MouseButtons(MouseButtons::LEFT);
    r.input.wheel = Vec2::new(0., 42.);
    r.input.time = r.desktop.accounts.finish_at.unwrap();
    r.desktop.frame_without_cursor(&r.input);
    assert!(!r.desktop.sign_in_active());
    assert_eq!(r.desktop.settings.mode, mode);
    let visible = &r.desktop.ui.input;
    assert_eq!(
        (visible.width, visible.height, visible.time),
        (390, 844, r.input.time)
    );
    assert!(visible.keys.is_empty() && visible.text.is_empty());
    assert!(visible.touches.is_empty());
    assert_eq!(visible.mods, Modifiers::default());
    assert!(visible.mouse.is_none() && visible.buttons.0 == 0 && visible.wheel == Vec2::ZERO);

    r.input.clear_sign_in_input();
    r.input.mouse = None;
    r.input.buttons = MouseButtons(0);
    r.input.wheel = Vec2::ZERO;
    r.mod_key(shortcut.key, chord);
    assert_ne!(r.desktop.settings.mode, mode);
}

#[test]
fn mobile_keypad_on_short_and_tall_screens_uses_only_touch() {
    let mut r = Rig::new(true);
    r.create("vera", "123456");
    assert!(r.desktop.ui.accounts.current().unwrap().pin);
    for (width, height) in [(390, 844), (320, 568)] {
        r.input.width = width;
        r.input.height = height;
        r.action(Action::Lock);
        r.wait(0.6);
        let x = width as f32 / 2.;
        r.drag(x, height as f32 - 10., 190.);
        assert!(r.gate().page == Page::Challenge);
        r.wait(0.6);
        // Tap the actual physical locations in each portrait design, without
        // duplicating the renderer calculation in this integration test.
        let (step_x, step_y, y) = if height == 844 {
            (97., 91., 382.)
        } else {
            (77., 71., 223.)
        };
        let touch = |r: &mut Rig, col: f32, row: f32| r.click(x + col * step_x, y + row * step_y);
        touch(&mut r, 0., 0.);
        assert_eq!(r.gate().secret.len(), 1);
        touch(&mut r, -1., 3.);
        assert_eq!(r.gate().secret.len(), 0);
        for i in 0..6 {
            touch(&mut r, (i % 3) as f32 - 1., (i / 3) as f32);
        }
        assert_eq!(r.gate().secret.len(), 6);
        touch(&mut r, 1., 3.);
        r.done();
    }
}

#[test]
fn moving_between_homes_discards_windows_and_authority() {
    let mut r = Rig::new(false);
    r.create("mira", "owner test");
    let path = "/home/user/owner-only.txt";
    r.desktop.sys.write_file(path, b"owner document").unwrap();
    r.command("account add");
    r.enter("owner test");
    r.tick();
    r.enter("guest");
    r.enter("guest test");
    r.enter("guest test");
    r.done();
    assert_eq!(r.desktop.ui.accounts.people.len(), 2);
    r.desktop.ui.clipboard.set_text("private").unwrap();
    r.desktop.open(AppKind::Settings, Some("account"));
    r.desktop.open(AppKind::Terminal, None);
    r.disk.borrow_mut().blocked = true;
    r.action(Action::Switch);
    assert!(!r.desktop.sign_in_active());
    r.disk.borrow_mut().blocked = false;
    r.command("account switch");
    r.key(Key::Enter);
    r.key(Key::Right);
    assert_eq!(r.gate().actor, 1);
    r.enter("guest test");
    r.done();
    assert_eq!(r.desktop.sys.exec("whoami").lines, vec!["guest"]);
    assert!(!r.desktop.ui.can_administer());
    assert_eq!(r.desktop.sys.exec("su").status, 1);
    assert!(r.desktop.sys.read_file(path).is_err());
    assert!(r.desktop.ui.clipboard.text().is_empty());
    assert!(r.desktop.windows.is_empty());
    for action in [
        Action::Root,
        Action::Disable,
        Action::Add,
        Action::Remove(0),
        Action::Role(1, true),
        Action::Timeout(0),
    ] {
        r.action(action);
        assert!(!r.desktop.sign_in_active());
    }
    r.desktop.sys.write_file(path, b"guest document").unwrap();
    r.action(Action::Switch);
    r.key(Key::Enter);
    r.key(Key::Tab);
    r.enter("owner test");
    r.done();
    assert!(r.desktop.ui.can_administer());
    assert_eq!(r.desktop.sys.read_file(path).unwrap(), b"owner document");
    r.command("account promote guest");
    r.enter("owner test");
    r.done();
    assert!(r.desktop.ui.accounts.people[1].admin);
    r.command("account remove guest");
    r.enter("owner test");
    r.done();
    assert_eq!(r.desktop.ui.accounts.people.len(), 1);
}

#[test]
fn elevation_is_explicit_temporary_and_revoked_when_locking() {
    let mut r = Rig::new(false);
    r.create("test", "verified");
    r.command("account timeout 0");
    r.enter("verified");
    r.done();
    assert!(!r.desktop.ui.root_active());
    r.command("su");
    r.enter("verified");
    r.done();
    assert!(r.desktop.ui.root_active());
    assert_eq!(r.desktop.sys.exec("whoami").lines, vec!["root"]);
    r.wait(301.);
    assert!(!r.desktop.ui.root_active());
    assert!(!r.desktop.sign_in_active());
    assert_eq!(r.desktop.sys.exec("whoami").lines, vec!["test"]);
    r.command("su");
    r.enter("verified");
    r.done();
    assert!(r.desktop.lock_session());
    r.tick();
    assert!(!r.desktop.ui.root_active());
    assert_eq!(r.desktop.sys.exec("whoami").lines, vec!["test"]);
    r.enter("verified");
    r.done();
    r.command("account timeout 1");
    r.enter("verified");
    r.done();
    r.wait(61.);
    assert!(r.gate().page == Page::Cover);
}

#[test]
fn missing_media_corruption_and_failed_enrollment_do_not_publish_credentials() {
    let mut r = Rig::new(false);
    r.command("account setup");
    r.enter("root");
    assert!(matches!(r.gate().problem, Some((Problem::Login, _))));
    r.key(Key::Escape);
    r.command("account setup");
    r.enter("test");
    r.enter("password");
    r.enter("different");
    assert!(matches!(r.gate().problem, Some((Problem::Mismatch, _))));
    assert_eq!(r.gate().previous.len(), 0);
    r.disk.borrow_mut().entropy_down = true;
    r.enter("password");
    r.enter("password");
    assert!(matches!(r.gate().problem, Some((Problem::Entropy, _))));
    assert_eq!(r.disk.borrow().jobs, 0);
    r.disk.borrow_mut().entropy_down = false;
    r.disk.borrow_mut().write_fault = true;
    r.enter("password");
    r.enter("password");
    r.tick();
    assert!(matches!(r.gate().problem, Some((Problem::Storage, _))));
    r.key(Key::Escape);
    r.key(Key::Escape);
    assert!(r.desktop.accounts.current.is_none());
    assert!(r.disk.borrow().bytes.is_none());
    let disk = r.disk.clone();
    drop(r);
    disk.borrow_mut().bytes = Some(vec![0; 16]);
    let mut bad = Rig::boot(disk.clone(), false);
    assert!(bad.gate().mode == Mode::Fault);
    bad.key(Key::Escape);
    disk.borrow_mut().bytes = None;
    bad.key(Key::Enter);
    assert!(bad.gate().mode == Mode::Fault);
    drop(bad);
    disk.borrow_mut().unavailable = true;
    let mut live = Rig::boot(disk, false);
    live.action(Action::Setup);
    assert!(!live.desktop.sign_in_active());
    assert!(!live.desktop.ui.accounts.available);
}

#[test]
fn passcode_change_commits_atomically_and_owner_can_disable_login() {
    let mut r = Rig::new(false);
    r.create("user", "original");
    let bytes = r.disk.borrow().bytes.clone();
    r.command("passwd");
    r.enter("original");
    r.tick();
    r.key(Key::Tab);
    r.key(Key::Enter);
    r.enter("654321");
    r.disk.borrow_mut().write_fault = true;
    r.enter("654321");
    r.tick();
    assert!(matches!(r.gate().problem, Some((Problem::Storage, _))));
    assert_eq!(r.disk.borrow().bytes, bytes);
    assert!(!r.desktop.ui.accounts.current().unwrap().pin);
    r.disk.borrow_mut().write_fault = false;
    r.enter("654321");
    r.enter("654321");
    r.done();
    assert!(r.desktop.ui.accounts.current().unwrap().pin);
    r.command("account disable");
    r.enter("654321");
    r.done();
    assert!(r.desktop.accounts.current.is_none());
    assert!(r.desktop.ui.accounts.people.is_empty());
    let reboot = Rig::boot(r.disk.clone(), false);
    assert!(!reboot.desktop.sign_in_active());
}

#[test]
fn a_busy_worker_does_not_pause_frames_or_replay_keys_on_success() {
    let mut r = Rig::new(false);
    r.create("user", "original");
    r.command("account add");
    r.disk.borrow_mut().busy_jobs = 2;
    r.disk.borrow_mut().async_job = true;
    r.enter("original");
    for _ in 0..4 {
        r.enter("ignored");
        assert!(r.desktop.accounts.job.is_some());
        assert!(r.desktop.animating());
        assert!(r.gate().login.is_empty());
    }
    r.enter("ignored");
    assert!(r.gate().page == Page::Name);
    assert!(r.gate().login.is_empty());
    assert_eq!(r.disk.borrow().jobs, 2);
}

#[test]
fn rate_limit_applies_to_every_prompt_and_refuses_replay() {
    let mut r = Rig::new(false);
    r.create("user", "original");
    r.action(Action::Lock);
    r.key(Key::Enter);
    for _ in 0..5 {
        r.enter("mistyped");
        r.tick();
    }
    assert_eq!(r.disk.borrow().jobs, 6);
    assert!(r.desktop.accounts.retry > r.desktop.ui.now + 14.);
    r.enter("original");
    assert_eq!(r.gate().secret.len(), 0);
    r.tick();
    assert_eq!(r.disk.borrow().jobs, 6);
    r.wait(15.);
    r.enter("original");
    r.done();
    assert_eq!(r.desktop.accounts.failures, 0);
}

#[test]
fn skin_preview_and_reset_keep_the_last_valid_source() {
    let mut r = Rig::new(false);
    r.action(Action::Design(ShellDesign::Edit));
    assert_eq!(
        r.desktop.sys.read_file(PAIR.style).unwrap(),
        PAIR.css.as_bytes()
    );
    let next = PAIR.css.replace("112px", "121px");
    r.desktop
        .sys
        .write_file(PAIR.style, next.as_bytes())
        .unwrap();
    r.desktop.reload_shell_file(PAIR.style);
    assert_eq!(r.desktop.ui.accounts.design.clock_size, 121.);
    r.desktop.sys.write_file(PAIR.layout, b"invalid").unwrap();
    r.desktop.reload_shell_file(PAIR.layout);
    assert_eq!(r.desktop.ui.accounts.design.clock_size, 121.);
    r.action(Action::Design(ShellDesign::Reset));
    assert_eq!(r.desktop.ui.accounts.design, Design::default());
}

#[test]
fn fresh_super_chords_consume_same_frame_launcher_and_text() {
    let mut r = Rig::new(false);
    r.create("lena", "new password");
    let mods = Modifiers {
        logo: true,
        ..Default::default()
    };
    r.input.keys.push(KeyEvent {
        key: Key::Super,
        down: true,
        mods,
    });
    r.mod_key(Key::Char('l'), mods);
    assert!(r.gate().page == Page::Cover);
    assert!(!r.desktop.launcher.open);
    r.wait(350.);
    r.input.text = "prefix".into();
    r.tick();
    assert_eq!(r.gate().secret.len(), 6);
    r.tick();
    assert_eq!(r.gate().secret.len(), 6);
    r.wait(61.);
    assert!(r.gate().page == Page::Cover);
    assert_eq!(r.gate().secret.len(), 0);
    r.enter("new password");
    r.done();
    r.action(Action::Add);
    r.enter("new password");
    r.tick();
    assert!(r.gate().page == Page::Name);
    r.wait(61.);
    assert!(r.gate().page == Page::Challenge);
    assert!(!r.desktop.ui.root_active());
}

#[test]
fn phone_login_preserves_explicit_tide_and_sheds_custom_images() {
    let mut enrolled = Rig::new(true);
    enrolled.create("lena", "123456");
    let mut restarted = Rig::boot(enrolled.disk.clone(), true);
    restarted
        .desktop
        .restore_wallpaper(crate::shell::Wallpaper::Tide);
    restarted.desktop.settings.custom_wallpaper = true;
    restarted.enter("123456");
    restarted.done();
    assert_eq!(
        restarted.desktop.settings.wallpaper,
        crate::shell::Wallpaper::Tide
    );
    assert!(restarted.desktop.wallpaper_restored);
    assert!(!restarted.desktop.settings.custom_wallpaper);
    assert!(restarted.desktop.ui.touch);
}

#[test]
fn terminal_keeps_unicode_login_and_historical_root_prompt_separate() {
    let mut r = Rig::new(false);
    r.create("Ирина", "temporary");
    r.desktop.open(AppKind::Terminal, None);
    r.wait(0.7);
    let submit = |r: &mut Rig, cmd: &str| {
        r.input.text = cmd.into();
        r.key(Key::Enter);
    };
    submit(&mut r, "id");
    r.command("su");
    r.enter("temporary");
    r.done();
    submit(&mut r, "whoami");
    r.action(Action::Drop);
    submit(&mut r, "su neverecho");
    let App::Terminal(terminal) = &r.desktop.windows[0].app else {
        panic!()
    };
    assert!(terminal.title().starts_with("Ирина"));
    assert!(
        terminal
            .lines
            .iter()
            .any(|line| line.text == "Ирина@node:~ $ id")
    );
    assert!(
        terminal
            .lines
            .iter()
            .any(|line| line.text == "root@node:~ # whoami")
    );
    assert!(
        terminal
            .lines
            .iter()
            .all(|line| !line.text.contains("neverecho"))
    );
    assert!(
        terminal
            .lines
            .iter()
            .any(|line| line.text == "Ирина@node:~ $ su")
    );
}


#[test]
fn protected_screen_discards_background_audio_and_its_resume_cursor() {
    let mut r = Rig::new(true);
    r.create("mira", "123456");
    let path = "/home/user/source.wav";
    let wav = include_bytes!("../../apps/video/fixtures/spiral.wav");
    r.desktop.sys.write_file(path, wav).unwrap();
    r.desktop.settings.sounds = false;
    r.desktop.settings.mixer.pcm = true;
    r.desktop.audio = Default::default();
    let id = r.desktop.open(AppKind::Video, Some(path));
    r.tick();
    r.desktop.set_minimized(id, true);
    r.tick();
    let playing = |r: &mut Rig| r.desktop.audio.prepare(&mut r.desktop.settings);
    assert!(playing(&mut r));
    assert!(r.desktop.lock_session());
    r.tick();
    assert!(r.desktop.sign_in_active());
    assert!(!playing(&mut r));
    r.wait(2.);
    assert!(!playing(&mut r));
    r.enter("123456");
    r.done();
    assert!(!playing(&mut r));
    r.desktop.close(id);
    r.wait(0.6);
    assert!(!playing(&mut r));
}

#[test]
fn protected_screen_discards_photo_prefix_before_unlock_and_close() {
    let mut r = Rig::new(true);
    r.create("mira", "123456");
    let path = "/home/user/large.ppm";
    let mut image = b"P3\n1 1\n255\n120 84 50\n".to_vec();
    image.resize(3 * 1024 * 1024, b' ');
    r.desktop.sys.write_file(path, &image).unwrap();
    let id = r.desktop.open(AppKind::Photos, Some(path));
    for _ in 0..3 {
        r.tick();
    }
    assert_eq!(r.disk.borrow().photo_offsets.first(), Some(&0));
    assert!(r.desktop.lock_session());
    r.tick();
    assert!(r.desktop.sign_in_active());
    let count = r.disk.borrow().photo_offsets.len();
    for _ in 0..4 {
        r.tick();
    }
    assert_eq!(r.disk.borrow().photo_offsets.len(), count);
    r.enter("123456");
    r.done();
    for _ in 0..3 {
        r.tick();
    }
    assert_eq!(r.disk.borrow().photo_offsets.get(count), Some(&0));
    r.desktop.close(id);
    let count = r.disk.borrow().photo_offsets.len();
    for _ in 0..4 {
        r.tick();
    }
    assert_eq!(r.disk.borrow().photo_offsets.len(), count);
}
// Only this in-memory test identity may produce a visual reference.
// The release renderer never exports a protected surface.
#[path = "../../../../../scripts/fixtures/recording.rs"]
mod lock_fixture;

fn lock_reference(r: &Rig, state: &str) {
    extern crate std;
    let Some(dir) = std::env::var_os("ORBITA_TEST_LOCK_PLAYER") else {
        return;
    };
    let (w, h) = (r.input.width, r.input.height);
    let painter = &r.desktop.ui.p;
    let mut image = vec![0; (w * h) as usize];
    crate::gfx::soft::SoftRenderer::new(w, h).render(
        painter.frame(),
        &painter.fonts.atlas,
        &mut image,
        w as usize,
    );
    let bytes: Vec<u8> = image
        .iter()
        .flat_map(|&pixel| [(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8])
        .collect();
    let path = std::path::Path::new(&dir).join(alloc::format!("lock-{w}-{state}.png"));
    let mut encoder = png::Encoder::new(std::fs::File::create(path).unwrap(), w, h);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&bytes)
        .unwrap();
}

#[test]
fn approved_cover_controls_one_local_track_and_stops_when_entering_credentials() {
    for phone in [true, false] {
        let mut r = Rig::new(phone);
        let secret = if phone {
            "123456"
        } else {
            "Trusted local fixture"
        };
        r.create("Lina", secret);
        assert!(!r.desktop.ui.accounts.lock_media);
        r.action(Action::LockMedia(true));
        assert!(r.desktop.ui.accounts.lock_media);
        let path = "/home/user/recording.mp3";
        r.desktop
            .sys
            .write_file(path, &lock_fixture::chart())
            .unwrap();
        r.desktop.settings.sounds = false;
        r.desktop.settings.mixer.pcm = true;
        r.desktop.audio = Default::default();
        let player = r.desktop.open(AppKind::Video, Some(path));
        for _ in 0..4 {
            r.tick();
        }
        r.desktop.set_minimized(player, true);
        r.tick();
        r.action(Action::Lock);
        r.wait(0.38);
        assert!(r.desktop.accounts.can_present_media(&r.desktop));
        assert!(r.desktop.audio.prepare(&mut r.desktop.settings));
        let view = |r: &Rig| {
            r.desktop.windows.iter().find_map(|w| match &w.app {
                App::Video(v) => v
                    .playback()
                    .map(|p| (p.playing, p.elapsed, p.duration, p.cover.is_some())),
                _ => None,
            })
        };
        assert!(view(&r).unwrap().3);
        lock_reference(&r, "playing");
        let x = r.input.width as f32 * 0.5;
        let y = r.input.height as f32 - if phone { 120. } else { 104. };
        r.click(x, y - 36.);
        assert!(!view(&r).unwrap().0);
        assert!(r.gate().page == Page::Cover);
        assert!(!r.desktop.audio.prepare(&mut r.desktop.settings));
        r.tick();
        r.wait(0.4);
        lock_reference(&r, "paused");
        r.click(x, y - 104.);
        let (_, elapsed, duration, _) = view(&r).unwrap();
        assert!((elapsed / duration - 0.5).abs() < 0.02);
        r.click(x, y - 36.);
        assert!(view(&r).unwrap().0);
        assert!(r.gate().page == Page::Cover);
        r.key(Key::Enter);
        assert!(r.gate().page == Page::Challenge);
        assert!(r.desktop.accounts.locked.is_none());
        assert!(view(&r).is_none());
        assert!(!r.desktop.audio.prepare(&mut r.desktop.settings));
        r.enter(secret);
        r.done();
        assert!(!view(&r).unwrap().0);
        r.action(Action::LockMedia(false));
        assert!(!r.desktop.ui.accounts.lock_media);
    }
}

#[test]
fn lock_cover_rejects_changed_identity_and_suppresses_inactive_or_private_items() {
    let mut r = Rig::new(true);
    r.create("Oleg", "123456");
    r.action(Action::LockMedia(true));
    let path = "/home/user/recording.wav";
    r.desktop
        .sys
        .write_file(path, include_bytes!("../../apps/video/fixtures/spiral.wav"))
        .unwrap();
    let id = r.desktop.open(AppKind::Video, Some(path));
    r.tick();
    r.action(Action::Lock);
    assert!(r.desktop.accounts.can_present_media(&r.desktop));
    r.desktop.settings.redact = true;
    assert!(!r.desktop.accounts.can_present_media(&r.desktop));
    r.desktop.settings.redact = false;
    r.desktop.accounts.gate.as_mut().unwrap().choose = true;
    assert!(!r.desktop.accounts.can_present_media(&r.desktop));
    r.desktop.accounts.gate.as_mut().unwrap().choose = false;
    let original = r.desktop.accounts.current;
    r.desktop.accounts.current = Some(1001);
    assert!(!r.desktop.accounts.can_present_media(&r.desktop));
    r.desktop.accounts.current = original;
    r.desktop.ui.accounts.lock_media = false;
    r.tick();
    assert!(r.desktop.accounts.locked.is_none());
    assert!(!r.desktop.audio.prepare(&mut r.desktop.settings));
    r.enter("123456");
    r.done();
    r.action(Action::LockMedia(true));
    r.action(Action::Lock);
    assert!(
        r.desktop.accounts.locked.is_none(),
        "paused audio cannot start on lock"
    );
    r.desktop.close(id);
}

#[test]
fn protected_screen_always_drops_the_pinned_browser_and_its_global_grant() {
    use crate::apps::App;
    use crate::shell::win_key;
    let mut r = Rig::new(true);
    r.create("mira", "123456");
    r.desktop.settings.look.animations = false;
    r.desktop.settings.sounds = false;
    r.action(Action::LockMedia(true));
    let path = "/home/user/Spiral.mov";
    r.desktop
        .sys
        .write_file(path, include_bytes!("../../apps/video/fixtures/spiral.mov"))
        .unwrap();
    let id = r.desktop.open(AppKind::Browser, Some(path));
    for _ in 0..18 {
        r.tick();
    }
    let read = |r: &Rig| {
        let App::Browser(app) = &r.desktop.windows.iter().find(|w| w.id == id).unwrap().app else {
            panic!()
        };
        (
            app.picture_bounds(),
            app.picture_pinned(win_key(id, 0)),
        )
    };
    r.input.mods = Modifiers {
        ctrl: true,
        shift: true,
        ..Default::default()
    };
    r.mod_key(Key::Char('p'), r.input.mods);
    r.tick();
    let area = read(&r).0.expect("local mini player");
    r.click(area.center().x, area.y + 24.);
    r.tick();
    assert!(read(&r).1);
    r.desktop.set_minimized(id, true);
    r.tick();
    let area = read(&r).0.unwrap();
    r.click(area.x + 24., area.bottom() - 24.);
    assert!(r.desktop.lock_session());
    r.tick();
    assert!(r.desktop.sign_in_active());
    assert_eq!(read(&r), (None, false));
    r.enter("123456");
    r.done();
    assert_eq!(read(&r), (None, false));
}

#[test]
fn builtin_settings_reports_the_resolved_section_once_at_open() {
    let mut rig = Rig::new(false);
    let terminal = rig.desktop.open(AppKind::Terminal, None);
    rig.wait(0.5);
    rig.tick();
    rig.input.text = "open settings language".into();
    rig.key(Key::Enter);
    rig.tick();
    let id = rig.desktop.focused.unwrap();
    assert_ne!(id, terminal);
    rig.wait(0.5);
    assert_eq!(rig.disk.borrow().settings_events, [(id, "language")]);

    let fallback = rig.desktop.open(AppKind::Settings, Some("unknown-page"));
    rig.desktop.mount_workspace(17, "preferences", Some("language")).unwrap();
    assert_eq!(
        rig.disk.borrow().settings_events,
        [(id, "language"), (fallback, "appearance")]
    );
}

#[test]
fn builtin_terminal_lifecycle_excludes_program_windows_and_denied_launches() {
    let mut rig = Rig::new(true);
    rig.desktop.open(AppKind::Terminal, None);
    rig.wait(0.5);
    assert!(rig.disk.borrow().terminal_events.is_empty());

    let mut rig = Rig::new(false);
    let id = rig.desktop.open(AppKind::Terminal, None);
    rig.wait(0.5);
    let package = rig.desktop.mount_workspace(17, "terminal", None).unwrap();
    rig.desktop.close(package);
    rig.wait(0.5);
    rig.desktop.set_minimized(id, true);
    rig.desktop.set_minimized(id, false);
    rig.desktop.close(id);
    rig.desktop.close(id);
    assert_eq!(rig.disk.borrow().terminal_events, [(id, true)]);
    rig.wait(0.5);
    rig.wait(0.5);
    assert_eq!(rig.disk.borrow().terminal_events, [(id, true), (id, false)]);
}
