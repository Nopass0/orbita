//! Native layer projects and lossless PNG exchange. Save into a new file
//! and verify it after closing, including when a name was just taken.
use crate::document::{Document, HEIGHT, Layer, MAX_LAYERS, WIDTH};
use std::fs::{File, OpenOptions};
use std::io::{Cursor, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 9] = b"ORBPAINT\x01";
const RAW: usize = WIDTH * HEIGHT * 4 + 2;
const LIMIT: usize = 8 << 20;
type Result<T> = std::result::Result<T, &'static str>;

pub(crate) fn project(doc: &Document) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&[doc.layers.len() as u8, doc.current as u8]);
    let mut raw = Vec::with_capacity(RAW);
    for layer in &doc.layers {
        raw.clear();
        raw.extend_from_slice(&[u8::from(layer.visible), layer.opaque]);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                raw.extend_from_slice(&layer.get(x, y).to_le_bytes());
            }
        }
        let block = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 3);
        out.extend_from_slice(&(block.len() as u32).to_le_bytes());
        out.extend_from_slice(&block);
    }
    out
}

fn decode_project(bytes: &[u8]) -> Option<Document> {
    let mut data = bytes.strip_prefix(MAGIC)?;
    let count = usize::from(*data.first()?);
    let current = usize::from(*data.get(1)?);
    if !(1..=MAX_LAYERS).contains(&count) || current >= count {
        return None;
    }
    data = &data[2..];
    let mut layers = Vec::with_capacity(count);
    for _ in 0..count {
        let n = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
        if !(6..=RAW + 65536).contains(&n) {
            return None;
        }
        let (block, rest) = data.get(4..)?.split_at_checked(n)?;
        data = rest;
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(block, RAW).ok()?;
        if raw.len() != RAW || raw[0] > 1 {
            return None;
        }
        let mut layer = Layer::empty();
        layer.visible = raw[0] == 1;
        layer.opaque = raw[1];
        for (i, p) in raw[2..].chunks_exact(4).enumerate() {
            let color = u32::from_le_bytes(p.try_into().ok()?);
            if color != 0 {
                layer.put(i % WIDTH, i / WIDTH, color);
            }
        }
        layers.push(layer);
    }
    data.is_empty().then_some(Document { layers, current })
}

pub(crate) fn png(doc: &Document) -> Result<Vec<u8>> {
    let mut raw = Vec::with_capacity(WIDTH * HEIGHT * 4);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            raw.extend_from_slice(&doc.pixel(x, y).to_le_bytes());
        }
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, WIDTH as u32, HEIGHT as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut output = encoder.write_header().map_err(|_| "Заголовок PNG")?;
    output.write_image_data(&raw).map_err(|_| "Запись PNG")?;
    output.finish().map_err(|_| "Завершение PNG")?;
    Ok(bytes)
}

fn fit(w: usize, h: usize) -> (usize, usize) {
    if w <= WIDTH && h <= HEIGHT {
        (w, h)
    } else if w * HEIGHT >= h * WIDTH {
        (WIDTH, (h * WIDTH / w).max(1))
    } else {
        ((w * HEIGHT / h).max(1), HEIGHT)
    }
}

/// The trusted screen encoder produces noninterlaced RGB8. Only retain its
/// current row and the fit-to-canvas layer, never another full-size bitmap.
pub(crate) fn decode_capture(data: &[u8]) -> Option<Layer> {
    if data.len() > orbita_sdk::abi::nr::VIEW_PASTE_PNG_LIMIT {
        return None;
    }
    let mut reader = png::Decoder::new_with_limits(Cursor::new(data), png::Limits { bytes: LIMIT })
        .read_info()
        .ok()?;
    let info = reader.info();
    let (w, h) = (info.width as usize, info.height as usize);
    if !(1..=65535).contains(&w)
        || !(1..=65535).contains(&h)
        || w.checked_mul(h)?.checked_mul(3)? > LIMIT
        || info.color_type != png::ColorType::Rgb
        || info.bit_depth != png::BitDepth::Eight
        || info.animation_control.is_some()
        || info.trns.is_some()
        || info.interlaced
    {
        return None;
    }
    let (dw, dh) = fit(w, h);
    let mut layer = Layer::empty();
    let mut y = 0;
    for row in 0..h {
        let line = reader.next_row().ok()??;
        if line.data().len() != w * 3 {
            return None;
        }
        if y < dh && row == (2 * y + 1) * h / (2 * dh) {
            for x in 0..dw {
                let at = ((2 * x + 1) * w / (2 * dw)) * 3;
                let [r, g, b] = *line.data().get(at..at + 3)?.first_chunk::<3>()?;
                layer.put(
                    x + (WIDTH - dw) / 2,
                    y + (HEIGHT - dh) / 2,
                    u32::from_le_bytes([r, g, b, 255]),
                );
            }
            y += 1;
        }
    }
    if y != dh || reader.next_row().ok()?.is_some() {
        return None;
    }
    reader.finish().ok()?;
    Some(layer)
}

fn decode_png(data: &[u8]) -> Option<Document> {
    let mut decoder =
        png::Decoder::new_with_limits(Cursor::new(data), png::Limits { bytes: LIMIT });
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = (reader.info().width as usize, reader.info().height as usize);
    if w == 0 || h == 0 || w > 4096 || h > 4096 || reader.info().animation_control.is_some() {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size().filter(|&n| n <= LIMIT)?];
    let frame = reader.next_frame(&mut buf).ok()?;
    if frame.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let channels = frame.color_type.samples();
    if frame.line_size != w * channels || frame.height as usize != h {
        return None;
    }
    let (dw, dh) = fit(w, h);
    let mut doc = Document::default();
    for y in 0..dh {
        for x in 0..dw {
            let at = ((y * h / dh) * w + x * w / dw) * channels;
            let c = match buf.get(at..at + channels)? {
                &[v] => [v, v, v, 255],
                &[v, a] => [v, v, v, a],
                &[r, g, b] => [r, g, b, 255],
                &[r, g, b, a] => [r, g, b, a],
                _ => return None,
            };
            if c[3] != 0 {
                doc.layer_mut().put(
                    x + (WIDTH - dw) / 2,
                    y + (HEIGHT - dh) / 2,
                    u32::from_le_bytes(c),
                );
            }
        }
    }
    Some(doc)
}

pub(crate) fn load(path: &Path) -> Result<Document> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| "Не удалось открыть файл")?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Ошибка чтения")?;
    if bytes.len() > LIMIT {
        return Err("Файл больше 8 МиБ");
    }
    if bytes.starts_with(MAGIC) {
        decode_project(&bytes).ok_or("Повреждён проект")
    } else {
        decode_png(&bytes).ok_or("Нужен PNG или проект Orbita Paint")
    }
}

pub(crate) fn save(doc: &Document, folder: &Path, export: bool) -> Result<PathBuf> {
    let (ext, bytes) = if export {
        ("png", png(doc)?)
    } else {
        ("orbpaint", project(doc))
    };
    for suffix in 1..=999 {
        let path = folder.join(format!("Drawing-{suffix:03}.{ext}"));
        let mut f = match OpenOptions::new().create_new(true).write(true).open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("Нет доступа к папке"),
        };
        let success = f.write_all(&bytes).and_then(|_| f.flush()).is_ok();
        drop(f);
        if !success {
            return Err("Не удалось записать файл");
        }
        let mut file = File::open(&path).map_err(|_| "Проверка записи не удалась")?;
        let mut check = [0; 8192];
        for chunk in bytes.chunks(check.len()) {
            if file.read_exact(&mut check[..chunk.len()]).is_err() || &check[..chunk.len()] != chunk
            {
                return Err("Ошибка сверки записи");
            }
        }
        if file.read(&mut check[..1]).ok() != Some(0) {
            return Err("Неожиданный размер файла");
        }
        return Ok(path);
    }
    Err("Нет свободного имени")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Tool, rgba};
    #[test]
    fn native_round_trip_preserves_hidden_layers_and_png_uses_composited_alpha() {
        let mut doc = Document::default();
        doc.layer_mut()
            .draw(Tool::Brush, (2, 5), (100, 40), 4, [12, 34, 56]);
        doc.layer_mut().opaque = 180;
        doc.layers.push(Layer::empty());
        doc.current = 1;
        doc.layer_mut()
            .draw(Tool::Fill, (2, 5), (2, 5), 4, [111, 222, 230]);
        doc.layer_mut().visible = false;
        let bytes = project(&doc);
        assert!(bytes.len() < 20000);
        assert_eq!(decode_project(&bytes), Some(doc.clone()));
        let pixels = decode_png(&png(&doc).unwrap()).unwrap();
        assert_eq!(pixels.pixel(2, 5), rgba([12, 34, 56], 180));
        assert_eq!(pixels.pixel(500, 120), 0);
        assert_eq!(pixels.layers.len(), 1);
    }
    #[test]
    fn bad_project_counts_truncation_trailing_bytes_and_checksum_are_rejected() {
        let data = project(&Document::default());
        for len in [0, 5, 10, 14, data.len() - 1] {
            assert!(decode_project(&data[..len]).is_none());
        }
        for at in [0, 8, 9, 10, 14, data.len() - 1] {
            let mut bad = data.clone();
            bad[at] ^= 255;
            assert!(decode_project(&bad).is_none());
        }
        let mut bad = data;
        bad.push(0);
        assert!(decode_project(&bad).is_none());
        assert!(decode_png(b"not an image").is_none());
    }
    #[test]
    fn never_clobbers_files_even_across_sessions() {
        let dir = std::env::temp_dir().join(format!("orbita-paint-save-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let first = dir.join("Drawing-001.orbpaint");
        std::fs::write(&first, b"private").unwrap();
        let doc = Document::default();
        let new = save(&doc, &dir, false).unwrap();
        assert_ne!(first, new);
        assert_eq!(load(&new).unwrap(), doc);
        assert_eq!(std::fs::read(&first).unwrap(), b"private");
        for path in [first, new] {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }
}
