use super::*;
use alloc::string::ToString;
use orbita_fs::provision::Layout;

impl Wizard {
    /// Number of visible choices in scrollable, bounded lists.
    pub const VISIBLE: usize = 4;

    /// Only controls on this page are eligible. A click arriving after
    /// a navigation cannot select an invisible disk or confirm writing.
    pub fn controls(&self) -> Vec<Item> {
        use Item::*;
        let mut items = Vec::with_capacity(9);
        include!(concat!(env!("OUT_DIR"), "/controls.rs"));
        items
    }
    fn choose(&mut self, item: Item) {
        if self.focus != item {
            self.touched = false;
            self.focus = item;
        }
        self.hint = None;
    }
    /// Scroll a page of time zones or targets without selecting anything.
    pub fn scroll(&mut self, by: isize) {
        let (len, make): (usize, fn(usize) -> Item) = match self.page {
            Page::Zone => (self.zones.len(), Item::Location),
            Page::Disk => (self.targets.len(), Item::Drive),
            _ => return,
        };
        if len == 0 {
            return;
        }
        self.offset = self
            .offset
            .saturating_add_signed(by)
            .min(len.saturating_sub(Self::VISIBLE));
        self.choose(make(self.offset));
    }

    fn cycle(&mut self, reverse: bool) {
        match self.focus {
            Item::Drive(i) | Item::Location(i) => {
                let (len, make): (usize, fn(usize) -> Item) = if self.page == Page::Disk {
                    (self.targets.len(), Item::Drive)
                } else {
                    (self.zones.len(), Item::Location)
                };
                if !reverse && i + 1 < len && i + 1 == self.offset + Self::VISIBLE {
                    self.offset += 1;
                    self.choose(make(i + 1));
                    return;
                }
                if reverse && i > 0 && i == self.offset {
                    self.offset -= 1;
                    self.choose(make(i - 1));
                    return;
                }
            }
            _ => {}
        }
        let items = self.controls();
        if !items.is_empty() {
            let i = items.iter().position(|v| *v == self.focus).unwrap_or(0);
            self.choose(items[(i + if reverse { items.len() - 1 } else { 1 }) % items.len()]);
        }
    }
    /// Escape cancels an unfinished review. It cannot interrupt a write.
    fn back(&mut self) -> Command {
        use Page::*;
        match self.page {
            Home => return Command::Exit,
            Locale | Failure => self.home(),
            Zone => self.show(Locale, Item::Zone),
            Network => self.show(Locale, Item::Next),
            Disk => {
                self.targets.clear();
                self.target = None;
                self.show(Network, Item::Next)
            }
            Partitions => self.show(Disk, Item::Next),
            Owner => {
                self.clear_private();
                self.show(Partitions, Item::Size)
            }
            Review => {
                self.clear_private();
                self.show(Owner, Item::Secret)
            }
            Confirm => {
                self.code.clear();
                self.show(Review, Item::Back)
            }
            Working | Complete | Booting => {}
        }
        Command::Stay
    }
    fn next(&mut self) -> Command {
        match self.page {
            Page::Locale => self.show(Page::Network, Item::Next),
            Page::Network => {
                self.show(Page::Disk, Item::Refresh);
                return Command::Enumerate;
            }
            Page::Disk => {
                if let Some(t) = self.target {
                    if self.size().is_none() {
                        self.data = Layout::max_data_mib(t.sectors).min(8192).to_string()
                    }
                    self.show(Page::Partitions, Item::Size)
                } else {
                    self.hint = Some(Hint::MissingDisk)
                }
            }
            Page::Partitions => {
                if self.size().is_some() {
                    self.show(Page::Owner, Item::Name)
                } else {
                    self.hint = Some(Hint::Size);
                    self.focus = Item::Size
                }
            }
            Page::Owner => {
                if self.ready_owner() {
                    return Command::Propose;
                }
            }
            Page::Review => {
                self.code.clear();
                self.show(Page::Confirm, Item::Digits);
            }
            Page::Confirm => {
                if let Some(permit) = self.plan.and_then(|plan| plan.confirm(&self.code)) {
                    self.code.clear();
                    self.show(Page::Working, Item::Next);
                    return Command::Install(permit);
                }
                self.code.clear();
                self.hint = Some(Hint::Code);
                self.focus = Item::Digits;
            }
            _ => {}
        }
        Command::Stay
    }
    /// Click activation, also used for keyboard actions.
    pub fn activate(&mut self, item: Item) -> Command {
        if matches!(self.page, Page::Working | Page::Booting) {
            return Command::Stay;
        }
        match item {
            Item::Language => {
                self.prefs.language = match self.prefs.language {
                    Language::Russian => Language::English,
                    Language::English => Language::Russian,
                };
                return Command::Stay;
            }
            Item::Motion => {
                self.prefs.reduce_motion = !self.prefs.reduce_motion;
                return Command::Stay;
            }
            Item::Contrast => {
                self.contrast = !self.contrast;
                return Command::Stay;
            }
            _ => {}
        }
        if !self.controls().contains(&item) {
            return Command::Stay;
        }
        self.choose(item);
        match item {
            Item::Demo => return Command::Demo,
            Item::Setup => self.show(Page::Locale, Item::Next),
            Item::Zone => {
                self.filter.clear();
                self.zones();
                let current = self
                    .zones
                    .iter()
                    .position(|x| Some(*x) == self.prefs.region)
                    .unwrap_or(0);
                self.show(Page::Zone, Item::Search);
                self.offset = current
                    .saturating_sub(1)
                    .min(self.zones.len().saturating_sub(Self::VISIBLE));
            }
            Item::Location(i) => {
                self.prefs.region = Some(self.zones[i]);
                self.show(Page::Locale, Item::Zone);
            }
            Item::Keyboard => {
                self.prefs.keyboard = match self.prefs.keyboard {
                    KeyboardLayout::English => KeyboardLayout::Russian,
                    KeyboardLayout::Russian => KeyboardLayout::English,
                }
            }
            Item::Theme => {
                self.prefs.theme = match self.prefs.theme {
                    Theme::Light => Theme::Dark,
                    Theme::Dark => Theme::Light,
                }
            }
            Item::Offline | Item::Ethernet => {
                self.prefs.ethernet = item == Item::Ethernet;
                self.focus = Item::Next;
            }
            Item::Drive(i) => {
                let target = self.targets[i];
                if self.target != Some(target) {
                    self.data.clear()
                }
                self.target = Some(target);
                self.focus = Item::Next;
            }
            Item::Refresh => {
                self.disks(Vec::new());
                return Command::Enumerate;
            }
            Item::Less | Item::More => self.adjust(item == Item::More),
            Item::Kind => {
                self.clear_private();
                self.pin = !self.pin;
                self.focus = Item::Secret;
            }
            Item::Next => return self.next(),
            Item::Back => return self.back(),
            Item::Reboot => return Command::Reboot,
            _ => {}
        }
        Command::Stay
    }
    /// Handle one key. Holding a key on the safe default cannot install.
    pub fn key(&mut self, key: Key) -> Command {
        if matches!(self.page, Page::Working | Page::Booting) {
            return Command::Stay;
        }
        match key {
            Key::Esc => return self.back(),
            Key::Backspace => self.edit(None),
            Key::Char(c) => self.edit(Some(c)),
            Key::Space if matches!(self.focus, Item::Secret | Item::Repeat) && !self.pin => {
                self.edit(Some(' '))
            }
            Key::Space => return self.activate(self.focus),
            Key::Enter => match self.focus {
                Item::Name => self.choose(Item::Secret),
                Item::Secret => self.choose(Item::Repeat),
                Item::Repeat | Item::Size | Item::Digits => return self.next(),
                Item::Search => {
                    if !self.zones.is_empty() {
                        self.choose(Item::Location(self.offset))
                    }
                }
                item => return self.activate(item),
            },
            Key::Left | Key::Right if self.focus == Item::Size => self.adjust(key == Key::Right),
            Key::Up | Key::Left => self.cycle(true),
            Key::Tab | Key::Right | Key::Down => self.cycle(false),
            Key::PageUp => self.scroll(-(Self::VISIBLE as isize)),
            Key::PageDown => self.scroll(Self::VISIBLE as isize),
            Key::Language => return self.activate(Item::Language),
            Key::Contrast => return self.activate(Item::Contrast),
            Key::Motion => return self.activate(Item::Motion),
        }
        Command::Stay
    }
}
