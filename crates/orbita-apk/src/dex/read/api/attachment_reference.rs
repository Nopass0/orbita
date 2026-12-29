//! Host-only method-shape report. No loader, permissions or native targets.
//! Its caller checks the SDK signature independently. The digest binds the
//! report to that download without making any trust decision in Orbita.
use super::*;
use alloc::format;
use sha2::{Digest, Sha256};

#[path = "creation_reference.rs"]
mod creation;

const WRAPPER: &str = "Landroid/content/ContextWrapper;";
const NAME: &str = "attachBaseContext";
const SIGNATURE: &str = "(Landroid/content/Context;)V";

impl AndroidApi {
    /// Classify the declared Application's Context hook in a fixed APK
    /// snapshot for external diagnostics. A matching SHA-256 is required,
    /// but is not a signature. No package bytes or names reach the output.
    /// This cannot admit, install or launch the package.
    pub fn attachment_reference(bytes: &[u8], expected: &[u8; 32]) -> Result<String> {
        if bytes.len() > orbita_zip::MAX_MANIFEST_REPORT {
            return Err(Error::Limit);
        }
        if Sha256::digest(bytes)[..] != expected[..] {
            return Err(Error::Changed);
        }
        let (manifest, modules, _) = orbita_zip::AndroidModules::open(bytes.len(), |at, out| {
            out.copy_from_slice(bytes.get(at..at.checked_add(out.len())?)?);
            Some(out.len())
        })?;
        let info = crate::Info::manifest(&manifest)?;
        let mut parts = Vec::new();
        // The host may keep the bounded DEX set (at most 64 MiB). Read
        // and decompress each member exactly once, in canonical order.
        modules.scan::<Error>(|number, data, _| {
            if number != parts.len() + 1 {
                return Err(Error::Multidex);
            }
            parts.push(data.to_vec());
            Ok(())
        })?;
        let index = DexIndex::build(parts.len(), TOTAL_BYTES, |n, _| {
            Ok(Cow::Borrowed(parts[n - 1].as_slice()))
        })?;
        let owner = info
            .components
            .iter()
            .find(|(kind, _)| *kind == "Application");
        let mut report = Shape::default();
        if [APPLICATION, CONTEXT, WRAPPER]
            .iter()
            .any(|name| index.find(name).is_some())
        {
            return Err(Bad);
        }
        if let Some((_, name)) = owner {
            let owner = format!("L{};", name.replace('.', "/"));
            let path = index.lineage(&owner)?;
            let (parent, local) = path.split_last().ok_or(Error::Framework)?;
            if parent != APPLICATION || local.is_empty() {
                return Err(Error::Framework);
            }
            let mut context_override = false;
            for name in local {
                let class = index.class(name)?.ok_or(Bad)?;
                context_override |= creation::overrides_context(&class);
                if let Some(method) = class.method("onCreate", "()V") {
                    if report.create_file == 0 {
                        report.create_file = class.file;
                        report.create_units = method.code_units;
                        report.prefix =
                            Some(creation::inspect(&index, &class, method, context_override)?);
                    } else {
                        report.prefix = Some(creation::UNKNOWN);
                    }
                }
                let Some(method) = class.method(NAME, SIGNATURE) else {
                    continue;
                };
                if report.file != 0 {
                    // A local super chain needs a separate call graph.
                    report.kind = Some(("other", "multiple"));
                    continue;
                }
                report.file = class.file;
                report.units = method.code_units;
                report.kind = Some(if method.direct || !hook_flags(method.access) {
                    ("other", "access")
                } else if let Some(offset) = method.code_offset {
                    shape(
                        &index,
                        &File(&index.parts[class.file - 1]),
                        offset,
                        method.code_units,
                        class.parent.as_deref().ok_or(Bad)?,
                    )?
                } else {
                    ("other", "no_code")
                });
            }
        }
        let (kind, detail) = report.kind.unwrap_or(("inherited", "absent"));
        let start = report.prefix.unwrap_or(creation::ABSENT);
        Ok(format!(
            "Static APK reference only: min={} dex={} attach={} file={} units={} create_file={} create_units={} detail={} create_start={} create_prefix={} create_next={}",
            info.min_sdk.unwrap_or(0),
            parts.len(),
            kind,
            report.file,
            report.units,
            report.create_file,
            report.create_units,
            detail,
            start.form,
            start.words,
            start.next,
        ))
    }
}

#[derive(Default)]
struct Shape {
    kind: Option<Classification>,
    file: usize,
    units: usize,
    create_file: usize,
    create_units: usize,
    prefix: Option<creation::Prefix>,
}

// Both fields are fixed labels. Never copy a method name, owner or
// any other text from the APK into a build log.
type Classification = (&'static str, &'static str);

fn hook_flags(flags: usize) -> bool {
    // ACC_FINAL and ACC_SYNTHETIC do not change virtual invocation.
    // Exclude private/static, bridge, synchronized, native and abstract.
    matches!(flags & !(0x10 | 0x1000), 1 | 4)
}

fn super_owner(owner: &str, parent: &str) -> Option<&'static str> {
    // attachment_reference checks the entire Application lineage and
    // rejects local definitions of all three framework classes. Another
    // local attach declaration always overrides this result with "multiple".
    Some(match owner {
        APPLICATION => "application",
        WRAPPER => "context_wrapper",
        name if name == parent => "local_parent",
        _ => return None,
    })
}

// Check the receiver, argument and method_id. Four words alone are
// insufficient to identify a super call.
fn shape(
    index: &DexIndex<'_>,
    d: &File<'_>,
    code: usize,
    units: usize,
    parent: &str,
) -> Result<Classification> {
    if !matches!(units, 4 | 7) {
        return Ok(("other", "width"));
    }
    if d.u16(code + 2)? != 2 || d.u16(code + 4)? < 2 {
        return Ok(("other", "parameters"));
    }
    if d.u16(code + 6)? != 0 {
        return Ok(("other", "tries"));
    }
    if d.u16(code + 16 + 2 * (units - 1))? != 0x000e {
        return Ok(("other", "tail"));
    }
    let registers = d.u16(code)?;
    let this = registers.checked_sub(2).ok_or(Bad)?;
    let base = this + 1;
    let op = d.u16(code + 16)?;
    let args = d.u16(code + 20)?;
    if !matches!(op, 0x206f | 0x0275) {
        return Ok(("other", "dispatch"));
    }
    if !((op == 0x206f && base <= 15 && args == (this | (base << 4)))
        || (op == 0x0275 && args == this))
    {
        return Ok(("other", "registers"));
    }
    let mut work = TEXT;
    let mut symbols = Symbols::checked(d, &mut work)?;
    let row = symbols.methods.at(d.u16(code + 18)?)?;
    let (name, proto) = symbols.signature(row)?;
    let receiver = symbols.ty(d.u16(row)?)?;
    if name != NAME || proto.descriptor != SIGNATURE {
        return Ok(("other", "member"));
    }
    let Some(detail) = super_owner(&receiver, parent) else {
        return Ok(("other", "owner"));
    };
    if units == 4 {
        return Ok(("super_only", detail));
    }
    let call = d.u16(code + 22)?;
    let arg = d.u16(code + 26)?;
    // Both this Application (p0) and the supplied base Context (p1)
    // can be passed to the installer. Preserve the distinction.
    if !(call == 0x0177 || (call == 0x1071 && arg <= 15)) || (arg != this && arg != base) {
        return Ok(("other", "installer"));
    }
    let row = symbols.methods.at(d.u16(code + 24)?)?;
    let (name, proto) = symbols.signature(row)?;
    let owner = symbols.ty(d.u16(row)?)?;
    if name != "install" || proto.descriptor != SIGNATURE {
        return Ok(("other", "installer"));
    }
    let library = match (owner.as_str(), arg == this) {
        ("Landroidx/multidex/MultiDex;", true) => "super_androidx_self",
        ("Landroidx/multidex/MultiDex;", false) => "super_androidx_context",
        ("Landroid/support/multidex/MultiDex;", true) => "super_support_self",
        ("Landroid/support/multidex/MultiDex;", false) => "super_support_context",
        _ => return Ok(("other", "installer")),
    };
    let Some(class) = index.class(&owner)? else {
        return Ok(("other", "installer"));
    };
    if !class
        .method("install", SIGNATURE)
        .is_some_and(|m| m.direct && m.access & 0x0f == 9 && m.code_offset.is_some())
    {
        return Ok(("other", "installer"));
    }
    Ok((library, detail))
}

#[cfg(test)]
mod tests {
    use super::*;

    const COUNT: &[u8] = include_bytes!("../../../../tests/launchcount/LaunchCount.apk");
    const APP: &[u8] = include_bytes!("../../../../tests/application/Application.apk");
    fn read(bytes: &[u8]) -> Result<String> {
        AndroidApi::attachment_reference(bytes, &Sha256::digest(bytes).into())
    }

    #[test]
    fn attachment_reference_uses_manifest_inheritance_and_excludes_other_context_helpers() {
        assert_eq!(
            read(APP).unwrap(),
            "Static APK reference only: min=28 dex=1 attach=inherited file=0 units=0 create_file=1 create_units=52 detail=absent create_start=super create_prefix=3 create_next=invoke"
        );
        // Ledger.open(this) is also a static call in a seven-unit method.
        // Only the real AndroidX or legacy MultiDex reference can match.
        assert_eq!(
            read(COUNT).unwrap(),
            "Static APK reference only: min=26 dex=2 attach=other file=1 units=7 create_file=1 create_units=11 detail=installer create_start=super create_prefix=3 create_next=invoke"
        );
        assert_eq!(
            AndroidApi::attachment_reference(APP, &[0; 32]),
            Err(Error::Changed)
        );
        assert!(read(&APP[..APP.len() - 10]).is_err());
    }

    #[test]
    fn attachment_reference_super_only_checks_exact_owner_receiver_and_return() {
        let index = DexIndex::inspect(COUNT).unwrap();
        let class = index
            .class("Ldev/orbita/launchcount/CountApplication;")
            .unwrap()
            .unwrap();
        let original = class.method(NAME, SIGNATURE).unwrap().code_offset.unwrap();
        let table = &index.parts[0];
        // Reuse the intact method table and append a separate synthetic
        // four-unit code item. Never alter, sign, install or execute the APK.
        let check = |ops: [u16; 4], tries: u16| {
            let mut test = table.to_vec();
            let at = test.len();
            for v in [2, 2, 2, tries, 0, 0, 4, 0].into_iter().chain(ops) {
                test.extend_from_slice(&v.to_le_bytes());
            }
            shape(&index, &File(&test), at, 4, APPLICATION)
        };
        let id = File(table).u16(original + 18).unwrap() as u16;
        for ops in [[0x206f, id, 0x10, 0x0e], [0x0275, id, 0, 0x0e]] {
            assert_eq!(check(ops, 0), Ok(("super_only", "application")));
            assert_eq!(check(ops, 1), Ok(("other", "tries")));
        }
        for (ops, reason) in [
            ([0x206f, id, 0x01, 0x0e], "registers"),
            ([0x206f, id, 0x10, 0x0f], "tail"),
            ([0x206e, id, 0x10, 0x0e], "dispatch"),
            (
                [
                    0x206f,
                    class.method("onCreate", "()V").unwrap().id,
                    0x10,
                    0x0e,
                ],
                "member",
            ),
            (
                [
                    0x206f,
                    class.method(NAME, SIGNATURE).unwrap().id,
                    0x10,
                    0x0e,
                ],
                "owner",
            ),
            ([0x0275, id, 1, 0x0e], "registers"),
        ] {
            assert_eq!(check(ops, 0), Ok(("other", reason)));
        }
    }

    #[test]
    fn attachment_reference_checks_virtual_flags_and_exact_framework_owner() {
        for visibility in [1, 4] {
            for modifier in [0, 0x10, 0x1000, 0x1010] {
                assert!(hook_flags(visibility | modifier));
            }
            for forbidden in [2, 8, 0x20, 0x40, 0x80, 0x100, 0x400, 0x10000, 0x20000] {
                assert!(!hook_flags(visibility | forbidden));
            }
        }
        for access in [0, 2, 5, 0x1000] {
            assert!(!hook_flags(access));
        }
        let local = "Ldev/orbita/Base;";
        assert_eq!(super_owner(APPLICATION, local), Some("application"));
        assert_eq!(super_owner(WRAPPER, APPLICATION), Some("context_wrapper"));
        assert_eq!(super_owner(local, local), Some("local_parent"));
        assert_eq!(super_owner(CONTEXT, local), None);
        assert_eq!(
            super_owner("Landroid/content/ContextWrapperX;", local),
            None
        );
        assert_eq!(super_owner("Ldev/orbita/Other;", local), None);
    }

    #[test]
    #[ignore = "requires the original ORBITA_TELEGRAM_FOSS_APK"]
    fn attachment_reference_recognizes_the_real_androidx_call_without_execution() {
        extern crate std;
        let bytes = std::fs::read(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
        let sha = Sha256::digest(&bytes);
        assert_eq!(
            format!("{sha:x}"),
            "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
        );
        let text = AndroidApi::attachment_reference(&bytes, &sha.into()).unwrap();
        std::println!("{text}");
        assert_eq!(
            text,
            "Static APK reference only: min=19 dex=6 attach=super_androidx_self file=1 units=7 create_file=1 create_units=273 detail=application create_start=receiver_catch_super create_prefix=13 create_next=static_read"
        );
    }
}
