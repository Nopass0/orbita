//! Discover bounded subtitle sidecars in the movie's own directory.
//! Retain only the selected track. Try one alternative on a malformed default.
use super::{LIMIT, Track};
use crate::system::{SystemPort, parent_path};
use alloc::{format, string::String, vec::Vec};
use orbita_abi::appearance::Language;

const TRACKS: usize = 12;

struct Sidecar {
    path: String,
    code: String,
    web: bool,
}

impl Sidecar {
    fn parse(folder: &str, stem: &str, name: &str) -> Option<Self> {
        if name.len() > 512
            || name
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '\\'))
        {
            return None;
        }
        let (base, ext) = name.rsplit_once('.')?;
        let web = ext.eq_ignore_ascii_case("vtt");
        if !web && !ext.eq_ignore_ascii_case("srt") {
            return None;
        }
        if !base.get(..stem.len())?.eq_ignore_ascii_case(stem) {
            return None;
        }
        let code = match base.get(stem.len()..)? {
            "" => "",
            suffix => {
                let code = suffix.strip_prefix('.')?;
                let mut pieces = code.split('-');
                let primary = pieces.next()?;
                if code.len() > 24
                    || !(2..=3).contains(&primary.len())
                    || !primary.bytes().all(|c| c.is_ascii_alphabetic())
                    || !pieces.all(|s| {
                        (1..=8).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric())
                    })
                {
                    return None;
                }
                code
            }
        };
        Some(Self {
            path: format!("{}/{}", folder.trim_end_matches('/'), name),
            code: code.to_ascii_lowercase(),
            web,
        })
    }

    fn read(&self, sys: &mut dyn SystemPort) -> Option<Track> {
        let bytes = sys.read_limited(&self.path, LIMIT)?;
        if bytes.len() > LIMIT {
            return None;
        }
        if self.web {
            Track::web(&bytes)
        } else {
            Track::parse(core::str::from_utf8(&bytes).ok()?)
        }
    }

    fn matches(&self, lang: Language) -> bool {
        let code = self.code.split('-').next().unwrap_or_default();
        code == lang.key() || matches!((code, lang.key()), ("rus", "ru") | ("eng", "en"))
    }

    fn label(&self, lang: Language) -> String {
        let kind = if self.web { "WebVTT" } else { "SRT" };
        let name = super::language_label(&self.code, lang);
        format!("{name} · {kind}")
    }
}

#[derive(Default)]
pub(in crate::apps::video) struct Local {
    entries: Vec<Sidecar>,
    current: Option<(usize, Track)>,
    attempted: bool,
    pub(in crate::apps::video) style: super::SubtitleStyle,
}

impl Local {
    pub(in crate::apps::video) fn new(path: Option<&str>, sys: &mut dyn SystemPort) -> Self {
        let mut local = Self::default();
        let Some(path) = path else { return local };
        let Some((stem, _)) = path.rsplit('/').next().and_then(|s| s.rsplit_once('.')) else {
            return local;
        };
        if stem.is_empty() {
            return local;
        }
        let folder = parent_path(path);
        let Ok(dir) = sys.list_dir(&folder) else {
            return local;
        };
        for entry in dir {
            if entry.is_dir || entry.size == 0 || entry.size > LIMIT as u64 {
                continue;
            }
            if let Some(sidecar) = Sidecar::parse(&folder, stem, &entry.name) {
                local.entries.push(sidecar);
                if local.entries.len() == TRACKS {
                    break;
                }
            }
        }
        local
            .entries
            .sort_unstable_by(|a, b| (&a.code, !a.web).cmp(&(&b.code, !b.web)));
        local
    }

    pub(in crate::apps::video) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(in crate::apps::video) fn available(&self) -> bool {
        !self.entries.is_empty()
    }

    pub(in crate::apps::video) fn initialize(&mut self, sys: &mut dyn SystemPort, lang: Language) {
        if self.attempted {
            return;
        }
        self.attempted = true;
        // One broken translation should not hide the companion SRT.
        // Limit first-open work to two reads even in a full directory.
        let find = |skip: Option<usize>| {
            self.entries
                .iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != skip)
                .min_by_key(|(_, file)| (!file.matches(lang), !file.code.is_empty()))
                .map(|(index, _)| index)
        };
        let Some(index) = find(None) else { return };
        let alternative = find(Some(index));
        if !self.choose(sys, index)
            && let Some(next) = alternative
        {
            self.choose(sys, next);
        }
    }

    pub(in crate::apps::video) fn choose(
        &mut self,
        sys: &mut dyn SystemPort,
        index: usize,
    ) -> bool {
        if self.current.as_ref().is_some_and(|(i, _)| *i == index) {
            return true;
        }
        let Some(track) = self.entries.get(index).and_then(|s| s.read(sys)) else {
            return false;
        };
        self.current = Some((index, track));
        true
    }

    pub(in crate::apps::video) fn selected(&self) -> Option<usize> {
        self.current.as_ref().map(|s| s.0)
    }

    pub(in crate::apps::video) fn track(&self) -> Option<&Track> {
        self.current.as_ref().map(|s| &s.1)
    }

    pub(in crate::apps::video) fn labels(&self, lang: Language) -> Vec<String> {
        self.entries.iter().map(|s| s.label(lang)).collect()
    }
}

#[cfg(all(test, feature = "system"))]
impl Track {
    pub(in crate::apps::video) fn load(path: &str, sys: &mut dyn SystemPort) -> Option<Self> {
        Local::new(Some(path), sys).entries.first()?.read(sys)
    }
}

#[test]
fn local_languages_accept_bcp_47_without_matching_another_movie_or_subdirectory() {
    for file in [
        "Movie.ru.vtt",
        "Movie.EN-US.SRT",
        "movie.vtt",
        "movie.zh-Hant-tw.vtt",
    ] {
        assert!(Sidecar::parse("/a", "movie", file).is_some(), "{file}");
    }
    for file in [
        "Movie.bad-code.exe",
        "Movie..vtt",
        "Movie.en.vtt/other.srt",
        "MovieC.vtt",
        "Movie.e.vtt",
        "Movie.en--GB.srt",
        "Movie.en.2.srt",
        "../Movie.srt",
    ] {
        assert!(Sidecar::parse("/a", "movie", file).is_none(), "{file}");
    }
}

#[cfg(feature = "system")]
#[test]
fn a_corrupt_preferred_translation_falls_back_without_discarding_a_loaded_track() {
    let mut sys = crate::system::DemoSystem::boxed();
    let data = b"WEBVTT\n\n00:00.000 --> 00:03.000\nEnglish";
    sys.write_file("/home/user/film.rus.vtt", b"WEBVTT\n\nincomplete")
        .unwrap();
    sys.write_file("/home/user/film.eng.vtt", data).unwrap();
    sys.write_file(
        "/home/user/film.srt",
        b"1\n00:00:00,000 --> 00:00:03,000\nOriginal",
    )
    .unwrap();
    let mut local = Local::new(Some("/home/user/film.avi"), sys.as_mut());
    local.initialize(sys.as_mut(), Language::Russian);
    assert_eq!(local.track().unwrap().at(1.), Some("Original"));
    assert!(!local.choose(sys.as_mut(), 2));
    assert_eq!(local.track().unwrap().at(1.), Some("Original"));
    let mut local = Local::new(Some("/home/user/film.avi"), sys.as_mut());
    local.initialize(sys.as_mut(), Language::English);
    assert_eq!(local.track().unwrap().at(1.), Some("English"));
}
