//! Document sprites are shared by the file grid, inspector and desktop.
use super::*;
use orbita_abi::appearance::Language;

macro_rules! assets {
    ($($kind:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub(in crate::apps) enum Kind { $($kind),+ }
        pub(super) const ART:&[&[u8]]=&[$(
            include_bytes!(concat!("../../../../../assets/icons/tide/files/ui/",$name,".png")),
        )+];
        pub(super) const NIGHT:&[&[u8]]=&[$(
            include_bytes!(concat!("../../../../../assets/icons/tide/files/ui/night/",$name,".png")),
        )+];
    };
}
assets! {
    Folder => "folder", Paper => "document", Image => "image",
    Code => "code", Script => "script", Archive => "archive",
    Audio => "audio", Video => "movie", Package => "package",
}

impl Kind {
    pub(in crate::apps) fn for_file(name: &str, directory: bool) -> Self {
        if directory {
            return Self::Folder;
        }
        let Some((_, ext)) = name.rsplit_once('.') else {
            return Self::Paper;
        };
        // Recognize ASCII extensions without allocating a lowercase name.
        let has = |names: &[&str]| names.iter().any(|s| ext.eq_ignore_ascii_case(s));
        if has(&["sh", "bash", "orbsh"]) {
            Self::Script
        } else if has(&[
            "rs",
            "toml",
            "json",
            "js",
            "ts",
            "jsx",
            "tsx",
            "py",
            "c",
            "h",
            "cpp",
            "css",
            "java",
            "xml",
            "html",
            "htm",
            "yaml",
            "yml",
            "orblang",
            "orblayout",
        ]) {
            Self::Code
        } else if has(&["wav", "flac", "m4a", "ogg", "mp3", "aac", "opus", "weba"]) {
            Self::Audio
        } else if has(&["avi", "mp4", "mov", "mkv", "webm", "m4v"]) {
            Self::Video
        } else if has(&["zip", "gz", "7z", "xz", "tar", "img"]) {
            Self::Archive
        } else if has(&[
            "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "pnm", "ppm", "pgm", "pbm", "tga", "qoi",
            "svg",
        ]) {
            Self::Image
        } else if has(&[
            "orbpkg", "orbexec", "deb", "appimage", "rpm", "apk", "exe", "msi", "bin", "jar",
        ]) {
            Self::Package
        } else {
            Self::Paper
        }
    }

    pub(in crate::apps) fn title(self, lang: Language) -> &'static str {
        match self {
            Self::Folder => lang.text("Папка", "Folder"),
            Self::Paper => lang.text("Документ", "Document"),
            Self::Image => lang.text("Изображение", "Image"),
            Self::Code => lang.text("Исходный код", "Source code"),
            Self::Script => lang.text("Скрипт", "Script"),
            Self::Archive => lang.text("Архив", "Archive"),
            Self::Audio => lang.text("Аудио", "Audio"),
            Self::Video => lang.text("Видео", "Video"),
            Self::Package => lang.text("Пакет", "Package"),
        }
    }

    pub(in crate::apps) fn fallback(self) -> Icon {
        match self {
            Self::Folder => Icon::FiFolder,
            Self::Image | Self::Video => Icon::FiImg,
            Self::Code | Self::Script => Icon::FiCode,
            Self::Archive | Self::Package => Icon::FiZip,
            Self::Audio => Icon::IVolume,
            Self::Paper => Icon::FiDoc,
        }
    }
}

pub(crate) fn file(ui: &mut Ui, name: &str, is_dir: bool, r: Rect, ink: crate::Color) {
    let kind = Kind::for_file(name, is_dir);
    let Some(Some(tile)) = ui.app_icons.documents.get(kind as usize) else {
        ui.icon(kind.fallback(), r, ink);
        return;
    };
    let night = ui
        .app_icons
        .dark_documents
        .get(kind as usize)
        .and_then(Option::as_ref)
        .unwrap_or(tile);
    draw_pair(&mut ui.p, r, 0., ui.theme.accent, [tile, night], ui.app_icons.night, 0.);
    if !is_dir || r.w < 28. {
        return;
    }
    let glyph = match name {
        "Домашняя" | "Home" | "user" => Icon::IHome,
        "Документы" | "Documents" => Icon::IFile,
        "Проекты" | "Projects" => Icon::ICode,
        "Загрузки" | "Downloads" => Icon::IDownload,
        "Изображения" | "Pictures" => Icon::IImage,
        "Рабочий стол" | "Desktop" => Icon::IDisplay,
        "Interface" => Icon::IPalette,
        "Icons" => Icon::IGrid,
        "Locales" | "Layouts" => Icon::IGlobe,
        _ => return,
    };
    let size = r.w * 0.34;
    let emblem = Rect::new(r.x + (r.w - size) * 0.5, r.y + r.h * 0.445, size, size);
    ui.icon_w(glyph, emblem, crate::Color::hex(0xfbfefffa), 1.18);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_document_decodes_and_script_and_folder_associations_are_explicit() {
        assert_eq!(ART.len(), NIGHT.len());
        for bytes in ART.iter().chain(NIGHT) {
            let (_, icon) = decode(bytes).unwrap();
            assert_eq!(icon.dimensions(), (128, 128));
            let mut buf = [0u32; 32 * 32];
            assert!(icon.blit_sprite(&mut buf, (32, 32, 32), [0, 0, 32, 32], [0, 0, 32, 32], 0));
            assert_eq!(buf[0], 0);
            assert_eq!(buf[16 * 32 + 16] >> 24, 255);
        }
        assert_eq!(Kind::for_file("a.cmd.sh", false), Kind::Script);
        assert_eq!(Kind::for_file("x.PnG", false), Kind::Image);
        assert_eq!(Kind::for_file("a.EXE", false), Kind::Package);
        assert_eq!(Kind::for_file("a.EXE", true), Kind::Folder);
        assert_eq!(Kind::for_file("a.EXE.md", false), Kind::Paper);
    }
}
