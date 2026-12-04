#![no_std]
#![no_main]

//! Native compatibility fixture for upstream Serde via alloc-only Postcard.

extern crate alloc;

use alloc::{string::String, vec::Vec};
use serde::{Deserialize, Serialize};

/// An owned record to exercise derive, heap allocation and UTF-8.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    name: String,
    samples: Vec<i32>,
}

/// Decodes one owned record and refuses trailing bytes after the record.
fn decode(input: &[u8]) -> Option<Record> {
    let (record, remaining) = postcard::take_from_bytes(input).ok()?;
    remaining.is_empty().then_some(record)
}

/// Verifies known fixture bytes, typed values, round-trip and bad input.
fn check_round_trip() -> bool {
    // UTF-8 byte length + "Орбита" + vector length + zigzag-varint samples.
    const INPUT: &[u8] = b"\x0c\xd0\x9e\xd1\x80\xd0\xb1\xd0\xb8\xd1\x82\xd0\xb0\x03\x0d\x00\x54";
    let Some(record) = decode(INPUT) else {
        return false;
    };
    record.name == "Орбита"
        && record.samples.as_slice() == [-7, 0, 42]
        && postcard::to_allocvec(&record).is_ok_and(|bytes| bytes == INPUT)
        && decode(&INPUT[..INPUT.len() - 1]).is_none()
        && decode(b"\x01\xff\x00").is_none()
        && decode(b"\x00\x00\x00").is_none()
}

orbita_sdk::entry! {
    fn main() -> i32 {
        if check_round_trip() {
            orbita_sdk::println!("serde postcard smoke: owned unicode round-trip and input validation passed");
            0
        } else {
            orbita_sdk::println!("serde postcard smoke: FAILED");
            1
        }
    }
}
