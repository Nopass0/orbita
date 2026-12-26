//! Read the kernel's numeric USB metadata. Unknown records are displayed
//! verbatim; only recognized formats can describe a driver or a rejection.
use super::{Language, String, format};

pub(super) fn port(path: &str) -> bool {
    let mut fields = path.split('.');
    let valid = |s: &str, max: u8| {
        s.bytes().all(|c| c.is_ascii_digit()) && s.parse::<u8>().is_ok_and(|n| n > 0 && n <= max)
    };
    fields.next().is_some_and(|field| valid(field, 255))
        && fields.enumerate().all(|(i, s)| i < 5 && valid(s, 15))
}

pub(super) fn id(text: &str) -> bool {
    text.split_once(':').is_some_and(|(vendor, product)| {
        [vendor, product]
            .iter()
            .all(|part| part.len() == 4 && part.bytes().all(|b| b.is_ascii_hexdigit()))
    })
}

pub(super) fn controller(line: &str) -> Option<&str> {
    let pci = line
        .strip_prefix("xHCI ")?
        .split_ascii_whitespace()
        .next()?;
    let (bus, rest) = pci.split_once(':')?;
    let (slot, function) = rest.split_once('.')?;
    (bus.len() == 2
        && slot.len() == 2
        && function.len() == 1
        && [bus, slot, function]
            .iter()
            .all(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
        && u8::from_str_radix(slot, 16).ok()? < 32
        && u8::from_str_radix(function, 16).ok()? < 8)
        .then_some(pci)
}

fn reason(key: &str, l: Language) -> Option<&'static str> {
    Some(match key {
        "interval" => l.text(
            "Недопустимый интервал опроса HID",
            "Invalid HID polling interval",
        ),
        "hid-endpoint" => l.text(
            "Нет подходящего входа или дескриптора HID",
            "No usable HID input or descriptor",
        ),
        "report-stall" => l.text(
            "Устройство отклонило чтение отчётов HID (STALL)",
            "HID report descriptor request rejected (STALL)",
        ),
        "hid-layout" => l.text(
            "Формат отчётов HID не поддерживается",
            "Unsupported HID report layout",
        ),
        "boot-stall" => l.text(
            "Устройство отклонило Boot Protocol (STALL)",
            "Boot Protocol rejected (STALL)",
        ),
        "class" => l.text(
            "Нет драйвера для этого класса или протокола",
            "No driver for this class or protocol",
        ),
        "storage-profile" => l.text(
            "USB-накопители отключены в этом режиме",
            "USB storage disabled in this boot mode",
        ),
        "storage-hub" => l.text(
            "Для накопителя нужен прямой порт USB",
            "Storage requires a direct USB port",
        ),
        "storage-mode" => l.text(
            "Этот режим накопителя не поддерживается",
            "Unsupported storage mode",
        ),
        "hub-depth" => l.text(
            "Превышен предел в пять внешних хабов",
            "More than five external hubs",
        ),
        "endpoint" => l.text(
            "Нет подходящей конечной точки USB",
            "No usable USB endpoint",
        ),
        "reset" => l.text("Не удалось сбросить порт USB", "USB port reset failed"),
        "control" => l.text("Ошибка управляющей передачи", "Control transfer failed"),
        "hub" => l.text(
            "Неподдерживаемый хаб или маршрут",
            "Unsupported hub or route",
        ),
        "descriptor" => l.text(
            "Некорректный дескриптор устройства",
            "Invalid USB device descriptor",
        ),
        "configuration" => l.text("Ошибка конфигурации USB", "Invalid USB configuration"),
        "setup" => l.text("Устройство не удалось настроить", "Device setup failed"),
        "limit" => l.text(
            "Показаны первые 16 интерфейсов",
            "Only the first 16 interfaces are shown",
        ),
        _ => return None,
    })
}

pub(super) struct Failure {
    pub title: String,
    pub detail: String,
    pub has_id: bool,
    pub truncated: bool,
}

pub(super) fn unbound(line: &str, l: Language) -> Option<Failure> {
    let mut parts = line.strip_prefix("unbound port=")?.split_ascii_whitespace();
    let path = parts.next()?;
    let speed = parts.next()?.strip_prefix("speed=")?.parse::<u8>().ok()?;
    let pair = parts.next()?;
    if !port(path) || speed > 5 || (pair != "?" && !id(pair)) {
        return None;
    }
    let mut key = parts.next()?;
    let mut label = String::from("USB");
    let mut suffix = String::new();
    if let Some(number) = key.strip_prefix("if=") {
        let interface = number.parse::<u8>().ok()?;
        let class = parts.next()?.strip_prefix("class=")?;
        if class.split(':').count() != 3
            || class
                .split(':')
                .any(|s| s.len() != 2 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return None;
        }
        let kind = match &class[..2] {
            "03" => "HID",
            "08" => l.text("Накопитель", "Storage"),
            "09" => l.text("Хаб", "Hub"),
            "ff" => l.text("Фирменный USB", "Vendor USB"),
            _ => "USB",
        };
        label = format!("{kind} · {} {interface}", l.text("интерфейс", "interface"));
        suffix = format!(" · {} {class}", l.text("класс", "class"));
        key = parts.next()?;
    }
    let key = key.strip_prefix("reason=")?;
    let reason = reason(key, l)?;
    if parts.next().is_some() {
        return None;
    }
    let vendor = if pair.starts_with("1532:") {
        "Razer "
    } else {
        ""
    };
    let has_id = pair != "?";
    let title = if has_id {
        format!("{vendor}{label} · {pair}")
    } else {
        label
    };
    let speed = match speed {
        1 => " · Full Speed",
        2 => " · Low Speed",
        3 => " · High Speed",
        4 => " · SuperSpeed",
        5 => " · SuperSpeedPlus",
        _ => "",
    };
    let detail = format!("{reason}. {} {path}{speed}{suffix}", l.text("Порт", "Port"));
    Some(Failure {
        title,
        detail,
        has_id,
        truncated: key == "limit",
    })
}
