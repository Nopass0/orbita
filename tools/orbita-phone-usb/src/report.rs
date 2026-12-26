//! Structured facts and blockers. Never serialize the transport identity.
use crate::{Error, Result, ports::Hint};
use crate::{
    discover::{
        Device, State,
        probe::{self, Facts},
        scan,
    },
    profile::{Package, Review},
    transport::{Tool, Transport},
};
use serde::Serialize;
mod html;

#[derive(Serialize)]
pub(crate) struct Entry {
    tool: Tool,
    state: State,
    facts: Facts,
    family: Option<&'static str>,
    architecture: Option<&'static str>,
    blockers: Vec<&'static str>,
}

impl Entry {
    fn fields(&self) -> &'static [(&'static str, &'static str)] {
        match self.state {
            State::Android => probe::ANDROID,
            State::Bootloader => probe::LOADER,
            _ => &[],
        }
    }
    fn title(&self) -> &str {
        self.facts
            .get("ro.product.model")
            .or_else(|| self.facts.get("product"))
            .unwrap_or("Телефон по USB")
    }
}

#[derive(Serialize)]
pub(crate) struct Report<'a> {
    schema: u8,
    simulation: bool,
    profile: Option<Review<'a>>,
    devices: Vec<Entry>,
    usb_hints: Vec<Hint>,
    issues: Vec<String>,
}

pub(crate) fn blockers(facts: &Facts, package: Option<&Package>) -> Vec<&'static str> {
    let mut issues = Vec::new();
    match facts.get("is-userspace") {
        Some("no") => {}
        Some("yes") => issues.push(
            "Работает fastbootd в Android. Для запуска из памяти нужен загрузчик устройства.",
        ),
        _ => issues.push("Загрузчик не подтвердил обычный режим Fastboot."),
    }
    if facts.get("unlocked") != Some("yes") {
        issues
            .push("Загрузчик заблокирован или его статус неизвестен. Утилита его не разблокирует.");
    }
    if let Some(p) = package {
        issues.extend(p.compare(facts));
    } else {
        issues.push(
            "Нет проверенного комплекта для этой платы. Собранный для QEMU образ не подходит.",
        );
    }
    issues
}

fn entry(sdk: &impl Transport, d: &Device, package: Option<&Package>) -> Entry {
    let mut issues = Vec::new();
    let facts = match probe::read(sdk, d) {
        Ok(f) => f,
        Err(err) => {
            issues.push(err.0);
            Facts::default()
        }
    };
    let architecture = facts.architecture();
    let family = facts.family();
    match d.state {
        State::Android=>{
            if architecture!=Some("Android ARM64"){
                issues.push("Android не сообщил поддержку arm64-v8a. ABI приложений не доказывает разрядность загрузчика.");
            }
            if facts.get("ro.boot.flash.locked")==Some("1"){
                issues.push("Android сообщает о заблокированном загрузчике. Диагностика доступна.");
            }
            issues.push("Подключение через ADB. Точное совпадение платы проверяется отдельно в USB Fastboot.");
        }
        State::Bootloader=>issues.extend(blockers(&facts,package)),
        State::Unauthorized=>issues.push("На своём телефоне проверьте отпечаток компьютера в запросе отладки по USB и разрешите подключение, если доверяете ему."),
        State::Offline=>issues.push("Проверьте кабель передачи данных и состояние телефона."),
        State::Recovery=>issues.push("Обнаружен recovery или sideload. Передача обновлений отключена."),
        State::Other=>issues.push("Режим USB не распознан."),
    }
    Entry {
        tool: d.tool,
        state: d.state,
        facts,
        architecture,
        family,
        blockers: issues,
    }
}

pub(crate) fn collect<'a>(
    sdk: &impl Transport,
    simulation: bool,
    package: Option<&'a Package>,
) -> Report<'a> {
    let mut inventory = scan(sdk);
    let mut devices = Vec::new();
    let loaders = inventory
        .devices
        .iter()
        .filter(|d| d.tool == Tool::Fastboot)
        .count();
    let uncertain = inventory.issues.iter().any(|s| s.starts_with("fastboot"));
    for dev in &inventory.devices {
        let mut d = entry(sdk, dev, package);
        if dev.tool == Tool::Fastboot && (loaders != 1 || uncertain) {
            d.blockers
                .push("Оставьте один однозначно распознанный Fastboot по USB.");
        }
        if simulation {
            d.blockers.push("Учебные данные. USB не используется.");
        }
        devices.push(d);
    }
    if devices.is_empty() {
        inventory.issues.push("Телефоны через Platform-Tools не найдены. Подключите кабель с данными и проверьте разрешение ADB или драйвер Fastboot.".into());
    }
    Report {
        schema: 1,
        simulation,
        profile: package.map(Package::review),
        devices,
        usb_hints: Vec::new(),
        issues: inventory.issues,
    }
}

pub(crate) fn passive(
    usb_hints: Vec<Hint>,
    simulation: bool,
    reason: Option<Error>,
) -> Report<'static> {
    let mut issues = Vec::new();
    if let Some(err) = reason {
        issues.push(err.0.to_owned());
    }
    if usb_hints.is_empty() {
        issues.push("Подходящих USB-интерфейсов не видно. Проверьте кабель с передачей данных и USB-режим телефона.".to_owned());
    }
    Report {
        schema: 1,
        simulation,
        profile: None,
        devices: Vec::new(),
        usb_hints,
        issues,
    }
}

impl Report<'_> {
    pub(crate) fn add_hints_if_empty(&mut self, read: impl FnOnce() -> Result<Vec<Hint>>) {
        if self.devices.is_empty() && !self.simulation && self.profile.is_none() {
            match read() {
                Ok(hints) => self.usb_hints = hints,
                Err(e) => self.issues.push(e.0.to_owned()),
            }
        }
    }

    pub(crate) fn compatible(&self) -> bool {
        !self.simulation && self.devices.iter().any(|d| d.blockers.is_empty())
    }

    pub(crate) fn print(&self) {
        println!(
            "Orbita Phone USB · {}",
            if self.simulation {
                "ДЕМОНСТРАЦИЯ"
            } else {
                "Диагностика USB"
            }
        );
        println!("Профили реальных плат в дистрибутив не включены.");
        if let Some(p) = &self.profile {
            println!(
                "  Профиль {} · {} · {} · boot v{} · {} Б",
                p.product, p.board, p.soc, p.header_version, p.image_bytes
            );
            println!("  SHA-256 образа    {}", p.image_sha256);
            println!("  SHA-256 издателя  {}", p.publisher_sha256);
        }
        for issue in &self.issues {
            println!("  • {issue}");
        }
        if !self.usb_hints.is_empty() {
            println!("\nПодсказки по VID:PID · Поддержку загрузки не подтверждают");
            for h in &self.usb_hints {
                println!(
                    "  {} · {} · {}\n    {}",
                    h.vid_pid,
                    h.vendor,
                    h.interfaces.join(", "),
                    h.notice
                );
            }
        }
        for (i, d) in self.devices.iter().enumerate() {
            println!(
                "\n{}. {} · {} · {}",
                i + 1,
                d.title(),
                d.tool.name(),
                d.state.label()
            );
            if let Some(f) = d.family {
                println!("  Семейство SoC (оценка)   {f}");
            }
            if let Some(a) = d.architecture {
                println!("  Архитектура приложений  {a}");
            }
            for &(key, label) in d.fields() {
                if let Some(v) = d.facts.get(key) {
                    println!("  {label:24} {v}");
                }
            }
            for reason in &d.blockers {
                println!("  • {reason}");
            }
            if d.blockers.is_empty() {
                println!(
                    "  Профиль совпал. Для загрузки в RAM нужен отдельный запуск и ручное согласие."
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
