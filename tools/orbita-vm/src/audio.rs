//! Output-only QEMU audio. Backend names are enumerated, so no path,
//! network address or input capability can be smuggled into a device flag.
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Output(&'static str);

impl Output {
    fn platform() -> Self {
        if cfg!(target_os = "windows") {
            Self("dsound")
        } else if cfg!(target_os = "macos") {
            Self("coreaudio")
        } else if cfg!(target_os = "linux") {
            Self("alsa")
        } else {
            Self("oss")
        }
    }

    pub(crate) fn extract(args: &[String]) -> Result<(Option<Self>, Vec<String>), String> {
        let mut audio = None;
        let mut other = Vec::new();
        for argument in args {
            let choice = if matches!(argument.as_str(), "--audio" | "--audio=auto") {
                Self::platform()
            } else if let Some(driver) = argument.strip_prefix("--audio=") {
                let name = [
                    "alsa",
                    "pa",
                    "pipewire",
                    "sdl",
                    "oss",
                    "coreaudio",
                    "dsound",
                ]
                .into_iter()
                .find(|s| *s == driver)
                .ok_or("audio expects alsa, pa, pipewire, sdl, oss, coreaudio or dsound")?;
                Self(name)
            } else {
                other.push(argument.clone());
                continue;
            };
            if audio.replace(choice).is_some() {
                return Err("duplicate audio option".into());
            }
        }
        Ok((audio, other))
    }

    pub(crate) fn attach(self, cmd: &mut Command, smoke: bool, arm: bool) {
        // The PCI AC'97 model advertises fixed input pins. No backend
        // voice is created for them. VirtIO additionally exposes only
        // stream zero, the output stream of QEMU's sound device.
        let backend = if smoke { "none" } else { self.0 };
        let card = if arm {
            "virtio-sound-device,streams=1,audiodev=pcm"
        } else {
            "AC97,audiodev=pcm"
        };
        let config = format!(
            "{backend},id=pcm,in.voices=0,out.voices=1,out.frequency=48000,out.channels=2,out.format=s16"
        );
        cmd.args(["-audiodev", &config, "-device", card]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_audio_by_default_no_capture_even_when_enabled() {
        let other = [String::from("--phone"), String::from("--network")];
        assert_eq!(Output::extract(&other), Ok((None, other.to_vec())));
        for option in [
            "--audio",
            "--audio=auto",
            "--audio=pipewire",
            "--audio=dsound",
        ] {
            let args = [other[0].clone(), option.into(), other[1].clone()];
            let (out, rest) = Output::extract(&args).unwrap();
            assert_eq!(rest, other);
            for smoke in [true, false] {
                for arm in [true, false] {
                    let mut cmd = Command::new("qemu");
                    out.unwrap().attach(&mut cmd, smoke, arm);
                    let args = cmd
                        .get_args()
                        .map(|arg| arg.to_str().unwrap())
                        .collect::<Vec<_>>();
                    assert_eq!(args.len(), 4);
                    assert_eq!(args[1].starts_with("none,"), smoke);
                    assert!(args[1].contains(",in.voices=0,out.voices=1,"));
                    assert_eq!(args[3].contains("streams=1,"), arm);
                    assert!(args[3].ends_with("audiodev=pcm"));
                }
            }
        }
    }

    #[test]
    fn inputs_external_options_and_repeated_destinations_are_rejected() {
        for opt in [
            "--audio=",
            "--audio=wav",
            "--audio=alsa,in.voices=1",
            "--audio=pa,server=host",
            "--audio=none",
        ] {
            assert!(Output::extract(&[opt.into()]).is_err());
        }
        assert!(Output::extract(&["--audio".into(), "--audio=alsa".into()]).is_err());
    }
}
