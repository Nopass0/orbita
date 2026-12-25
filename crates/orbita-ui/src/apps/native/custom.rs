//! File-backed overrides use the same validator, SDK resources and image
//! cache as package-supplied scenes. The original declaration is immutable.
use super::NativeView;
use crate::system::SystemPort;
use alloc::string::String;

const SOURCE_DIR: &str = "/home/user/OrbitaUI";
pub(super) const SOURCE_LIMIT: usize = 8192;

impl NativeView {
    /// Stable HTML and CSS paths for this version of the application layout.
    /// The original layout, stock stylesheet and ordered actions identify the design.
    /// Window titles, live labels and subsequent edits never affect the path.
    pub fn source_paths(&self) -> (String, String) {
        let src = &self.resources;
        let mut key = crate::ui::id2(crate::ui::id(&src.layout), crate::ui::id(&src.css));
        for name in &src.actions {
            key = crate::ui::id2(key, crate::ui::id(name));
        }
        let base = alloc::format!("{SOURCE_DIR}/v1-{key:016x}");
        (alloc::format!("{base}.html"), alloc::format!("{base}.css"))
    }

    /// Install editable copies of missing design files. Existing user files,
    /// including invalid edits, remain untouched. Returns HTML then CSS paths.
    pub fn export(&self, sys: &mut dyn SystemPort) -> Result<(String, String), String> {
        if self.resources.layout.is_empty() {
            return Err("Окно ещё не загружено".into());
        }
        let paths = self.source_paths();
        sys.mkdir(SOURCE_DIR)?;
        let entries = sys.list_dir(SOURCE_DIR)?;
        for (path, text) in [
            (&paths.0, &self.resources.layout),
            (&paths.1, &self.resources.css),
        ] {
            let name = path.rsplit('/').next().unwrap_or("");
            match entries.iter().find(|e| e.name == name) {
                Some(e) if e.is_dir => return Err(alloc::format!("Здесь находится папка: {path}")),
                Some(_) => {}
                None => sys.write_file(path, text.as_bytes())?,
            }
        }
        Ok(paths)
    }

    /// Validate both user files, then atomically replace the node list.
    /// Keeps dynamic labels, the window ID and decoded images. An invalid
    /// edit or read error leaves the previous layout and pending action intact.
    /// Call only at a reload boundary, never once per frame.
    pub fn reload(&mut self, sys: &mut dyn SystemPort) -> Result<(), String> {
        if self.resources.layout.is_empty() {
            return Err("Окно ещё не загружено".into());
        }
        let (layout, style) = self.source_paths();
        let entries = sys.list_dir(SOURCE_DIR)?;
        let mut read = |path: &str| -> Result<String, String> {
            let name = path.rsplit('/').next().unwrap_or("");
            let entry = entries
                .iter()
                .find(|e| !e.is_dir && e.name == name)
                .ok_or_else(|| alloc::format!("Файл отсутствует: {path}"))?;
            if entry.size > SOURCE_LIMIT as u64 {
                return Err(alloc::format!("Больше 8 КиБ: {path}"));
            }
            String::from_utf8(sys.read_file(path)?)
                .map_err(|_| alloc::format!("Требуется UTF-8: {path}"))
        };
        let layout = read(&layout)?;
        let style = read(&style)?;
        if !self.change_design(&layout, &style, true) {
            return Err("Проверьте разметку, стили и имена действий. Сохранён прежний вид.".into());
        }
        self.events.clear();
        Ok(())
    }
}
