//! A typed initializer gates its configuration on the SDK, constructs a
//! loader from the application context and forwards it to a base class.
use super::*;
#[path = "discovery_delay.rs"]
mod delay;
#[path = "discovery_glyph.rs"]
mod glyph;
#[path = "discovery_instance.rs"]
mod instance;
#[path = "discovery_singleton.rs"]
mod singleton;

const BOXED: &str = "Ljava/lang/Boolean;";
const APP_CONTEXT: &str = "Landroid/content/Context;";
const CTOR: &str = "(Landroid/content/Context;)V";

pub(crate) struct Binding {
    bodies: Option<[Method; 3]>,
    classes: Vec<Local>,
    pub slot: usize,
    pub allowance: usize,
    pub sdk: u16,
    pub boxed: u16,
    pub config: u16,
    pub constructor: u16,
    pub loader: u16,
    pub create: u16,
    pub object_init: u16,
    pub application: u16,
    pub context: u16,
    pub parent: u16,
    pub parent_type: String,
    pub signature: String,
    pub setup: Option<glyph::Setup>,
    pub factory: Option<singleton::Factory>,
    pub instance: Option<instance::Instance>,
    pub resume: Option<delay::Delay>,
    pub delay_owner: String,
    pub delay_name: String,
}

fn allocation(c: &mut Cursor<'_>) -> Result<(u8, u16)> {
    let dst = c.local(0x22)?;
    let kind = c.next()?;
    c.ops.push(Op::Startup(StartupOp::Allocate { dst, kind }));
    Ok((dst, kind))
}

fn boolean(s: &mut Symbols<'_, '_>, c: &mut Cursor<'_>, value: i32) -> Result<u16> {
    let src = c.local_number(value)?;
    let id = c.public_call(s, 0x71, &[src], BOXED, "valueOf", "(Z)Ljava/lang/Boolean;")?;
    let dst = c.result()?;
    if c.take(0x11)? != dst {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(dst)));
    Ok(id)
}

fn callable(constructor: &DexMethod, target: &DexClass, caller: &DexClass, expected: &str) -> bool {
    constructor.direct
        && constructor.name == "<init>"
        && constructor.signature == expected
        && constructor.code_offset.is_some()
        && constructor.code_units != 0
        && (constructor.access == 0x10001
            || matches!(constructor.access, 0x10000 | 0x10004)
                && same_package(&target.descriptor, &caller.descriptor))
}

fn context_loader(
    s: &mut Symbols<'_, '_>,
    class: &Class,
    init: &DexMethod,
) -> Result<(Method, u16, u16, u16)> {
    if class.class.parent.as_deref() != Some(OBJECT)
        || class.fields.len() != 1
        || class.class.interfaces.len() != 1
        || class.class.access & 0x400 != 0
    {
        return Err(Bad);
    }
    let mut c = Cursor::straight(s.d, &class.class, init, 2, 1, 10)?;
    let base = c.public_call(s, 0x70, &[c.this], OBJECT, "<init>", "()V")?;
    let app = c.public_call(
        s,
        0x6e,
        &[c.this + 1],
        APP_CONTEXT,
        "getApplicationContext",
        "()Landroid/content/Context;",
    )?;
    let dst = c.result()?;
    if c.take(0x5b)? != dst | (c.this << 4) {
        return Err(Bad);
    }
    let field = c.next()?;
    let item = class.field(field)?;
    if item.access != 0x12 || s.ty(usize::from(item.ty))? != APP_CONTEXT || c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Field {
        store: true,
        actor: c.this,
        register: dst,
        field,
    });
    c.ops.push(Op::Return(None));
    Ok((c.finish(2)?, base, app, field))
}

impl Binding {
    pub(in super::super::super) fn capture(
        s: &mut Symbols<'_, '_>,
        caller: &DexClass,
        ty: usize,
        target: &Bridge,
        dependency: (usize, usize),
        eager: &[super::super::Draft],
        helper: &DexClass,
        layout: &fields::Layout,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let d = s.d;
        let typed = declared(caller, target.target, &[1, 0x11])?;
        if typed.direct || target.result != BOXED || result_type(&typed.signature)? != BOXED {
            return Err(Bad);
        }
        let mut graph = Graph {
            draft: Draft {
                link: super::Binding {
                    owner: u16::try_from(ty).map_err(|_| Bad)?,
                    ..Default::default()
                },
                methods: Vec::new(),
                classes: Vec::new(),
            },
            jobs: Vec::new(),
            locate,
            file: caller.file,
            pool: false,
        };
        let mut c = Cursor::straight(d, caller, typed, 2, 2, 29)?;
        let (sdk, branch) = c.sdk_guard(19)?;
        let (dst, config) = allocation(&mut c)?;
        let config_name = s.ty(usize::from(config))?;
        let child = graph.class(s, &config_name, &caller.descriptor)?;
        if child.ty != config
            || child.class.access & 0x400 != 0
            || !child.class.interfaces.is_empty()
            || !child.fields.is_empty()
        {
            return Err(Bad);
        }
        let constructor = c.invoke(0x70, &[dst, c.this + 1])?;
        let init = declared(&child.class, constructor, &[0x10000, 0x10001, 0x10004])?;
        if !callable(init, &child.class, caller, CTOR) {
            return Err(Bad);
        }
        let parent_type = child.class.parent.clone().ok_or(Bad)?;
        let base = graph.class(s, &parent_type, &config_name)?;
        if base.class.parent.as_deref() != Some(OBJECT)
            || base.class.access & 0x10 != 0
            || !base.class.interfaces.is_empty()
        {
            return Err(Bad);
        }
        let start = c.invoke(0x71, &[dst])?;
        let (def, local, service) = open(s, caller, start, true, locate)?;
        let initialize = accessible(
            &service,
            caller,
            start,
            &alloc::format!("({}){}", parent_type, service.descriptor),
        )?;
        let delay = c.invoke(0x6e, &[c.this, c.this + 1])?;
        let delay = declared(caller, delay, &[0, 1, 0x10, 0x11])?;
        if delay.direct || delay.signature != CTOR || !valid_identifier(&delay.name) {
            return Err(Bad);
        }
        let boxed = boolean(s, &mut c, 1)?;
        c.target(branch)?;
        if boolean(s, &mut c, 0)? != boxed {
            return Err(Bad);
        }
        let body = c.finish(2)?;

        let mut c = Cursor::straight(d, &child.class, init, 2, 2, 13)?;
        let (dst, loader) = allocation(&mut c)?;
        let name = s.ty(usize::from(loader))?;
        let source = graph.class(s, &name, &config_name)?;
        let create = c.invoke(0x70, &[dst, c.this + 1])?;
        let loader_init = source.constructor(create, &config_name)?;
        if source.ty != loader || loader_init.signature != CTOR {
            return Err(Bad);
        }
        let (loader_body, object_init, application, context) =
            context_loader(s, &source, loader_init)?;
        let parent = c.invoke(0x70, &[c.this, dst])?;
        let super_init = declared(&base.class, parent, &[0x10000, 0x10001, 0x10004])?;
        let signature = alloc::format!("({})V", source.class.interfaces[0]);
        if !callable(super_init, &base.class, &child.class, &signature) {
            return Err(Bad);
        }
        // The call is encoded against the subclass, but the declaration
        // can be inherited. Never resolve by name alone.
        let flag = c.local_number(1)?;
        let method = c.invoke(0x6e, &[c.this, flag])?;
        let (name, proto) = s.signature(s.methods.at(usize::from(method))?)?;
        let setter = base.class.method(&name, &proto.descriptor).ok_or(Bad)?;
        if !valid_identifier(&name)
            || body::owner(s, method)? != config_name
            || proto.descriptor != alloc::format!("(I){}", parent_type)
            || child.class.method(&name, &proto.descriptor).is_some()
            || setter.direct
            || !matches!(setter.access, 1 | 0x11)
            || setter.code_offset.is_none()
            || c.next()? != 0xe
        {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let setup = glyph::Setup::capture(
            s,
            &base,
            super_init,
            &source,
            object_init,
            method,
            setter,
            initialize,
            &service,
            locate,
        )
        .ok();
        let factory = setup.as_ref().and_then(|_| {
            singleton::Factory::capture(s, &service, def, initialize, object_init, &base).ok()
        });
        let instance = setup.as_ref().zip(factory.as_ref()).and_then(|(g, f)| {
            instance::Instance::capture(
                s,
                &service,
                def,
                &base,
                g,
                f,
                delay.id,
                sdk,
                object_init,
                locate,
            )
            .ok()
        });
        let resume = instance.as_ref().filter(|i| i.publishes()).and_then(|_| {
            let action = eager
                .iter()
                .find(|d| d.link.index == dependency.0)
                .and_then(|d| d.link.activation.as_ref());
            delay::Delay::capture(s, caller, delay, dependency, action, helper, layout, locate).ok()
        });
        let bodies = [body, c.finish(2)?, loader_body];
        let mut classes = vec![local];
        for item in graph.draft.classes {
            classes.push(Local {
                file: item.class.file,
                ty: item.ty,
                access: item.class.access,
                owner: item.class.descriptor.clone(),
            });
        }
        Ok(Self {
            allowance: bodies.iter().map(|m| m.ops.len()).sum(),
            bodies: Some(bodies),
            slot: 0,
            classes,
            sdk,
            boxed,
            config,
            constructor,
            loader,
            create,
            object_init,
            application,
            context,
            parent,
            parent_type,
            signature,
            setup,
            factory,
            instance,
            resume,
            delay_owner: caller.descriptor.clone(),
            delay_name: delay.name.clone(),
        })
    }

    pub(in super::super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        sdk: u16,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<early::Edges> {
        if self.sdk != sdk
            || slot + 3 > Discovery::MAX_METHODS
            || [BOXED, APP_CONTEXT, OBJECT]
                .iter()
                .any(|name| lookup(name).is_some())
            || self.classes.iter().any(|item| {
                !lookup(&item.owner).is_some_and(|(file, id, flags)| {
                    usize::from(file) == item.file && id == item.ty && flags as usize == item.access
                })
            })
        {
            return None;
        }
        let bodies = self.bodies.take()?;
        let mut edges = early::Edges::default();
        for (n, method) in bodies.iter().enumerate() {
            edges.trace(slot + n, &method.ops, None).ok()?;
        }
        self.slot = slot;
        start.methods.extend(bodies.map(Some));
        if let Some(mut setup) = self.setup.take()
            && let Some(extra) = setup.install(start, slot + 3, &mut edges, lookup)
        {
            self.allowance += extra;
            self.setup = Some(setup);
        }
        if let Some(mut factory) = self.factory.take()
            && let Some(setup) = self.setup.as_ref()
            && factory.install(start, setup.slot + 5, &mut edges).is_some()
        {
            self.factory = Some(factory);
        }
        if let Some(mut instance) = self.instance.take()
            && let Some(f) = self.factory.as_mut()
            && let Some(extra) = instance.install(start, f.slot + 2, &mut edges, lookup)
        {
            f.allowance += extra;
            self.instance = Some(instance);
        }
        if let Some(mut resume) = self.resume.take()
            && let Some(a) = self
                .instance
                .as_ref()
                .and_then(|i| i.internal.as_ref())
                .and_then(|x| x.access.as_ref())
            && resume
                .install(start, a.slot + 2, &mut edges, lookup)
                .is_some()
        {
            self.resume = Some(resume);
        }
        Some(edges)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_sdk_guard_requires_distinct_registers_exact_threshold_and_forward_branch()
     {
        let verify = |words: [u16; 6]| {
            let words = words.map(u16::to_le_bytes);
            let mut c = Cursor {
                words: &words,
                pc: 0,
                ops: Vec::new(),
                registers: 4,
                outs: 2,
                this: 2,
            };
            c.sdk_guard(19)
        };
        let words = [0x60, 17, 0x113, 19, 0x1034, 19];
        assert_eq!(verify(words), Ok((17, (2, 23))));
        for (index, value) in [
            (0, 0x62),
            (2, 0x13),
            (2, 0x213),
            (3, 18),
            (4, 0x134),
            (4, 0x1035),
            (5, 0),
            (5, 0xffff),
        ] {
            let mut changed = words;
            changed[index] = value;
            assert!(verify(changed).is_err());
        }
    }
}
