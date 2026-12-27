//! Bounded imports and exclusive copy-on-save. Never overwrite the source.
use orbita_office::{Document, File, Kind, Workbook, book::Sheet};
use std::fs::{File as Handle, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

const INPUT_LIMIT: usize = 2 * 1024 * 1024;

pub(crate) fn load(path: &Path) -> Result<File, &'static str> {
    let mut buffer = Vec::new();
    let mut file = Handle::open(path)
        .map_err(|_| "Файл недоступен")?
        .take((INPUT_LIMIT + 1) as u64);
    file.read_to_end(&mut buffer).map_err(|_| "Ошибка чтения")?;
    if buffer.len() > INPUT_LIMIT {
        return Err("Размер файла превышает 2 МиБ");
    }
    if let Some(ext) = path.extension().and_then(|v| v.to_str())
        && (ext.eq_ignore_ascii_case("csv") || ext.eq_ignore_ascii_case("txt"))
    {
        let s = std::str::from_utf8(&buffer)
            .map_err(|_| "Требуется UTF-8")?
            .trim_start_matches('\u{feff}');
        if ext.eq_ignore_ascii_case("txt") {
            return Ok(File::Text(
                Document::from_text(s).map_err(|_| "Не удалось прочитать текст")?,
            ));
        }
        let first = s.lines().next().unwrap_or("");
        let separator = [',', ';', '\t']
            .into_iter()
            .max_by_key(|&c| first.matches(c).count())
            .unwrap();
        let sheet =
            Sheet::from_csv("Sheet1", s, separator).map_err(|_| "Не удалось прочитать CSV")?;
        return Ok(File::Book(Workbook {
            sheets: vec![sheet],
        }));
    }
    File::open(&buffer).map_err(|e| match e {
        orbita_office::Error::Limit => "Сложный или слишком большой документ",
        orbita_office::Error::Unsupported => "Неподдерживаемые функции документа",
        _ => "Нужен корректный DOCX, XLSX или PPTX",
    })
}

pub(crate) fn save(
    file: &File,
    folder: &Path,
    export: Option<usize>,
) -> Result<PathBuf, &'static str> {
    let (stem, ext, bytes) = if let Some(index) = export {
        match file {
            File::Book(book) => (
                "Sheet",
                "csv",
                book.sheets[index].csv().map_err(|_| "CSV")?.into_bytes(),
            ),
            File::Text(text) => ("Document", "txt", text.text().into_bytes()),
            File::Slides(deck) => (
                "Slides",
                "txt",
                deck.slides
                    .iter()
                    .map(|s| format!("{}\n{}", s.title, s.body))
                    .collect::<Vec<_>>()
                    .join("\n\n")
                    .into_bytes(),
            ),
        }
    } else {
        let bytes = file.save().map_err(|_| "Не удалось создать файл")?;
        if bytes.len() > INPUT_LIMIT || File::open(&bytes).as_ref() != Ok(file) {
            return Err("Не удалось проверить документ");
        }
        let name = match file.kind() {
            Kind::Text => "Document",
            Kind::Book => "Workbook",
            Kind::Slides => "Slides",
        };
        (name, file.kind().extension(), bytes)
    };
    for n in 1..=999 {
        let path = folder.join(format!("{stem}-{n:03}.{ext}"));
        let mut dest = match OpenOptions::new().create_new(true).write(true).open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("Нет доступа к папке"),
        };
        dest.write_all(&bytes)
            .and_then(|_| dest.flush())
            .map_err(|_| "Не удалось записать файл")?;
        drop(dest);
        let mut handle = Handle::open(&path).map_err(|_| "Файл недоступен")?;
        let mut buffer = [0; 8192];
        for chunk in bytes.chunks(buffer.len()) {
            let actual = &mut buffer[..chunk.len()];
            if handle.read_exact(actual).is_err() || actual != chunk {
                return Err("Ошибка сверки записи");
            }
        }
        if handle.read(&mut buffer[..1]).ok() != Some(0) {
            return Err("Неверный размер файла");
        }
        return Ok(path);
    }
    Err("Нет свободного имени")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_stays_intact_and_open_uses_the_package_not_the_suffix() {
        let tmp = std::env::temp_dir().join(format!(
            "orbita-office-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&tmp).unwrap();
        let existing = tmp.join("Document-001.docx");
        std::fs::write(&existing, b"previous").unwrap();
        let file = File::Text(Document::from_text("Сохранить\nпроверить").unwrap());
        let next = save(&file, &tmp, None).unwrap();
        assert_eq!(next, tmp.join("Document-002.docx"));
        assert_eq!(std::fs::read(&existing).unwrap(), b"previous");
        let alias = tmp.join("alias.xlsx");
        std::fs::rename(next, &alias).unwrap();
        assert_eq!(load(&alias), Ok(file.clone()));
        let plain = save(&file, &tmp, Some(0)).unwrap();
        assert_eq!(load(&plain), Ok(file));
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
