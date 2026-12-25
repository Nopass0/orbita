use super::*;

const FILE: &str = "/home/user/Modules/thermo.wat";
const BIN: &str = "/home/user/Modules/thermo.wasm";

fn session() -> Desktop {
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    d.module_command(None, "new thermo");
    assert_eq!(d.sys.read_file(FILE).unwrap(), SAMPLE);
    d
}

fn finish(d: &mut Desktop) {
    for i in 0..1200 {
        if d.modules.queue.is_empty() && d.modules.active.is_none() {
            assert!(d.notices.iter().all(|n| !n.indeterminate));
            return;
        }
        // Exercise the visible progress indicator and its cleanup as well.
        d.ui.now += if i == 1 { 0.30 } else { 0.016 };
        d.poll_modules();
    }
    panic!("unbounded extension task");
}

fn edit(d: &mut Desktop, body: &str) {
    d.sys.write_file(FILE, body.as_bytes()).unwrap();
    d.reload_saved(FILE);
}

#[test]
fn watching_a_local_save_swaps_once_and_never_publishes_invalid_or_stale_code() {
    let mut d = session();
    d.module_command(None, "watch thermo 20");
    finish(&mut d);
    let slot = d.modules.find("thermo").unwrap();
    assert_eq!((slot.generation, slot.watcher), (1, Some(20)));
    assert!(d.notices[0].text.ends_with("68 °F"));
    assert_eq!(d.notices[0].file.as_deref(), Some(FILE));
    let old = d.sys.read_file(BIN).unwrap();
    assert_eq!(&old[..4], b"\0asm");
    for bad in [
        "(module",
        r#"(module (func (export "run") (param i32) (result i32) unreachable))"#,
        r#"(module (func (export "run") (param i32) (result i32) (loop br 0) unreachable))"#,
    ] {
        edit(&mut d, bad);
        finish(&mut d);
        assert_eq!(d.notices[0].status, Status::Warning);
        assert_eq!(d.modules.find("thermo").unwrap().generation, 1);
        assert_eq!(d.sys.read_file(BIN).unwrap(), old);
    }
    let changed = r#"(module (func (export "run") (param i32) (result i32)
                      local.get 0 i32.const 7 i32.add))"#;
    edit(&mut d, changed);
    d.poll_modules();
    d.ui.now += 0.35;
    d.poll_modules();
    assert!(d.notices.iter().any(|n| n.indeterminate));
    edit(&mut d, &changed.replace("const 7", "const 9"));
    finish(&mut d);
    assert_eq!(d.modules.find("thermo").unwrap().generation, 2);
    assert!(d.notices[0].text.ends_with("29"));
    assert_ne!(d.sys.read_file(BIN).unwrap(), old);
    d.module_command(None, "unwatch thermo");
    edit(&mut d, "(module)");
    finish(&mut d);
    assert_eq!(d.modules.find("thermo").unwrap().watcher, None);
    d.module_command(None, "run thermo 7");
    finish(&mut d);
    assert_eq!(d.notices[0].text, "thermo(7) = 16");
}

#[test]
fn manual_load_never_overwrites_independent_changes_and_stop_does_not_remove_files() {
    let mut d = session();
    d.module_command(None, "build thermo");
    d.poll_modules();
    d.sys.write_file(BIN, b"independent").unwrap();
    finish(&mut d);
    assert!(d.modules.slots.is_empty());
    assert_eq!(d.sys.read_file(BIN).unwrap(), b"independent");
    assert_eq!(d.notices[0].status, Status::Warning);
    d.module_command(None, "reload thermo");
    d.poll_modules();
    d.sys.write_file(FILE, b"changed elsewhere").unwrap();
    finish(&mut d);
    assert!(d.modules.slots.is_empty());
    d.module_command(None, "new thermo");
    assert_eq!(d.sys.read_file(FILE).unwrap(), b"changed elsewhere");
    d.sys.write_file(FILE, SAMPLE).unwrap();
    d.module_command(None, "build thermo");
    finish(&mut d);
    assert!(d.modules.slots.is_empty());
    let built = d.sys.read_file(BIN).unwrap();
    d.module_command(None, "load thermo 0");
    finish(&mut d);
    assert_eq!(d.modules.slots.len(), 1);
    d.module_command(None, "reload thermo");
    d.poll_modules();
    d.module_command(None, "cancel");
    finish(&mut d);
    assert_eq!(d.modules.find("thermo").unwrap().generation, 1);
    d.module_command(None, "stop thermo");
    assert!(d.modules.find("thermo").is_none());
    assert_eq!(d.sys.read_file(BIN).unwrap(), built);
    assert_eq!(d.sys.read_file(FILE).unwrap(), SAMPLE);
}

#[test]
fn scripts_and_terminal_actions_share_one_ordered_queue_per_session() {
    let mut d = session();
    let out = d
        .sys
        .exec("module build thermo 5 && module load thermo 20 && module run thermo -40");
    assert_eq!(out.status, 0, "{:?}", out.lines);
    d.poll_ui_actions();
    finish(&mut d);
    assert_eq!(d.notices[0].text, "thermo(-40) = -40 °F");
    let result = d
        .sys
        .exec("module eval thermo 20 > compiled.txt; cat compiled.txt");
    assert_eq!(result.status, 0);
    assert_eq!(result.lines, ["68 °F"]);
    d.module_command(None, "edit thermo");
    assert!(d.windows.iter().any(|w| w.app.kind() == AppKind::Editor));
    d.module_command(None, "run ../thermo");
    assert_eq!(d.notices[0].status, Status::Warning);
    assert!(d.modules.queue.is_empty());
    assert!(!d.modules.active.is_some());
}

#[test]
fn unwatch_disarms_pending_and_running_requests_without_dropping_other_commands() {
    let mut d = session();
    d.module_command(None, "watch thermo 19");
    d.poll_modules();
    assert!(d.modules.active.is_some());
    d.module_command(None, "watch thermo 20");
    d.module_command(None, "build thermo 21");
    d.module_command(None, "unwatch thermo");
    finish(&mut d);
    assert!(d.modules.slots.is_empty());
    assert!(d.notices[0].text.ends_with("69 °F"));
    assert!(d.sys.read_file(BIN).is_ok());
}

#[test]
fn editor_shortcuts_watch_and_reload_one_revision_and_respect_an_external_writer() {
    use crate::input::{FrameInput, Key, KeyEvent, Modifiers};
    let mut d = Desktop::new(crate::system::DemoSystem::boxed());
    d.settings.look.animations = false;
    d.module_command(None, "sample");
    assert_eq!(d.sys.read_file(FILE).unwrap(), SAMPLE);
    assert!(d.modules.slots.is_empty());
    let press = |d: &mut Desktop, key, ctrl, shift, text: &str| {
        let mods = Modifiers {
            ctrl,
            shift,
            ..Default::default()
        };
        d.frame(&FrameInput {
            width: 1280,
            height: 800,
            scale: 1.,
            time: d.ui.now + 0.25,
            keys: alloc::vec![KeyEvent {
                key,
                mods,
                down: true
            }],
            mods,
            text: String::from(text),
            ..Default::default()
        });
    };
    press(&mut d, Key::Enter, true, true, "");
    finish(&mut d);
    assert_eq!(d.modules.find("thermo").unwrap().watcher, Some(0));
    assert_eq!(d.notices[0].text, "thermo v1 · watch · 32 °F");
    press(&mut d, Key::Char('a'), true, false, "");
    let update = r#"(module (func (export "run") (param i32) (result i32) i32.const 99))"#;
    press(&mut d, Key::Char('a'), false, false, update);
    press(&mut d, Key::Enter, true, false, "");
    finish(&mut d);
    assert_eq!(d.sys.read_file(FILE).unwrap(), update.as_bytes());
    assert_eq!(d.notices[0].text, "thermo v2 · watch · 99");
    assert_eq!(d.modules.find("thermo").unwrap().watcher, Some(0));
    d.sys
        .write_file(FILE, b"changed by another window")
        .unwrap();
    press(&mut d, Key::Enter, true, false, "");
    assert!(d.modules.queue.is_empty() && d.modules.active.is_none());
    d.module_command(None, "sample");
    assert_eq!(d.sys.read_file(FILE).unwrap(), b"changed by another window");
}
