#![no_std]
#![no_main]

use orbita_sdk::std;
use std::collections::BTreeMap;
use std::io::{ErrorKind, Result};
use std::prelude::v1::*;

const PATH: &str = "/home/std-compat.txt";

fn exercise_std_paths() -> Result<()> {
    let mut phrases = BTreeMap::new();
    phrases.insert("greeting", String::from("Привет, Orbita"));
    let text = std::format!("{}!", phrases["greeting"]);
    std::fs::write(PATH, text.as_bytes())?;
    if std::fs::read_to_string(PATH)? != text {
        return Err(ErrorKind::InvalidData.into());
    }

    std::fs::write(PATH, [])?;
    if !std::fs::read(PATH)?.is_empty() {
        return Err(ErrorKind::InvalidData.into());
    }

    std::fs::write(PATH, [0xff])?;
    if !matches!(std::fs::read_to_string(PATH), Err(error) if error.kind() == ErrorKind::InvalidData)
    {
        return Err(ErrorKind::InvalidData.into());
    }
    if !matches!(
        std::fs::read("/home/std-compat-missing.txt"),
        Err(error) if error.kind() == ErrorKind::NotFound
    ) {
        return Err(ErrorKind::Other.into());
    }
    std::fs::write(PATH, text)
}

orbita_sdk::entry! {
    fn main() -> i32 {
        match exercise_std_paths() {
            Ok(()) => {
                std::println!("std-compat: collections, UTF-8, empty and missing files passed");
                0
            }
            Err(error) => {
                std::println!("std-compat: {error}");
                1
            }
        }
    }
}
