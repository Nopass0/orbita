//! Link the recursive application initializer and its tracing guard as
//! separate original methods. The platform class exists on API 19/20,
//! while its zero-argument isEnabled overload does not.
use super::*;
#[path = "discovery_delegates.rs"]
mod delegates;
#[path = "discovery_enabled.rs"]
mod enabled;
#[path = "discovery_recursive.rs"]
mod recursive;
#[path = "discovery_reflection.rs"]
mod reflection;

const NO_METHOD: &str = "Ljava/lang/NoSuchMethodError;";
const NO_CLASS: &str = "Ljava/lang/NoClassDefFoundError;";
const ILLEGAL_STATE: &str = "Ljava/lang/IllegalStateException;";
const CONSTRUCTOR: &str = "Ljava/lang/reflect/Constructor;";
const CLASS_ARRAY: &str = "[Ljava/lang/Class;";
const OBJECT_ARRAY: &str = "[Ljava/lang/Object;";
const LIST: &str = "Ljava/util/List;";

pub(crate) struct Initialize {
    pub enabled: u16,
    pub launch: recursive::Launch,
    pub reflect: Option<reflection::Binding>,
    pub delegates: Option<Vec<delegates::Binding>>,
    pub bridges: Option<Vec<delegates::Bridge>>,
    pub eager: Vec<delegates::eager::Binding>,
    pub wrapper: enabled::Guard,
}
pub(super) struct Draft {
    link: Initialize,
    reflect: Option<reflection::Draft>,
    delegates: Option<delegates::Draft>,
    body: Method,
    probe: Method,
    handlers: [[usize; 2]; 2],
}

impl Draft {
    pub(super) fn capture(
        symbols: &mut Symbols<'_, '_>,
        file: usize,
        helper: &DexClass,
        layout: &fields::Layout,
        error: &DexClass,
        interface: &DexClass,
        classes: &[candidates::Candidate],
        definitions: &[DexClass],
        sites: &iteration::Sites,
        trace: &lookup::Sites,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let method = declared(helper, sites.target, &[2, 0x12])?;
        let (body, enabled, runner, launch) = recursive::read(
            symbols, helper, method, layout, error, interface, sites, trace,
        )?;
        let (def, class) = local(symbols, symbols.d, file, &trace.trace, OBJECT, locate)?;
        let (probe, wrapper, guards) = enabled::read(symbols, &class, def, enabled)?;
        Ok(Self {
            delegates: delegates::Draft::capture(
                symbols,
                interface,
                classes,
                definitions,
                &launch,
                helper,
                layout,
                locate,
            )
            .ok(),
            reflect: reflection::Draft::capture(symbols, &class, def, &wrapper).ok(),
            link: Initialize {
                enabled,
                wrapper,
                launch,
                reflect: None,
                delegates: None,
                bridges: None,
                eager: Vec::new(),
            },
            body,
            probe,
            handlers: [runner, guards],
        })
    }
    pub(super) fn finish(
        mut self,
        bundle: &mut Bundle,
        trace: &mut Trace,
        start: &mut ProviderStart,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) {
        if [NO_METHOD, NO_CLASS, ILLEGAL_STATE, CONSTRUCTOR, LIST]
            .iter()
            .any(|s| lookup(s).is_some())
        {
            return;
        }
        for (i, body) in [&self.body, &self.probe].into_iter().enumerate() {
            for handler in self.handlers[i] {
                if trace.edges.trace(9 + i, &body.ops, Some(handler)).is_err() {
                    return;
                }
            }
        }
        start.methods.extend([Some(self.body), Some(self.probe)]);
        if let Some(draft) = self.reflect
            && bundle
                .classes
                .iter()
                .all(|c| !c.implements || (c.constructor.is_some() && !c.name.contains('$')))
        {
            draft.finish(&mut self.link, trace, start, &lookup);
            if self.link.reflect.is_some()
                && let Some(implementations) = self.delegates
            {
                implementations.finish(&mut self.link, trace, start, lookup);
            }
        }
        bundle.initialize = Some(self.link);
    }
}

impl Cursor<'_> {
    fn int_result(&mut self) -> Result<u8> {
        let dst = self.local(0xa)?;
        self.ops.push(Op::Result(dst));
        Ok(dst)
    }
    fn public_call(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        opcode: u8,
        regs: &[u8],
        class: &str,
        name: &str,
        sig: &str,
    ) -> Result<u16> {
        let method = if opcode == 0x71 && regs.is_empty() {
            self.end_call()?
        } else {
            self.invoke(opcode, regs)?
        };
        import(symbols, method, class, name, sig)?;
        Ok(method)
    }
}
