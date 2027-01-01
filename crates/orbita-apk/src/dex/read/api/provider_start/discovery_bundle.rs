//! Resolve the package resource and class references while the same DEX
//! member is in memory. Only the native body invokes the lookups or mutates
//! the event's sets. An unsupported class keeps the caller suspended.
use super::*;
#[path = "discovery_candidates.rs"]
mod candidates;
#[path = "discovery_initialize.rs"]
mod initialize;
#[path = "discovery_iteration.rs"]
mod iteration;

const ITERATOR: &str = "Ljava/util/Iterator;";
const MISSING_CLASS: &str = "Ljava/lang/ClassNotFoundException;";

pub(crate) struct Bundle {
    pub sites: iteration::Sites,
    pub key: String,
    pub resource: u32,
    pub classes: Vec<candidates::Candidate>,
    pub interface: String,
    pub initialize: Option<initialize::Initialize>,
}

pub(super) struct Draft {
    bundle: Bundle,
    method: Method,
    handler: usize,
    owners: Vec<(String, u16, usize)>,
    initialize: Option<initialize::Draft>,
}

impl Draft {
    pub(super) fn capture(
        symbols: &mut Symbols<'_, '_>,
        file: usize,
        helper: &DexClass,
        lookup: &lookup::Sites,
        layout: &fields::Layout,
        error: &DexClass,
        names: &[&str],
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        if !(1..=16).contains(&names.len()) || names.windows(2).any(|a| a[0] >= a[1]) {
            return Err(Error::Limit);
        }
        let run = declared(helper, lookup.target, &[0, 1, 0x10, 0x11])?;
        let (method, sites, handler) = iteration::read(symbols, helper, run, layout, error)?;
        let mut owners = Vec::new();
        let (key, resource) =
            candidates::resource(symbols, file, sites.marker, locate, &mut owners)?;
        let interface = candidates::interface(symbols, file, sites.literal, locate, &mut owners)?;
        let (classes, definitions): (Vec<_>, Vec<_>) = names
            .iter()
            .map(|name| candidates::read(symbols, file, name, &interface, locate, &mut owners))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .unzip();
        let initialize = initialize::Draft::capture(
            symbols,
            file,
            helper,
            layout,
            error,
            &interface,
            &classes,
            &definitions,
            &sites,
            lookup,
            locate,
        )
        .ok();
        Ok(Self {
            initialize,
            method,
            handler,
            owners,
            bundle: Bundle {
                initialize: None,
                sites,
                key,
                resource,
                classes,
                interface: interface.descriptor,
            },
        })
    }

    pub(super) fn finish(
        mut self,
        trace: &mut Trace,
        file: usize,
        start: &mut ProviderStart,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) {
        if [ITERATOR, MISSING_CLASS]
            .iter()
            .any(|s| lookup(s).is_some())
            || self.owners.iter().any(|(name, id, flags)| {
                !lookup(name).is_some_and(|(f, i, b)| {
                    usize::from(f) == file && i == *id && b as usize == *flags
                })
            })
        {
            return;
        }
        if trace
            .edges
            .trace(8, &self.method.ops, Some(self.handler))
            .is_err()
        {
            return;
        }
        start.methods.push(Some(self.method));
        if let Some(init) = self.initialize {
            init.finish(&mut self.bundle, trace, start, lookup);
        }
        trace.bundle = Some(self.bundle);
    }
}
