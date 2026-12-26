//! Keyboard and pointer controller. Opening the welcome page and choosing
//! demo have no disk-enumeration side effect. Sensitive buffers are bounded
//! and erased on back, cancellation and hand-off.
mod edit;
mod input;
use crate::{
    Error, Result,
    install::{Permit, Phase, Progress, Proposal, Target},
    settings::{Preferences, Records},
};
use alloc::{string::String, vec::Vec};
use orbita_abi::appearance::{Language, Theme};
use orbita_ui::{
    input::layout_shortcut::KeyboardLayout,
    shell::{accounts, timezone::Region},
};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

/// Visible pages. Working and Complete have no path back to a previous
/// confirmation. A retry requires repeating the review on a blank disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Boot or install.
    Home,
    /// Language, time zone, initial keyboard and appearance.
    Locale,
    /// Scroll or filter the full IANA list.
    Zone,
    /// Explicit offline or supported Ethernet.
    Network,
    /// No implicit selection.
    Disk,
    /// Adjust space used by the data partition.
    Partitions,
    /// Administrator, PIN or password and confirmation.
    Owner,
    /// Read-only overview.
    Review,
    /// A new challenge for this installation.
    Confirm,
    /// Reading the selected RAM-only image. No disk operation is offered.
    Booting,
    /// Only scanning can be cancelled.
    Working,
    /// Remove the USB drive before rebooting.
    Complete,
    /// No automatic retry.
    Failure,
}

/// Stable semantic controls for focus, pointer hit testing and accessibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Item {
    Demo,
    Setup,
    Language,
    Zone,
    Keyboard,
    Theme,
    Search,
    Location(usize),
    Offline,
    Ethernet,
    Drive(usize),
    Refresh,
    Less,
    Size,
    More,
    Name,
    Kind,
    Secret,
    Repeat,
    Digits,
    Next,
    Back,
    Reboot,
    Contrast,
    Motion,
}

/// Input from the firmware, including a small set of accessibility keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Key {
    Enter,
    Esc,
    Space,
    Up,
    Down,
    Left,
    Right,
    Tab,
    Backspace,
    Char(char),
    PageUp,
    PageDown,
    Language,
    Contrast,
    Motion,
}

/// Only these transitions may ask the firmware to do work.
pub enum Command {
    /// Redraw only.
    Stay,
    /// Read and launch the isolated Live kernel.
    Demo,
    /// Refresh supported disk identities without reading their contents.
    Enumerate,
    /// Request a fresh random GUID before showing the plan.
    Propose,
    /// Consent accepted. No implicit transition here from Review.
    Install(Permit),
    /// Return to firmware.
    Exit,
    /// The user has removed the USB drive and requested restart.
    Reboot,
}

/// Validation errors shown inline without throwing away the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hint {
    MissingDisk,
    Size,
    Name,
    Secret,
    Mismatch,
    TooLong,
    Code,
}

/// All state is local to one firmware launch.
pub struct Wizard {
    /// Volatile firmware input diagnostics, excluded from installation records.
    pub input: crate::pointer::devices::Report,
    pub(crate) page: Page,
    pub(crate) focus: Item,
    pub(crate) prefs: Preferences,
    pub(crate) contrast: bool,
    pub(crate) hint: Option<Hint>,
    pub(crate) error: Option<Error>,
    pub(crate) loaded: u16,
    pub(crate) progress: Option<Progress>,
    pub(crate) targets: Vec<Target>,
    pub(crate) target: Option<Target>,
    pub(crate) data: String,
    pub(crate) name: String,
    pub(crate) pin: bool,
    secrets: [Zeroizing<String>; 2],
    pub(crate) plan: Option<Proposal>,
    pub(crate) code: String,
    pub(crate) filter: String,
    pub(crate) zones: Vec<Region>,
    pub(crate) offset: usize,
    pub(crate) touched: bool,
    pub(crate) writing: bool,
}
impl Default for Wizard {
    fn default() -> Self {
        Self {
            input: Default::default(),
            page: Page::Home,
            focus: Item::Demo,
            prefs: Preferences::default(),
            contrast: false,
            hint: None,
            error: None,
            loaded: 0,
            progress: None,
            targets: Vec::new(),
            target: None,
            data: String::new(),
            name: String::new(),
            pin: true,
            secrets: [
                Zeroizing::new(String::with_capacity(128)),
                Zeroizing::new(String::with_capacity(128)),
            ],
            plan: None,
            code: String::new(),
            filter: String::new(),
            zones: Vec::new(),
            offset: 0,
            touched: false,
            writing: false,
        }
    }
}
impl Wizard {
    /// Current page.
    pub fn page(&self) -> Page {
        self.page
    }
    /// Keyboard selection.
    pub fn focus(&self) -> Item {
        self.focus
    }
    /// Persistable settings.
    pub fn preferences(&self) -> Preferences {
        self.prefs
    }
    /// Read-only review or confirmation plan, never a write permit.
    pub fn proposal(&self) -> Option<Proposal> {
        self.plan
    }
    /// Number of masked characters for drawing. Never returns the text.
    pub fn masked_len(&self, repeat: bool) -> usize {
        self.secrets[usize::from(repeat)].chars().count()
    }

    fn clear_private(&mut self) {
        for s in self.secrets.iter_mut() {
            s.zeroize();
        }
        self.code.clear();
        self.plan = None;
    }
    fn show(&mut self, page: Page, focus: Item) {
        self.page = page;
        self.focus = focus;
        self.touched = false;
        self.hint = None;
        self.offset = 0;
    }
    /// Retry and cancellation start at the safe option, with no disk retained.
    pub fn home(&mut self) {
        self.clear_private();
        self.name.clear();
        self.data.clear();
        self.target = None;
        self.targets.clear();
        self.progress = None;
        self.error = None;
        self.writing = false;
        self.show(Page::Home, Item::Demo);
    }
    /// Update candidates only in the explicit disk selection step.
    pub fn disks(&mut self, mut disks: Vec<Target>) {
        if self.page != Page::Disk {
            return;
        }
        disks.sort_unstable_by_key(|t| (t.sata.device, t.sata.function, t.sata.port));
        // Never offer an ambiguous physical address twice.
        let mut i = 0;
        while i < disks.len() {
            let n = disks[i..]
                .iter()
                .take_while(|x| x.sata == disks[i].sata)
                .count();
            if n > 1 {
                disks.drain(i..i + n);
            } else {
                i += 1
            }
        }
        disks.truncate(32);
        self.targets = disks;
        self.target = None;
        self.data.clear();
        self.offset = 0;
        self.focus = if self.targets.is_empty() {
            Item::Refresh
        } else {
            Item::Drive(0)
        };
    }
    /// Create the exact review using 128 bits from firmware entropy.
    pub fn propose(&mut self, mut random: [u8; 16]) -> Result<()> {
        if self.page != Page::Owner || !self.ready_owner() {
            return Err(Error::Profile);
        }
        if random == [0; 16] {
            return Err(Error::Entropy);
        }
        random[7] = (random[7] & 15) | 64;
        random[8] = (random[8] & 63) | 128;
        let target = self.target.ok_or(Error::Unsupported)?;
        let size = self.size().ok_or(Error::Capacity)?;
        self.plan = Some(Proposal::new(target, size, random)?);
        self.show(Page::Review, Item::Next);
        Ok(())
    }
    /// Report actual bytes read from the boot medium in thousandths.
    pub fn demo_progress(&mut self, loaded: u16) {
        if matches!(self.page, Page::Home | Page::Booting) && self.focus == Item::Demo {
            self.page = Page::Booting;
            self.loaded = loaded.min(1000);
        }
    }
    /// Render progress only after explicit confirmation. The installation
    /// implementation supplies the measured fraction for the current phase.
    pub fn progress(&mut self, step: Progress) {
        if self.page == Page::Working {
            self.writing |= step.phase != Phase::Scan;
            self.progress = Some(step);
        }
    }
    /// Materialize account credentials once. Erase both edit buffers on failure too.
    pub fn records(&mut self, salt: [u8; 16]) -> Result<Records> {
        if self.page != Page::Working || !self.ready_owner() {
            return Err(Error::Profile);
        }
        let result = self
            .prefs
            .provision(&self.name, &self.secrets[0], self.pin, salt);
        self.clear_private();
        result
    }
    /// Finish only after the publisher's final verification.
    pub fn complete(&mut self) {
        if self.page == Page::Working
            && self.progress
                == Some(Progress {
                    phase: Phase::Done,
                    amount: 1000,
                })
        {
            self.clear_private();
            self.show(Page::Complete, Item::Reboot)
        }
    }
    /// Acknowledge an I/O failure, never offer to erase nonempty media.
    pub fn fail(&mut self, error: Error) {
        self.clear_private();
        self.error = Some(error);
        self.show(Page::Failure, Item::Back);
    }
}
