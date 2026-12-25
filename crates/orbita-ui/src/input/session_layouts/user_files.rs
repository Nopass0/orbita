//! User-editable layouts, separate from the installed index and preferences.
use super::{Layout, MAX_BYTES, MAX_LAYOUTS, SessionLayout, SessionLayouts};
use crate::system::{SystemPort, parent_path};
use alloc::{format, string::String, vec::Vec};
use core::fmt::Write;
use orbita_abi::keyboard_layout::valid_id;

const DIR: &str = "/home/user/Layouts";
const USAGE: &str = "layout new | edit | load | use <id> · layout import /путь";
const EXISTS: &str = "Раскладка уже существует. Используйте layout edit или layout load";

fn path_for(id: &str) -> Result<String, String> {
    if !valid_id(id) || matches!(id, "en" | "ru" | "builtin") {
        return Err(String::from(
            "Нужен новый ID из строчных латинских букв, цифр и дефисов",
        ));
    }
    Ok(format!("{DIR}/{id}.orblayout"))
}

fn template(id: &str) -> String {
    let mut text = format!("orbita-keyboard-layout-v1\n{id}\n{id}\n");
    // HID Keyboard/Keypad usages in strictly ascending order.
    for (start, normal, shift) in [
        (
            4,
            "abcdefghijklmnopqrstuvwxyz",
            "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        ),
        (0x1e, "1234567890", "!@#$%^&*()"),
        (0x2c, " -=[]\\", " _+{}|"),
        (0x33, ";'`,./", ":\"~<>?"),
        (0x64, "\\", "|"),
    ] {
        for (i, (base, upper)) in normal.bytes().zip(shift.bytes()).enumerate() {
            let _ = writeln!(text, "{:02X}\t{base:04X}\t{upper:04X}", start + i);
        }
    }
    text
}

fn size(sys: &mut dyn SystemPort, path: &str) -> Result<Option<usize>, String> {
    if !path.starts_with('/') || path[1..].split('/').any(|s| matches!(s, "" | "." | "..")) {
        return Err(String::from("Нужен абсолютный путь к файлу раскладки"));
    }
    let name = path.rsplit('/').next().unwrap_or("");
    let Some(entry) = sys
        .list_dir(&parent_path(path))?
        .into_iter()
        .find(|e| e.name == name)
    else {
        return Ok(None);
    };
    if entry.is_dir || entry.size > MAX_BYTES as u64 {
        return Err(String::from("Выберите файл раскладки до 4096 байт"));
    }
    Ok(Some(entry.size as usize))
}

fn read(sys: &mut dyn SystemPort, path: &str) -> Result<Vec<u8>, String> {
    let n = size(sys, path)?.ok_or("Раскладка не найдена")?;
    let bytes = sys.read_file(path)?;
    if bytes.len() != n || bytes.len() > MAX_BYTES {
        return Err(String::from("Файл изменился. Загрузите раскладку ещё раз"));
    }
    Ok(bytes)
}

impl SessionLayouts {
    /// True only when the selected ID can be represented by the boot index.
    /// Never offer persistence for a volatile file under the user's home.
    pub fn can_persist(&self) -> bool {
        let installed = self.first_user.unwrap_or(self.entries.len());
        installed > 0 && self.selected.is_none_or(|pos| pos < installed)
    }

    /// Execute a desktop layout command. Creation and editing return the
    /// absolute path to open in the editor. Loading and importing activate
    /// the new mapping. Built-in language selection remains with the caller.
    pub fn command(
        &mut self,
        args: &str,
        sys: &mut dyn SystemPort,
    ) -> Result<Option<String>, String> {
        let (action, arg) = args.trim().split_once(char::is_whitespace).ok_or(USAGE)?;
        let arg = arg.trim();
        match action {
            "use" => {
                if matches!(arg, "en" | "ru" | "builtin") {
                    self.use_builtin();
                } else {
                    self.select(Some(arg))
                        .map_err(|_| "Раскладка не загружена")?;
                }
            }
            "new" => {
                let path = path_for(arg)?;
                let source = template(arg);
                self.apply_user(source.as_bytes(), Some(arg), false, true, sys)?;
                return Ok(Some(path));
            }
            "edit" => {
                let path = path_for(arg)?;
                // Allow repairing an invalid mapping without applying it.
                size(sys, &path)?.ok_or("Раскладка не найдена")?;
                return Ok(Some(path));
            }
            "load" => {
                let bytes = read(sys, &path_for(arg)?)?;
                self.apply_user(&bytes, Some(arg), true, false, sys)?;
            }
            "import" => {
                let bytes = read(sys, arg)?;
                self.apply_user(&bytes, None, true, true, sys)?;
            }
            _ => return Err(String::from(USAGE)),
        }
        Ok(None)
    }

    /// Revalidate a just-saved user file. Unrelated or not-yet-loaded paths
    /// return false. Invalid edits keep both the previous map and selection.
    pub fn reload_saved(&mut self, path: &str, sys: &mut dyn SystemPort) -> Result<bool, String> {
        let Some(id) = path
            .strip_prefix(DIR)
            .and_then(|p| p.strip_prefix('/'))
            .and_then(|name| name.strip_suffix(".orblayout"))
        else {
            return Ok(false);
        };
        let Some(pos) = self.index(id) else {
            return Ok(false);
        };
        if self.first_user.is_none_or(|start| pos < start) {
            return Ok(false);
        }
        let bytes = read(sys, path)?;
        self.apply_user(&bytes, Some(id), false, false, sys)?;
        Ok(true)
    }

    fn apply_user(
        &mut self,
        bytes: &[u8],
        expected: Option<&str>,
        activate: bool,
        create: bool,
        sys: &mut dyn SystemPort,
    ) -> Result<(), String> {
        let pack = Layout::parse(bytes).map_err(|err| format!("Ошибка раскладки: {err:?}"))?;
        let path = path_for(pack.id())?;
        if expected.is_some_and(|id| id != pack.id()) {
            return Err(String::from("ID раскладки не совпадает с именем файла"));
        }
        let pos = self.index(pack.id());
        if let Some(index) = pos {
            if create || self.first_user.is_none_or(|start| index < start) {
                return Err(String::from(EXISTS));
            }
        } else {
            if self.entries.len() >= MAX_LAYOUTS {
                return Err(format!("Можно добавить до {MAX_LAYOUTS} раскладок"));
            }
            self.entries
                .try_reserve(1)
                .map_err(|_| "Недостаточно памяти")?;
        }
        let mut next = SessionLayout::new(pack).ok_or("ID зарезервирован")?;
        if create {
            sys.mkdir(DIR)?;
            if size(sys, &path)?.is_some() {
                return Err(String::from(EXISTS));
            }
            sys.write_file(&path, bytes)?;
        }
        // Nothing above this point changes the current input table.
        let index = if let Some(index) = pos {
            next.set_selected(self.selected == Some(index));
            self.entries[index] = next;
            index
        } else {
            let index = self.entries.len();
            self.first_user.get_or_insert(index);
            self.entries.push(next);
            index
        };
        if activate {
            self.select_position(index)
                .map_err(|_| "Ошибка выбора раскладки")?;
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "system"))]
mod tests {
    use super::*;
    use crate::system::ShellPort;

    #[test]
    fn create_edit_load_save_and_repair_without_resetting_input() {
        let mut sys = ShellPort::demo("test", "cpu");
        let mut set = SessionLayouts::default();
        let path = set.command("new demo", &mut sys).unwrap().unwrap();
        assert_eq!(path, "/home/user/Layouts/demo.orblayout");
        let initial = sys.read_file(&path).unwrap();
        assert_eq!(core::str::from_utf8(&initial).unwrap().lines().count(), 52);
        assert!(set.active().is_none());
        set.command("load demo", &mut sys).unwrap();
        assert_eq!(set.active().unwrap().text_for_set1(0x1e, true), Some('A'));
        assert!(!set.can_persist());
        for bad in [b"broken".as_slice(), template("some-other-id").as_bytes()] {
            sys.write_file(&path, bad).unwrap();
            assert!(set.reload_saved(&path, &mut sys).is_err());
            assert_eq!(set.active().unwrap().text_for_set1(0x1e, true), Some('A'));
        }
        assert_eq!(
            set.command("edit demo", &mut sys).unwrap().as_ref(),
            Some(&path)
        );
        let changed = b"orbita-keyboard-layout-v1\ndemo\nExample\n04\t00E9\t00C9\n";
        sys.write_file(&path, changed).unwrap();
        assert!(set.reload_saved(&path, &mut sys).unwrap());
        assert_eq!(set.active().unwrap().text_for_set1(0x1e, false), Some('é'));
        assert!(
            !set.reload_saved("/home/user/unrelated.txt", &mut sys)
                .unwrap()
        );
        set.command("use ru", &mut sys).unwrap();
        assert!(set.active().is_none());
        assert!(set.reload_saved(&path, &mut sys).unwrap());
        assert!(set.active().is_none());
        set.command("use demo", &mut sys).unwrap();
        assert!(set.active().is_some());
    }

    #[test]
    fn import_copies_by_verified_id_and_never_replaces_an_existing_file() {
        let mut sys = ShellPort::demo("test", "cpu");
        let mut set = SessionLayouts::default();
        let path = "/home/user/My file.txt";
        sys.write_file(path, template("custom-2").as_bytes())
            .unwrap();
        set.command("import /home/user/My file.txt", &mut sys)
            .unwrap();
        assert_eq!(set.active().unwrap().id(), "custom-2");
        let file = path_for("custom-2").unwrap();
        let original = sys.read_file(&file).unwrap();
        let mut next = SessionLayouts::default();
        assert!(next.command("new custom-2", &mut sys).is_err());
        assert_eq!(sys.read_file(&file).unwrap(), original);
        next.command("load custom-2", &mut sys).unwrap();
        sys.write_file(path, &alloc::vec![0;MAX_BYTES+1]).unwrap();
        assert!(
            set.command("import /home/user/My file.txt", &mut sys)
                .is_err()
        );
        assert_eq!(set.active().unwrap().id(), "custom-2");
    }

    #[test]
    fn protects_builtin_and_installed_choices_and_rejects_traversal() {
        let mut sys = ShellPort::demo("test", "cpu");
        let mut set = SessionLayouts::default();
        let installed = template("de");
        set.replace([Layout::parse(installed.as_bytes()).unwrap()], Some("de"))
            .unwrap();
        for args in [
            "new en",
            "load ru",
            "new ../bad",
            "new bad/name",
            "new de",
            "import ../file",
            "use missing",
        ] {
            assert!(set.command(args, &mut sys).is_err(), "{args}");
        }
        assert_eq!(set.active().unwrap().id(), "de");
        assert!(set.can_persist());
        set.command("new user-1", &mut sys).unwrap();
        assert!(set.can_persist());
        set.command("use user-1", &mut sys).unwrap();
        assert!(!set.can_persist());
        set.command("use de", &mut sys).unwrap();
        assert!(set.can_persist());
    }
}
