//! USB-only discovery. Neither the serial nor the USB path enters the report.
use crate::transport::{Request, Response, Tool, Transport};
use crate::{Error, Result};
use serde::Serialize;

pub(crate) mod mock;
pub(crate) mod probe;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    Android,
    Unauthorized,
    Offline,
    Recovery,
    Bootloader,
    Other,
}

impl State {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Android => "Android",
            Self::Unauthorized => "Ожидается согласие на телефоне",
            Self::Offline => "Не отвечает",
            Self::Recovery => "Recovery или sideload",
            Self::Bootloader => "Fastboot",
            Self::Other => "Неизвестный режим",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Device {
    pub(crate) tool: Tool,
    pub(crate) state: State,
    serial: String,
    path: Option<String>,
}

impl Device {
    pub(crate) fn serial(&self) -> &str {
        &self.serial
    }
}

#[derive(Default)]
pub(crate) struct Inventory {
    pub(crate) devices: Vec<Device>,
    pub(crate) issues: Vec<String>,
}

pub(crate) fn safe_id(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn local_id(s: &str) -> bool {
    safe_id(s)
        && !s.starts_with("emulator-")
        && !s.starts_with("adb-")
        && !s.contains("_adb-tls-")
        && !matches!(s, "unknown" | "null")
}

fn parse_line(tool: Tool, line: &str) -> Option<Device> {
    let mut words = line.split_ascii_whitespace();
    let serial = words.next()?;
    if !local_id(serial) {
        return None;
    }
    let state = match (tool, words.next()?) {
        (Tool::Adb, "device") => State::Android,
        (Tool::Adb, "unauthorized" | "authorizing") => State::Unauthorized,
        (Tool::Adb, "offline") => State::Offline,
        (Tool::Adb, "recovery" | "sideload" | "rescue") => State::Recovery,
        (Tool::Fastboot, "fastboot") => State::Bootloader,
        (Tool::Adb, _) => State::Other,
        _ => return None,
    };
    let mut paths = words.filter_map(|w| w.strip_prefix("usb:"));
    let path = paths
        .next()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-:/".contains(&c))
        })
        .map(String::from);
    if paths.next().is_some() {
        return None;
    }
    Some(Device {
        tool,
        state,
        serial: serial.to_owned(),
        path,
    })
}

fn list<T: Transport>(sdk: &T, tool: Tool, issues: &mut Vec<String>) -> Result<Vec<Device>> {
    let Response { ok, stdout, .. } = sdk.query(Request::Devices(tool))?;
    if !ok {
        return Err(Error("Не удалось перечислить устройства."));
    }
    let lines: Vec<_> = stdout
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "List of devices attached" && !s.starts_with("* daemon"))
        .collect();
    if lines.len() > 32 {
        return Err(Error("Слишком много подключений для одного сеанса."));
    }
    let mut devices = Vec::new();
    let mut direct = None;
    for line in &lines {
        if line.contains("no permissions") || line.contains("????????") {
            issues.push(format!(
                "{} · Проверьте USB-драйвер и права доступа.",
                tool.name()
            ));
            continue;
        }
        let Some(dev) = parse_line(tool, line) else {
            issues.push(format!(
                "{} · Пропущено сетевое, виртуальное или неизвестное подключение.",
                tool.name()
            ));
            continue;
        };
        if lines
            .iter()
            .filter(|l| l.split_ascii_whitespace().next() == Some(dev.serial()))
            .count()
            != 1
        {
            return Err(Error(
                "Два подключения с одинаковым идентификатором. Оставьте одно устройство.",
            ));
        }
        // On Windows ADB can omit usb: even for a wired connection. -d queries
        // exactly one USB transport. A network/virtual device cannot select itself here.
        if tool == Tool::Adb && dev.path.is_none() {
            let local = direct.get_or_insert_with(|| {
                sdk.query(Request::SingleUsbSerial)
                    .ok()
                    .filter(|r| r.ok)
                    .map(|r| r.stdout.trim().to_owned())
                    .unwrap_or_default()
            });
            if dev.serial() != local {
                issues.push(
                    "adb · USB не подтверждён. Оставьте один телефон и проверьте кабель.".into(),
                );
                continue;
            }
        }
        devices.push(dev);
    }
    Ok(devices)
}

pub(crate) fn scan(sdk: &impl Transport) -> Inventory {
    let mut inventory = Inventory::default();
    for tool in [Tool::Adb, Tool::Fastboot] {
        match list(sdk, tool, &mut inventory.issues) {
            Ok(entries) => inventory.devices.extend(entries),
            Err(err) => inventory.issues.push(format!("{} · {err}", tool.name())),
        }
    }
    inventory
}

pub(crate) fn one_fastboot(sdk: &impl Transport) -> Result<Device> {
    let mut issues = Vec::new();
    let mut devices = list(sdk, Tool::Fastboot, &mut issues)?;
    if devices.len() != 1 || !issues.is_empty() {
        return Err(Error(
            "Для запуска нужен ровно один однозначно определённый USB Fastboot.",
        ));
    }
    Ok(devices.remove(0))
}

#[cfg(test)]
mod tests;
