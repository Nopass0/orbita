//! Built-in synthetic transports share discovery, parsing and eligibility code.
//! They never spawn SDK tools, touch a USB device or accept a boot command.
use super::probe::{ANDROID, LOADER};
use crate::{
    Error, Result,
    transport::{Request, Response, Tool, Transport},
};

#[derive(Clone, Copy)]
pub(crate) enum Mock {
    Android,
    Loader,
    Fastbootd,
    Locked,
    Multiple,
    Absent,
}

impl Mock {
    pub(crate) fn parse(v: &str) -> Result<Self> {
        match v {
            "android" => Ok(Self::Android),
            "loader" => Ok(Self::Loader),
            "fastbootd" => Ok(Self::Fastbootd),
            "locked" => Ok(Self::Locked),
            "multiple" => Ok(Self::Multiple),
            "absent" => Ok(Self::Absent),
            _ => Err(Error("Неизвестный тестовый сценарий.")),
        }
    }
}

pub(crate) const ADB_ID: &str = "LABUSB001";
pub(crate) const FAST_ID: &str = "LABBOOT001";

impl Transport for Mock {
    fn query(&self, request: Request<'_>) -> Result<Response> {
        use Mock::*;
        let mut r = Response {
            ok: true,
            stdout: String::new(),
            stderr: String::new(),
        };
        match request {
            Request::Devices(Tool::Adb) => {
                r.stdout = "List of devices attached\n".into();
                if matches!(self, Android | Multiple) {
                    r.stdout.push_str("LABUSB001\tdevice usb:1-2 product:demo model:Demo_1 device:mock-arm transport_id:9\n");
                }
                if matches!(self, Multiple) {
                    r.stdout
                        .push_str("LABWAIT003\tunauthorized usb:1-4 transport_id:10\n");
                }
            }
            Request::Devices(Tool::Fastboot) => {
                if matches!(self, Loader | Fastbootd | Locked | Multiple) {
                    r.stdout = "LABBOOT001\tfastboot usb:1-7\n".into();
                }
            }
            Request::Property(ADB_ID, key) if ANDROID.iter().any(|f| f.0 == key) => {
                let answer = match key {
                    "ro.product.manufacturer" => "Orbita Lab",
                    "ro.product.model" => "Demo One",
                    "ro.product.device" => "mock-arm",
                    "ro.product.board" => "mockboard",
                    "ro.board.platform" => "sdm845",
                    "ro.hardware" => "qcom",
                    "ro.product.cpu.abilist" => "arm64-v8a,armeabi-v7a,armeabi",
                    "ro.product.cpu.abi" => "arm64-v8a",
                    "ro.build.version.release" => "11",
                    "ro.build.version.sdk" => "30",
                    "ro.bootloader" => "lab-21",
                    "ro.boot.hardware.revision" => "2",
                    "ro.boot.slot_suffix" => "_a",
                    "ro.boot.verifiedbootstate" => "green",
                    "ro.boot.flash.locked" => "1",
                    _ => "",
                };
                r.stdout = format!("{answer}\r\n");
            }
            Request::Variable(FAST_ID, key) if LOADER.iter().any(|f| f.0 == key) => {
                let answer = match key {
                    "product" => "mock-arm",
                    "variant" => "lab",
                    "hw-revision" => "2",
                    "version-bootloader" => "lab-21",
                    "is-userspace" if matches!(self, Fastbootd) => "yes",
                    "is-userspace" => "no",
                    "unlocked" if matches!(self, Locked) => "no",
                    "unlocked" => "yes",
                    "secure" => "yes",
                    "slot-count" => "2",
                    "current-slot" => "a",
                    "max-download-size" => "0x04000000",
                    _ => return Err(Error("Неизвестный параметр стенда.")),
                };
                r.stderr = format!("{key}: {answer}\r\nFinished. Total time: 0.004s\r\n");
            }
            _ => return Err(Error("Стенд поддерживает только запросы диагностики.")),
        }
        Ok(r)
    }
}
