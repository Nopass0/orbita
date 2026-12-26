//! Repaint the real wizard with a simulated drive and no hardware access.
//! All outputs must be new files, under a new directory.
use orbita_fs::provision::MIB;
use orbita_setup::{
    Error,
    install::{Phase, Progress, Target},
    ui::{Change, Screen},
    wizard::{Command, Item, Key, Wizard},
};
use std::{env, fs, io::Write, path::PathBuf, time::Instant};

fn main() {
    let mut args = env::args().skip(1);
    let folder = PathBuf::from(
        args.next()
            .expect("preview NEW_DIR [width height] [motion]"),
    );
    let width: usize = args.next().map_or(1280, |n| n.parse().expect("width"));
    let height: usize = args.next().map_or(800, |n| n.parse().expect("height"));
    let motion = args.next().as_deref() == Some("motion");
    let mut screen = Screen::new(width, height).expect("screen");
    fs::create_dir(&folder).expect("new directory");
    let show = |screen: &Screen, name: &str| {
        let mut f = std::io::BufWriter::new(
            fs::File::create_new(folder.join(format!("{name}.ppm"))).unwrap(),
        );
        write!(f, "P6\n{width} {height}\n255\n").unwrap();
        let mut row = vec![0; width * 3];
        for line in screen.pixels().chunks_exact(width) {
            for (rgb, pixel) in row.as_chunks_mut::<3>().0.iter_mut().zip(line) {
                rgb.copy_from_slice(&pixel.to_be_bytes()[1..]);
            }
            f.write_all(&row).unwrap();
        }
        f.flush().unwrap();
    };
    let render = |screen: &mut Screen, w: &Wizard, name: &str| {
        let start = Instant::now();
        screen.update(w, None, None, Change::Immediate);
        eprintln!("{name}: {} ns", start.elapsed().as_nanos());
        show(screen, name);
    };
    let mut w = Wizard::default();
    render(&mut screen, &w, "00-welcome");
    w.activate(Item::Setup);
    if motion {
        screen.update(&w, None, None, Change::Forward);
        for i in 0..=18 {
            let now = Instant::now();
            screen.advance(i * 1_000_000 / 60);
            eprintln!("transition frame {i}: {} ns", now.elapsed().as_nanos());
            show(&screen, &format!("transition-{i:02}"));
        }
        return;
    }
    render(&mut screen, &w, "01-main");
    w.activate(Item::Zone);
    render(&mut screen, &w, "02-zone");
    w.key(Key::Esc);
    w.activate(Item::Next);
    render(&mut screen, &w, "03-network");
    assert!(matches!(w.activate(Item::Next), Command::Enumerate));
    let path = [
        2, 1, 12, 0, 0xd0, 0x41, 3, 10, 0, 0, 0, 0, 1, 1, 6, 0, 2, 31, 3, 0x12, 10, 0, 5, 0, 255,
        255, 0, 0, 127, 255, 4, 0,
    ];
    w.disks(vec![
        Target::direct(42, 7, &path, u64::from(256 * 1024 * MIB)).unwrap(),
    ]);
    w.activate(Item::Drive(0));
    render(&mut screen, &w, "04-drive");
    w.activate(Item::Next);
    render(&mut screen, &w, "05-partitions");
    w.activate(Item::Next);
    for s in ["Aurora", "762453", "762453"] {
        for c in s.chars() {
            w.key(Key::Char(c));
        }
        if w.focus() == Item::Repeat {
            render(&mut screen, &w, "06-owner");
        }
        w.key(Key::Enter);
    }
    w.propose([96; 16]).unwrap();
    render(&mut screen, &w, "07-review");
    w.activate(Item::Next);
    render(&mut screen, &w, "08-confirm");
    let p = w.proposal().unwrap();
    for c in p.digits().chars() {
        w.key(Key::Char(c));
    }
    assert!(matches!(w.key(Key::Enter), Command::Install(_)));
    w.progress(Progress {
        phase: Phase::Scan,
        amount: 635,
    });
    render(&mut screen, &w, "09-scan");
    w.fail(Error::Occupied);
    render(&mut screen, &w, "10-failure");
    w.home();
    w.activate(Item::Language);
    w.activate(Item::Setup);
    w.activate(Item::Theme);
    render(&mut screen, &w, "11-appearance");
    w.activate(Item::Contrast);
    render(&mut screen, &w, "12-contrast");
}
