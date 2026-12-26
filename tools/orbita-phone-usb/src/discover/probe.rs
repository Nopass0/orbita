//! No bulk getprop / getvar all. Keep a small stable list of non-user data.
use super::{Device, State};
use crate::{
    Error, Result,
    transport::{Request, Response, Transport},
};
use serde::Serialize;
use std::collections::BTreeMap;

/// Display order is also the allowlist of arguments passed to platform tools.
pub(crate) const ANDROID: &[(&str, &str)] = &[
    ("ro.product.manufacturer", "Производитель"),
    ("ro.product.model", "Модель"),
    ("ro.product.device", "Код устройства"),
    ("ro.product.board", "Плата"),
    ("ro.board.platform", "Платформа"),
    ("ro.hardware", "Аппаратура"),
    ("ro.soc.manufacturer", "Производитель SoC"),
    ("ro.soc.model", "Модель SoC"),
    ("ro.product.cpu.abilist", "Архитектуры Android"),
    ("ro.product.cpu.abi", "Основной ABI"),
    ("ro.build.version.release", "Версия Android"),
    ("ro.build.version.sdk", "Android SDK"),
    ("ro.bootloader", "Загрузчик"),
    ("ro.boot.hardware.revision", "Ревизия платы"),
    ("ro.boot.slot_suffix", "Активный слот"),
    ("ro.boot.verifiedbootstate", "Состояние AVB"),
    ("ro.boot.flash.locked", "Блокировка загрузчика"),
    ("ro.boot.dynamic_partitions", "Динамические разделы"),
];

pub(crate) const LOADER: &[(&str, &str)] = &[
    ("product", "Код устройства"),
    ("variant", "Вариант"),
    ("hw-revision", "Ревизия платы"),
    ("version-bootloader", "Загрузчик"),
    ("is-userspace", "Fastbootd"),
    ("unlocked", "Разблокирован"),
    ("secure", "Проверка подписей"),
    ("slot-count", "Число слотов"),
    ("current-slot", "Активный слот"),
    ("max-download-size", "Предел передачи, байты"),
];

#[derive(Debug, Default, Clone, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub(crate) struct Facts(BTreeMap<&'static str, String>);

impl Facts {
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    pub(crate) fn family(&self) -> Option<&'static str> {
        let keys = [
            "ro.soc.manufacturer",
            "ro.soc.model",
            "ro.board.platform",
            "ro.hardware",
        ];
        for value in keys.iter().filter_map(|k| self.get(k)) {
            let lower = value.to_ascii_lowercase();
            let v = lower.as_str();
            let digits = |p: &str| {
                v.strip_prefix(p)
                    .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
            };
            if v == "qcom"
                || v.contains("qualcomm")
                || v.contains("snapdragon")
                || ["sdm", "sm", "msm", "apq", "qcs", "qcm"]
                    .iter()
                    .any(|p| digits(p))
            {
                return Some("Qualcomm Snapdragon");
            }
            if v.contains("mediatek") || v == "mtk" || digits("mt") {
                return Some("MediaTek");
            }
            if v.contains("exynos") || digits("s5e") || digits("universal") {
                return Some("Samsung Exynos");
            }
            if v.contains("tensor")
                || matches!(v, "gs101" | "gs201" | "zuma" | "zumapro" | "laguna")
            {
                return Some("Google Tensor");
            }
            if v.contains("hisilicon") || v.contains("kirin") || digits("hi") {
                return Some("HiSilicon Kirin");
            }
            if v.contains("unisoc")
                || v.contains("spreadtrum")
                || v == "sprd"
                || digits("ums")
                || digits("sc")
            {
                return Some("Unisoc / Spreadtrum");
            }
            if v.contains("rockchip") || digits("rk") {
                return Some("Rockchip");
            }
            if v.contains("tegra") || v == "nvidia" {
                return Some("NVIDIA Tegra");
            }
            if v == "intel" || v.starts_with("intel ") {
                return Some("Intel x86");
            }
        }
        None
    }

    pub(crate) fn architecture(&self) -> Option<&'static str> {
        let abi = self
            .get("ro.product.cpu.abilist")
            .or_else(|| self.get("ro.product.cpu.abi"))?;
        let abis = || abi.split(',').map(str::trim);
        if abis().any(|s| s == "arm64-v8a") {
            Some("Android ARM64")
        } else if abis().any(|s| s == "x86_64") {
            Some("Android x86-64")
        } else if abis().any(|s| matches!(s, "armeabi" | "armeabi-v7a")) {
            Some("Android ARM 32")
        } else if abis().any(|s| s == "x86") {
            Some("Android x86")
        } else if abis().any(|s| s == "riscv64") {
            Some("Android RISC-V 64")
        } else {
            None
        }
    }

    pub(crate) fn max_download(&self) -> Option<u64> {
        let s = self.get("max-download-size")?;
        if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            u64::from_str_radix(hex, 16).ok()
        } else {
            s.parse().ok()
        }
    }
}

fn value<'a>(s: &'a str, serial: &str) -> Option<&'a str> {
    let s = s.trim();
    if s.is_empty()
        || s.len() > 160
        || s.chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        || s == serial
        || (serial.len() >= 6 && s.contains(serial))
    {
        return None;
    }
    Some(s)
}

fn variable<'a>(r: &'a Response, key: &str, serial: &str) -> Option<&'a str> {
    if !r.ok {
        return None;
    }
    let mut matches = r.stdout.lines().chain(r.stderr.lines()).filter_map(|line| {
        let s = line
            .trim()
            .strip_prefix("(bootloader)")
            .unwrap_or(line)
            .trim();
        s.strip_prefix(key)?.strip_prefix(':')
    });
    let v = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    value(v, serial)
}

pub(crate) fn read(sdk: &impl Transport, device: &Device) -> Result<Facts> {
    let mut facts = Facts::default();
    let serial = device.serial();
    let fields = match device.state {
        State::Android => ANDROID,
        State::Bootloader => LOADER,
        _ => return Ok(facts),
    };
    for &(key, _) in fields {
        let response;
        let v = match device.state {
            State::Android => {
                response = sdk.query(Request::Property(serial, key))?;
                response
                    .ok
                    .then(|| value(&response.stdout, serial))
                    .flatten()
            }
            State::Bootloader => {
                response = sdk.query(Request::Variable(serial, key))?;
                variable(&response, key, serial)
            }
            _ => return Err(Error("Режим устройства изменён.")),
        };
        if let Some(v) = v {
            facts.0.insert(key, v.to_owned());
        }
    }
    Ok(facts)
}

#[cfg(test)]
mod tests;
