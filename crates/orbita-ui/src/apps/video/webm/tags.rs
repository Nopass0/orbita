//! WebM text tags and a local attachment named cover.*. Selecting
//! an attachment never resolves the embedded filename as a path.
use super::{Element, MAX_CLUSTER, Result};
use crate::apps::video::audio::tags::Collector;
use alloc::borrow::Cow;

fn simple(el: Element<'_>, dst: &mut Collector<'_>) -> Result<()> {
    let (mut name, mut value) = (None, None);
    el.children(16, |part| {
        match part.id {
            0x45a3 => name = Some(part.payload),
            0x4487 => value = Some(part.payload),
            _ => {}
        }
        Ok(())
    })?;
    if let (Some(key), Some(text)) = (name, value) {
        dst.field(key, text);
    }
    Ok(())
}

fn attachment<'a>(el: Element<'a>, dst: &mut Collector<'a>) -> Result<()> {
    let mut name = None;
    let mut data = None;
    el.children(16, |part| {
        match part.id {
            0x466e => name = Some(part.payload),
            0x465c => data = Some(part.payload),
            _ => {}
        }
        Ok(())
    })?;
    if let (Some(file), Some(bytes)) = (name, data)
        && file.len() <= 64
        && let Some(stem) = file.split(|&b| b == b'.').next()
        && (stem.eq_ignore_ascii_case(b"cover") || stem.eq_ignore_ascii_case(b"front"))
    {
        dst.art(Cow::Borrowed(bytes), true);
    }
    Ok(())
}

pub(in crate::apps::video) fn read<'a>(input: &'a [u8], dst: &mut Collector<'a>) {
    let _ = Element::root(input).children(16, |root| {
        if root.id != 0x18538067 {
            return Ok(());
        }
        root.children(MAX_CLUSTER + 64, |section| {
            if section.payload.len() > 1024 * 1024 {
                return Ok(());
            }
            match section.id {
                0x1254c367 => section.children(64, |tag| {
                    if tag.id != 0x7373 {
                        return Ok(());
                    }
                    tag.children(128, |field| {
                        if field.id == 0x67c8 {
                            simple(field, dst)?;
                        }
                        Ok(())
                    })
                }),
                0x1941a469 => section.children(16, |el| {
                    if el.id == 0x61a7 {
                        attachment(el, dst)?;
                    }
                    Ok(())
                }),
                _ => Ok(()),
            }
        })
    });
}
