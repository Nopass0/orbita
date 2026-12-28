#![cfg(feature = "wizard")]
mod common;
use common::*;
use orbita_abi::appearance::{Language, Snapshot, Theme};
use orbita_fs::{
    diskfs::{OrbitaDiskFs, SectorDevice},
    fat::FatVolume,
    provision::{DATA_START, Layout, MIB, MIN_DATA_MIB},
};
use orbita_setup::{
    Error, Volume,
    install::{self, Device, Phase, Proposal, Target},
    payload::Role,
    settings::Preferences,
    wizard::{Command, Item, Key, Page, Wizard},
};
use orbita_ui::{
    input::layout_shortcut::{KeyboardLayout, LayoutPreference},
    shell::{Settings, profile},
};

fn target() -> Target {
    let path = [
        2, 1, 12, 0, 0xd0, 0x41, 3, 10, 0, 0, 0, 0, 1, 1, 6, 0, 2, 31, 3, 0x12, 10, 0, 5, 0, 255,
        255, 0, 0, 127, 255, 4, 0,
    ];
    Target::direct(42, 7, &path, u64::from(140 * MIB)).unwrap()
}
struct Media {
    io: Sparse,
    id: Option<Target>,
    silent_swap_at: Option<u32>,
    controller_lost: bool,
    read_to: u32,
}
impl Default for Media {
    fn default() -> Self {
        Self {
            io: Sparse::default(),
            id: Some(target()),
            silent_swap_at: None,
            controller_lost: false,
            read_to: 0,
        }
    }
}
impl SectorDevice for Media {
    fn read_sector(&mut self, i: u32, b: &mut [u8; 512]) -> bool {
        if Some(i) == self.silent_swap_at {
            self.id.as_mut().unwrap().generation += 1;
        }
        self.read_to = i;
        self.io.read_sector(i, b)
    }
    fn write_sector(&mut self, i: u32, b: &[u8; 512]) -> bool {
        assert!(i < target().sectors);
        self.io.write_sector(i, b)
    }
}
impl Volume for Media {
    fn flush(&mut self) -> bool {
        self.io.flush()
    }
}
impl Device for Media {
    fn current(&self) -> Option<Target> {
        self.id
    }
    fn writable_target(&self) -> Option<Target> {
        assert_eq!(self.read_to, target().sectors - 1);
        assert_eq!(self.io.writes, 0);
        self.id.filter(|_| !self.controller_lost)
    }
}

fn enter(w: &mut Wizard, s: &str) {
    for c in s.chars() {
        assert!(matches!(w.key(Key::Char(c)), Command::Stay))
    }
}
fn begin() -> Wizard {
    let mut w = Wizard::default();
    assert!(matches!(w.activate(Item::Setup), Command::Stay));
    assert_eq!(w.page(), Page::Locale);
    w.activate(Item::Language);
    w.activate(Item::Keyboard);
    w.activate(Item::Motion);
    w.activate(Item::Theme);
    w.activate(Item::Zone);
    enter(&mut w, "Asia/Kathmandu");
    w.key(Key::Enter);
    w.key(Key::Enter);
    assert_eq!(w.preferences().region.unwrap().name(), "Asia/Kathmandu");
    w.activate(Item::Next);
    assert_eq!(w.page(), Page::Network);
    w.activate(Item::Ethernet);
    assert!(matches!(w.key(Key::Enter), Command::Enumerate));
    w.disks(vec![target()]);
    assert!(matches!(w.activate(Item::Next), Command::Stay));
    assert_eq!(w.page(), Page::Disk);
    w.activate(Item::Drive(0));
    w.activate(Item::Next);
    enter(&mut w, "31");
    w.key(Key::Enter);
    assert_eq!(w.page(), Page::Partitions);
    w.key(Key::Backspace);
    enter(&mut w, "2");
    w.key(Key::Enter);
    assert_eq!(w.page(), Page::Owner);
    w
}
#[test]
fn default_demo_stale_pointer_and_ambiguous_paths_never_consent() {
    let mut w = Wizard::default();
    assert!(matches!(w.key(Key::Enter), Command::Demo));
    assert!(matches!(w.activate(Item::Next), Command::Stay));
    w.disks(vec![target()]);
    assert!(matches!(w.activate(Item::Drive(0)), Command::Stay));
    assert_eq!(w.page(), Page::Home);
    assert!(matches!(w.key(Key::Esc), Command::Exit));
    w.activate(Item::Setup);
    w.key(Key::Enter);
    w.key(Key::Enter);
    w.disks(vec![
        target(),
        Target {
            handle: 99,
            ..target()
        },
    ]);
    assert!(!w.controls().contains(&Item::Drive(0)));
    assert!(matches!(w.activate(Item::Next), Command::Stay));
    for _ in 0..24 {
        assert!(!matches!(w.key(Key::Enter), Command::Install(_)))
    }
}

#[test]
fn back_unsets_pin_and_a_bad_code_never_issues_a_permit() {
    let mut w = begin();
    enter(&mut w, "root");
    w.key(Key::Enter);
    enter(&mut w, "123456");
    w.key(Key::Enter);
    enter(&mut w, "123457");
    assert!(matches!(w.key(Key::Enter), Command::Stay));
    assert_eq!(w.focus(), Item::Name);
    enter(&mut w, "x");
    w.activate(Item::Next);
    assert_eq!(w.focus(), Item::Repeat);
    w.key(Key::Backspace);
    enter(&mut w, "6");
    assert!(matches!(w.key(Key::Enter), Command::Propose));
    assert_eq!(w.propose([0; 16]), Err(Error::Entropy));
    w.propose(ID).unwrap();
    assert_eq!(w.page(), Page::Review);
    assert!(matches!(w.key(Key::Enter), Command::Stay));
    enter(&mut w, "00");
    assert!(matches!(w.key(Key::Enter), Command::Stay));
    w.key(Key::Esc);
    w.key(Key::Esc);
    assert_eq!(w.page(), Page::Owner);
    assert!(w.proposal().is_none());
    assert_eq!((w.masked_len(true), w.masked_len(false)), (0, 0));
}

#[test]
fn blank_install_uses_confirmed_port_and_survives_cold_remount() {
    let mut w = begin();
    enter(&mut w, "first");
    w.key(Key::Enter);
    enter(&mut w, "123456");
    w.key(Key::Enter);
    enter(&mut w, "123456");
    assert!(matches!(w.key(Key::Enter), Command::Propose));
    w.propose(ID).unwrap();
    let proposal = w.proposal().unwrap();
    let area = proposal.layout().data().unwrap();
    assert_eq!(area.sectors(), MIN_DATA_MIB * MIB);
    w.key(Key::Enter);
    enter(&mut w, proposal.digits());
    let Command::Install(permit) = w.key(Key::Enter) else {
        panic!("permit")
    };
    w.complete();
    assert_eq!(w.page(), Page::Working);
    let records = w.records([77; 16]).unwrap();
    assert_eq!(w.masked_len(false), 0);
    let kernel = pe(7003, 19);
    let system = manifest(&pe(550, 17), &kernel)
        .check(Role::System, &kernel)
        .unwrap();
    let mut media = Media::default();
    let mut steps = Vec::new();
    install::install(&mut media, permit, &system, &records, |p| {
        steps.push(p);
        w.progress(p);
        p.phase == Phase::Scan // cancellation after first write is ignored
    })
    .unwrap();
    w.complete();
    assert_eq!(w.page(), Page::Complete);
    assert!(matches!(w.key(Key::Enter), Command::Reboot));
    assert_eq!(steps.first().unwrap().phase, Phase::Scan);
    assert_eq!(steps.last().unwrap().phase, Phase::Done);
    assert!(
        steps
            .windows(2)
            .all(|pair| pair[0].phase != pair[1].phase || pair[0].amount <= pair[1].amount)
    );
    let layout = Layout::installed(
        &mut media,
        target().sectors.into(),
        proposal.layout().esp_guid(),
    )
    .unwrap();
    assert_eq!(layout, proposal.layout());
    assert!(
        media
            .io
            .data
            .keys()
            .all(|i| *i < DATA_START + area.sectors() || *i >= target().sectors - 33)
    );
    let mut esp = layout.esp().view(&mut media);
    let mut fat = FatVolume::mount(&mut esp).unwrap();
    assert_eq!(fat.read_file("/EFI/BOOT/BOOTX64.EFI").unwrap(), kernel);
    assert_eq!(fat.read_file("/ORBITA.NET").unwrap(), b"1");
    assert!(fat.read_file("/DEMO.EFI").is_err());
    let mut d = area.view(&mut media);
    let fs = OrbitaDiskFs::mount_for_device(&mut d, area.sectors().into()).unwrap();
    let mut get = |file| fs.read_file(&mut d, file).unwrap();
    let account = get("/.orbita-accounts.dat");
    assert!(account.starts_with(b"OBAC"));
    assert!(!account.windows(6).any(|x| x == b"123456"));
    let layout = LayoutPreference::decode(&get("/etc/orbita-keyboard-layout.dat")).unwrap();
    assert_eq!(layout.layout, KeyboardLayout::Russian);
    let mut s = Settings::default();
    assert!(profile::restore(&mut s, &get("/etc/orbita-desktop.dat")));
    assert!(!s.look.animations);
    assert_eq!(s.region.unwrap().name(), "Asia/Kathmandu");
    let bits = u64::from_le_bytes(get("/etc/orbita-appearance.dat").try_into().unwrap());
    let saved = Snapshot::decode(bits).unwrap().appearance;
    assert_eq!(saved.theme, Theme::Dark);
    assert_eq!(saved.language, Language::English);
}
#[test]
fn unchanged_media_without_a_supported_controller_after_scan_gets_no_writes() {
    let records = Preferences::default()
        .provision("first", "123456", true, [42; 16])
        .unwrap();
    let kernel = pe(558, 7);
    let system = manifest(&pe(522, 3), &kernel)
        .check(Role::System, &kernel)
        .unwrap();
    let plan = Proposal::new(target(), 32, ID).unwrap();
    let mut media = Media {
        controller_lost: true,
        ..Media::default()
    };
    let result = install::install(
        &mut media,
        plan.confirm(plan.digits()).unwrap(),
        &system,
        &records,
        |_| true,
    );
    assert_eq!(result, Err(Error::Changed));
    assert_eq!(media.current(), Some(target()));
    assert_eq!(media.read_to, target().sectors - 1);
    assert_eq!((media.io.writes, media.io.flushes), (0, 0));
}

#[test]
fn refuse_any_data_read_error_late_cancellation_changed_media_or_demo_before_first_write() {
    let records = Preferences::default()
        .provision("first", "123456", true, [42; 16])
        .unwrap();
    let demo = pe(522, 3);
    let kernel = pe(558, 7);
    let expected = manifest(&demo, &kernel);
    let p = Proposal::new(target(), 32, ID).unwrap();
    let run = |mut media: Media, err: Error, stop: u16, role: Role| {
        let valid = expected
            .check(role, if role == Role::Demo { &demo } else { &kernel })
            .unwrap();
        let res = install::install(
            &mut media,
            p.confirm(p.digits()).unwrap(),
            &valid,
            &records,
            |step| step.amount < stop,
        );
        assert_eq!(res, Err(err));
        assert_eq!(media.io.writes, 0);
        assert_eq!(media.io.flushes, 0);
    };
    for (at, byte) in [
        (0, 510),
        (7 * MIB + 5, 33),
        (DATA_START + 1, 0),
        (target().sectors - 1, 511),
    ] {
        let mut disk = Media::default();
        disk.io.data.entry(at).or_insert([0; 512])[byte] = 1;
        run(disk, Error::Occupied, 1001, Role::System);
    }
    let mut err = Media::default();
    err.io.read_fail = Some(1089);
    run(err, Error::Read, 1001, Role::System);
    run(
        Media {
            id: None,
            ..Media::default()
        },
        Error::Changed,
        1001,
        Role::System,
    );
    run(
        Media {
            silent_swap_at: Some(2024),
            ..Media::default()
        },
        Error::Changed,
        1001,
        Role::System,
    );
    run(Media::default(), Error::Cancelled, 1000, Role::System);
    run(Media::default(), Error::Payload, 1001, Role::Demo);
}
