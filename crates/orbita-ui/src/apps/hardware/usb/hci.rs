//! Only the kernel's exact USB schema may offer the read-only inspection.
//! For stale rows the kernel rechecks the instance and hardware link.
use super::{Language, String, device_id, format};
use core::fmt::Write;

pub(super) struct Adapter {
    pub title: String,
    pub detail: String,
    pub instance: u64,
    pub idle: bool,
}

fn number<T: core::str::FromStr>(field: &str, prefix: &str) -> Option<T> {
    let raw = field.strip_prefix(prefix)?;
    raw.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| raw.parse().ok())
        .flatten()
}

pub(super) fn parse(line: &str, l: Language) -> Option<Adapter> {
    let id = device_id(line)?;
    let mut fields = line.split_ascii_whitespace();
    let port = fields.next()?.strip_prefix("port=")?;
    if port.contains('.') {
        return None;
    }
    if fields.nth(3) != Some("BluetoothHCI") {
        return None;
    }
    let instance = number::<u64>(fields.next()?, "instance=")?;
    if instance == 0 {
        return None;
    }
    let state = fields.next()?.strip_prefix("state=")?;
    let mut detail=match state {
        "idle"=>String::from(l.text(
            "Можно прочитать версию и возможности адаптера. Радиопоиск и сопряжение не запускаются.",
            "Read the adapter version and features. No radio scan or pairing.")),
        "reading"=>String::from(l.text("Читаем сведения об адаптере…","Reading local controller information…")),
        "timeout"=>String::from(l.text("Адаптер не ответил вовремя. Подключите его заново.","Adapter timeout. Reconnect the device.")),
        "transfer"=>String::from(l.text("Ошибка передачи по USB. Подключите адаптер заново.","USB transfer failed. Reconnect the adapter.")),
        "event"=>String::from(l.text("Ответ адаптера не соответствует запросу HCI.","Unexpected response to the HCI request.")),
        "refused"=>{
            let status=number::<u8>(fields.next()?,"status=")?;
            format!("{} 0x{status:02x}",l.text("Адаптер отклонил запрос. Код","Controller rejected the request. Status"))
        }
        "ready"=>{
            let version=number::<u8>(fields.next()?,"version=")?;
            let revision=number::<u16>(fields.next()?,"revision=")?;
            let company=number::<u16>(fields.next()?,"company=")?;
            let subversion=number::<u16>(fields.next()?,"subversion=")?;
            let le=match fields.next()?{
                "le=1"=>l.text("заявлен","advertised"),
                "le=0"=>l.text("не заявлен","not advertised"),
                _=>return None
            };
            let spec=match version {
                6=>"4.0",7=>"4.1",8=>"4.2",9=>"5.0",10=>"5.1",11=>"5.2",12=>"5.3",
                13=>"5.4",14=>"6.0",15=>"6.1",16=>"6.2",_=>"?"
            };
            format!("HCI {spec} (0x{version:02x}) · LE {le} · {} 0x{company:04x} · HCI rev 0x{revision:04x} · LMP 0x{subversion:04x} · {}",
             l.text("код производителя","company"),l.text("Сопряжение не выполнялось","No pairing attempted"))
        }
        _=>return None,
    };
    if fields.next().is_some() {
        return None;
    }
    let _ = write!(detail, " · {} {port}", l.text("Порт", "Port"));
    Some(Adapter {
        title: format!("Bluetooth USB · {id}"),
        detail,
        instance,
        idle: state == "idle",
    })
}
