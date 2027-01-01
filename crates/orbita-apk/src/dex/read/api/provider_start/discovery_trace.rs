//! Read a package's own ProviderInfo metadata after the application's
//! actual trace wrappers have run. Foreign platform classes are rejected.
use super::*;
#[path = "discovery_bundle.rs"]
mod bundle;
#[path = "discovery_lookup.rs"]
mod lookup;
#[path = "discovery_wrappers.rs"]
mod wrappers;

const CLASS: &str = "Ljava/lang/Class;";
const PM: &str = "Landroid/content/pm/PackageManager;";
const MISSING: &str = "Landroid/content/pm/PackageManager$NameNotFoundException;";
const COMPONENT: &str = "Landroid/content/ComponentName;";
const VERSION: &str = "Landroid/os/Build$VERSION;";
const TRACE: &str = "Landroid/os/Trace;";
const REFLECT: &str = "Ljava/lang/reflect/Method;";
const BUNDLE: &str = "Landroid/os/Bundle;";

pub(crate) struct Trace {
    pub lookup: lookup::Sites,
    pub begin: wrappers::Begin,
    pub bundle: Option<bundle::Bundle>,
    pub(super) edges: early::Edges,
}

pub(super) struct Draft {
    link: Trace,
    methods: [Method; 3],
    bundle: Option<bundle::Draft>,
    owners: [(String, u16); 2],
}

impl Draft {
    pub(super) fn capture(
        symbols: &mut Symbols<'_, '_>,
        file: usize,
        helper: &DexClass,
        run: &DexMethod,
        layout: &fields::Layout,
        provider: usize,
        error: &DexClass,
        names: &[&str],
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let (reader, sites, catches) =
            lookup::read(symbols, helper, run, layout.context, provider, error)?;
        let (outer, inner, begin, owners) = wrappers::read(symbols, file, &sites, locate)?;
        let bundle = bundle::Draft::capture(
            symbols,
            file,
            helper,
            sites.target,
            layout,
            error,
            names,
            locate,
        )
        .ok();
        let mut edges = early::Edges::default();
        for handler in catches {
            edges.trace(5, &reader.ops, Some(handler))?;
        }
        edges.trace(6, &outer.ops, None)?;
        edges.trace(7, &inner.ops, None)?;
        Ok(Self {
            link: Trace {
                lookup: sites,
                bundle: None,
                begin,
                edges,
            },
            methods: [reader, outer, inner],
            bundle,
            owners,
        })
    }
    pub(super) fn finish(
        mut self,
        link: &mut Discovery,
        start: &mut ProviderStart,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) {
        if [
            CLASS,
            PM,
            MISSING,
            COMPONENT,
            VERSION,
            TRACE,
            REFLECT,
            INFO,
            BUNDLE,
            "Ljava/lang/Throwable;",
        ]
        .iter()
        .any(|s| lookup(s).is_some())
        {
            return;
        }
        for (name, ty) in &self.owners {
            if !lookup(name).is_some_and(|(file, id, flags)| {
                usize::from(file) == link.file && id == *ty && matches!(flags, 0 | 1 | 0x10 | 0x11)
            }) {
                return;
            }
        }
        start.methods.extend(self.methods.map(Some));
        if let Some(bundle) = self.bundle {
            bundle.finish(&mut self.link, link.file, start, lookup);
        }
        link.trace = Some(self.link);
    }
}
