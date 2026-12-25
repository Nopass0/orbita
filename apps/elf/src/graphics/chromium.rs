//! Boot-only Chromium checks. No browser tab, shell URI, command line or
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
    fn select(command: &[String]) -> Result<Self, String> {
        let [name] = command else {
            return Err("Chromium diagnostic takes no parameters".into());
        };
        match name.as_str() {
            "@chromium-dom" => Ok(Self::Dom),
            "@chromium-frame" => Ok(Self::Frame),
            "@chromium-http" => Ok(Self::Http),
            _ => Err("unsupported Chromium diagnostic".into()),
        }
    }

    fn command(self) -> Vec<String> {
        // The guest does not implement Linux namespaces. These switches
        // belong only to this fixed, developer-authored diagnostic in a
        // fresh overlay. They must never be inherited by the browser,
        // normal ELF launcher, downloads, or any user-selected document.
        let mut cmd = vec![
            "/usr/lib/chromium/chromium",
            "--headless",
            "--disable-gpu",
            "--disable-background-networking",
            "--no-first-run",
            "--disable-dev-shm-usage",
            "--no-sandbox",
            "--no-zygote",
            "--single-process",
            "--disable-breakpad",
            "--disable-crash-reporter",
            "--disable-crashpad-for-testing",
            "--password-store=basic",
            "--user-data-dir=/tmp/orbita-chromium-probe",
        ];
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
        run: impl FnOnce(&mut Store, &[String], bool) -> Result<i32, String>,
    ) -> Result<Option<crate::store::Bytes>, String> {
        fs.files.remove(PNG);
        if self != Self::Http {
            fs.insert("/home/test.html", HTML.to_vec());
        }
        let code = run(&mut fs, &self.command(), self == Self::Http)?;
        if code != 0 {
            return Err(format!("Chromium diagnostic exited with {code}"));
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
    let probe = Probe::select(command)?;
    let fs = ports::chromium_fixture(source)?;
    let image = probe.run(fs, |fs, args, http| {
        runtime::run_chromium_fixture(fs, args, trace, http)
    })?;
    if let Some(image) = image {
        emit_frame("chromium", "PNG", &image)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_only_accepts_the_three_static_commands() {
        assert!(Probe::select(&[]).is_err());
        for name in ["@chromium-dom", "@chromium-frame", "@chromium-http"] {
            let probe = Probe::select(&[name.into()]).unwrap();
            assert!(Probe::select(&[name.into(), "http://example.org/".into()]).is_err());
            let command = probe.command();
            let url = command.last().unwrap();
            assert_eq!(url, if probe == Probe::Http { HTTP } else { LOCAL });
            assert_eq!(command.iter().filter(|arg| arg.contains("://")).count(), 1);
            assert_eq!(
                command.iter().any(|a| a == "--dump-dom"),
                probe == Probe::Dom
            );
        }
        for name in [
            "chromium",
            "@chromium",
            "@chromium-http ",
            "@chromium-http/",
        ] {
            assert!(Probe::select(&[name.into()]).is_err());
        }
    }

    #[test]
    fn missing_stale_or_failed_output_never_proves_paint() {
        let mut fs = Store::new();
        fs.insert(PNG, b"stale".to_vec());
        fs.insert("/home/test.html", b"other".to_vec());
        let no_image = Probe::Frame.run(fs, |fs, _, ip| {
            assert!(!ip && !fs.files.contains_key(PNG));
            assert_eq!(fs.files["/home/test.html"].as_slice(), HTML);
            Ok(0)
        });
        assert!(no_image.is_err());
        for code in [0, 1] {
            let result = Probe::Http.run(Store::new(), |fs, _, ip| {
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
        fs.insert("/usr/lib/chromium/chromium", vec![1]);
        fs.insert("/archives/chromium", vec![2]);
        fs.insert("/home/documents", vec![3]);
        let error = run(&mut fs, &["@chromium-frame".into()], false).unwrap_err();
        assert!(error.contains("missing") || error.contains("checksum"));
        assert_eq!(fs.files["/home/documents"].as_slice(), &[3]);
    }
}
