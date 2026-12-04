#![no_std]
#![no_main]

use orbita_sdk::{println, std};
use serde_config::{Config, SAMPLE};
use std::{fs, io::ErrorKind};

const INPUT: &str = "/home/user/serde-config.json";
const OUTPUT: &str = "/run/serde-config-roundtrip.json";

fn check_config() -> Result<(), &'static str> {
    let contents = match fs::read(INPUT) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => SAMPLE.into(),
        Err(_) => return Err("cannot read configuration"),
    };
    let config: Config =
        serde_json::from_slice(&contents).map_err(|_| "invalid JSON configuration")?;
    let encoded =
        serde_json::to_vec_pretty(&config).map_err(|_| "cannot serialize configuration")?;
    fs::write(OUTPUT, &encoded).map_err(|_| "cannot write roundtrip file")?;
    let saved = fs::read(OUTPUT).map_err(|_| "cannot read roundtrip file")?;
    let decoded: Config = serde_json::from_slice(&saved).map_err(|_| "invalid roundtrip JSON")?;
    if decoded != config {
        return Err("roundtrip data differs");
    }
    println!(
        "serde-config: roundtrip ok ({}; {} labels)",
        config.name,
        config.labels.len()
    );
    Ok(())
}

orbita_sdk::entry! {
    fn main() -> i32 {
        match check_config() {
            Ok(()) => 0,
            Err(error) => {
                println!("serde-config: {error}");
                1
            }
        }
    }
}
