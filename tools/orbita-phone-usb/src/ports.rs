//! Passive USB hints without ADB, serial numbers or vendor-specific requests.
//! Aggregate by VID:PID. Identical devices cannot be counted or selected here.
use crate::{Error, Result};
use serde::Serialize;
use std::collections::BTreeMap;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(windows, test))]
mod pnp;

#[derive(Default)]
struct Interfaces {
    adb: bool,
    fastboot: bool,
    media: bool,
    private: bool,
}

impl Interfaces {
    fn observe(&mut self, class: u8, subclass: u8, protocol: u8) {
        match (class, subclass, protocol) {
            (0xff, 0x42, 0x01) => self.adb = true,
            (0xff, 0x42, 0x03) => self.fastboot = true,
            (0x06, 0x01, 0x01) => self.media = true,
            (0xff, _, _) => self.private = true,
            _ => {}
        }
    }
}

type Devices = BTreeMap<(u16, u16), Interfaces>;

#[derive(Serialize, Debug)]
pub(crate) struct Hint {
    pub(crate) vid_pid: String,
    pub(crate) vendor: &'static str,
    pub(crate) interfaces: Vec<&'static str>,
    pub(crate) notice: &'static str,
}

fn vendor(id: u16) -> Option<&'static str> {
    Some(match id {
        0x18d1 => "Google",
        0x04e8 => "Samsung",
        0x2717 => "Xiaomi",
        0x12d1 => "Huawei",
        0x22b8 => "Motorola",
        0x1004 => "LG",
        0x0fce => "Sony",
        0x0bb4 => "HTC",
        0x2a70 => "OnePlus",
        0x22d9 => "OPPO",
        0x2d95 => "vivo",
        0x17ef => "Lenovo",
        0x0b05 => "ASUS",
        0x19d2 => "ZTE",
        0x2e04 => "HMD",
        0x2a45 => "Meizu",
        0x05c6 => "Qualcomm",
        0x0e8d => "MediaTek",
        0x1782 => "Spreadtrum",
        _ => return None,
    })
}

fn hints(devices: Devices) -> Vec<Hint> {
    devices.into_iter().filter_map(|((vid,pid),i)|{
        let maker=vendor(vid);
        if vid==0 || (!i.adb && !i.fastboot && (maker.is_none() || (!i.media && !i.private))){
            return None;
        }
        let mut interfaces=Vec::new();
        if i.adb{interfaces.push("ADB");}
        if i.fastboot{interfaces.push("Fastboot");}
        if i.media{interfaces.push("PTP / MTP");}
        let notice = if i.adb || i.fastboot{
            "Дескриптор USB найден. Проверьте драйвер и статус в Platform-Tools."
        }else if i.media{
            "Интерфейс передачи изображений. Для диагностики Android понадобится подтверждённый ADB."
        }else{
            interfaces.push("Интерфейс производителя");
            "Только возможное совпадение по производителю. Тип устройства не подтверждён."
        };
        Some(Hint{vid_pid:format!("{vid:04X}:{pid:04X}"),vendor:maker.unwrap_or("Производитель неизвестен"),interfaces,notice})
    }).collect()
}

#[cfg(target_os = "linux")]
pub(crate) fn local() -> Result<Vec<Hint>> {
    linux::scan(std::path::Path::new("/sys/bus/usb/devices"))
}

#[cfg(windows)]
pub(crate) fn local() -> Result<Vec<Hint>> {
    pnp::scan(&crate::transport::windows_inventory()?)
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(crate) fn local() -> Result<Vec<Hint>> {
    Err(Error(
        "Пассивная диагностика USB доступна в Windows и Linux.",
    ))
}

pub(crate) fn sample() -> Vec<Hint> {
    let mut devs = Devices::new();
    devs.entry((0x18d1, 0x4ee7))
        .or_default()
        .observe(0xff, 0x42, 1);
    devs.entry((0x04e8, 0x6860))
        .or_default()
        .observe(0x06, 1, 1);
    hints(devs)
}

#[cfg(test)]
mod tests;
