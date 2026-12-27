//! Exercise the actual Debian gdbus client. A user action starts each run,
//! including on a fixture disk. No direct notification is sent by this UI.
use super::{Machine, Permit, Store, environment, ip, notifications::Bus};
use orbita_sdk::view::{View, WaitEvent};
use std::time::{Duration, Instant};

const PROGRAM: &[&str] = &[
    "/usr/bin/gdbus",
    "call",
    "--session",
    "--dest",
    "org.freedesktop.Notifications",
    "--object-path",
    "/org/freedesktop/Notifications",
    "--method",
    "org.freedesktop.Notifications.Notify",
    "--timeout",
    "10",
    "--",
    "GDBus",
    "0",
    "",
    "GDBus",
    "Сообщение из приложения Linux",
    "[]",
    "{}",
    "-1",
];

fn send(fs: &mut Store) -> Result<bool, String> {
    let _permit = Permit::enter()?;
    let mut env = environment(fs);
    env.extend(["GIO_USE_VFS=local", "GSETTINGS_BACKEND=memory"].map(String::from));
    env.retain(|v| !v.starts_with("LANG="));
    env.push("LANG=C.UTF-8".into());
    let mut vm = Machine::new(fs, false);
    vm.ip = ip::Policy::Offline;
    vm.expires = Some(Instant::now() + Duration::from_secs(30));
    let bus = Bus::start(&mut vm.domain, &vm.fs, &mut env)
        .ok_or("private notification service unavailable")?;
    vm.notices = Some(Box::new(bus));
    let args = PROGRAM
        .iter()
        .copied()
        .map(String::from)
        .collect::<Vec<_>>();
    let registers = vm.load(&args, &env)?;
    let result = vm.run(registers);
    vm.locks.collect(&mut vm.fs, true);
    let status = result?;
    let accepted = vm.notices.as_ref().map_or(0, |bus| bus.accepted());
    println!("elf: gdbus exit={status} notifications={accepted}");
    Ok(status == 0 && accepted == 1)
}

/// Run the desktop notification exercise in the supplied private tree.
pub fn show(fs: &mut Store) -> Result<i32, String> {
    let view = View::show(
        "GDBus · Linux",
        include_str!("../../ui/notify.html"),
        include_str!("../../ui/notify.css"),
        &["notice.send", "close"],
        &[],
    )
    .ok_or("open this preview using bg elf notify")?;
    println!("elf: gdbus ready");
    let mut count = 0_u32;
    loop {
        match view.wait(0) {
            WaitEvent::Closed | WaitEvent::Action("close") => return Ok(0),
            WaitEvent::Action("notice.send") => {
                view.text("status", "GDBus …");
                if send(fs)? {
                    count = count.saturating_add(1);
                    view.text("status", &format!("GDBus → Orbita · OK ({count})"));
                } else {
                    view.text("status", "GDBus → Orbita · ×");
                }
            }
            _ => {}
        }
    }
}
