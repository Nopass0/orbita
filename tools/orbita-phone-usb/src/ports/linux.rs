//! Read the host's cached USB descriptors from sysfs. No device node opens.
use super::{Devices, Error, Hint, Result, hints};
use std::{fs, io::Read, path::Path};

fn number(path: &Path, name: &str) -> Option<u16> {
    let mut text = String::new();
    fs::File::open(path.join(name))
        .ok()?
        .take(12)
        .read_to_string(&mut text)
        .ok()?;
    let v = text.trim();
    if v.is_empty() || v.len() > 4 || !v.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(v, 16).ok()
}

fn class(path: &Path, name: &str) -> Option<u8> {
    number(path, name)?.try_into().ok()
}

pub(super) fn scan(root: &Path) -> Result<Vec<Hint>> {
    let error = Error("Список устройств USB в sysfs недоступен.");
    let mut devices = Devices::new();
    for (index, entry) in fs::read_dir(root).map_err(|_| error)?.enumerate() {
        if index >= 4096 {
            return Err(error);
        }
        let entry = entry.map_err(|_| error)?;
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name
            .to_str()
            .filter(|n| n.contains('-') && !n.contains(':'))
        else {
            continue;
        };
        let (Some(vid), Some(pid)) = (number(&path, "idVendor"), number(&path, "idProduct")) else {
            continue;
        };
        let Ok(sub) = fs::read_dir(&path) else {
            continue;
        };
        let prefix = format!("{name}:");
        for interface in sub.take(1024).flatten() {
            if !interface.file_name().to_string_lossy().starts_with(&prefix) {
                continue;
            }
            let intf = interface.path();
            if let (Some(c), Some(s), Some(p)) = (
                class(&intf, "bInterfaceClass"),
                class(&intf, "bInterfaceSubClass"),
                class(&intf, "bInterfaceProtocol"),
            ) {
                devices.entry((vid, pid)).or_default().observe(c, s, p);
            }
        }
    }
    Ok(hints(devices))
}
