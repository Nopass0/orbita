//! Link a complete inherited Application.onCreate while the verified primary
//! DEX is in memory. No code item, try region or unresolved import is
//! callable merely because the instruction stream passed these checks.
use super::*;
use crate::dex::{Long, StartupOp};
#[path = "create_callback.rs"]
mod callback;
#[path = "create_cursor.rs"]
mod cursor;
#[path = "create_logging.rs"]
mod logging;
#[path = "create_message.rs"]
mod message;
#[path = "create_references.rs"]
mod references;
#[path = "create_settings.rs"]
mod settings_link;
#[cfg(all(test, any(unix, windows)))]
#[path = "create_inherited_tests.rs"]
pub(super) mod tests;

const BUILDER: &str = "Ljava/lang/StringBuilder;";
const MANAGER: &str = "Landroid/content/pm/PackageManager;";
const INFO: &str = "Landroid/content/pm/PackageInfo;";
const HANDLER: &str = "Landroid/os/Handler;";
const CLOCK: &str = "Landroid/os/SystemClock;";
const SYSTEM: &str = "Ljava/lang/System;";
const FILE: &str = "Ljava/io/File;";
const FAILURE: &str = "Ljava/lang/RuntimeException;";
const EXCEPTION: &str = "Ljava/lang/Exception;";
const LINK_ERROR: &str = "Ljava/lang/UnsatisfiedLinkError;";
const BUILD: &str = "Landroid/os/Build;";
const PLATFORM_LOG: &str = "Landroid/util/Log;";
const WRITER: &str = "Ljava/io/OutputStreamWriter;";
const RUNNABLE: &str = "Ljava/lang/Runnable;";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dispatch {
    Platform(&'static str, &'static str),
    Inherited(&'static str),
    Static,
    Construct(u16),
    Virtual(u16),
    ExternalTask(u16),
    ExternalPost(u16),
    ExternalFactory(u16),
    ExternalFormat(u16),
    Native,
    Interface(u16),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    kind: Dispatch,
    owner: u16,
    method: u16,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Region {
    first: usize,
    limit: usize,
    handler: usize,
    kind: Option<&'static str>,
}

// An operand is live only until a later write to the same register.
// Generation numbers refer to the producing instruction in this method.
// They are not DEX constants and never become runtime values.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Operand {
    reg: u8,
    generation: u16,
}
#[derive(Clone, Copy)]
struct Point {
    pc: usize,
    op: usize,
}
struct Jump {
    op: usize,
    address: usize,
}

#[derive(Default)]
struct Bindings {
    imports: BTreeMap<u16, Target>,
    literals: BTreeMap<u16, String>,
    owners: BTreeMap<u16, String>,
}

pub(crate) struct InitialLog {
    pub start: u16,
    pub append_time: usize,
    pub finish: usize,
    pub level: usize,
    pub owner: u16,
    pub initializer: u16,
    pub call_unit: usize,
    pub call_site: usize,
    pub builder: u16,
    pub constructor: usize,
    pub literal: u16,
    pub append: usize,
    pub clock: usize,
    pub site: usize,
    pub unit: usize,
}
pub(crate) struct Setup {
    pub log: InitialLog,
    pub receiver: u16,
    pub context: u16,
    pub getter: u16,
    pub parent: u16,
    pub flag: u16,
    pub owner: u16,
    pub initializer: u16,
    pub site: usize,
    pub unit: usize,
}

pub(crate) struct Inherited {
    pub method: usize,
    pub at: usize,
    pub units: usize,
    end: usize,
    pub setup: Setup,
    pub settings: settings_link::Preferences,
    pub logging: logging::Logging,
    pub delivery: message::Delivery,
    pub methods: Vec<Option<Method>>,
    regions: [Region; 4],
    edges: early::Edges,
    names: Bindings,
    loader: Target,
    native: Target,
}

struct Cursor<'a, 'b> {
    index: &'a DexIndex<'a>,
    unit: &'a Tables<'a>,
    symbols: Symbols<'a, 'b>,
    fields: Table,
    callback: &'a str,
    code: &'a [u8],
    this: Operand,
    regs: [Option<u16>; 16],
    pc: usize,
    ops: Vec<Op>,
    names: Bindings,
    classes: BTreeMap<u16, DexClass>,
}

impl Inherited {
    pub(super) fn link(
        index: &DexIndex<'_>,
        unit: &Tables<'_>,
        chain: &[&StartupClass],
        owner: &str,
        method: &DexMethod,
        bindings: &[Binding],
    ) -> Result<Self> {
        let at = method.code_offset.ok_or(Bad)?;
        let d = &unit.d;
        let registers = d.u16(at)?;
        let units = d.word(at + 12)?;
        if method.direct
            || !matches!(method.access, 1 | 0x11)
            || method.name != "onCreate"
            || method.signature != "()V"
            || !(2..=16).contains(&registers)
            || d.u16(at + 2)? != 1
            || d.u16(at + 4)? != 3
            || d.u16(at + 6)? != 4
            || !(1..=512).contains(&units)
            || units != method.code_units
            || chain.last().map(|c| c.owner.as_str()) != Some(owner)
            || chain.iter().any(|c| {
                c.methods.iter().any(|m| {
                    matches!(
                        (m.name.as_str(), m.signature.as_str()),
                        ("getApplicationContext", "()Landroid/content/Context;")
                            | ("getCacheDir", "()Ljava/io/File;")
                            | (
                                "getSharedPreferences",
                                "(Ljava/lang/String;I)Landroid/content/SharedPreferences;"
                            )
                    )
                })
            })
        {
            return Err(Error::Framework);
        }
        let mut work = SYMBOL_BYTES;
        let mut regs = [None; 16];
        regs[registers - 1] = Some(0);
        let mut c = Cursor {
            index,
            unit,
            symbols: Symbols::checked(d, &mut work)?,
            fields: Table::read(d, 80, 8)?,
            callback: owner,
            code: d.at(at + 16, units * 2)?,
            this: Operand {
                reg: (registers - 1) as u8,
                generation: 0,
            },
            regs,
            pc: 0,
            ops: Vec::new(),
            names: Bindings::default(),
            classes: BTreeMap::new(),
        };
        let (ranges, loader, native, setup) = c.callback()?;
        if c.pc != units {
            return Err(Bad);
        }
        let (end, regions) = c.regions(
            at + 16 + units * 2,
            ranges,
            [None, Some(EXCEPTION), Some(LINK_ERROR), Some(EXCEPTION)],
        )?;
        if bindings.iter().any(|b| at < b.end && b.offset < end) {
            return Err(Bad);
        }
        let (settings, holder) = c.settings(&setup, (at, end), bindings)?;
        let (logging, initialize_log) =
            c.logging(&setup, &[(at, end), settings.region], bindings)?;
        let delivery = c.delivery(
            &setup,
            &logging,
            &[(at, end), settings.region, logging.region, logging.encoded],
            bindings,
        )?;
        let method = usize::from(method.id);
        let mut edges = early::Edges::default();
        edges.trace_handlers(method, &c.ops, &regions.map(|r| r.handler))?;
        let body = Method {
            registers: registers as u8,
            params: 1,
            pairs: 0,
            ops: c.ops,
            guard: None,
        };
        Ok(Self {
            method,
            at,
            units,
            end,
            setup,
            settings,
            logging,
            delivery,
            methods: vec![Some(body), Some(holder), Some(initialize_log)],
            regions,
            edges,
            names: c.names,
            loader,
            native,
        })
    }

    pub(crate) fn body(&self) -> Result<&Method> {
        self.methods.first().and_then(Option::as_ref).ok_or(Bad)
    }
    pub(crate) fn allows(&self, entry: usize, site: usize, cost: usize, writes: u64) -> bool {
        self.edges.allows(self.method, entry, site, cost, writes)
    }
    pub(crate) fn holder(&self) -> Result<&Method> {
        self.methods.get(1).and_then(Option::as_ref).ok_or(Bad)
    }
    pub(crate) fn logger(&self) -> Result<&Method> {
        self.methods.get(2).and_then(Option::as_ref).ok_or(Bad)
    }
    pub(crate) fn initial_text(&self) -> Result<&str> {
        self.names
            .literals
            .get(&self.setup.log.literal)
            .map(String::as_str)
            .ok_or(Bad)
    }
    pub(crate) fn logging_owner(&self) -> Result<&str> {
        self.names
            .owners
            .get(&self.setup.log.owner)
            .map(String::as_str)
            .ok_or(Bad)
    }
    pub(crate) fn settings_owner(&self) -> Result<&str> {
        self.names
            .owners
            .get(&self.setup.owner)
            .map(String::as_str)
            .ok_or(Bad)
    }
    pub(crate) fn validate(&self, id: usize, loader: &SignedClassPath) -> Result<()> {
        if self.method != id
            || self.at + 16 + self.units * 2 >= self.end
            || self.body()?.ops.is_empty()
            || self.holder()?.ops.is_empty()
            || self.logger()?.ops.is_empty()
            || self.logging.flag == self.logging.instance
            || self.logging.units == 0
            || self.initial_text()?.is_empty()
            || self.setup.log.site >= self.setup.log.call_site
            || self.setup.log.call_site >= self.body()?.ops.len()
            || self.setup.log.call_unit >= self.units
            || self.setup.log.unit >= self.setup.log.call_unit
            || self.setup.log.unit >= self.units
            || self.settings.units == 0
            || self.settings.open == self.settings.query
            || self.settings.open_site >= self.settings.query_site
            || self.settings.query_site >= self.holder()?.ops.len()
            || self.names.imports.get(&self.loader.method) != Some(&self.loader)
            || self.names.imports.get(&self.native.method) != Some(&self.native)
            || self.loader.kind != Dispatch::Static
            || self.native.kind != Dispatch::Native
            || self
                .regions
                .iter()
                .any(|r| !self.edges.allows(id, r.handler, r.handler, 1, 0))
            || !self.edges.allows(id, 0, 0, 1, 0)
        {
            return Err(Bad);
        }
        self.validate_delivery(loader)?;
        for external in [
            APPLICATION,
            CONTEXT,
            settings_link::VERSION,
            settings_link::STORE,
            "Ljava/lang/Object;",
            BUILDER,
            MANAGER,
            INFO,
            HANDLER,
            CLOCK,
            FILE,
            FAILURE,
            EXCEPTION,
            LINK_ERROR,
            BUILD,
            RUNNABLE,
            STRING,
            "Landroid/os/Looper;",
            "Ljava/lang/Throwable;",
        ] {
            if !loader.external_definition(external) {
                return Err(Error::Framework);
            }
        }
        for (ty, name) in &self.names.owners {
            loader.primary_class(name, usize::from(*ty))?;
        }
        Ok(())
    }
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn generated_sizes(&self) -> (usize, usize) {
        Self::generated(self.body().unwrap())
    }
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn logger_sizes(&self) -> (usize, usize) {
        Self::generated(self.logger().unwrap())
    }
    #[cfg(all(test, any(unix, windows)))]
    fn generated(existing: &Method) -> (usize, usize) {
        let body = Method {
            registers: existing.registers,
            params: existing.params,
            pairs: 0,
            ops: existing.ops.clone(),
            guard: None,
        };
        let expected = body
            .ops
            .iter()
            .map(|op| {
                !matches!(
                    op,
                    Op::Nop
                        | Op::Goto(_)
                        | Op::If { .. }
                        | Op::Case { .. }
                        | Op::Const(..)
                        | Op::Move(..)
                        | Op::Long(..)
                        | Op::Literal { .. }
                        | Op::Math { .. }
                )
            })
            .collect();
        crate::native::method_sizes(body, expected)
    }
    pub(crate) fn report(&self, out: &mut dyn core::fmt::Write) -> Result<()> {
        writeln!(out,"APK prologue Application linked=1/{} units={} ops={} handlers={} imports={} literals={} loader={} native={}",
            self.method,self.units,self.body()?.ops.len(),self.regions.len(),self.names.imports.len(),self.names.literals.len(),self.loader.method,self.native.method).map_err(|_|Bad)
    }
}
