//! Explicit operations. A diagnostic scan can never turn into a boot implicitly.
use crate::{Error, Result, discover::mock::Mock, profile::Inputs};
use std::{
    ffi::{OsStr, OsString},
    path::PathBuf,
};

pub(crate) const HELP: &str = r#"Orbita Phone USB
  orbita-phone-usb usb [--json REPORT.json] [--html REPORT.html] [--mock multiple]
  orbita-phone-usb scan [--platform-tools DIR] [--json REPORT.json] [--html REPORT.html]
  orbita-phone-usb scan --mock android|loader|locked|fastbootd|multiple|absent [--html REPORT.html]
  orbita-phone-usb inspect-dtb --dtb BOARD.dtb [--json REPORT.json]
  orbita-phone-usb verify --profile BOARD.json --signature BOARD.sig --key PUBLISHER.der --pin SHA256 --image boot.img
  orbita-phone-usb check  <как verify> [--platform-tools DIR] [--json REPORT.json] [--html REPORT.html]
  orbita-phone-usb boot   <как verify> [--platform-tools DIR]

usb    Пассивная проверка USB без Android SDK и без авторизации на телефоне.
scan   Только диагностика по USB через официальные Android SDK Platform-Tools.
inspect-dtb  Проверка описания платы OnePlus 6 без телефона. Не даёт права загрузки.
verify Локальная проверка подписанного профиля и образа ARM64 без USB.
check  Дополнительно сверяет плату, версию загрузчика и режим Fastboot.
boot   Только для проверенной платы. Нужно отдельное согласие в терминале.
--mock Вымышленные устройства для проверки интерфейса. USB не используется.

Обычный Android, Recovery, fastbootd и заблокированные устройства доступны
только для диагностики. Серийный номер в отчёт не попадает. Аппаратных
профилей в комплекте пока нет. Образы EFI и QEMU virt не подходят."#;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Mode {
    Usb,
    Scan,
    InspectDtb,
    Verify,
    Check,
    Boot,
}

pub(crate) struct Args {
    pub(crate) mode: Mode,
    pub(crate) tools: Option<PathBuf>,
    pub(crate) json: Option<PathBuf>,
    pub(crate) html: Option<PathBuf>,
    pub(crate) simulation: Option<Mock>,
    pub(crate) input: Option<Inputs>,
    pub(crate) dtb: Option<PathBuf>,
}

const INVALID: Error = Error("Проверьте аргументы. Справка доступна по --help.");

fn set<T>(slot: &mut Option<T>, value: T) -> Result<()> {
    if slot.replace(value).is_some() {
        return Err(INVALID);
    }
    Ok(())
}

fn output(path: &OsStr, ext: &str) -> Result<PathBuf> {
    let p = PathBuf::from(path);
    if p.extension() != Some(OsStr::new(ext))
        || p.file_name()
            .is_none_or(|n| n.to_string_lossy().contains(':'))
    {
        return Err(INVALID);
    }
    Ok(p)
}

pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Option<Args>> {
    let mut it = args.into_iter();
    let mode = match it.next().as_deref().map(OsStr::to_str) {
        None | Some(Some("-h" | "--help")) if it.next().is_none() => return Ok(None),
        Some(Some("usb")) => Mode::Usb,
        Some(Some("scan")) => Mode::Scan,
        Some(Some("check")) => Mode::Check,
        Some(Some("inspect-dtb")) => Mode::InspectDtb,
        Some(Some("verify")) => Mode::Verify,
        Some(Some("boot")) => Mode::Boot,
        _ => return Err(INVALID),
    };
    let mut args = Args {
        mode,
        tools: None,
        json: None,
        html: None,
        simulation: None,
        input: None,
        dtb: None,
    };
    let (mut profile, mut signature, mut image, mut key, mut pin) = (None, None, None, None, None);
    let signed = matches!(mode, Mode::Verify | Mode::Check | Mode::Boot);
    while let Some(arg) = it.next() {
        let value = it
            .next()
            .filter(|s| !s.is_empty() && !s.to_string_lossy().starts_with("--"))
            .ok_or(INVALID)?;
        let keyname = arg.to_str().ok_or(INVALID)?;
        let reports = matches!(mode, Mode::Usb | Mode::Scan | Mode::Check);
        match keyname {
            "--mock" if mode == Mode::Scan => set(
                &mut args.simulation,
                Mock::parse(value.to_str().ok_or(INVALID)?)?,
            )?,
            "--mock" if mode == Mode::Usb && value == "multiple" => {
                set(&mut args.simulation, Mock::Multiple)?
            }
            "--dtb" if mode == Mode::InspectDtb => set(&mut args.dtb, PathBuf::from(value))?,
            "--platform-tools" if matches!(mode, Mode::Scan | Mode::Check | Mode::Boot) => {
                set(&mut args.tools, PathBuf::from(value))?
            }
            "--json" if reports || mode == Mode::InspectDtb => set(&mut args.json, output(&value, "json")?)?,
            "--html" if reports => set(&mut args.html, output(&value, "html")?)?,
            "--profile" if signed => set(&mut profile, PathBuf::from(value))?,
            "--signature" if signed => set(&mut signature, PathBuf::from(value))?,
            "--key" if signed => set(&mut key, PathBuf::from(value))?,
            "--pin" if signed => set(&mut pin, value.into_string().map_err(|_| INVALID)?)?,
            "--image" if signed => set(&mut image, PathBuf::from(value))?,
            _ => return Err(INVALID),
        }
    }
    if args.simulation.is_some() && args.tools.is_some() {
        return Err(INVALID);
    }
    if mode == Mode::InspectDtb && args.dtb.is_none() {
        return Err(INVALID);
    }
    if signed {
        args.input = Some(Inputs {
            profile: profile.ok_or(INVALID)?,
            signature: signature.ok_or(INVALID)?,
            image: image.ok_or(INVALID)?,
            key: key.ok_or(INVALID)?,
            pin: pin.ok_or(INVALID)?,
        });
    }
    Ok(Some(args))
}

#[cfg(test)]
mod tests;
