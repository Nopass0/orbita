//! Verify a static AtomicBoolean guard and the entire constructor chain
//! of a listener before allowing registration on this Application.
use super::*;
const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicBoolean;";
const APP: &str = "Landroid/app/Application;";
const CALLBACK: &str = "Landroid/app/Application$ActivityLifecycleCallbacks;";
const ACTIVITY: &str = "Landroid/app/Activity;";

pub(crate) struct Binding {
    pub clinit: u16,
    pub atomic: u16,
    pub init: u16,
    pub field: u16,
    pub exchange: u16,
    pub context: u16,
    pub application: u16,
    pub callback: u16,
    pub construct: u16,
    pub parent: u16,
    pub base: u16,
    pub register: u16,
    pub events: [u16; 7],
    pub next: u16,
    pub owner: String,
    pub name: String,
}

pub(super) struct Draft {
    methods: [Method; 4],
    link: Binding,
    classes: [Local; 2],
}

fn static_field(symbols: &mut Symbols<'_, '_>, def: usize, id: u16) -> Result<()> {
    let d = symbols.d;
    let mut p = d.word(def + 24)?;
    if p == 0 || d.word(def + 28)? != 0 || d.leb(&mut p)? != 1 || d.leb(&mut p)? != 0 {
        return Err(Bad);
    }
    d.leb(&mut p)?;
    d.leb(&mut p)?;
    let key = next_id(d, &mut p, 0, 0)?;
    let row = Table::read(d, 80, 8)?.at(key)?;
    if key != usize::from(id)
        || !matches!(d.leb(&mut p)?, 0xa | 0x1a)
        || d.u16(row)? != d.word(def)?
        || symbols.ty(d.u16(row + 2)?)? != ATOMIC
    {
        return Err(Error::Framework);
    }
    Ok(())
}

fn flag(c: &mut Cursor<'_>, object: u8) -> Result<u8> {
    let pair = c.take(0x12)?;
    let dst = pair & 15;
    if dst >= c.this || dst == object || pair >> 4 > 1 {
        return Err(Bad);
    }
    c.ops.push(Op::Const(dst, i32::from(pair >> 4)));
    Ok(dst)
}

fn constructor(d: &File<'_>, class: &DexClass, id: u16) -> Result<(Method, u16)> {
    let method = declared(class, id, &[0x10000, 0x10001])?;
    let at = method.code_offset.ok_or(Bad)?;
    if !method.direct
        || method.name != "<init>"
        || method.signature != "()V"
        || method.code_units != 4
        || d.word(at + 12)? != 4
        || d.u16(at)? != 1
        || d.u16(at + 2)? != 1
        || d.u16(at + 4)? != 1
        || d.u16(at + 6)? != 0
        || class.static_fields != 0
        || class.instance_fields != 0
        || class.methods.iter().any(|m| m.name == "<clinit>")
    {
        return Err(Error::Framework);
    }
    isolated(class, method, at + 24)?;
    let mut c = Cursor {
        words: d.at(at + 16, 8)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers: 1,
        outs: 1,
        this: 0,
    };
    let parent = c.invoke(0x70, &[0])?;
    if c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    Ok((c.finish(1)?, parent))
}

pub(super) fn callbacks(class: &DexClass, parent: &DexClass) -> Result<[u16; 7]> {
    if !class.interfaces.is_empty()
        || class.parent.as_deref() != Some(&parent.descriptor)
        || parent.interfaces.len() != 1
        || parent.interfaces[0] != CALLBACK
        || parent.access & 0x10 != 0
    {
        return Err(Error::Framework);
    }
    let mut ids = [0; 7];
    for (i, name) in [
        "onActivityCreated",
        "onActivityStarted",
        "onActivityResumed",
        "onActivityPaused",
        "onActivityStopped",
        "onActivitySaveInstanceState",
        "onActivityDestroyed",
    ]
    .into_iter()
    .enumerate()
    {
        let signature = if matches!(i, 0 | 5) {
            "(Landroid/app/Activity;Landroid/os/Bundle;)V"
        } else {
            "(Landroid/app/Activity;)V"
        };
        let base = parent.method(name, signature).ok_or(Bad)?;
        let implemented = class.method(name, signature);
        if base.access & 0x10 != 0 && implemented.is_some() {
            return Err(Bad);
        }
        let method = implemented.unwrap_or(base);
        for member in [base, method] {
            if member.direct
                || !matches!(member.access, 1 | 0x11)
                || member.code_offset.is_none()
                || member.code_units == 0
            {
                return Err(Bad);
            }
        }
        ids[i] = method.id;
    }
    Ok(ids)
}

impl Draft {
    pub(super) fn capture(
        symbols: &mut Symbols<'_, '_>,
        def: usize,
        dispatcher: &DexClass,
        run: &DexMethod,
        then: &DexMethod,
        owner: &str,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let d = symbols.d;
        let clinit = dispatcher.method("<clinit>", "()V").ok_or(Bad)?;
        if !clinit.direct
            || clinit.access != 0x10008
            || dispatcher.static_fields != 1
            || dispatcher.instance_fields != 0
        {
            return Err(Bad);
        }
        let mut c = Cursor::straight(d, dispatcher, clinit, 0, 2, 16)?;
        let object = c.local(0x22)?;
        let atomic = c.next()?;
        if symbols.ty(usize::from(atomic))? != ATOMIC {
            return Err(Error::Framework);
        }
        c.ops.push(Op::Startup(StartupOp::Allocate {
            dst: object,
            kind: atomic,
        }));
        let initial = flag(&mut c, object)?;
        let init = c.public_call(symbols, 0x70, &[object, initial], ATOMIC, "<init>", "(Z)V")?;
        if c.take(0x69)? != object {
            return Err(Bad);
        }
        let field = c.next()?;
        static_field(symbols, def, field)?;
        c.ops.push(Op::Startup(StartupOp::Store {
            src: object,
            field,
            opcode: 0x69,
        }));
        if c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let shared = c.finish(0)?;

        let mut c = Cursor::straight(d, dispatcher, run, 1, 2, 40)?;
        let object = c.local(0x62)?;
        if c.next()? != field {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::ReadStatic {
            dst: object,
            field,
            opcode: 0x62,
        }));
        let value = flag(&mut c, object)?;
        let exchange =
            c.public_call(symbols, 0x6e, &[object, value], ATOMIC, "getAndSet", "(Z)Z")?;
        let fresh = c.boolean(&[])?;
        if c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        c.target(fresh)?;
        let context = c.public_call(
            symbols,
            0x6e,
            &[c.this],
            CONTEXT,
            "getApplicationContext",
            "()Landroid/content/Context;",
        )?;
        let app = c.result()?;
        if c.take(0x1f)? != app {
            return Err(Bad);
        }
        let application = c.next()?;
        if symbols.ty(usize::from(application))? != APP {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::Cast {
            object: app,
            interface: application,
        }));
        let instance = c.local(0x22)?;
        iteration::spare(instance, &[app])?;
        let callback = c.next()?;
        c.ops.push(Op::Startup(StartupOp::Allocate {
            dst: instance,
            kind: callback,
        }));
        let construct = c.invoke(0x70, &[instance])?;
        let register = c.public_call(
            symbols,
            0x6e,
            &[app, instance],
            APP,
            "registerActivityLifecycleCallbacks",
            "(Landroid/app/Application$ActivityLifecycleCallbacks;)V",
        )?;
        if c.next()? != 0xe {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let dispatch = c.finish(1)?;

        let (class_def, child_loc, listener) = open(symbols, dispatcher, construct, false, locate)?;
        if callback != child_loc.ty
            || d.word(class_def + 28)? != 0
            || !same_package(&dispatcher.descriptor, &listener.descriptor)
        {
            return Err(Bad);
        }
        let (child, parent) = constructor(d, &listener, construct)?;
        let (parent_def, parent_loc, ancestor) = open(symbols, &listener, parent, true, locate)?;
        if d.word(parent_def + 28)? != 0
            || !same_package(&listener.descriptor, &ancestor.descriptor)
        {
            return Err(Bad);
        }
        let (superclass, base) = constructor(d, &ancestor, parent)?;
        import(symbols, base, OBJECT, "<init>", "()V")?;
        let events = callbacks(&listener, &ancestor)?;
        Ok(Self {
            methods: [shared, dispatch, child, superclass],
            classes: [child_loc, parent_loc],
            link: Binding {
                clinit: clinit.id,
                atomic,
                init,
                field,
                exchange,
                context,
                application,
                callback,
                construct,
                parent,
                base,
                register,
                events,
                next: then.id,
                owner: owner.into(),
                name: then.name.clone(),
            },
        })
    }
    pub(super) fn finish(
        self,
        trace: &mut Trace,
        start: &mut ProviderStart,
        slot: usize,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<Binding> {
        if slot + 4 > Discovery::MAX_METHODS
            || [ATOMIC, APP, CALLBACK, ACTIVITY]
                .iter()
                .any(|s| lookup(s).is_some())
            || self.classes.iter().any(|local| {
                !lookup(&local.owner).is_some_and(|(f, t, v)| {
                    usize::from(f) == local.file && t == local.ty && v as usize == local.access
                })
            })
        {
            return None;
        }
        for (i, m) in self.methods.iter().enumerate() {
            trace.edges.trace(slot + i, &m.ops, None).ok()?;
        }
        start.methods.extend(self.methods.into_iter().map(Some));
        Some(self.link)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_atomic_arguments_do_not_alias_the_receiver() {
        for (pair, allowed) in [
            (0x01, true),
            (0x11, true),
            (0x10, false),
            (0x21, false),
            (0xf1, false),
            (0x12, false),
        ] {
            let words = [[0x12, pair]];
            let mut c = Cursor {
                words: &words,
                pc: 0,
                ops: Vec::new(),
                registers: 2,
                outs: 2,
                this: 2,
            };
            assert_eq!(flag(&mut c, 0).is_ok(), allowed);
        }
    }
}
