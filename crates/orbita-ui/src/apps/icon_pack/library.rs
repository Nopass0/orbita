//! Named icon library. A menu owns a list of names, never an index into a
//! live directory. Copying an icon to an app detaches it from the source.
use super::*;
use alloc::collections::BTreeMap;
use orbita_abi::appearance::Language;

/// Stable keys in storage, with disjoint namespaces for Files and folders.
/// The selector stores only an index into this immutable list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    App(AppKind),
    File(documents::Kind),
}

impl From<AppKind> for Target {
    fn from(app: AppKind) -> Self {
        Self::App(app)
    }
}

impl Target {
    pub(crate) fn all() -> impl Iterator<Item = Self> {
        AppKind::ALL.into_iter().map(Self::App)
            .chain(documents::Kind::ALL.iter().copied().map(Self::File))
    }

    pub(super) fn destination(self) -> String {
        match self {
            Self::App(app) => format!("/home/user/.orbita-icon-{}.png", app.key()),
            Self::File(kind) => format!("/home/user/.orbita-file-icon-{}.png", kind.key()),
        }
    }

    pub(crate) fn title(self, language: Language) -> &'static str {
        match self {
            Self::App(app) => app.title_in(language),
            Self::File(kind) => kind.title(language),
        }
    }

    pub(in crate::apps) fn glyph(self) -> Icon {
        match self {
            Self::App(app) => app.glyph(),
            Self::File(kind) => kind.fallback(),
        }
    }

    pub(in crate::apps) fn request(self, path: String) -> crate::apps::Request {
        use crate::apps::Request;
        match self {
            Self::App(app) => Request::Icon(app, path),
            Self::File(kind) => Request::FileIcon(kind, path),
        }
    }
}


const DIRECTORY: &str = "/home/user/Icons";
const LIMIT: usize = 32;

pub(crate) fn valid_name(name: &str) -> bool {
    (1..=52).contains(&name.len())
        && name.trim() == name
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.' | '(' | ')'))
}

fn label(path: &str) -> Option<&str> {
    let (name, ext) = path.rsplit('/').next()?.rsplit_once('.')?;
    (ext.eq_ignore_ascii_case("png") && valid_name(name)).then_some(name)
}

pub(super) fn read(sys: &mut dyn SystemPort, path: &str) -> Result<(Vec<u8>, Tile), String> {
    let invalid = "Нужен PNG до 256×256 и 256 КиБ в домашней папке";
    if !path.starts_with("/home/user/")
        || path
            .split('/')
            .skip(1)
            .any(|s| matches!(s, "" | "." | ".."))
        || !sys.list_dir(&parent_path(path))?.iter().any(|e| {
            !e.is_dir
                && e.size <= MAX_BYTES as u64
                && Some(e.name.as_str()) == path.rsplit('/').next()
        })
    {
        return Err(invalid.into());
    }
    let bytes = sys.read_limited(path, MAX_BYTES).ok_or(invalid)?;
    let tile = decode(&bytes).ok_or(invalid)?;
    Ok((bytes, tile))
}

impl Icons {
    pub(in crate::apps) fn load_library(&mut self, sys: &mut dyn SystemPort) {
        let mut entries = BTreeMap::new();
        let mut candidates = 0;
        for entry in sys.list_dir(DIRECTORY).unwrap_or_default() {
            if entry.is_dir || entry.size > MAX_BYTES as u64 {
                continue;
            }
            let Some(name) = label(&entry.name) else {
                continue;
            };
            if candidates == LIMIT {
                break;
            }
            candidates += 1;
            if let Some(raw) = sys.read_limited(&format!("{DIRECTORY}/{}", entry.name), MAX_BYTES)
                && let Some(tile) = decode(&raw)
            {
                entries.insert(String::from(name), tile);
            }
        }
        self.library = entries;
    }

    pub(crate) fn names(&self) -> Vec<String> {
        self.library.keys().cloned().collect()
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<Tile> {
        self.library.get(name).cloned()
    }

    pub(in crate::apps) fn assigned(&self, kind: Target) -> Option<&Tile> {
        self.overrides.iter().find_map(|(key, tile)| (*key == kind).then_some(tile))
    }

    pub(crate) fn installed(&self, kind: impl Into<Target>) -> Option<&str> {
        let tile = self.assigned(kind.into())?;
        Some(
            self.library
                .iter()
                .find_map(|(name, t)| (tile.0 == t.0).then_some(name.as_str()))
                .unwrap_or(""),
        )
    }

    pub(crate) fn import(
        &mut self,
        sys: &mut dyn SystemPort,
        path: &str,
    ) -> Result<String, String> {
        let name = label(path).ok_or("Нужен .png с буквами и цифрами в имени до 52 байт")?;
        let (bytes, tile) = read(sys, path)?;
        sys.mkdir(DIRECTORY)?;
        let files = sys.list_dir(DIRECTORY)?;
        let mut count = 0;
        let mut found = false;
        for file in files {
            if let Some(old) = label(&file.name) {
                if !file.is_dir && file.size <= MAX_BYTES as u64 {
                    count += 1;
                }
                if old == name {
                    if file.is_dir || path != format!("{DIRECTORY}/{}", file.name) {
                        return Err("Имя уже занято в коллекции".into());
                    }
                    found = true;
                }
            }
        }
        if count + usize::from(!found) > LIMIT {
            return Err(format!("В коллекции до {LIMIT} значков"));
        }
        if !found {
            sys.write_file(&format!("{DIRECTORY}/{name}.png"), &bytes)?;
        }
        self.library.insert(name.into(), tile);
        Ok(name.into())
    }

    pub(super) fn resolve(
        &self,
        sys: &mut dyn SystemPort,
        name: &str,
    ) -> Result<(Vec<u8>, Tile), String> {
        let current = self.library.get(name).ok_or("Значок не установлен")?;
        let leaf = sys
            .list_dir(DIRECTORY)?
            .into_iter()
            .find(|f| !f.is_dir && label(&f.name) == Some(name))
            .ok_or("Нет файла в коллекции")?
            .name;
        let (raw, tile) = read(sys, &format!("{DIRECTORY}/{leaf}"))?;
        if tile.0 != current.0 {
            return Err("Значок изменён, обновите коллекцию".into());
        }
        Ok((raw, tile))
    }
}

pub(crate) fn draw(ui: &mut Ui, key: &str, r: Rect) -> bool {
    let Some(tile) = ui.app_icons.lookup(key) else {
        return false;
    };
    ui.p.bitmap_card(r, 0., ui.theme.accent, || Some(tile));
    true
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::system::DemoSystem;
    const SOURCE: &str = "/home/user/Лес 2.PNG";
    const COPY: &str = "/home/user/Icons/Лес 2.png";
    const PNG: &[u8] = include_bytes!("../../../../../assets/wallpapers/previews/alpine.png");

    #[test]
    fn import_install_restart_and_remove_are_independent() {
        let mut port = DemoSystem::boxed();
        let sys = port.as_mut();
        let mut icons = Icons::default();
        let app = AppKind::Calculator;
        sys.write_file(SOURCE, PNG).unwrap();
        assert_eq!(icons.import(sys, SOURCE).unwrap(), "Лес 2");
        assert_eq!(icons.names(), ["Лес 2"]);
        sys.remove(SOURCE).unwrap();
        assert_eq!(sys.read_file(COPY).unwrap(), PNG);
        icons.install(sys, app, "@Лес 2").unwrap();
        let mut restored = Icons::default();
        restored.restore(sys);
        assert_eq!(restored.installed(app), Some("Лес 2"));
        sys.remove(COPY).unwrap();
        restored.restore(sys);
        assert_eq!(restored.installed(app), Some(""));
        assert_eq!(sys.read_file(&Target::App(app).destination()).unwrap(), PNG);
        restored.install(sys, app, "default").unwrap();
        restored.restore(sys);
        assert_eq!(restored.installed(app), None);
        assert!(sys.read_file(&Target::App(app).destination()).is_err());
    }

    #[test]
    fn folders_and_files_keep_their_own_png_and_follow_user_switches() {
        let mut alice = DemoSystem::boxed();
        let mut bob = DemoSystem::boxed();
        let sys = alice.as_mut();
        let mut icons = Icons::default();
        let folder = Target::File(documents::Kind::Folder);
        let pdf = Target::File(documents::Kind::Pdf);
        sys.write_file(SOURCE, PNG).unwrap();
        icons.import(sys, SOURCE).unwrap();
        icons.install(sys, folder, "@Лес 2").unwrap();
        icons.install(sys, pdf, SOURCE).unwrap();
        assert_eq!(icons.installed(folder), Some("Лес 2"));
        assert_eq!(icons.installed(AppKind::Files), None);
        sys.write_file(SOURCE, b"damaged").unwrap();
        assert!(icons.install(sys, folder, SOURCE).is_err());
        assert_eq!(sys.read_file(&folder.destination()).unwrap(), PNG);
        sys.remove(COPY).unwrap();
        icons.restore(bob.as_mut());
        assert_eq!(icons.installed(folder), None);
        icons.restore(sys);
        assert_eq!(icons.installed(folder), Some(""));
        assert_eq!(icons.installed(pdf), Some(""));
        icons.install(sys, folder, "default").unwrap();
        assert!(sys.read_file(&folder.destination()).is_err());
        assert_eq!(sys.read_file(&pdf.destination()).unwrap(), PNG);
        sys.write_file(&pdf.destination(), b"not a PNG").unwrap();
        icons.restore(sys);
        assert_eq!(icons.installed(pdf), None);
    }

    #[test]
    fn shelf_does_not_clobber_an_existing_file_or_use_a_stale_menu() {
        let mut port = DemoSystem::boxed();
        let sys = port.as_mut();
        let mut icons = Icons::default();
        sys.mkdir(DIRECTORY).unwrap();
        sys.write_file(SOURCE, PNG).unwrap();
        sys.write_file(COPY, b"mine").unwrap();
        assert!(icons.import(sys, SOURCE).is_err());
        assert_eq!(sys.read_file(COPY).unwrap(), b"mine");
        icons.load_library(sys);
        assert!(icons.names().is_empty());
        sys.write_file(COPY, PNG).unwrap();
        icons.import(sys, COPY).unwrap();
        sys.write_file(COPY, TILES[0].1).unwrap();
        assert!(icons.install(sys, AppKind::Files, "@Лес 2").is_err());
        assert!(sys.read_file(&Target::App(AppKind::Files).destination()).is_err());
        assert!(icons.install(sys, AppKind::Files, "@missing").is_err());
    }

    #[test]
    fn names_and_imports_are_bounded_to_the_user_directory() {
        for invalid in [
            ".bad",
            "",
            " name",
            "end ",
            "../x",
            "ax/b",
            "x\n",
            &"я".repeat(27),
        ] {
            assert!(!valid_name(invalid));
        }
        assert!(valid_name(&"я".repeat(26)));
        let mut port = DemoSystem::boxed();
        let sys = port.as_mut();
        sys.write_file(SOURCE, PNG).unwrap();
        let mut icons = Icons::default();
        assert!(icons.import(sys, "/home/user/../user/Лес 2.PNG").is_err());
        sys.mkdir(DIRECTORY).unwrap();
        for i in 0..LIMIT {
            sys.write_file(&format!("{DIRECTORY}/img-{i}.png"), PNG)
                .unwrap();
        }
        assert!(icons.import(sys, SOURCE).is_err());
        assert!(sys.read_file(COPY).is_err());
    }
}
