//! Shared checked DEX symbol tables and host-only method reports.
//! A method ID does not imply execution, reachability, or a valid program.
//! This parser cannot construct a Program and does not issue permissions.
mod directory;
#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
pub(crate) use directory::bootstrap;
pub(super) use directory::type_letter;
pub use directory::{
    ActivityLinks, ArrayCall, ArrayLinks, ArrayMethod, ClassLocation, ConstructorLink, DexClass,
    DexIndex, DexMethod, InitialField, ModuleClass, ModuleLink, ProviderCode, SignedClassPath,
    SignedModules, SignedStartup, StartupClass,
};
#[cfg(any(unix, windows))]
mod lifecycle;
use super::*;
#[cfg(any(unix, windows))]
use alloc::collections::BTreeSet;

const DEX_BYTES: usize = 16 * 1024 * 1024;
#[cfg(any(unix, windows))]
const TOTAL_BYTES: usize = 64 * 1024 * 1024;
#[cfg(any(unix, windows))]
const METHODS: usize = 512 * 1024;
#[cfg(any(unix, windows))]
const SYMBOL_WORK: usize = 96 * 1024 * 1024;
#[cfg(any(unix, windows))]
const OUTPUT_BYTES: usize = 8 * 1024 * 1024;

#[cfg(any(unix, windows))]
#[derive(Clone, Copy)]
enum Scope {
    Android,
    Java,
}

#[cfg(any(unix, windows))]
impl Scope {
    fn includes(self, name: &str) -> bool {
        match self {
            Self::Android => {
                name.starts_with("Landroid/") && !name.starts_with("Landroid/support/")
            }
            Self::Java => name.starts_with("Ljava/") || name.starts_with("Ljavax/"),
        }
    }
}

#[cfg(any(unix, windows))]
/// Read-only, host-side comparison with the Android DEX method resolver.
/// Each signature is listed once even if referenced from several DEX files.
/// A matching resolver entry does not prove that the method's arguments,
/// return value, instructions or runtime permissions are supported.
#[derive(Debug)]
pub struct AndroidApi {
    /// Number of DEX files in the archive.
    pub files: usize,
    /// Number of distinct platform descriptors for which a handler exists.
    pub matched: usize,
    /// Platform method references ordered by exact DEX signature.
    pub methods: BTreeMap<String, bool>,
}

#[cfg(any(unix, windows))]
struct Limits {
    symbols: usize,
    methods: usize,
    output: usize,
}

#[cfg(any(unix, windows))]
impl AndroidApi {
    /// Examine canonical classes.dex, classes2.dex, etc. in an in-memory APK.
    /// This checks ZIP CRC and DEX header integrity, not publisher signatures.
    /// No Android code runs, no data is extracted to the host filesystem.
    pub fn inspect(bytes: &[u8]) -> Result<Self> {
        Self::inspect_scope(bytes, Scope::Android)
    }

    /// Compare java.* and javax.* imports in DEX with the APK interpreter.
    /// This does not measure the independent JVM used for desktop JARs.
    pub fn inspect_java(bytes: &[u8]) -> Result<Self> {
        Self::inspect_scope(bytes, Scope::Java)
    }

    fn inspect_scope(bytes: &[u8], scope: Scope) -> Result<Self> {
        let index = orbita_zip::Index::open(bytes)?;
        let files = index.names().filter(|s| crate::headers::is_dex(s)).count();
        if !index.names().any(|s| s == "AndroidManifest.xml") {
            return Err(Error::Manifest);
        }
        if files == 0 || files > 32 {
            return Err(Error::Multidex);
        }
        let mut report = Self {
            files,
            matched: 0,
            methods: BTreeMap::new(),
        };
        let mut budget = Limits {
            symbols: SYMBOL_WORK,
            methods: METHODS,
            output: OUTPUT_BYTES,
        };
        let mut remaining = TOTAL_BYTES;
        for number in 1..=files {
            let data = index
                .android_dex(number, remaining)?
                .ok_or(Error::Multidex)?;
            remaining = remaining.checked_sub(data.len()).ok_or(Error::Limit)?;
            report.add(&File(&data), &mut budget, scope)?;
        }
        Ok(report)
    }

    fn add(&mut self, d: &File<'_>, budget: &mut Limits, scope: Scope) -> Result<()> {
        let mut symbols = Symbols::read(d, &mut budget.symbols)?;
        let mut local = BTreeSet::new();
        for def in d.section(96, 32, 1 << 16)? {
            let index = d.word(def)?;
            symbols.types.at(index)?;
            if !local.insert(index) {
                return Err(Bad);
            }
        }
        let rows = d.section(88, 8, 1 << 16)?;
        budget.methods = budget.methods.checked_sub(rows.len()).ok_or(Error::Limit)?;
        for row in rows {
            let class = d.u16(row)?;
            if local.contains(&class) {
                continue;
            }
            let owner = symbols.ty(class)?;
            if !scope.includes(&owner) {
                continue;
            }
            let (name, p) = symbols.signature(row)?;
            let id = format!("{owner}->{name}{}", p.descriptor);
            if !id.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(Bad);
            }
            if self.methods.contains_key(&id) {
                continue;
            }
            if self.methods.len() >= 65536 {
                return Err(Error::Limit);
            }
            budget.output = budget.output.checked_sub(id.len()).ok_or(Error::Limit)?;
            let matched = Target::framework(&owner, false, &name, &p).is_ok();
            self.methods.insert(id, matched);
            self.matched += usize::from(matched);
        }
        Ok(())
    }
}

/// Checked symbol references shared by the directory and the host reports.
struct Symbols<'d, 'b> {
    d: &'d File<'d>,
    strings: Table,
    types: Table,
    protos: Table,
    methods: Table,
    work: &'b mut usize,
}

impl<'d, 'b> Symbols<'d, 'b> {
    fn read(d: &'d File<'d>, work: &'b mut usize) -> Result<Self> {
        d.check_header(DEX_BYTES)?;
        // Read only table references. Per-table bounds here are independent
        // from the much smaller executable class and instruction budgets.
        let mut end = 112;
        for (offset, width, _) in SECTIONS {
            let limit = if offset == 56 { 1 << 20 } else { 1 << 16 };
            let mut section = d.section(offset, width, limit)?;
            if let Some(start) = section.next() {
                if start < end {
                    return Err(Bad);
                }
                end = start + (section.len() + 1) * width;
            }
        }
        if end > d.word(108)? {
            return Err(Bad);
        }
        d.data(d.word(52)?, 4)?;
        Self::checked(d, work)
    }

    // The directory retains the same immutable bytes after read() succeeds.
    fn checked(d: &'d File<'d>, work: &'b mut usize) -> Result<Self> {
        let strings = Table::read(d, 56, 4)?;
        let types = Table::read(d, 64, 4)?;
        let protos = Table::read(d, 72, 12)?;
        Ok(Self {
            d,
            strings,
            types,
            protos,
            methods: Table::read(d, 88, 8)?,
            work,
        })
    }

    fn symbol(&mut self, index: usize) -> Result<String> {
        let value = self.d.string(self.d.word(self.strings.at(index)?)?)?;
        *self.work = self.work.checked_sub(value.len() + 1).ok_or(Error::Limit)?;
        Ok(value)
    }

    fn ty(&mut self, index: usize) -> Result<String> {
        self.symbol(self.d.word(self.types.at(index)?)?)
    }

    fn signature(&mut self, row: usize) -> Result<(String, Proto)> {
        let d = self.d;
        let name = self.symbol(d.word(row + 4)?)?;
        let at = self.protos.at(d.u16(row + 2)?)?;
        let shorty = self.symbol(d.word(at)?)?;
        let ret = self.ty(d.word(at + 4)?)?;
        if shorty.as_bytes().first() != Some(&directory::type_letter(&ret, true)?) {
            return Err(Bad);
        }
        let mut descriptor = String::from("(");
        let parameters = d.word(at + 8)?;
        let mut count = 0;
        let mut slots = 0usize;
        if parameters != 0 {
            d.data(parameters, 4)?;
            count = d.word(parameters)?;
            if count > 128 {
                return Err(Error::Limit);
            }
            for i in 0..count {
                let arg = self.ty(d.u16(parameters + 4 + i * 2)?)?;
                if shorty.as_bytes().get(i + 1) != Some(&directory::type_letter(&arg, false)?) {
                    return Err(Bad);
                }
                // Shorties count parameters. Invoke operands count words.
                slots += if matches!(arg.as_str(), "J" | "D") {
                    2
                } else {
                    1
                };
                descriptor.push_str(&arg);
                if descriptor.len() > 4096 {
                    return Err(Error::Limit);
                }
            }
        }
        if shorty.len() != count + 1 {
            return Err(Bad);
        }
        descriptor.push(')');
        descriptor.push_str(&ret);
        Ok((
            name,
            Proto {
                descriptor,
                count: u8::try_from(slots).map_err(|_| Error::Limit)?,
            },
        ))
    }
}

struct Table {
    start: usize,
    count: usize,
    width: usize,
}

impl Table {
    fn read(d: &File<'_>, offset: usize, width: usize) -> Result<Self> {
        Ok(Self {
            start: d.word(offset + 4)?,
            count: d.word(offset)?,
            width,
        })
    }

    fn at(&self, index: usize) -> Result<usize> {
        if index >= self.count {
            return Err(Bad);
        }
        let size = index.checked_mul(self.width).ok_or(Bad)?;
        self.start.checked_add(size).ok_or(Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_costs_apply_before_a_report_is_published() {
        let index =
            orbita_zip::Index::open(include_bytes!("../../../tests/details/Details.apk")).unwrap();
        let data = index.android_dex(1, TOTAL_BYTES).unwrap().unwrap();
        for (symbols, methods, output) in [
            (0, METHODS, OUTPUT_BYTES),
            (SYMBOL_WORK, 0, OUTPUT_BYTES),
            (SYMBOL_WORK, METHODS, 0),
        ] {
            let mut report = AndroidApi {
                files: 1,
                matched: 0,
                methods: BTreeMap::new(),
            };
            let mut budget = Limits {
                symbols,
                methods,
                output,
            };
            assert_eq!(
                report.add(&File(&data), &mut budget, Scope::Android),
                Err(Error::Limit)
            );
            assert!(report.methods.is_empty());
        }
    }

    #[test]
    fn reference_offsets_must_be_in_bounds() {
        let table = Table {
            start: 112,
            count: 2,
            width: 12,
        };
        assert_eq!(table.at(1), Ok(124));
        assert_eq!(table.at(2), Err(Bad));
        assert_eq!(table.at(usize::MAX), Err(Bad));
        assert_eq!(
            Table {
                start: usize::MAX,
                ..table
            }
            .at(1),
            Err(Bad)
        );
    }
}
