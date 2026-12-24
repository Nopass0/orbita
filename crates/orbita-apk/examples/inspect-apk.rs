//! Local static check for APK compatibility reports. Only manifest data
//! is read. No package code or libraries are loaded by this example.
use orbita_apk::Info;
use std::{fs::File, io::Read, path::PathBuf};

fn main() -> Result<(), String> {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("usage: inspect-apk path/to/file.apk")?;
    let file = File::open(&path).map_err(|e| e.to_string())?;
    let stat = file.metadata().map_err(|e| e.to_string())?;
    let limit = orbita_zip::MAX_INDEX;
    if !stat.is_file() || stat.len() > limit as u64 {
        return Err("select a local APK of at most 64 MiB".into());
    }
    let mut data = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 != stat.len() {
        return Err("the source changed during reading".into());
    }
    let info = Info::metadata(&data).map_err(|e| e.describe(false))?;
    println!("Source {path:?}");
    println!("Manifest only. Code and signature unverified. No permissions granted.");
    println!(
        "{} {} ({}) · {} bytes",
        info.id,
        info.version,
        info.version_code,
        data.len()
    );
    println!("minSdk {:?} targetSdk {:?}", info.min_sdk, info.target_sdk);
    println!("DEX {} · ABI {}", info.dex_files, info.abis.join(", "));
    println!("Launcher {}", info.launcher.as_deref().unwrap_or("-"));
    for name in info.activities {
        println!("Activity {name}");
    }
    for (kind, name) in info.components {
        println!("{kind} {name}");
    }
    for name in info.permissions {
        println!("Requested {name}");
    }
    Ok(())
}
