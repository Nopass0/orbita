//! One narrow entry point for media and CSS feature tests. The callback
//! receives only validated UTF-8 and the numbers supplied by the script.
use super::{Caller, Host};

pub enum StyleQuery {
    Supports,
    Media {
        width: u16,
        height: u16,
        density: u16,
        dark: bool,
        coarse: bool,
        reduced_motion: bool,
    },
}

pub type StyleTest = fn(&str, StyleQuery) -> bool;

pub(super) fn probe(
    mut c: Caller<Host>,
    ptr: i32,
    length: i32,
    flags: i32,
    width: i32,
    height: i32,
    density: i32,
) -> i32 {
    let Some(callback) = c.data().style else {
        return 0;
    };
    if c.data().probes == 0 || !(1..=1024).contains(&length) || !(0..=8).contains(&flags) {
        return 0;
    }
    c.data_mut().probes -= 1;
    let query = if flags == 8 {
        StyleQuery::Supports
    } else {
        let (Ok(width), Ok(height), Ok(density)) = (
            u16::try_from(width),
            u16::try_from(height),
            u16::try_from(density),
        ) else {
            return 0;
        };
        StyleQuery::Media {
            width,
            height,
            density,
            dark: flags & 1 != 0,
            coarse: flags & 2 != 0,
            reduced_motion: flags & 4 != 0,
        }
    };
    let Some(memory) = c.get_export("memory").and_then(|e| e.into_memory()) else {
        return 0;
    };
    let Some(bytes) = memory
        .data(&c)
        .get(ptr as usize..)
        .and_then(|b| b.get(..length as usize))
    else {
        return 0;
    };
    core::str::from_utf8(bytes).is_ok_and(|s| callback(s, query)) as i32
}
