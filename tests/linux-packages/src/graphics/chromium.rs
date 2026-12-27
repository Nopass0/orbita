//! Boot-only Chromium and Google Chrome checks. No browser tab, shell URI, command line or
//! user profile can supply a URL or additional flags to this entry point.
use super::{Store, emit_frame};
use crate::{ports, runtime};

const LOCAL: &str = "file:///home/test.html";
const HTTP: &str = "http://10.0.2.2:18166/test.html";
const HTML: &[u8] = include_bytes!("../../../../scripts/fixtures/chromium/test.html");
const PNG: &str = "/home/chromium.png";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Probe {
    Dom,
    Frame,
    Http,
}

impl Probe {
    fn select(command: &[String]) -> Result<(&'static str, Self), String> {
        let [name] = command else {
            return Err("Chromium diagnostic takes no parameters".into());
        };
        match name.as_str() {
            "@chromium-dom" => Ok(("chromium", Self::Dom)),
            "@chromium-frame" => Ok(("chromium", Self::Frame)),
            "@chromium-http" => Ok(("chromium", Self::Http)),
            "@chrome-dom" => Ok(("chrome", Self::Dom)),
            "@chrome-frame" => Ok(("chrome", Self::Frame)),
            "@chrome-http" => Ok(("chrome", Self::Http)),
            _ => Err("unsupported Chromium diagnostic".into()),
        }
    }

    fn command(self, program: &str) -> Vec<String> {
        let memory = if cfg!(target_os = "orbita") {
            use orbita_sdk::sys::os::{self, Ram};
            Ram::from_info(&os::info()).map(Ram::mib)
        } else {
            None
        };
        self.command_for_ram(program, memory)
    }

    fn command_for_ram(self, program: &str, memory_mib: Option<u64>) -> Vec<String> {
        // Fixed, developer-authored document in an ephemeral root. No
        // switch here may be inherited by the browser, a normal ELF
        // launcher, a download or any user-selected document.
        let mut cmd = vec![
            program,
            "--headless",
            "--disable-gpu",
            "--disable-background-networking",
            "--no-first-run",
            // This one-shot test has no desktop default-browser setting,
            // background updater or persistent shader cache.
            "--no-default-browser-check",
            "--disable-component-update",
            "--disable-gpu-shader-disk-cache",
            "--disable-dev-shm-usage",
            "--disable-breakpad",
            "--disable-crash-reporter",
            "--disable-crashpad-for-testing",
            "--user-data-dir=/tmp/orbita-chromium-probe",
        ];
        if Some(program) == ports::entry("chromium") {
            // Only the existing, boot-only Chromium fixture. Do not
            // transfer its process model to a separate browser profile.
            cmd.extend([
                "--no-sandbox",
                "--no-zygote",
                "--single-process",
                "--password-store=basic",
            ]);
        } else {
            // Keep Chrome's process sandbox intact. Isolate background
            // work from the measured document and use the single virtual
            // CPU exposed to the Linux ABI for software rasterization.
            cmd.extend([
                "--disable-default-apps",
                "--disable-component-extensions-with-background-pages",
                "--disable-features=OptimizationHints,OptimizationGuideModelDownloading,OptimizationGuideOnDeviceModel,MediaRouter,Translate",
                "--num-raster-threads=1",
            ]);
        }
        // Chrome's renderer asks for 512 MiB of writable V8 code pages
        // per process. On small guests, run the fixed JS test in V8's own
        // interpreter and avoid unused background extension renderers.
        if Some(program) == ports::entry("chrome") && memory_mib.is_none_or(|n| n < 6144) {
            cmd.extend([
                "--js-flags=--jitless",
                "--renderer-process-limit=1",
                "--disable-extensions",
                "--disable-sync",
            ]);
        }
        match self {
            Self::Dom => cmd.push("--dump-dom"),
            Self::Frame | Self::Http => {
                cmd.push("--window-size=800,450");
                cmd.push("--screenshot=/home/chromium.png");
            }
        }
        cmd.push(if self == Self::Http { HTTP } else { LOCAL });
        cmd.into_iter().map(String::from).collect()
    }

    fn run(
        self,
        mut fs: Store,
        profile: &str,
        run: impl FnOnce(&mut Store, &[String], bool) -> Result<i32, String>,
    ) -> Result<Option<crate::store::Bytes>, String> {
        fs.files.remove(PNG);
        if self != Self::Http {
            fs.insert("/home/test.html", HTML.to_vec());
        }
        let program = ports::entry(profile).ok_or("missing browser profile")?;
        let code = run(&mut fs, &self.command(program), self == Self::Http)?;
        if code != 0 {
            return Err(format!("{profile} diagnostic exited with {code}"));
        }
        if self == Self::Dom {
            return Ok(None);
        }
        let data = fs.files.remove(PNG).ok_or("missing Chromium screenshot")?;
        if data.len() > 256 << 10
            || !data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
            || data.get(16..24) != Some(&[0, 0, 3, 32, 0, 0, 1, 194])
        {
            return Err("unexpected Chromium PNG size or format".into());
        }
        Ok(Some(data))
    }
}

/// Read only the pinned Chromium dependency closure from the boot archive.
/// Discard the temporary root and profile after a single invocation.
pub(in crate::graphics) fn run(
    source: &mut Store,
    command: &[String],
    trace: bool,
) -> Result<(), String> {
    let (profile, probe) = Probe::select(command)?;
    let fs = ports::chromium_fixture(source, profile)?;
    let start = std::time::Instant::now();
    let image = probe.run(fs, profile, |fs, args, http| {
        runtime::run_chromium_fixture(fs, args, trace, http)
    });
    println!(
        "elf: browser engine={profile} run_us={}",
        start.elapsed().as_micros()
    );
    if let Some(image) = image? {
        emit_frame(profile, "PNG", &image)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_only_accepts_static_commands_for_the_pinned_profile() {
        assert!(Probe::select(&[]).is_err());
        for (profile, program) in [
            ("chromium", "/usr/lib/chromium/chromium"),
            ("chrome", "/opt/google/chrome/chrome"),
        ] {
            for kind in ["dom", "frame", "http"] {
                let name = format!("@{profile}-{kind}");
                let (selected, probe) = Probe::select(std::slice::from_ref(&name)).unwrap();
                assert_eq!(selected, profile);
                assert!(Probe::select(&[name, "http://example.org/".into()]).is_err());
                let command = probe.command(ports::entry(selected).unwrap());
                assert_eq!(command[0], program);
                assert_eq!(
                    command.last().unwrap(),
                    if kind == "http" { HTTP } else { LOCAL }
                );
                assert_eq!(command.iter().filter(|arg| arg.contains("://")).count(), 1);
                assert_eq!(command.iter().any(|a| a == "--dump-dom"), kind == "dom");
            }
        }
        for name in [
            "chromium",
            "@chromium",
            "@chromium-http ",
            "@chromium-http/",
            "@chrome",
            "@chrome-http ",
            "@chrome-frame/",
            "@servo-dom",
        ] {
            assert!(Probe::select(&[name.into()]).is_err());
        }
    }

    #[test]
    fn chrome_probes_keep_the_default_process_sandbox() {
        let program = ports::entry("chrome").unwrap();
        for action in [Probe::Dom, Probe::Frame, Probe::Http] {
            for mib in [Some(4096), Some(6144), None] {
                let args = action.command_for_ram(program, mib);
                for arg in &args {
                    assert!(!arg.contains("sandbox") && !arg.contains("zygote"));
                    assert_ne!(arg, "--single-process");
                    assert!(!arg.contains("--ignore-certificate"));
                    assert!(!arg.contains("password-store"));
                }
                assert!(args.iter().any(|arg| arg == "--num-raster-threads=1"));
            }
        }
    }

    #[test]
    fn small_guests_run_the_same_script_with_the_v8_interpreter() {
        let chrome = ports::entry("chrome").unwrap();
        for mib in [Some(4096), Some(6144), None] {
            let args = Probe::Dom.command_for_ram(chrome, mib);
            assert_eq!(
                args.iter().any(|arg| arg == "--js-flags=--jitless"),
                mib != Some(6144)
            );
            assert!(args.iter().any(|arg| arg == "--dump-dom"));
            assert_eq!(args.last().unwrap(), LOCAL);
        }
        let args = Probe::Dom.command_for_ram(ports::entry("chromium").unwrap(), Some(2048));
        assert!(!args.iter().any(|arg| arg.starts_with("--js-flags=")));
    }

    #[test]
    fn missing_stale_or_failed_output_never_proves_paint() {
        let mut fs = Store::new();
        fs.insert(PNG, b"stale".to_vec());
        fs.insert("/home/test.html", b"other".to_vec());
        let no_image = Probe::Frame.run(fs, "chromium", |fs, _, ip| {
            assert!(!ip && !fs.files.contains_key(PNG));
            assert_eq!(fs.files["/home/test.html"].as_slice(), HTML);
            Ok(0)
        });
        assert!(no_image.is_err());
        for code in [0, 1] {
            let result = Probe::Http.run(Store::new(), "chrome", |fs, _, ip| {
                assert!(ip && !fs.files.contains_key("/home/test.html"));
                fs.insert(PNG, b"corrupt".to_vec());
                Ok(code)
            });
            assert!(result.is_err());
        }
    }

    #[test]
    fn diagnostic_does_not_accept_an_unverified_executable() {
        let mut fs = Store::new();
        fs.insert("/home/documents", vec![3]);
        for profile in ["chromium", "chrome"] {
            fs.insert(ports::entry(profile).unwrap(), vec![1]);
            fs.insert(&format!("/archives/{profile}"), vec![2]);
            let error = run(&mut fs, &[format!("@{profile}-frame")], false).unwrap_err();
            assert!(error.contains("missing") || error.contains("checksum"));
            assert_eq!(fs.files["/home/documents"].as_slice(), &[3]);
        }
        assert!(ports::chromium_fixture(&mut fs, "node").is_err());
    }
}
