//! Сведения о работающей системе для страницы параметров.
use super::AppCx;
use alloc::{format, string::String};

/// System values in the language of the open preferences window.
pub(super) fn facts(cx: &mut AppCx) -> [(&'static str, String); 8] {
    let lang = cx.settings.language;
    let info = cx.sys.info();
    let seconds = cx.stats.uptime.max(0.) as u64;
    [
        (lang.text("Система", "System"), info.os),
        (lang.text("Платформа", "Platform"), info.machine),
        (lang.text("Логические процессоры", "Logical processors"), format!("{}", info.cpus)),
        (lang.text("Память", "Memory"), info.memory),
        (lang.text("Видеоадаптер", "Graphics adapter"), info.gpu),
        (lang.text("Рендерер", "Renderer"), info.renderer),
        (lang.text("Сеть", "Network"), cx.sys.network()),
        (lang.text("Время работы", "Uptime"), format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)),
    ]
}
