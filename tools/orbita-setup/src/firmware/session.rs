//! Translate input to wizard commands. Idle sessions block on firmware
//! events. A fresh pointer-down is required to activate the next page.
use super::*;
use display::Display;
use input::{Clock, Input, Point};

struct Session {
    wizard: Wizard,
    view: Display,
    input: Input,
    clock: Clock,
    cursor: Option<(usize, usize)>,
    hover: Option<Item>,
    pressed: Option<Item>,
    down: bool,
    next_frame: u64,
    #[cfg(feature = "trace")]
    frames: Frames,
}

pub(super) fn run(failed: bool) -> Result<Leave> {
    let view = Display::open()?;
    let input = Input::new(view.width, view.height);
    let mut app = Session {
        view,
        input,
        clock: Clock::new(),
        cursor: None,
        hover: None,
        pressed: None,
        down: false,
        wizard: Wizard::default(),
        next_frame: 0,
        #[cfg(feature = "trace")]
        frames: Frames::default(),
    };
    if failed {
        app.wizard.fail(Error::Payload)
    }
    app.render(Change::Immediate)?;
    loop {
        if let Some(key) = input::key() {
            let previous = app.wizard.page();
            app.hover = None;
            app.pressed = None;
            app.cursor = None;
            let intent = app.wizard.key(key);
            let edit = matches!(key, Key::Char(_) | Key::Space | Key::Backspace);
            if let Some(exit) = app.dispatch(intent, previous, edit)? {
                return Ok(exit);
            }
        } else if let Some(point) = app.input.read() {
            if let Some(exit) = app.pointer(point)? {
                return Ok(exit);
            }
        } else {
            let wait = app
                .view
                .screen
                .moving()
                .then(|| app.next_frame.saturating_sub(app.clock.now()));
            app.input.wait(wait);
        }
        if app.view.screen.moving() && app.clock.now() >= app.next_frame {
            app.frame()?;
        }
    }
}

impl Session {
    fn pointer(&mut self, point: Point) -> Result<Option<Leave>> {
        let previous = self.wizard.page();
        let old = (self.hover, self.pressed);
        let moved = self.cursor != Some((point.x, point.y));
        self.cursor = Some((point.x, point.y));
        let target = self.view.screen.hit(point.x, point.y);
        self.hover = target;
        if point.down && !self.down {
            self.pressed = target
        }
        let released = !point.down && self.down;
        self.down = point.down;
        if released
            && let Some(item) = self.pressed.take()
            && Some(item) == target
        {
            let intent = self.wizard.activate(item);
            return self.dispatch(intent, previous, false);
        }
        if point.wheel != 0 && matches!(previous, Page::Disk | Page::Zone) {
            self.pressed = None;
            self.wizard.scroll(point.wheel);
            self.render(Change::Immediate)?;
        } else if old != (self.hover, self.pressed) {
            self.render(Change::Focus)?;
        } else if moved {
            self.view.present(self.cursor, false)?;
        }
        Ok(None)
    }

    fn dispatch(&mut self, intent: Command, previous: Page, edit: bool) -> Result<Option<Leave>> {
        let result = match intent {
            Command::Exit => return Ok(Some(Leave::Exit)),
            Command::Reboot => return Ok(Some(Leave::Reboot)),
            Command::Stay => Ok(()),
            Command::Enumerate => {
                let targets = disk::enumerate();
                trace!("eligible drives={}", targets.len());
                self.wizard.disks(targets);
                Ok(())
            }
            Command::Propose => random::fresh().and_then(|nonce| self.wizard.propose(nonce)),
            Command::Demo => match self.demo() {
                Ok(image) => return Ok(Some(Leave::Start(image))),
                Err(error) => Err(error),
            },
            Command::Install(permit) => self.install(permit),
        };
        if let Err(error) = result {
            trace!("operation stopped {error:?}");
            self.wizard.fail(error)
        }
        let page = self.wizard.page();
        let change = if page != previous {
            self.hover = None;
            self.pressed = None;
            if (page as usize) < (previous as usize) {
                Change::Back
            } else {
                Change::Forward
            }
        } else if edit {
            Change::Immediate
        } else {
            Change::Focus
        };
        self.render(change)?;
        Ok(None)
    }

    fn demo(&mut self) -> Result<Handle> {
        self.pressed = None;
        self.hover = None;
        self.wizard.demo_progress(0);
        self.render(Change::Immediate)?;
        let mut last = self.clock.now();
        images::demo(|n| {
            let now = self.clock.now();
            if n == 1000 || now.saturating_sub(last) >= 66_000 {
                self.wizard.demo_progress(n);
                let _ = self.render(Change::Immediate);
                last = self.clock.now();
            }
        })
    }
    fn install(&mut self, permit: Permit) -> Result<()> {
        self.pressed = None;
        self.hover = None;
        self.render(Change::Immediate)?;
        let plan = self.wizard.proposal().ok_or(Error::Changed)?;
        let payload = images::read(Role::System, |_| {})?;
        let system = images::IMAGES.check(Role::System, &payload)?;
        let records = self.wizard.records(random::fresh()?)?;
        let mut disk = disk::Disk::bind(plan.target())?;
        let mut stage = None;
        let mut last = 0;
        install::install(&mut disk, permit, &system, &records, |progress| {
            let changed = stage != Some(progress.phase);
            self.wizard.progress(progress);
            if changed {
                trace!("phase {:?}", progress.phase);
                stage = Some(progress.phase);
            }
            let now = self.clock.now();
            if changed || now.saturating_sub(last) >= 125_000 {
                let display = self.render(Change::Immediate);
                if display.is_err() && progress.phase == Phase::Scan {
                    return false;
                }
                last = self.clock.now();
            }
            // Once writing starts finish verification even if display or
            // input is lost. Discard keystrokes queued during installation.
            !(input::key() == Some(Key::Esc) && progress.phase == Phase::Scan)
        })?;
        self.wizard.complete();
        Ok(())
    }
    fn render(&mut self, change: Change) -> Result<()> {
        let start = self.clock.now();
        self.view
            .screen
            .update(&self.wizard, self.hover, self.pressed, change);
        if self.view.screen.moving() {
            #[cfg(feature = "trace")]
            {
                self.frames = Frames::default();
            }
            self.frame()?;
        } else {
            self.view.present(self.cursor, true)?;
        }
        let _ = start;
        trace!(
            "view {:?} {:?} prepare_us={}",
            self.wizard.page(),
            self.wizard.focus(),
            self.clock.now().saturating_sub(start)
        );
        Ok(())
    }
    fn frame(&mut self) -> Result<()> {
        let now = self.clock.now();
        self.view.screen.advance(now);
        self.view.present(self.cursor, true)?;
        self.next_frame = now.saturating_add(16_666);
        #[cfg(feature = "trace")]
        self.frames
            .record(self.clock.now(), !self.view.screen.moving());
        Ok(())
    }
}

#[cfg(feature = "trace")]
#[derive(Default)]
struct Frames {
    n: usize,
    times: [u64; 32],
}
#[cfg(feature = "trace")]
impl Frames {
    fn record(&mut self, now: u64, last: bool) {
        if let Some(t) = self.times.get_mut(self.n) {
            *t = now;
            self.n += 1
        }
        if last {
            let start = self.times[0];
            for t in &mut self.times[..self.n] {
                *t = t.saturating_sub(start)
            }
            trace!("present_us={:?}", &self.times[..self.n]);
        }
    }
}
