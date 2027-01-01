//! Bind interface and virtual invocations to the same signed owner and
//! registry that completed the lifecycle initializer. No names or DEX
//! indexes of application methods are assumed.
use super::*;
#[path = "discovery_register.rs"]
mod register;

pub(crate) struct Observer {
    methods: Option<[Method; 2]>,
    classes: Vec<Local>,
    pub slot: usize,
    pub allowance: usize,
    pub owner: u16,
    pub getter: u16,
    pub registry: u16,
    pub field: u16,
    pub listener: u16,
    pub constructor: u16,
    pub fields: [u16; 2],
    pub object_init: u16,
    pub add: u16,
    pub implementation: u16,
    pub target: String,
    pub name: String,
    pub signature: String,
    pub registration: Option<register::Registration>,
}

fn definition(
    s: &mut Symbols<'_, '_>,
    caller: &DexClass,
    descriptor: &str,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<(Local, DexClass)> {
    let d = s.d;
    let index = locate(descriptor).ok_or(Bad)?;
    if index >= d.word(96)? || !inheritance::valid_base(descriptor) {
        return Err(Bad);
    }
    let def = d.word(100)? + 32 * index;
    let ty = u16::try_from(d.word(def)?).map_err(|_| Bad)?;
    let access = d.word(def + 4)?;
    let parent = s.parent(def, descriptor)?;
    if s.ty(usize::from(ty))? != descriptor
        || parent.as_deref() != Some(OBJECT)
        || d.word(def + 28)? != 0
        || access & 1 == 0 && !same_package(descriptor, &caller.descriptor)
    {
        return Err(Bad);
    }
    let local = Local {
        file: caller.file,
        ty,
        access,
        owner: descriptor.into(),
    };
    let mut class = DexClass {
        file: caller.file,
        descriptor: descriptor.into(),
        parent,
        access,
        interfaces: Vec::new(),
        static_fields: 0,
        instance_fields: 0,
        methods: Vec::new(),
    };
    s.members(def, &mut class)?;
    Ok((local, class))
}

// A package-private parent is legal only from the interface declaring it.
// No executable initializers or inherited default bodies may be skipped.
fn assignable(
    s: &mut Symbols<'_, '_>,
    listener: &DexClass,
    parameter: &str,
    classes: &mut Vec<Local>,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<()> {
    let mut current = None;
    for _ in 0..8 {
        let caller = current.as_ref().unwrap_or(listener);
        let [name] = caller.interfaces.as_slice() else {
            return Err(Bad);
        };
        let (local, base) = definition(s, caller, name, locate)?;
        if !matches!(base.access, 0x600 | 0x601)
            || base.static_fields != 0
            || base.instance_fields != 0
            || classes.iter().any(|v| v.ty == local.ty)
            || base.methods.iter().any(|m| {
                m.direct
                    || m.access != 0x401
                    || m.code_offset.is_some()
                    || !valid_identifier(&m.name)
            })
        {
            return Err(Bad);
        }
        for method in &base.methods {
            let body = listener
                .method(&method.name, &method.signature)
                .ok_or(Bad)?;
            if body.direct
                || !matches!(body.access, 1 | 0x11 | 0x1001 | 0x1011)
                || body.code_offset.is_none()
                || body.code_units == 0
            {
                return Err(Bad);
            }
        }
        classes.push(local);
        if base.descriptor == parameter {
            return (base.interfaces.is_empty() && base.access == 0x601)
                .then_some(())
                .ok_or(Bad);
        }
        current = Some(base);
    }
    Err(Bad)
}

fn constructor(
    s: &mut Symbols<'_, '_>,
    listener: &DexClass,
    def: usize,
    init: &DexMethod,
    outer: &str,
    registry: &str,
) -> Result<(Method, [u16; 2], u16)> {
    let d = s.d;
    let at = init.code_offset.ok_or(Bad)?;
    if listener.instance_fields != 2
        || d.u16(at)? != 3
        || d.u16(at + 2)? != 3
        || d.u16(at + 4)? != 1
        || d.u16(at + 6)? != 0
        || d.word(at + 12)? != 8
        || init.code_units != 8
    {
        return Err(Bad);
    }
    isolated(listener, init, at + 32)?;
    let mut c = Cursor {
        words: d.at(at + 16, 16)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers: 3,
        this: 0,
        outs: 1,
    };
    let mut remaining = instance::Fields::read(s, listener, def)?;
    let mut fields = [0; 2];
    for (n, ty) in [outer, registry].into_iter().enumerate() {
        let register = 1 + n as u8;
        if c.take(0x5b)? != register {
            return Err(Bad);
        }
        let field = remaining.take(s, c.next()?, 0x1010, ty)?;
        c.ops.push(Op::Field {
            store: true,
            register,
            actor: 0,
            field,
        });
        fields[n] = field;
    }
    let parent = c.public_call(s, 0x70, &[0], OBJECT, "<init>", "()V")?;
    if c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.push(Op::Return(None));
    Ok((c.finish(3)?, fields, parent))
}

impl Observer {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        caller: &DexClass,
        action: &activation::Binding,
        interface: &DexClass,
        get: &DexMethod,
        listener: &DexClass,
        def: usize,
        init: &DexMethod,
        kind: u16,
        add: u16,
        parameter: &str,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let result = get.signature.strip_prefix("()").ok_or(Bad)?;
        let (owner_def, owner_local, owner) = open(s, caller, action.getter, true, locate)?;
        if owner.interfaces.len() != 1 || owner.interfaces[0] != interface.descriptor {
            return Err(Bad);
        }
        let getter = owner.method(&get.name, &get.signature).ok_or(Bad)?;
        if getter.direct || !matches!(getter.access, 1 | 0x11) {
            return Err(Bad);
        }
        let mut c = Cursor::straight(s.d, &owner, getter, 1, 0, 3)?;
        let (dst, field) = c.member(0x54, c.this)?;
        if field != action.registry_field || c.take(0x11)? != dst {
            return Err(Bad);
        }
        c.ops.push(Op::Return(Some(dst)));
        let (_, registry_local, registry) = open(s, caller, action.dispatch, false, locate)?;
        if registry.parent.as_deref() != Some(result)
            || registry_local.ty != action.registry
            || registry.descriptor != action.target
        {
            return Err(Bad);
        }
        instance::Fields::read(s, &owner, owner_def)?.take(s, field, 0x12, &registry.descriptor)?;
        let (base_local, base) = definition(s, caller, result, locate)?;
        if base.access != 0x401 || !base.interfaces.is_empty() {
            return Err(Bad);
        }
        let declaration = base.methods.iter().find(|m| m.id == add).ok_or(Bad)?;
        let implementation = registry
            .method(&declaration.name, &declaration.signature)
            .ok_or(Bad)?;
        if declaration.direct
            || declaration.access != 0x401
            || declaration.code_offset.is_some()
            || implementation.direct
            || !matches!(implementation.access, 1 | 0x11)
            || implementation.code_offset.is_none()
            || implementation.code_units == 0
        {
            return Err(Bad);
        }
        let (ctor, fields, object_init) =
            constructor(s, listener, def, init, &caller.descriptor, result)?;
        let owner_id = owner_local.ty;
        let mut classes = vec![owner_local, registry_local, base_local];
        assignable(s, listener, parameter, &mut classes, locate)?;
        let identity = listener.method("hashCode", "()I").is_none()
            && listener.method("equals", "(Ljava/lang/Object;)Z").is_none();
        let registration = register::Registration::capture(
            s,
            &registry,
            implementation,
            action,
            parameter,
            listener,
            &classes,
            identity,
            locate,
        )
        .ok();
        Ok(Self {
            methods: Some([c.finish(1)?, ctor]),
            classes,
            slot: 0,
            allowance: 0,
            owner: owner_id,
            getter: getter.id,
            registry: action.registry,
            field,
            listener: kind,
            constructor: init.id,
            fields,
            object_init,
            add,
            implementation: implementation.id,
            registration,
            target: registry.descriptor.clone(),
            name: implementation.name.clone(),
            signature: implementation.signature.clone(),
        })
    }
    pub(super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<()> {
        if slot + 2 > Discovery::MAX_METHODS
            || self.classes.iter().any(|item| {
                !lookup(&item.owner).is_some_and(|(file, id, flags)| {
                    usize::from(file) == item.file && id == item.ty && flags as usize == item.access
                })
            })
        {
            return None;
        }
        let methods = self.methods.take()?;
        for (n, m) in methods.iter().enumerate() {
            edges.trace(slot + n, &m.ops, None).ok()?;
        }
        self.allowance = methods.iter().map(|m| m.ops.len()).sum();
        self.slot = slot;
        start.methods.extend(methods.map(Some));
        if let Some(mut registration) = self.registration.take()
            && registration
                .install(start, slot + 2, edges, lookup)
                .is_some()
        {
            self.registration = Some(registration);
        }
        Some(())
    }
}
