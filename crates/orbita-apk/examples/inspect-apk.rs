//! Local static metadata and optional APK v2 verification.
//! No DEX program or shared library is loaded for execution.
use orbita_apk::{Info, Package};
use orbita_zip::MAX_MANIFEST_REPORT;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
};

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

#[cfg(any(unix, windows))]
fn show_class(data: &[u8], owner: &str) -> Result<(), String> {
    let index = orbita_apk::DexIndex::inspect(data).map_err(|e| e.describe(false))?;
    let class = index
        .class(owner)
        .map_err(|e| e.describe(false))?
        .ok_or("class not defined")?;
    let path = index
        .lineage(owner)
        .map_err(|e| e.describe(false))?
        .join(" -> ");
    println!("Static DEX declarations. Signature unverified. No code executed.");
    println!(
        "{} classes | {} DEX bytes | {} index bytes",
        index.classes(),
        index.dex_bytes(),
        index.directory_bytes()
    );
    println!("DEX {} | {}", class.file, path.escape_default());
    let direct = class.methods.iter().filter(|m| m.direct).count();
    println!(
        "{} interfaces | fields {} static {} instance | methods {} direct {} virtual",
        class.interfaces.len(),
        class.static_fields,
        class.instance_fields,
        direct,
        class.methods.len() - direct
    );
    for m in class.methods {
        let kind = if m.direct { "direct" } else { "virtual" };
        print!(
            "{kind} {}{} access=0x{:x} ",
            m.name.escape_default(),
            m.signature.escape_default(),
            m.access
        );
        match m.code_offset {
            Some(at) => println!("code@0x{at:x} units={}", m.code_units),
            None => println!("native/abstract"),
        }
    }
    Ok(())
}

#[derive(Default)]
struct Reads {
    requests: usize,
    transferred: usize,
    largest: usize,
}

fn read_part(file: &mut (impl Read + Seek), at: usize, out: &mut [u8]) -> Option<usize> {
    if file.seek(SeekFrom::Start(at as u64)).ok()? != at as u64 {
        return None;
    }
    file.read_exact(out).ok()?;
    Some(out.len())
}

fn ranged_manifest(file: &mut (impl Read + Seek), size: usize) -> Result<(Info, Reads), String> {
    let mut reads = Reads::default();
    let info = Info::manifest_report_at(size, |at: usize, out: &mut [u8]| {
        read_part(file, at, out)?;
        reads.requests += 1;
        reads.transferred += out.len();
        reads.largest = reads.largest.max(out.len());
        Some(out.len())
    })
    .map_err(|e| e.describe(false))?;
    Ok((info, reads))
}

fn signed_startup_at(file: &mut (impl Read + Seek), size: usize) -> Result<String, String> {
    orbita_apk::SignedStartup::read_at(size, |at, out| read_part(file, at, out))
        .map(|report| report.to_string())
        .map_err(|e| e.to_string())
}

fn signed_modules_at(file: &mut (impl Read + Seek), size: usize) -> Result<String, String> {
    orbita_apk::SignedModules::read_at(size, |at, out| read_part(file, at, out))
        .map(|report| report.to_string())
        .map_err(|e| e.to_string())
}

fn ranged_signature(file: &mut (impl Read + Seek), size: usize) -> Result<String, String> {
    use orbita_apk::Signature;
    use std::fmt::Write;
    let report = Signature::verify_at(size, |at, out| read_part(file, at, out))
        .map_err(|reason| reason.to_string())?;
    let mut text = String::from("APK v2 verified · Certificate SHA-256 ");
    for byte in report.certificate_sha256 {
        write!(text, "{byte:02x}").unwrap();
    }
    text.push_str("\nFile SHA-256 ");
    for byte in report.file_sha256 {
        write!(text, "{byte:02x}").unwrap();
    }
    text.push('\n');
    Ok(text)
}

fn constructors_at(file: &mut (impl Read + Seek), size: usize) -> Result<String, String> {
    let mut reads = Reads::default();
    let links = orbita_apk::ActivityLinks::read_at(size, |at, out| {
        read_part(file, at, out)?;
        reads.requests += 1;
        reads.transferred += out.len();
        reads.largest = reads.largest.max(out.len());
        Some(out.len())
    })
    .map_err(|e| e.describe(false))?;
    Ok(format!(
        "{links}Read {} of {} bytes in {} requests, largest {} bytes\n",
        reads.transferred, size, reads.requests, reads.largest
    ))
}

fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: inspect-apk [--attachment-reference SHA256 | --manifest-at | --constructors-at | --check-startup-at | --check-modules-at | --signature-at | --checksum | --review | --android-api | --java-api | --lifecycle | --class DEX_DESCRIPTOR] path/to/file.apk | --manifest AndroidManifest.xml";
    let first = args.next().ok_or(usage)?;
    let checksum = first == "--checksum";
    let manifest = first == "--manifest";
    let attachment = if first == "--attachment-reference" {
        let text = args.next().ok_or(usage)?.into_string().map_err(|_| usage)?;
        if text.len() != 64 || !text.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(usage.into());
        }
        let mut digest = [0u8; 32];
        for (i, byte) in digest.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(|_| usage)?;
        }
        Some(digest)
    } else {
        None
    };
    let signature = first == "--signature-at";
    let constructors = first == "--constructors-at";
    let startup = first == "--check-startup-at";
    let modules = first == "--check-modules-at";
    let ranged = first == "--manifest-at" || signature || constructors || startup || modules;
    let review = first == "--review";
    let java = first == "--java-api";
    let lifecycle = first == "--lifecycle";
    let class = if first == "--class" {
        Some(args.next().ok_or(usage)?.into_string().map_err(|_| usage)?)
    } else {
        None
    };
    let api =
        attachment.is_some() || java || lifecycle || class.is_some() || first == "--android-api";
    let path = PathBuf::from(if manifest || ranged || review || api || checksum {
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
    } else if constructors {
        orbita_zip::MAX_INDEX
    } else if ranged || attachment.is_some() {
        MAX_MANIFEST_REPORT
    } else if review {
        orbita_apk::MAX_APK
    } else {
        orbita_zip::MAX_INDEX
    };
    if !stat.is_file() || stat.len() > limit as u64 {
        return Err(if manifest {
            "select a binary AndroidManifest.xml of at most 256 KiB"
        } else if (ranged && !constructors) || attachment.is_some() {
            "select a local APK of at most 512 MiB for inspection"
        } else if review {
            "select a local APK of at most 8 MiB"
        } else {
            "select a local APK of at most 64 MiB"
        }
        .into());
    }
    if ranged {
        let mut file = file;
        let size = stat.len() as usize;
        let text = if constructors {
            constructors_at(&mut file, size)?
        } else if signature || startup || modules {
            stat.modified().map_err(|e| e.to_string())?;
            if modules {
                signed_modules_at(&mut file, size)?
            } else if startup {
                signed_startup_at(&mut file, size)?
            } else {
                ranged_signature(&mut file, size)?
            }
        } else {
            let (info, _) = ranged_manifest(&mut file, size)?;
            manifest_report(&info, size)
        };
        let after = file.metadata().map_err(|e| e.to_string())?;
        if after.len() != stat.len() || after.modified().ok() != stat.modified().ok() {
            return Err("the source changed during reading".into());
        }
        print!("{text}");
        return Ok(());
    }
    let data = read_snapshot(file, stat.len() as usize)?;
    #[cfg(not(any(unix, windows)))]
    if api {
        return Err("Android API inspection requires a Unix or Windows host".into());
    }
    #[cfg(any(unix, windows))]
    if let Some(digest) = attachment {
        let report = orbita_apk::AndroidApi::attachment_reference(&data, &digest)
            .map_err(|e| e.describe(false))?;
        println!("{report}");
        return Ok(());
    }
    #[cfg(any(unix, windows))]
    if let Some(owner) = class {
        return show_class(&data, &owner);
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
    show(info, data.len(), !manifest);
    Ok(())
}

// Emit bounded, single-line fields even when a package contains long
// component names or many declarations. Never echo the local file path.
fn manifest_report(info: &Info, size: usize) -> String {
    use std::fmt::Write;
    const MAX_ROWS: usize = 12;
    let mut text = format!(
        "{} {} ({}) · {} bytes\nDEX {} · ABI {}\n",
        info.id,
        info.version.escape_default(),
        info.long_version_code(),
        size,
        info.dex_files,
        if info.abis.is_empty() {
            "-".into()
        } else {
            info.abis.join(", ")
        }
    );
    for activity in info.activities.iter().take(MAX_ROWS) {
        writeln!(text, "Activity {}", activity.escape_default()).unwrap();
    }
    for (kind, name) in info.components.iter().take(MAX_ROWS) {
        writeln!(text, "{kind} {}", name.escape_default()).unwrap();
    }
    for permission in info.permissions.iter().take(MAX_ROWS) {
        writeln!(text, "Requested {}", permission.escape_default()).unwrap();
    }
    for (name, count) in [
        ("activities", info.activities.len()),
        ("components", info.components.len()),
        ("permissions", info.permissions.len()),
    ] {
        if count > MAX_ROWS {
            writeln!(text, "{} more {name}", count - MAX_ROWS).unwrap();
        }
    }
    text
}

fn show(info: Info, size: usize, headers: bool) {
    println!(
        "{} {} ({}) · {} bytes",
        info.id, info.version, info.version_code, size
    );
    println!("minSdk {:?} targetSdk {:?}", info.min_sdk, info.target_sdk);
    if headers {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_startup_reads_one_dex_and_requires_complete_v2_verification() {
        let bytes = include_bytes!("../tests/application/Application.apk");
        let text = signed_startup_at(&mut std::io::Cursor::new(bytes), bytes.len()).unwrap();
        assert!(text.starts_with("APK v2 verified"));
        assert!(text.contains("primary DEX only (1 of 1)"));
        assert!(text.contains("No installation, execution or permissions"));
        assert!(text.contains("JournalFactory;"));
        assert!(text.contains("direct parent + return"));
        assert!(text.contains("Provider Ldev/orbita/application/JournalProvider;"));
        assert!(text.contains("Retained report="));
        assert!(signed_startup_at(&mut std::io::Cursor::new(bytes), bytes.len() + 1).is_err());
    }

    #[test]
    fn signed_modules_checks_each_file_and_identifies_declaring_ancestors() {
        let bytes = include_bytes!("../tests/stepsbase/StepsBase.apk");
        let text = signed_modules_at(&mut std::io::Cursor::new(bytes), bytes.len()).unwrap();
        assert!(text.starts_with("APK v2 verified") && text.contains("2 DEX selected"));
        assert!(text.contains("constructor call DEX1 #1") && text.contains("to DEX2 #2"));
        assert!(text.contains("table reference DEX1 #2") && text.contains("to DEX2 #4"));
        assert!(text.contains("No installation, execution or permissions"));
        assert!(signed_modules_at(&mut std::io::Cursor::new(bytes), bytes.len() + 1).is_err());
    }

    #[test]
    fn constructor_report_names_each_dex_without_claiming_package_validation() {
        let bytes = include_bytes!("../tests/stepsbase/StepsBase.apk");
        let mut file = std::io::Cursor::new(bytes);
        let text = constructors_at(&mut file, bytes.len()).unwrap();
        assert!(text.starts_with("DEX structure only, signature unverified"));
        assert!(text.contains("no code executed or permissions granted"));
        assert!(text.contains("dev.orbita.stepsbase · 2 DEX"));
        assert!(text.contains("DEX1 Ldev/orbita/stepsbase/PageActivity; <init>()V"));
        assert!(text.contains("DEX2 Ldev/orbita/reading/TitleActivity;"));
        assert!(!text.contains("APK v2 verified"));
        assert!(constructors_at(&mut file, bytes.len() + 1).is_err());
    }

    #[test]
    fn ranged_report_matches_a_separate_manifest_read_and_fails_on_short_files() {
        let bytes = include_bytes!("../tests/counter/Counter.apk");
        let mut file = std::io::Cursor::new(bytes);
        let (info, reads) = ranged_manifest(&mut file, bytes.len()).unwrap();
        assert_eq!(info.id, Info::inspect(bytes).unwrap().id);
        assert!(reads.transferred < bytes.len());
        assert!(reads.largest <= 64 * 1024);
        assert!(ranged_manifest(&mut file, bytes.len() + 1).is_err());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn manifest_report_caps_each_list_and_escapes_untrusted_text() {
        let bytes = include_bytes!("../tests/counter/Counter.apk");
        let (mut info, _) = ranged_manifest(&mut std::io::Cursor::new(bytes), bytes.len()).unwrap();
        assert_eq!(info.dex_files, 1);
        assert!(info.diagnostics.is_empty() && info.preview_png.is_none());
        info.version = "1\nforged".into();
        info.activities = vec!["A\nB".into(); 15];
        info.components = vec![("service", "C\tD".into()); 20];
        info.permissions = vec!["E\u{1b}F".into(); 13];
        let text = manifest_report(&info, bytes.len());
        assert!(text.starts_with("dev.orbita.counter 1\\nforged ("));
        assert!(text.contains(&format!("{} bytes\nDEX 1 · ABI -\n", bytes.len())));
        assert_eq!(text.matches("Activity A\\nB\n").count(), 12);
        assert_eq!(text.matches("service C\\tD\n").count(), 12);
        assert_eq!(text.matches("Requested E\\u{1b}F\n").count(), 12);
        assert!(text.ends_with("3 more activities\n8 more components\n1 more permissions\n"));
        assert_eq!(text.lines().count(), 41);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn signature_report_includes_both_hashes_only_for_a_complete_verified_file() {
        let bytes = include_bytes!("../tests/links/Links.apk");
        let mut file = std::io::Cursor::new(bytes);
        let report = ranged_signature(&mut file, bytes.len()).unwrap();
        assert_eq!(
            report,
            concat!(
                "APK v2 verified · Certificate SHA-256 ",
                "b7da15abd08670fd43ebc6107c50c5a654a969378e61ac23303afe05cc3e593d\n",
                "File SHA-256 373332fbd4d7954860b82b5c0869a922db9a4b81472cd0922557cc4274a3c7dc\n",
            )
        );
        assert!(ranged_signature(&mut file, bytes.len() + 1).is_err());
        let mut altered = bytes.to_vec();
        altered[10] ^= 1;
        let failure =
            ranged_signature(&mut std::io::Cursor::new(altered), bytes.len()).unwrap_err();
        assert_eq!(failure, "APK v2 unverified, Invalid");
    }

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
