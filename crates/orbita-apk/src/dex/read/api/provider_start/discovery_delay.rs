//! Resolve the deferred lookup against its own declared dependency.
//! A cache hit is obtained by executing the original synchronized method.
//! Both the miss branch and monitor cleanup must be intact in the DEX.
use super::*;
#[path = "discovery_observer.rs"]
mod observer;

const LOOKUP: &str = "(Ljava/lang/Class;)Ljava/lang/Object;";
const GET: &str = "(Ljava/lang/Object;)Ljava/lang/Object;";

pub(crate) struct Delay {
    methods: Option<[Method; 3]>,
    classes: Vec<Local>,
    catch: usize,
    pub slot: usize,
    pub allowance: usize,
    pub child: usize,
    pub factory: u16,
    pub component: u16,
    pub query: u16,
    pub get: u16,
    pub interface: u16,
    pub getter: u16,
    pub owner: String,
    pub name: String,
    pub signature: String,
    pub observer: Option<observer::Observer>,
}

fn cached(
    s: &mut Symbols<'_, '_>,
    helper: &DexClass,
    m: &DexMethod,
    layout: &fields::Layout,
) -> Result<(Method, usize, u16)> {
    let d = s.d;
    let at = m.code_offset.ok_or(Bad)?;
    let registers = d.u16(at)?;
    if !(5..=16).contains(&registers)
        || m.code_units != 26
        || d.word(at + 12)? != 26
        || d.u16(at + 2)? != 2
        || d.u16(at + 4)? != 3
        || d.u16(at + 6)? != 1
    {
        return Err(Bad);
    }
    let mut c = Cursor {
        words: d.at(at + 16, 52)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        this: (registers - 2) as u8,
        outs: 3,
    };
    let monitor = c.read_shared(layout.lock)?;
    c.monitor(monitor, true)?;
    let begin = c.pc;
    let (map, field) = c.member(0x54, c.this)?;
    if field != layout.map || map == monitor {
        return Err(Bad);
    }
    let get = c.public_call(s, 0x72, &[map, c.this + 1], TABLE, "get", GET)?;
    let result = c.result()?;
    if result == monitor {
        return Err(Bad);
    }
    let present = c.branch(0x39, result)?;
    let (set, _, _) = c.new_object(s, HASH_SET)?;
    if set == monitor {
        return Err(Bad);
    }
    let create = c.invoke(0x70, &[c.this, c.this + 1, set])?;
    let body = declared(helper, create, &[2])?;
    if !body.direct
        || !valid_identifier(&body.name)
        || body.signature != "(Ljava/lang/Class;Ljava/util/Set;)Ljava/lang/Object;"
    {
        return Err(Bad);
    }
    let value = c.result()?;
    if value == monitor || value == result || c.take(7)? != result | (value << 4) {
        return Err(Bad);
    }
    c.ops.push(Op::Move(result, value));
    c.target(present)?;
    c.monitor(monitor, false)?;
    if c.take(0x11)? != result {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(result)));
    let catch = c.ops.len();
    let cleanup = c.pc;
    let fault = c.catch_register()?;
    if fault == monitor {
        return Err(Bad);
    }
    c.monitor(monitor, false)?;
    let end = c.pc;
    c.throw(fault)?;
    let mut pos = try_items(d, at + 68, [(begin, end, 1)])?;
    if d.at(pos, 2)? != [1, 0] {
        return Err(Bad);
    }
    pos += 2;
    if d.leb(&mut pos)? != cleanup {
        return Err(Bad);
    }
    isolated(helper, m, pos)?;
    Ok((c.finish(2)?, catch, get))
}

fn component(s: &mut Symbols<'_, '_>, helper: &DexClass, id: u16) -> Result<(Method, u16)> {
    let m = declared(helper, id, &[1, 0x11])?;
    if m.direct || m.signature != LOOKUP || !valid_identifier(&m.name) {
        return Err(Bad);
    }
    let mut c = Cursor::straight(s.d, helper, m, 2, 2, 5)?;
    let query = c.invoke(0x6e, &[c.this, c.this + 1])?;
    let value = c.result()?;
    if c.take(0x11)? != value {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(value)));
    Ok((c.finish(2)?, query))
}

impl Delay {
    pub(crate) fn pending(&self) -> u16 {
        self.observer.as_ref().map_or(self.getter, |o| {
            o.registration.as_ref().map_or(o.implementation, |site| {
                site.wrap.as_ref().map_or(site.constructor, |w| w.put)
            })
        })
    }
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        caller: &DexClass,
        method: &DexMethod,
        dependency: (usize, usize),
        action: Option<&activation::Binding>,
        helper: &DexClass,
        layout: &fields::Layout,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let (child, ty) = dependency;
        if child >= 16 || method.signature != CTOR || method.direct || helper.file != caller.file {
            return Err(Bad);
        }
        let mut c = Cursor::straight(s.d, caller, method, 2, 3, 25)?;
        let factory = c.invoke(0x71, &[c.this + 1])?;
        accessible(
            helper,
            caller,
            factory,
            &alloc::format!("({}){}", APP_CONTEXT, helper.descriptor),
        )?;
        let singleton = c.result()?;
        let token = c.local(0x1c)?;
        if token == singleton || usize::from(c.next()?) != ty {
            return Err(Bad);
        }
        c.ops
            .push(Op::Class(token, ClassId::Defined(4 + child as u8)));
        let lookup = c.invoke(0x6e, &[singleton, token])?;
        let (second, query) = component(s, helper, lookup)?;
        let m = declared(helper, query, &[0, 1, 0x10, 0x11])?;
        if m.direct || !valid_identifier(&m.name) || query == lookup || m.signature != LOOKUP {
            return Err(Bad);
        }
        let (third, catch, get) = cached(s, helper, m, layout)?;
        let value = c.result()?;
        if c.take(0x1f)? != value {
            return Err(Bad);
        }
        let interface = c.next()?;
        c.ops.push(Op::Startup(StartupOp::Cast {
            object: value,
            interface,
        }));
        let mut owners = Vec::new();
        let class = candidates::interface(s, caller.file, interface, locate, &mut owners)?;
        let getter = c.invoke(0x72, &[value])?;
        let declaration = class.methods.iter().find(|m| m.id == getter).ok_or(Bad)?;
        let result = declaration.signature.strip_prefix("()").ok_or(Bad)?;
        if !inheritance::valid_base(result) {
            return Err(Bad);
        }
        let target = c.result()?;
        let (dst, kind) = allocation(&mut c)?;
        if dst == target {
            return Err(Bad);
        }
        let ctor = c.invoke(0x70, &[dst, c.this, target])?;
        let (def, local, listener) = open(s, caller, ctor, true, locate)?;
        let init = declared(&listener, ctor, &[0x10000, 0x10001, 0x10004])?;
        if local.ty != kind
            || listener.interfaces.len() != 1
            || listener.static_fields != 0
            || listener.methods.iter().any(|m| m.name == "<clinit>")
            || !callable(
                init,
                &listener,
                caller,
                &alloc::format!("({}{})V", caller.descriptor, result),
            )
        {
            return Err(Bad);
        }
        let add = c.invoke(0x6e, &[target, dst])?;
        let (name, method) = s.signature(s.methods.at(usize::from(add))?)?;
        let param = method
            .descriptor
            .strip_prefix('(')
            .and_then(|v| v.strip_suffix(")V"))
            .ok_or(Bad)?;
        if body::owner(s, add)? != result
            || !valid_identifier(&name)
            || !inheritance::valid_base(param)
            || c.next()? != 0xe
        {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let observer = action.and_then(|action| {
            observer::Observer::capture(
                s,
                caller,
                action,
                &class,
                declaration,
                &listener,
                def,
                init,
                kind,
                add,
                param,
                locate,
            )
            .ok()
        });
        let mut classes = vec![local];
        for (owner, ty, access) in owners {
            classes.push(Local {
                file: caller.file,
                ty,
                access,
                owner,
            });
        }
        Ok(Self {
            methods: Some([c.finish(2)?, second, third]),
            classes,
            slot: 0,
            allowance: 0,
            catch,
            child,
            factory,
            component: lookup,
            query,
            get,
            interface,
            getter,
            observer,
            owner: class.descriptor,
            name: declaration.name.clone(),
            signature: declaration.signature.clone(),
        })
    }
    pub(super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<()> {
        if slot + 3 > 92
            || [HASH_SET, TABLE].iter().any(|v| lookup(v).is_some())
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
            edges
                .trace(slot + n, &m.ops, (n == 2).then_some(self.catch))
                .ok()?;
        }
        self.allowance = methods.iter().map(|m| m.ops.len()).sum();
        self.slot = slot;
        start.methods.extend(methods.map(Some));
        if let Some(mut observer) = self.observer.take()
            && observer.install(start, slot + 3, edges, lookup).is_some()
        {
            self.allowance += observer.allowance;
            self.observer = Some(observer);
        }
        Some(())
    }
}
