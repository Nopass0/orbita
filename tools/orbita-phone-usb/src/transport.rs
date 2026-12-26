//! Official Android platform tools only. Device metadata is never a command line.
use crate::{Error, Result};
use serde::Serialize;
use std::{
    env,
    ffi::OsStr,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Tool {
    Adb,
    Fastboot,
}

impl Tool {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Adb => "adb",
            Self::Fastboot => "fastboot",
        }
    }
}

pub(crate) enum Request<'a> {
    Devices(Tool),
    SingleUsbSerial,
    Property(&'a str, &'static str),
    Variable(&'a str, &'static str),
    Boot(&'a str, &'a Path),
}

impl Request<'_> {
    fn tool(&self) -> Tool {
        match self {
            Self::Devices(tool) => *tool,
            Self::SingleUsbSerial | Self::Property(..) => Tool::Adb,
            Self::Variable(..) | Self::Boot(..) => Tool::Fastboot,
        }
    }

    fn args(&self) -> Vec<&OsStr> {
        use Request::*;
        match self {
            Devices(_) => vec!["devices".as_ref(), "-l".as_ref()],
            SingleUsbSerial => vec!["-d".as_ref(), "get-serialno".as_ref()],
            Property(serial, key) => vec![
                "-s".as_ref(),
                serial.as_ref(),
                "shell".as_ref(),
                "getprop".as_ref(),
                key.as_ref(),
            ],
            Variable(serial, key) => vec![
                "-s".as_ref(),
                serial.as_ref(),
                "getvar".as_ref(),
                key.as_ref(),
            ],
            Boot(serial, image) => vec![
                "-s".as_ref(),
                serial.as_ref(),
                "boot".as_ref(),
                image.as_os_str(),
            ],
        }
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(match self {
            Self::Boot(..) => 120,
            Self::Devices(_) => 12,
            _ => 4,
        })
    }
}

/// Diagnostic output is untrusted. Never print it or include it in a saved report.
pub(crate) struct Response {
    pub(crate) ok: bool,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

pub(crate) trait Transport {
    fn query(&self, request: Request<'_>) -> Result<Response>;
}

pub(crate) struct Sdk {
    root: PathBuf,
}

impl Sdk {
    pub(crate) fn locate(root: Option<PathBuf>) -> Result<Self> {
        let roots = if let Some(root) = root {
            vec![root]
        } else {
            let mut roots = Vec::new();
            for (var, suffix) in [
                ("ANDROID_SDK_ROOT", "platform-tools"),
                ("ANDROID_HOME", "platform-tools"),
                ("LOCALAPPDATA", "Android/Sdk/platform-tools"),
                ("HOME", "Android/Sdk/platform-tools"),
                ("HOME", "Library/Android/sdk/platform-tools"),
            ] {
                if let Some(v) = env::var_os(var).filter(|v| Path::new(v).is_absolute()) {
                    roots.push(PathBuf::from(v).join(suffix));
                }
            }
            roots
        };
        roots
            .into_iter()
            .find_map(|root| {
                let sdk = Self {
                    root: root.canonicalize().ok()?,
                };
                (sdk.file(Tool::Adb).is_file() || sdk.file(Tool::Fastboot).is_file()).then_some(sdk)
            })
            .ok_or(Error(
                "Укажите папку официальных Android SDK Platform-Tools через --platform-tools.",
            ))
    }

    fn file(&self, tool: Tool) -> PathBuf {
        self.root
            .join(format!("{}{}", tool.name(), env::consts::EXE_SUFFIX))
    }
}

#[cfg(windows)]
pub(crate) fn windows_inventory() -> Result<String> {
    let failed =
        Error("Не удалось получить USB-интерфейсы через PnPUtil. Проверьте версию Windows.");
    let root = env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(failed)?;
    let bin = root.join("System32");
    let mut cmd = Command::new(bin.join("pnputil.exe"));
    cmd.current_dir(bin)
        .args(["/enum-devices", "/connected", "/bus", "USB", "/deviceids"]);
    let data = execute(&mut cmd, Duration::from_secs(10), true).map_err(|_| failed)?;
    if !data.ok {
        return Err(failed);
    }
    Ok(data.stdout)
}

const MAX_OUTPUT: u64 = 64 * 1024;
fn capture(input: impl Read + Send + 'static, limit: u64) -> mpsc::Receiver<io::Result<Vec<u8>>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut data = Vec::new();
        let result = input.take(limit + 1).read_to_end(&mut data);
        let _ = tx.send(result.map(|_| data));
    });
    rx
}

fn read(rx: mpsc::Receiver<io::Result<Vec<u8>>>, limit: u64, pnp: bool) -> Result<String> {
    let bytes = rx
        .recv_timeout(Duration::from_secs(2))
        .ok()
        .and_then(|v| v.ok())
        .filter(|v| v.len() <= limit as usize)
        .ok_or(Error("Неполный или слишком длинный ответ Platform-Tools."))?;
    if pnp {
        // Only ASCII USB IDs and compatible class codes are used. PnP output
        // may have OEM code-page labels or zero-padded UTF-16LE ASCII bytes.
        return Ok(String::from_utf8_lossy(&bytes).replace('\0', ""));
    }
    String::from_utf8(bytes)
        .map_err(|_| Error("Кодировка ответа Platform-Tools не поддерживается."))
}

impl Transport for Sdk {
    fn query(&self, request: Request<'_>) -> Result<Response> {
        let tool = request.tool();
        let path = self.file(tool);
        if !path.is_file() {
            return Err(Error("Файл инструмента отсутствует."));
        }
        let mut command = Command::new(path);
        for key in [
            "ANDROID_SERIAL",
            "ADB_SERVER_SOCKET",
            "ANDROID_ADB_SERVER_ADDRESS",
            "ANDROID_ADB_SERVER_PORT",
            "ADB_TRACE",
            "ADB_MDNS_AUTO_CONNECT",
            "FASTBOOT_DEVICE",
        ] {
            command.env_remove(key);
        }
        command.args(request.args()).current_dir(&self.root);
        execute(&mut command, request.timeout(), false)
    }
}

fn execute(command: &mut Command, timeout: Duration, pnp: bool) -> Result<Response> {
    let limit = if pnp { 1024 * 1024 } else { MAX_OUTPUT };
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Error("Не удалось запустить инструмент Android SDK."))?;
    let stdout = capture(child.stdout.take().expect("piped stdout"), limit);
    let stderr = capture(child.stderr.take().expect("piped stderr"), limit);
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error(
                    "Устройство не ответило вовремя. Проверьте подключение и режим.",
                ));
            }
        }
    };
    Ok(Response {
        ok: status.success(),
        stdout: read(stdout, limit, pnp)?,
        stderr: read(stderr, limit, pnp)?,
    })
}

#[cfg(test)]
mod tests;
