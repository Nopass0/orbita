//! Validate the command line before opening a window or touching the playlist.
use crate::player::{Clock, Speed};

pub(super) const USAGE: &str =
    "video [--volume 0..100] [--speed 0.5|0.75|1|1.25|1.5|2] [--start seconds|--frame 1..] [--paused] [--loop|--once] [--stats] [--] [file|folder]";

#[derive(Default, Clone, Copy)]
pub(super) struct Launch {
    pub(super) volume: Option<u16>,
    pub(super) start_ms: u64,
    pub(super) frame: Option<usize>,
    pub(super) stats: bool,
    speed: Speed,
    paused: bool,
    repeat: Option<bool>,
}

impl Launch {
    pub(super) fn parse(mut args: impl Iterator<Item = String>) -> Option<(Self, Option<String>)> {
        let mut launch = Self::default();
        let mut positioned = false;
        let mut source = None;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--speed" => launch.speed = Speed::parse(&args.next()?)?,
                "--stats" => launch.stats = true,
                "--volume" => {
                    let percent: u16 = args.next()?.parse().ok()?;
                    if percent > 100 { return None; }
                    launch.volume = Some(percent * 10);
                }
                "--start" if !positioned => {
                    launch.start_ms = args.next()?.parse::<u64>().ok()?.checked_mul(1000)?;
                    positioned = true;
                }
                "--frame" if !positioned => {
                    launch.frame = Some(args.next()?.parse::<usize>().ok()?.checked_sub(1)?);
                    launch.paused = true;
                    positioned = true;
                }
                "--paused" => launch.paused = true,
                "--loop" => launch.repeat = Some(true),
                "--once" => launch.repeat = Some(false),
                "--" if source.is_none() => {
                    source = Some(args.next()?);
                    if args.next().is_some() { return None; }
                    break;
                }
                _ if arg.starts_with('-') || source.is_some() => return None,
                _ => source = Some(arg),
            }
        }
        if source.as_deref() == Some("") { return None; }
        Some((launch, source))
    }

    pub(super) fn apply(self, clock: &mut Clock) {
        clock.position = self.start_ms.min(clock.duration);
        clock.speed = self.speed;
        clock.playing = !self.paused && clock.position < clock.duration;
        if let Some(repeat) = self.repeat { clock.repeat = repeat; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Option<(Launch, Option<String>)> {
        Launch::parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn speed_accepts_only_exact_supported_ratios() {
        for value in ["0.5", "0.75", "1", "1.25", "1.5", "2"] {
            let (opts, _) = parse(&["--speed", value, "--start", "3"]).unwrap();
            let mut clock = Clock::start(8000, false, 100);
            opts.apply(&mut clock);
            assert_eq!(clock.speed.label(), value);
            clock.advance(1100);
            assert_eq!(clock.position, 3000 + u64::from(clock.speed.quarters()) * 250);
        }
        for value in ["0", "-1", "", "1.9", "inf", "NaN", "999"] {
            assert!(parse(&["--speed", value]).is_none());
        }
    }

    #[test]
    fn frame_numbers_are_one_based_and_exclusive_with_start() {
        let (opts, _) = parse(&["--frame", "1"]).unwrap();
        assert_eq!(opts.frame, Some(0));
        assert!(opts.paused);
        for args in [["--start", "0", "--frame", "1"], ["--frame", "5", "--start", "1"]] {
            assert!(parse(&args).is_none());
        }
        assert!(parse(&["--frame", "0"]).is_none());
    }

    #[test]
    fn launch_keeps_the_source_and_applies_the_initial_position_and_volume() {
        let (options, path) = parse(&["--volume", "40", "--start", "2", "--paused",
            "--loop", "/home/user/Мой клип.mp4"]).unwrap();
        assert_eq!(path.as_deref(), Some("/home/user/Мой клип.mp4"));
        assert_eq!(options.volume, Some(400));
        let mut clock = Clock::start(8000, false, 10);
        options.apply(&mut clock);
        clock.advance(2010);
        assert_eq!(clock.position, 2000);
        assert!(clock.repeat && !clock.playing);
        let (options, path) = parse(&["--start", "10", "--volume", "0", "--once"]).unwrap();
        assert_eq!(path, None);
        assert_eq!(options.volume, Some(0));
        options.apply(&mut clock);
        assert_eq!(clock.position, 8000);
        assert!(!clock.repeat && !clock.playing);
    }

    #[test]
    fn defaults_preserve_playback_and_invalid_options_never_become_file_names() {
        let mut clock = Clock::start(8000, true, 10);
        assert!(!parse(&[]).unwrap().0.stats);
        assert!(parse(&["--stats", "--start", "3"]).unwrap().0.stats);
        parse(&[]).unwrap().0.apply(&mut clock);
        assert!(clock.playing && clock.repeat);
        assert_eq!(parse(&["--", "--clip.mp4"]).unwrap().1.as_deref(), Some("--clip.mp4"));
        for args in [&["--volume", "101"], &["--volume", "-1"], &["--start", "-1"],
            &["--start", "18446744073709551615"], &["a.mp4", "b.mp4"]] {
            assert!(parse(args).is_none());
        }
        for arg in ["--", "--start", "--volume", "--unknown", ""] {
            assert!(parse(&[arg]).is_none());
        }
    }
}
