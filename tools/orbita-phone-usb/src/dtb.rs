//! Local analysis of a complete device tree, never a profile or a boot token.
use crate::{Error, Result, profile, save};
use orbita_handset::board::{MAX_TREE, sdm845};
use std::path::Path;

fn reason(error: sdm845::Error) -> Error {
    use sdm845::Error::*;
    Error(match error {
        Identity => "Ожидается описание платы OnePlus 6 (enchilada, SDM845). Идентификаторы не совпали.",
        Tree => "Некорректная структура DTB v17 или формат адресов.",
        Memory => "Не удалось проверить разметку оперативной памяти платы.",
        Reservation => "Конфликт или неизвестный формат резервных областей памяти.",
        Framebuffer => "Размеры, формат или диапазон кадрового буфера не подтверждены.",
    })
}

pub(crate) fn inspect(path: &Path, json: Option<&Path>) -> Result<()> {
    let bytes = profile::file(path, MAX_TREE)?;
    let r = sdm845::inspect(&bytes).map_err(reason)?;
    let sum = profile::fingerprint(&bytes);
    println!("Описание платы   OnePlus 6 · enchilada · Qualcomm SDM845");
    println!("SHA-256 DTB      {sum}");
    match r.ram_bytes {
        Some(n) => println!("ОЗУ по описанию  {} МиБ · областей {}", n >> 20, r.banks),
        None => println!("ОЗУ              Нулевой шаблон. Размер должен передать загрузчик."),
    }
    println!("Резерв           Областей {} · {} байт", r.fixed, r.fixed_bytes);
    println!(
        "Запрошено        Областей {} · {} байт до выравнивания",
        r.dynamic, r.dynamic_bytes
    );
    match r.framebuffer {
        Some(f) => println!(
            "Экран по DTB     {} × {} · шаг {} байт",
            f.panel.width, f.panel.height, f.stride
        ),
        None => println!("Экран            Загрузчик не передал описание simple-framebuffer."),
    }
    println!("Проверен только локальный файл. Периферия не опрошена, загрузка не разрешена.");
    if let Some(path) = json {
        let body = serde_json::json!({
            "source":"local-dtb","board":"oneplus,enchilada","soc":"qcom,sdm845","sha256":sum,
            "boot_authorized":false,"hardware_tested":false,"ram_bytes":r.ram_bytes,"banks":r.banks,
            "fixed_regions":r.fixed,"fixed_bytes":r.fixed_bytes,"dynamic_regions":r.dynamic,
            "dynamic_bytes":r.dynamic_bytes,"framebuffer":r.framebuffer.map(|f|
                serde_json::json!({"width":f.panel.width,"height":f.panel.height,"stride":f.stride})),
        });
        let mut data = serde_json::to_vec_pretty(&body).map_err(|_| Error("Ошибка подготовки JSON."))?;
        data.push(b'\n');
        save(path, &data)?;
    }
    Ok(())
}
