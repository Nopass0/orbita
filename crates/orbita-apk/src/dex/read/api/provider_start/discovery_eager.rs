//! An initializer may require registration in the same helper's discovered
//! set. Bind the actual membership method and the typed entrypoint together.
//! The static dispatch and owner calls remain distinct DEX references.
use super::*;
#[path = "discovery_hooks.rs"]
mod hooks;
#[path = "discovery_objects.rs"]
mod objects;
pub(super) use objects::deferred::Binding as Deferred;

pub(crate) struct Binding {
    pub index: usize,
    pub slot: usize,
    pub factory: u16,
    pub class_of: u16,
    pub check: u16,
    pub dispatch: u16,
    pub hooks: Option<hooks::Binding>,
    pub objects: Option<objects::Binding>,
    pub activation: Option<objects::activation::Binding>,
    pub owner: String,
    pub name: String,
    pub error: u16,
    pub cause: u16,
    pub message: String,
}

pub(super) struct Draft {
    link: Binding,
    hooks: Option<hooks::Draft>,
    objects: Option<objects::Draft>,
    methods: [Method; 2],
    classes: [Local; 2],
}
struct Local {
    file: usize,
    ty: u16,
    access: usize,
    owner: String,
}

fn same_package(owner: &str, caller: &str) -> bool {
    match (owner.rsplit_once('/'), caller.rsplit_once('/')) {
        (Some((a, _)), Some((b, _))) => a == b,
        (None, None) => true,
        _ => false,
    }
}

// A package-private class or invocation is accessible only from a caller
// in that package and the same signed loader. No untrusted aliases.
fn open(
    symbols: &mut Symbols<'_, '_>,
    caller: &DexClass,
    method: u16,
    parent_is_object: bool,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<(usize, Local, DexClass)> {
    let d = symbols.d;
    let owner = body::owner(symbols, method)?;
    if !inheritance::valid_base(&owner) || owner == caller.descriptor {
        return Err(Bad);
    }
    let ordinal = locate(&owner).ok_or(Bad)?;
    if ordinal >= d.word(96)? {
        return Err(Bad);
    }
    let def = d.word(100)? + 32 * ordinal;
    let ty = u16::try_from(d.word(def)?).map_err(|_| Bad)?;
    let access = d.word(def + 4)?;
    let parent = symbols.parent(def, &owner)?;
    if !matches!(access, 0 | 1 | 0x10 | 0x11)
        || symbols.ty(usize::from(ty))? != owner
        || parent.is_none()
        || (parent_is_object && parent.as_deref() != Some(OBJECT))
        || (access & 1 == 0 && !same_package(&owner, &caller.descriptor))
    {
        return Err(Error::Framework);
    }
    let local = Local {
        file: caller.file,
        ty,
        access,
        owner: owner.clone(),
    };
    let mut class = DexClass {
        file: caller.file,
        descriptor: owner,
        parent,
        access,
        interfaces: Vec::new(),
        static_fields: 0,
        instance_fields: 0,
        methods: Vec::new(),
    };
    symbols.members(def, &mut class)?;
    Ok((def, local, class))
}

fn accessible<'a>(
    owner: &'a DexClass,
    caller: &DexClass,
    method: u16,
    signature: &str,
) -> Result<&'a DexMethod> {
    let m = declared(owner, method, &[8, 9, 0x18, 0x19])?;
    if !m.direct
        || !valid_identifier(&m.name)
        || m.signature != signature
        || (m.access & 1 == 0 && !same_package(&caller.descriptor, &owner.descriptor))
    {
        return Err(Error::Framework);
    }
    Ok(m)
}

fn membership(
    d: &File<'_>,
    helper: &DexClass,
    check: u16,
    set: u16,
    contains: u16,
) -> Result<Method> {
    let test = declared(helper, check, &[1, 0x11])?;
    if test.direct || test.signature != "(Ljava/lang/Class;)Z" || !valid_identifier(&test.name) {
        return Err(Bad);
    }
    let mut c = Cursor::straight(d, helper, test, 2, 2, 16)?;
    let (collection, field) = c.member(0x54, c.this)?;
    if field != set || c.invoke(0x72, &[collection, c.this + 1])? != contains {
        return Err(Bad);
    }
    let answer = c.int_result()?;
    if c.take(0x0f)? != answer {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(answer)));
    c.finish(2)
}

fn validate_message(message: &str) -> Result<()> {
    // Exception text stays in this event. Signed multiline messages are
    // legal, while embedded NULs and unrelated control bytes are not.
    if message.len() > 512
        || message
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return Err(Error::Limit);
    }
    Ok(())
}

impl Draft {
    pub(super) fn capture(
        symbols: &mut Symbols<'_, '_>,
        caller: &DexClass,
        index: usize,
        target: &Bridge,
        helper: &DexClass,
        layout: &fields::Layout,
        launch: &recursive::Launch,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let d = symbols.d;
        let method = declared(caller, target.target, &[1, 0x11])?;
        if method.direct || result_type(&method.signature)? != target.result {
            return Err(Bad);
        }
        let mut c = Cursor::straight(d, caller, method, 2, 2, 64)?;
        let context = c.this + 1;
        let factory = c.invoke(0x71, &[context])?;
        accessible(
            helper,
            caller,
            factory,
            &alloc::format!("(Landroid/content/Context;){}", helper.descriptor),
        )?;
        let singleton = c.result()?;
        let class_of = c.public_call(
            symbols,
            0x6e,
            &[c.this],
            OBJECT,
            "getClass",
            "()Ljava/lang/Class;",
        )?;
        let actual = c.result()?;
        iteration::spare(actual, &[singleton])?;
        let check = c.invoke(0x6e, &[singleton, actual])?;
        let query = membership(d, helper, check, layout.set, launch.contains)?;
        let lazy = c.boolean(&[])?;
        let dispatch = c.invoke(0x71, &[context])?;
        let init = c.invoke(0x71, &[context])?;
        let get = c.end_call()?;
        let result = c.result()?;
        if c.take(0x11)? != result {
            return Err(Bad);
        }
        c.ops.push(Op::Return(Some(result)));

        c.target(lazy)?;
        let exception = c.local(0x22)?;
        let error = c.next()?;
        if symbols.ty(usize::from(error))? != ILLEGAL_STATE {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::Allocate {
            dst: exception,
            kind: error,
        }));
        let text = c.local(0x1a)?;
        iteration::spare(text, &[exception])?;
        let message = symbols.symbol(usize::from(c.next()?))?;
        validate_message(&message)?;
        c.ops.push(Op::Label(text, 0));
        let cause = c.public_call(
            symbols,
            0x70,
            &[exception, text],
            ILLEGAL_STATE,
            "<init>",
            "(Ljava/lang/String;)V",
        )?;
        c.throw(exception)?;
        let body = c.finish(2)?;

        let (def, first, dispatcher) = open(symbols, caller, dispatch, true, locate)?;
        let (_, second, owner) = open(symbols, caller, init, true, locate)?;
        let run = accessible(
            &dispatcher,
            caller,
            dispatch,
            "(Landroid/content/Context;)V",
        )?;
        let then = accessible(&owner, caller, init, "(Landroid/content/Context;)V")?;
        let getter = accessible(&owner, caller, get, &alloc::format!("(){}", target.result))?;
        if first.ty == second.ty
            || !dispatcher.interfaces.is_empty()
            || !owner.interfaces.iter().any(|s| s == &target.result)
        {
            return Err(Error::Framework);
        }
        let hooks =
            hooks::Draft::capture(symbols, def, &dispatcher, run, then, &second.owner, locate).ok();
        let objects = hooks
            .as_ref()
            .and_then(|_| objects::Draft::capture(symbols, &second, locate).ok());
        let activation = objects
            .as_ref()
            .and_then(|graph| graph.activation(symbols, then, getter, locate).ok());
        Ok(Self {
            objects,
            hooks,
            link: Binding {
                hooks: None,
                objects: None,
                activation,
                index,
                slot: 0,
                factory,
                class_of,
                check,
                dispatch,
                owner: first.owner.clone(),
                name: run.name.clone(),
                error,
                cause,
                message,
            },
            methods: [body, query],
            classes: [first, second],
        })
    }
    pub(super) fn finish(
        mut self,
        link: &mut Initialize,
        trace: &mut Trace,
        start: &mut ProviderStart,
        slot: usize,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) {
        if self.classes.iter().any(|local| {
            !lookup(&local.owner).is_some_and(|(file, ty, flags)| {
                usize::from(file) == local.file && ty == local.ty && flags as usize == local.access
            })
        }) {
            return;
        }
        for (i, m) in self.methods.iter().enumerate() {
            if trace.edges.trace(slot + i, &m.ops, None).is_err() {
                return;
            }
        }
        if slot + 2 > Discovery::MAX_METHODS {
            return;
        }
        self.link.slot = slot;
        start.methods.extend(self.methods.into_iter().map(Some));
        if let Some(hooks) = self.hooks {
            self.link.hooks = hooks.finish(trace, start, slot + 2, lookup);
        }
        if self.link.hooks.is_some()
            && let Some(objects) = self.objects
        {
            self.link.objects = objects.finish(&mut trace.edges, start, slot + 6, lookup);
        }
        link.eager.push(self.link);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_package_access_uses_complete_binary_components() {
        assert!(same_package("Lapp/a/Service;", "Lapp/a/Caller;"));
        assert!(!same_package("Lapp/a/Service;", "Lapp/ab/Caller;"));
        assert!(!same_package("Lapp/a/Service;", "Lapp/a/sub/Caller;"));
        assert!(!same_package("Lapp/a/Service;", "LService;"));
    }
    #[test]
    fn provider_initialization_multiline_exception_text_has_a_separate_limit() {
        assert!(validate_message("Use a manifest entry\nfor this class.").is_ok());
        assert!(validate_message("bad\u{1b}").is_err());
        assert!(validate_message("closed\0").is_err());
        assert!(validate_message(&"x".repeat(513)).is_err());
    }
}
