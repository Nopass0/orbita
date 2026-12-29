//! Static look at the methods actually declared on manifest entry classes.
//! Never walk unknown branches or present a cross-reference as execution.
use super::*;

const ROWS: usize = 16;
const PREFIX: usize = 12;

impl AndroidApi {
    /// Identify the factory, Application, eligible private provider and selected Activity methods,
    /// including a launcherless plain-text SEND receiver. Show only a short
    /// straight-line prefix. A known signature is only a resolver match.
    /// APK admission, callbacks and JNI are separate.
    pub fn lifecycle(bytes: &[u8]) -> Result<Vec<String>> {
        let index = orbita_zip::Index::open(bytes)?;
        let (info, _) = crate::Info::indexed_manifest(&index)?;
        let mut entries = Vec::new();
        for tag in ["AppComponentFactory", "Application"] {
            if let Some((_, name)) = info.components.iter().find(|(k, _)| *k == tag) {
                entries.push(Entry::new(tag, name));
            }
        }
        if let Some((provider, _)) = &info.private_provider {
            entries.push(Entry::new("Provider", provider));
        }
        if let Some(class) = info.entry_activity() {
            entries.push(Entry::new("Activity", class));
        }
        if entries.is_empty() {
            return Err(Error::Launcher);
        }
        if !(1..=32).contains(&info.dex_files) {
            return Err(Error::Multidex);
        }
        let mut work = SYMBOL_WORK;
        let mut remaining = TOTAL_BYTES;
        for n in 1..=info.dex_files {
            let data = index.android_dex(n, remaining)?.ok_or(Error::Multidex)?;
            remaining = remaining.checked_sub(data.len()).ok_or(Error::Limit)?;
            let d = File(&data);
            let mut symbols = Symbols::read(&d, &mut work)?;
            let mut seen = BTreeSet::new();
            for def in d.section(96, 32, 1 << 16)? {
                let owner = d.word(def)?;
                if !seen.insert(owner) {
                    return Err(Bad);
                }
                let ty = symbols.ty(owner)?;
                for entry in &mut entries {
                    if entry.owner == ty {
                        entry.inspect(&mut symbols, def, n)?;
                    }
                }
            }
        }
        let mut result = Vec::new();
        for mut entry in entries {
            if entry.lines.is_empty() {
                entry
                    .lines
                    .push(format!("{} {} not defined in DEX", entry.kind, entry.owner));
            }
            if entry.kind == "Activity" && info.text_entry().is_some() {
                let actions = if info.launcher.is_some() {
                    "  entry MAIN + SEND text/plain"
                } else {
                    "  entry SEND text/plain"
                };
                entry.lines.insert(1, String::from(actions));
            }
            result.extend(entry.lines);
        }
        if result
            .iter()
            .any(|s| !s.bytes().all(|b| b == b' ' || b.is_ascii_graphic()))
        {
            return Err(Bad);
        }
        Ok(result)
    }
}

struct Entry {
    kind: &'static str,
    owner: String,
    lines: Vec<String>,
}

impl Entry {
    fn new(kind: &'static str, class: &str) -> Self {
        Self {
            kind,
            owner: format!("L{};", class.replace('.', "/")),
            lines: Vec::new(),
        }
    }

    fn inspect(&mut self, symbols: &mut Symbols<'_, '_>, def: usize, number: usize) -> Result<()> {
        if !self.lines.is_empty() {
            return Err(Error::Multidex);
        }
        let d = symbols.d;
        let parent = symbols.ty(d.word(def + 8)?)?;
        self.lines.push(format!(
            "{} {} extends {} (DEX {})",
            self.kind, self.owner, parent, number
        ));
        let mut offset = d.word(def + 24)?;
        if offset == 0 {
            return Ok(());
        }
        d.data(offset, 1)?;
        let fields = d
            .leb(&mut offset)?
            .checked_add(d.leb(&mut offset)?)
            .ok_or(Bad)?;
        let direct = d.leb(&mut offset)?;
        let virtuals = d.leb(&mut offset)?;
        if fields > d.word(80)? || direct.checked_add(virtuals).ok_or(Bad)? > symbols.methods.count
        {
            return Err(Bad);
        }
        for _ in 0..fields {
            d.leb(&mut offset)?;
            d.leb(&mut offset)?;
        }
        let mut ids = BTreeSet::new();
        for count in [direct, virtuals] {
            let mut id = 0usize;
            for _ in 0..count {
                id = id.checked_add(d.leb(&mut offset)?).ok_or(Bad)?;
                let row = symbols.methods.at(id)?;
                if d.u16(row)? != d.word(def)? || !ids.insert(id) {
                    return Err(Bad);
                }
                let flags = d.leb(&mut offset)?;
                let code = d.leb(&mut offset)?;
                let name = symbols.symbol(d.word(row + 4)?)?;
                if !matches!(
                    name.as_str(),
                    "<clinit>"
                        | "<init>"
                        | "attachBaseContext"
                        | "onCreate"
                        | "instantiateApplication"
                        | "instantiateActivity"
                        | "instantiateProvider"
                        | "instantiateReceiver"
                        | "instantiateService"
                ) {
                    continue;
                }
                let (_, proto) = symbols.signature(row)?;
                let factory =
                    self.kind == "AppComponentFactory" && factory_import(&name, &proto).is_ok();
                let signature = proto.descriptor;
                if !factory
                    && !matches!(
                        (self.kind, name.as_str(), signature.as_str()),
                        (_, "<clinit>" | "<init>", "()V")
                            | ("Application", "onCreate", "()V")
                            | ("Provider", "onCreate", "()Z")
                            | (
                                "Application",
                                "attachBaseContext",
                                "(Landroid/content/Context;)V"
                            )
                            | ("Activity", "onCreate", BUNDLE)
                    )
                {
                    continue;
                }
                if self.lines.len() > ROWS * (PREFIX + 2) {
                    return Err(Error::Limit);
                }
                if flags & (0x100 | 0x400) != 0 {
                    self.lines
                        .push(format!("  {name}{signature} native/abstract"));
                    continue;
                }
                self.lines
                    .push(format!("  {name}{signature} code@0x{code:x}"));
                self.prefix(symbols, code)?;
            }
        }
        Ok(())
    }

    fn prefix(&mut self, symbols: &mut Symbols<'_, '_>, code: usize) -> Result<()> {
        let d = symbols.d;
        d.data(code, 4)?;
        let length = d.word(code + 12)?;
        let first = code + 16;
        d.at(first, length.checked_mul(2).ok_or(Bad)?)?;
        let mut pc = 0;
        for _ in 0..PREFIX {
            if pc >= length {
                return Err(Bad);
            }
            let at = first + 2 * pc;
            let op = d.u16(at)? & 255;
            let width = match op {
                0x6e..=0x72 | 0x74..=0x78 => 3,
                0x22 | 0x1a | 0x13 => 2,
                _ => 1,
            };
            if pc + width > length {
                return Err(Bad);
            }
            let mark = format!("    +{pc:04x}");
            match op {
                0x0e => {
                    self.lines.push(format!("{mark} return-void"));
                    return Ok(());
                }
                0x22 => {
                    let class = symbols.ty(d.u16(at + 2)?)?;
                    self.lines
                        .push(format!("{mark} new-instance {class} (stop)"));
                    return Ok(());
                }
                0x6e..=0x72 | 0x74..=0x78 => {
                    let row = symbols.methods.at(d.u16(at + 2)?)?;
                    let owner = symbols.ty(d.u16(row)?)?;
                    let (name, proto) = symbols.signature(row)?;
                    let status = if Target::framework(&owner, false, &name, &proto).is_ok() {
                        "known signature"
                    } else if Scope::Android.includes(&owner) || Scope::Java.includes(&owner) {
                        "unknown signature"
                    } else {
                        "custom call"
                    };
                    self.lines.push(format!(
                        "{mark} {status} {owner}->{name}{}",
                        proto.descriptor
                    ));
                    if status != "known signature" {
                        return Ok(());
                    }
                }
                // No string contents, registers, metadata or parameter
                // values are printed. Only a few unambiguous widths skip.
                0x01 | 0x07 | 0x0a | 0x0c | 0x12 | 0x13 | 0x1a => (),
                _ => {
                    self.lines.push(format!("{mark} opcode 0x{op:02x} (stop)"));
                    return Ok(());
                }
            }
            pc += width;
        }
        self.lines.push(String::from("    prefix limit"));
        Ok(())
    }
}
