//! Local static report of the manifest and limited header previews.
//! No DEX program or shared library is loaded for execution.
use orbita_apk::{Info, Package};
use std::{fs::File, io::Read, path::PathBuf};

fn show_signature(signature: orbita_apk::Signature) {
    match signature {
        orbita_apk::Signature::V2(cert) => {
            print!("APK v2 · Certificate SHA-256 ");
            for byte in cert {
                print!("{byte:02x}");
            }
            println!();
        }
        orbita_apk::Signature::RsaSize(bits) => {
            println!("APK v2 · RSA {bits} bits outside the 2048–4096 policy, signer unverified")
        }
        other => println!("APK v2 · {other:?}"),
    }
}

// Reserve once for this file, plus one byte to detect a concurrent append.
// The caller has already applied the size limit for the selected operation.
fn read_snapshot(file: impl Read, length: usize) -> Result<Vec<u8>, String> {
    let bound = length.checked_add(1).ok_or("file too large")?;
    let mut data = Vec::new();
    data.try_reserve_exact(bound).map_err(|e| e.to_string())?;
    file.take(bound as u64)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() != length {
        return Err("the source changed during reading".into());
    }
    Ok(data)
}

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: inspect-apk [--checksum | --review | --android-api | --java-api | --lifecycle] path/to/file.apk | --manifest AndroidManifest.xml";
    let first = args.next().ok_or(usage)?;
    let checksum = first == "--checksum";
    let manifest = first == "--manifest";
    let review = first == "--review";
    let java = first == "--java-api";
    let lifecycle = first == "--lifecycle";
    let api = java || lifecycle || first == "--android-api";
    let path = PathBuf::from(if manifest || review || api || checksum {
        args.next().ok_or(usage)?
    } else {
        first
    });
    if args.next().is_some() {
        return Err(usage.into());
    }
    let file = File::open(&path).map_err(|e| e.to_string())?;
    let stat = file.metadata().map_err(|e| e.to_string())?;
    let limit = if manifest {
        256 * 1024
    } else if review {
        orbita_apk::MAX_APK
    } else {
        orbita_zip::MAX_INDEX
    };
    if !stat.is_file() || stat.len() > limit as u64 {
        return Err(if manifest {
            "select a binary AndroidManifest.xml of at most 256 KiB"
        } else if review {
            "select a local APK of at most 8 MiB"
        } else {
            "select a local APK of at most 64 MiB"
        }
        .into());
    }
    let data = read_snapshot(file, stat.len() as usize)?;
    #[cfg(not(any(unix, windows)))]
    if api {
        return Err("Android API inspection requires a Unix or Windows host".into());
    }
    #[cfg(any(unix, windows))]
    if lifecycle {
        println!(
            "Static entry instructions. No APK code executed. Signature and reachability unverified."
        );
        for line in orbita_apk::AndroidApi::lifecycle(&data).map_err(|e| e.describe(false))? {
            println!("{line}");
        }
        return Ok(());
    }
    #[cfg(any(unix, windows))]
    if api {
        let (name, report) = if java {
            ("Java in DEX", orbita_apk::AndroidApi::inspect_java(&data))
        } else {
            ("Android", orbita_apk::AndroidApi::inspect(&data))
        };
        let report = report.map_err(|e| e.describe(false))?;
        println!("Static {name} method IDs. Signature, code and runtime permissions unverified.");
        println!(
            "DEX {} | distinct {} | known {} | missing {}",
            report.files,
            report.methods.len(),
            report.matched,
            report.methods.len() - report.matched
        );
        for (id, known) in report.methods {
            println!("{} {id}", if known { "known" } else { "missing" });
        }
        return Ok(());
    }
    if checksum {
        let mut card =
            orbita_apk::Preview::new(std::sync::Arc::new(data)).map_err(|e| e.describe(false))?;
        let mut slices = 1u32;
        while !card.advance() {
            slices += 1;
        }
        println!(
            "Read only · {} · {} bytes · {slices} slices",
            card.info.id,
            card.size()
        );
        show_signature(card.signature().ok_or("missing verdict")?);
        print!("File SHA-256 ");
        for byte in card.file_sha256().ok_or("missing file digest")? {
            print!("{byte:02x}");
        }
        println!();
        return Ok(());
    }
    if review {
        let package = Package::inspect(data).map_err(|e| e.describe(false))?;
        println!("Reviewer {} · {} bytes", package.info().id, package.size());
        show_signature(package.signature());
        match package.installable() {
            Ok(()) => println!("Supported by the native DEX profile. No code executed."),
            Err(e) => println!("Installation unavailable · {}", e.describe(false)),
        }
        for row in &package.info().diagnostics {
            println!("{}", row.text(false));
        }
        return Ok(());
    }
    let info = if manifest {
        Info::manifest(&data)
    } else {
        Info::preview(&data)
    }
    .map_err(|e| e.describe(false))?;
    println!("Source {path:?}");
    if manifest {
        println!("Manifest only. APK unavailable. No permissions granted.");
    } else {
        println!("Manifest and headers. Code and signature unverified. No permissions granted.");
    }
    println!(
        "{} {} ({}) · {} bytes",
        info.id,
        info.version,
        info.version_code,
        data.len()
    );
    println!("minSdk {:?} targetSdk {:?}", info.min_sdk, info.target_sdk);
    if !manifest {
        println!("DEX {} · ABI {}", info.dex_files, info.abis.join(", "));
        println!(
            "Unverified label {:?} · Launcher PNG {} bytes",
            info.label,
            info.preview_png.as_ref().map_or(0, Vec::len)
        );
    }
    println!("Launcher {}", info.launcher.as_deref().unwrap_or("-"));
    if let Some(alias) = info.launcher_alias.as_deref() {
        println!("Launcher alias {alias}");
    }
    if let Some(receiver) = info.text_entry() {
        println!("SEND text/plain {receiver}");
    }
    for row in &info.diagnostics {
        println!("{}", row.text(false));
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_reserves_for_the_actual_length_and_rejects_short_or_growing_files() {
        let length = 1024 * 1024 + 17;
        let bytes = vec![42; length];
        let data = read_snapshot(bytes.as_slice(), length).unwrap();
        assert_eq!(data, bytes);
        assert_eq!(data.capacity(), length + 1);
        assert!(read_snapshot(bytes.as_slice(), length + 1).is_err());
        let mut growing = bytes.as_slice();
        assert!(read_snapshot(&mut growing, 32).is_err());
        assert_eq!(growing.len(), length - 33);
        assert!(read_snapshot(&[][..], usize::MAX).is_err());
    }
}
