//! Read-only compatibility hints. A prefix is not an integrity check. Nothing
//! here is used for installation, interpreter dispatch, or permission checks.
use super::{DEX_LIMIT, DEX_NAMES, Info, dex};
use alloc::{borrow::Cow, format, string::String, vec::Vec};
use orbita_zip::{HEADER_BYTES, Header};

const MAX_HEADERS: usize = 16;

pub(super) fn is_dex(name: &str) -> bool {
    name.strip_prefix("classes")
        .and_then(|s| s.strip_suffix(".dex"))
        .is_some_and(|index| index.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn library_abi(name: &str) -> Option<&str> {
    let (abi, path) = name.strip_prefix("lib/")?.split_once('/')?;
    path.ends_with(".so").then_some(abi)
}

/// One bounded, untrusted line of APK diagnostics. Diagnostic data cannot
/// be passed to any launch or storage operation in place of a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic(Detail);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Detail {
    Native,
    Application,
    Parts(usize),
    Bytes(usize),
    Tables(usize, usize),
    Member(String, usize),
    Dex(u16, usize, usize),
    Version(u16),
    #[cfg(not(any(target_os = "uefi", target_os = "none")))]
    Library(u8, u16, Match),
    Unreadable,
    Skipped(usize),
}

#[cfg(not(any(target_os = "uefi", target_os = "none")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Match {
    Yes,
    Different,
    Unknown,
}

impl Diagnostic {
    /// Short, single-line display text. All names come from the archive,
    /// never from a trust store or a lookup in the filesystem.
    pub fn text(&self, russian: bool) -> String {
        let l = |ru: &'static str, en: &'static str| if russian { ru } else { en };
        match &self.0 {
            Detail::Native => l(
                "Загрузка JNI и .so недоступна",
                "JNI and .so loading unavailable",
            )
            .into(),
            Detail::Application => {
                l("Требуется своя Application", "Requires custom Application").into()
            }
            Detail::Parts(n) => format!("DEX · {n} / {} {}", DEX_NAMES.len(), l("макс.", "max")),
            Detail::Bytes(n) => format!("DEX · {n} / {DEX_LIMIT} {}", l("байт макс.", "bytes max")),
            Detail::Tables(i, n) => {
                let label = match i {
                    0 => l("Строки", "Strings"),
                    1 => l("Типы", "Types"),
                    2 => l("Сигнатуры", "Prototypes"),
                    3 => l("Поля", "Fields"),
                    4 => l("Методы", "Methods"),
                    _ => l("Классы", "Classes"),
                };
                format!(
                    "{label} · {n} / {} {}",
                    dex::SECTIONS[*i].2,
                    l("макс.", "max")
                )
            }
            Detail::Member(name, n) => format!("{name} · {n} {}", l("Б", "B")),
            Detail::Dex(version, classes, methods) => format!(
                "DEX {version:03} · {} {classes} · {} {methods}",
                l("классы", "classes"),
                l("методы", "methods")
            ),
            Detail::Version(version) => {
                format!("DEX {version:03} · {}", l("нет поддержки", "unsupported"))
            }
            #[cfg(not(any(target_os = "uefi", target_os = "none")))]
            Detail::Library(bits, machine, abi) => {
                let kind = match machine {
                    3 => "x86",
                    8 => "MIPS",
                    40 => "ARM",
                    62 => "x86-64",
                    183 => "AArch64",
                    243 => "RISC-V",
                    _ => "",
                };
                let state = match abi {
                    Match::Yes => "",
                    Match::Different => l(" · неверный ABI", " · ABI mismatch"),
                    Match::Unknown => l(" · неизвестный ABI", " · unknown ABI"),
                };
                if kind.is_empty() {
                    format!("ELF{bits} · EM {machine}{state}")
                } else {
                    format!("ELF{bits} · {kind}{state}")
                }
            }
            Detail::Unreadable => l("Заголовок не распознан", "Header unavailable").into(),
            Detail::Skipped(n) => format!("{} {n}", l("Заголовков пропущено", "Headers omitted")),
        }
    }
}

fn member_name(name: &str) -> String {
    if name.len() <= 96
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_' | b'/' | b'+'))
    {
        String::from(name)
    } else if is_dex(name) {
        String::from("classes….dex")
    } else {
        format!("lib/{}/….so", library_abi(name).unwrap_or("?"))
    }
}

fn word(bytes: &[u8], pos: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(pos..pos + 4)?.try_into().ok()?) as usize)
}

fn dex_header(bytes: &[u8], size: usize, totals: &mut [usize; 6]) -> Option<Detail> {
    if bytes.len() < 112
        || !bytes.starts_with(b"dex\n")
        || bytes[7] != 0
        || !bytes[4..7].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let version = core::str::from_utf8(&bytes[4..7])
        .ok()?
        .parse::<u16>()
        .ok()?;
    if !dex::supported_version(&bytes[4..8]) {
        return Some(Detail::Version(version));
    }
    if word(bytes, 32)? != size
        || word(bytes, 36)? != 112
        || word(bytes, 40)? != 0x12345678
        || word(bytes, 104)?.checked_add(word(bytes, 108)?)? != size
    {
        return None;
    }
    let mut counts = [0; 6];
    for (i, (p, width, _)) in dex::SECTIONS.into_iter().enumerate() {
        let count = word(bytes, p)?;
        let at = word(bytes, p + 4)?;
        if (count == 0 && at != 0)
            || (count != 0
                && (at < 112 || at % 4 != 0 || at.checked_add(count.checked_mul(width)?)? > size))
        {
            return None;
        }
        counts[i] = count;
    }
    for (total, n) in totals.iter_mut().zip(counts) {
        *total = total.saturating_add(n)
    }
    Some(Detail::Dex(version, counts[5], counts[4]))
}

#[cfg(not(any(target_os = "uefi", target_os = "none")))]
fn library_header(bytes: &[u8], abi: &str) -> Option<Detail> {
    if !bytes.starts_with(b"\x7fELF")
        || bytes.get(5..7)? != [1, 1]
        || bytes.get(16..18)? != [3, 0]
        || word(bytes, 20)? != 1
    {
        return None;
    }
    let bits = match bytes[4] {
        1 if bytes.len() >= 52 && bytes.get(40..42)? == [52, 0] => 32,
        2 if bytes.len() >= 64 && bytes.get(52..54)? == [64, 0] => 64,
        _ => return None,
    };
    let machine = u16::from_le_bytes(bytes[18..20].try_into().ok()?);
    let expected = match abi {
        "armeabi" | "armeabi-v7a" => Some((32, 40)),
        "arm64-v8a" => Some((64, 183)),
        "x86" => Some((32, 3)),
        "x86_64" => Some((64, 62)),
        "mips" => Some((32, 8)),
        "mips64" => Some((64, 8)),
        "riscv64" => Some((64, 243)),
        _ => None,
    };
    let status = match expected {
        Some(pair) if pair == (bits, machine) => Match::Yes,
        Some(_) => Match::Different,
        None => Match::Unknown,
    };
    Some(Detail::Library(bits, machine, status))
}

pub(super) fn inspect<'a>(
    info: &Info,
    names: impl Iterator<Item = &'a str>,
    header: impl Fn(&str) -> Option<Header>,
) -> Vec<Diagnostic> {
    inspect_with_dex(info, names, &[], header)
}

// Only the executable review supplies files. They form a contiguous prefix
// of DEX_NAMES in extraction order, independent of the ZIP directory order.
pub(super) fn inspect_with_dex<'a>(
    info: &Info,
    names: impl Iterator<Item = &'a str>,
    files: &[Cow<'_, [u8]>],
    header: impl Fn(&str) -> Option<Header>,
) -> Vec<Diagnostic> {
    let mut rows = Vec::new();
    if !info.abis.is_empty() {
        rows.push(Diagnostic(Detail::Native))
    }
    if info.custom_application {
        rows.push(Diagnostic(Detail::Application))
    }
    if info.dex_files > DEX_NAMES.len() {
        rows.push(Diagnostic(Detail::Parts(info.dex_files)))
    }
    let mut members = Vec::new();
    let mut n = 0;
    let mut bytes = 0usize;
    let mut totals = [0; 6];
    // ZIP directories are sorted. Canonical DEX names precede libraries.
    // Count skipped members but never decode them, including malformed input.
    for name in names {
        let abi = library_abi(name);
        if abi.is_none() && !is_dex(name) {
            continue;
        }
        // Device builds already list the ABI directories in Info. Do not
        // inflate or parse native library headers in a firmware review.
        #[cfg(any(target_os = "uefi", target_os = "none"))]
        if abi.is_some() {
            continue;
        }
        n += 1;
        if n > MAX_HEADERS {
            continue;
        }
        // A successfully extracted member already contains the prefix. For
        // rejected or missing members retain the bounded diagnostic reader.
        let extracted = DEX_NAMES
            .iter()
            .zip(files)
            .find_map(|(&key, data)| (key == name).then_some(data.as_ref()));
        let preview;
        let (declared, prefix) = if let Some(data) = extracted {
            (data.len(), Some(&data[..data.len().min(HEADER_BYTES)]))
        } else {
            let Some(member) = header(name) else { continue };
            preview = member;
            (preview.declared, preview.prefix.as_deref())
        };
        if abi.is_none() {
            bytes = bytes.saturating_add(declared)
        }
        members.push(Diagnostic(Detail::Member(member_name(name), declared)));
        let summary = prefix.and_then(|prefix| match abi {
            #[cfg(not(any(target_os = "uefi", target_os = "none")))]
            Some(abi) => library_header(prefix, abi),
            _ => dex_header(prefix, declared, &mut totals),
        });
        members.push(Diagnostic(summary.unwrap_or(Detail::Unreadable)));
    }
    if bytes > DEX_LIMIT {
        rows.push(Diagnostic(Detail::Bytes(bytes)))
    }
    for (i, total) in totals.into_iter().enumerate() {
        if total > dex::SECTIONS[i].2 {
            rows.push(Diagnostic(Detail::Tables(i, total)))
        }
    }
    rows.extend(members);
    if n > MAX_HEADERS {
        rows.push(Diagnostic(Detail::Skipped(n - MAX_HEADERS)))
    }
    rows
}
