//! CPU and desktop geometry for the *explicit* QEMU reference path.
//! No-flag runs remain reproducible offline TCG tests.
use super::Guest;
use std::{path::Path, process::Command};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Engine {
    #[default]
    Tcg,
    Kvm,
    Whpx,
    PreferKvm,
    PreferWhpx,
}

impl Engine {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Tcg => "tcg",
            Self::Kvm => "kvm",
            Self::Whpx => "whpx",
            Self::PreferKvm => "kvm-or-tcg",
            Self::PreferWhpx => "whpx-or-tcg",
        }
    }

    pub(super) fn attach(self, cmd: &mut Command, network: bool) {
        match self {
            Self::Kvm | Self::PreferKvm => {
                cmd.args(["-accel", "kvm"]);
            }
            Self::Whpx | Self::PreferWhpx => {
                cmd.args(["-accel", "whpx,kernel-irqchip=off"]);
            }
            Self::Tcg => {}
        }
        if matches!(self, Self::Tcg | Self::PreferKvm | Self::PreferWhpx) {
            cmd.args(["-accel", "tcg"]);
        }
        // "host" fails under TCG. "max" follows the selected accelerator.
        // qemu64 needs explicit RDRAND for the SDK's TLS entropy checks.
        let cpu = match self {
            Self::Tcg if network => "qemu64,+rdrand",
            Self::Tcg => "qemu64",
            Self::Kvm => "host",
            _ => "max",
        };
        cmd.args(["-cpu", cpu]);
    }
}

#[derive(Default, Debug)]
pub(crate) struct Tuning {
    engine: Option<Engine>,
    pub(super) mode: Option<String>,
}

impl Tuning {
    pub(crate) fn extract(args: &[String]) -> Result<(Self, Vec<String>), String> {
        let mut tuning = Self {
            engine: Some(Engine::Tcg),
            mode: None,
        };
        let mut accel = false;
        let mut rest = Vec::new();
        for arg in args {
            if let Some(name) = arg.strip_prefix("--accel=") {
                if accel {
                    return Err("duplicate --accel".into());
                }
                accel = true;
                tuning.engine = match name {
                    "tcg" => Some(Engine::Tcg),
                    "kvm" => Some(Engine::Kvm),
                    "whpx" => Some(Engine::Whpx),
                    "auto" => None,
                    _ => return Err("reference --accel expects auto, kvm, whpx or tcg".into()),
                };
            } else if let Some(mode) = arg.strip_prefix("--resolution=") {
                if tuning.mode.is_some()
                    || !matches!(
                        mode,
                        "1024x768" | "1280x720" | "1366x768" | "1600x900" | "1920x1080"
                    )
                {
                    return Err("expected one supported desktop --resolution=WIDTHxHEIGHT".into());
                }
                tuning.mode = Some(mode.to_owned());
            } else {
                rest.push(arg.clone());
            }
        }
        Ok((tuning, rest))
    }

    pub(super) fn resolve(&self, guest: Guest, program: &Path) -> Result<Engine, String> {
        if self.mode.is_some() && guest != Guest::Desktop {
            return Err("--resolution is only for the single desktop GOP profile".into());
        }
        if let Some(engine) = self.engine {
            return Ok(engine);
        }
        let linux = cfg!(all(target_os = "linux", target_arch = "x86_64"));
        let windows = cfg!(all(windows, target_arch = "x86_64"));
        if !windows && !(linux && Path::new("/dev/kvm").exists()) {
            return Ok(Engine::Tcg);
        }
        // A second -accel allows runtime fallback. A backend compiled out
        // of this QEMU, however, must not be named even as the first choice.
        let list = Command::new(program)
            .args(["-accel", "help"])
            .output()
            .map_err(|e| format!("cannot inspect QEMU accelerators: {e}"))?;
        let text = String::from_utf8_lossy(&list.stdout);
        Ok(if linux && text.split_whitespace().any(|a| a == "kvm") {
            Engine::PreferKvm
        } else if windows && text.split_whitespace().any(|a| a == "whpx") {
            Engine::PreferWhpx
        } else {
            Engine::Tcg
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn split(line: &str) -> Result<(Tuning, Vec<String>), String> {
        Tuning::extract(
            &line
                .split_ascii_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        )
    }
    #[test]
    fn validates_mode_before_launch_and_keeps_other_flags() {
        let (t, rest) = split("--network --resolution=1280x720 --accel=auto --smoke").unwrap();
        assert_eq!(t.mode.as_deref(), Some("1280x720"));
        assert_eq!(t.engine, None);
        assert_eq!(rest, ["--network", "--smoke"]);
        for guest in [
            Guest::Phone,
            Guest::Virgl,
            Guest::Vulkan,
            Guest::Displays(2),
        ] {
            assert!(t.resolve(guest, Path::new("missing")).is_err());
        }
        assert_eq!(split("").unwrap().0.engine, Some(Engine::Tcg));
        for s in [
            "--accel=auto --accel=tcg",
            "--accel=wrong",
            "--resolution=0x1",
            "--resolution=1280x720 --resolution=1280x720",
            "--resolution=1024x768,debug",
        ] {
            assert!(split(s).is_err());
        }
    }

    #[test]
    fn only_auto_requests_a_fallback_and_a_compatible_cpu() {
        for engine in [
            Engine::Kvm,
            Engine::Whpx,
            Engine::PreferKvm,
            Engine::PreferWhpx,
        ] {
            let mut cmd = Command::new("qemu");
            engine.attach(&mut cmd, true);
            let args = cmd
                .get_args()
                .map(|s| s.to_str().unwrap())
                .collect::<Vec<_>>();
            let auto = matches!(engine, Engine::PreferKvm | Engine::PreferWhpx);
            assert_eq!(args.contains(&"tcg"), auto);
            assert_eq!(args.iter().filter(|s| **s == "-cpu").count(), 1);
            assert_eq!(
                args.last().copied(),
                Some(if engine == Engine::Kvm { "host" } else { "max" })
            );
        }
    }
}
