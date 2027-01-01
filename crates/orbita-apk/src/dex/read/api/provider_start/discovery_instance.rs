//! Bind a local private constructor to the already verified configuration.
//! Read/write pairs keep the DEX field IDs. Access flags, source and
//! destination types, actor registers and all control-flow joins are checked.
use super::*;
#[path = "discovery_arrays.rs"]
mod arrays;
#[path = "discovery_helper.rs"]
mod internal;
const LOCK: &str = "Ljava/util/concurrent/locks/ReentrantReadWriteLock;";
const API: &str = "Ljava/util/concurrent/locks/ReadWriteLock;";
const HANDLER: &str = "Landroid/os/Handler;";
const LOOPER: &str = "Landroid/os/Looper;";
const SET: &str = "Ljava/util/Set;";
const COLLECTION: &str = "Ljava/util/Collection;";

pub(crate) struct Instance {
    method: Option<Method>,
    classes: [Local; 3],
    pub slot: usize,
    pub lock: u16,
    pub lock_init: u16,
    pub lock_field: u16,
    pub state: u16,
    pub pairs: [(u16, u16); 8],
    pub handler: u16,
    pub main: u16,
    pub handler_init: u16,
    pub handler_field: u16,
    pub collection: u16,
    pub clinit: u16,
    pub owner: String,
    pub arrays: Option<arrays::Arrays>,
    pub callbacks: u16,
    pub source: u16,
    pub helper: u16,
    pub helper_ctor: u16,
    pub helper_name: String,
    pub helper_signature: String,
    pub internal: Option<internal::Helper>,
    pub delay: u16,
}

pub(super) struct Fields(Vec<(u16, usize, u16)>);
impl Fields {
    pub(super) fn read(s: &mut Symbols<'_, '_>, class: &DexClass, def: usize) -> Result<Self> {
        let d = s.d;
        let mut p = d.word(def + 24)?;
        if p == 0
            || class.instance_fields > MAX_FIELDS
            || class.static_fields > MAX_FIELDS
            || d.leb(&mut p)? != class.static_fields
            || d.leb(&mut p)? != class.instance_fields
        {
            return Err(Bad);
        }
        d.leb(&mut p)?;
        d.leb(&mut p)?;
        for _ in 0..class.static_fields {
            d.leb(&mut p)?;
            d.leb(&mut p)?;
        }
        let table = Table::read(d, 80, 8)?;
        let mut id = 0;
        let mut fields = Vec::new();
        let mut names = BTreeSet::new();
        for n in 0..class.instance_fields {
            id = next_id(d, &mut p, id, n)?;
            let row = table.at(id)?;
            let flags = d.leb(&mut p)?;
            let name = s.symbol(d.word(row + 4)?)?;
            if d.u16(row)? != d.word(def)?
                || flags & 8 != 0
                || !valid_identifier(&name)
                || !names.insert(name)
            {
                return Err(Bad);
            }
            fields.push((
                u16::try_from(id).map_err(|_| Bad)?,
                flags,
                d.u16(row + 2)? as u16,
            ));
        }
        Ok(Self(fields))
    }
    pub(super) fn take(
        &mut self,
        s: &mut Symbols<'_, '_>,
        id: u16,
        access: usize,
        ty: &str,
    ) -> Result<u16> {
        let index = self
            .0
            .iter()
            .position(|&(k, a, _)| k == id && a == access)
            .ok_or(Bad)?;
        let (_, _, kind) = self.0.swap_remove(index);
        if s.ty(usize::from(kind))? != ty {
            return Err(Bad);
        }
        Ok(id)
    }
}

fn fetch(c: &mut Cursor<'_>, opcode: u8) -> Result<(u8, u16)> {
    let word = c.take(opcode)?;
    let dst = word & 15;
    if dst >= c.this || word >> 4 != c.this + 1 {
        return Err(Bad);
    }
    let field = c.next()?;
    c.ops.push(Op::Field {
        register: dst,
        actor: c.this + 1,
        store: false,
        field,
    });
    Ok((dst, field))
}

fn callbacks(c: &mut Cursor<'_>, s: &mut Symbols<'_, '_>, base: &Class, set: u8) -> Result<u16> {
    let (ref1, field) = fetch(c, 0x54)?;
    let item = base.field(field)?;
    if item.access != 0 || s.ty(usize::from(item.ty))? != SET || ref1 == set {
        return Err(Bad);
    }
    let missing = c.branch(0x38, ref1)?;
    let (ref2, second) = fetch(c, 0x54)?;
    if second != field || ref2 == set {
        return Err(Bad);
    }
    c.public_call(s, 0x72, &[ref2], SET, "isEmpty", "()Z")?;
    let empty = c.local(0x0a)?;
    if empty == set {
        return Err(Bad);
    }
    c.ops.push(Op::Result(empty));
    let skip = c.branch(0x39, empty)?;
    let (ref3, third) = fetch(c, 0x54)?;
    if third != field || ref3 == set {
        return Err(Bad);
    }
    c.public_call(
        s,
        0x72,
        &[set, ref3],
        SET,
        "addAll",
        "(Ljava/util/Collection;)Z",
    )?;
    c.target(missing)?;
    c.target(skip)?;
    Ok(field)
}

fn helper(
    c: &mut Cursor<'_>,
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    locate: &impl Fn(&str) -> Option<usize>,
) -> Result<(u8, Local, DexClass, u16, usize)> {
    let (dst, ty) = allocation(c)?;
    let id = c.invoke(0x70, &[dst, c.this])?;
    let (def, local, child) = open(s, class, id, false, locate)?;
    let m = declared(&child, id, &[0x10000, 0x10001, 0x10004])?;
    if local.ty != ty
        || !child.interfaces.is_empty()
        || child.static_fields != 0
        || child.methods.iter().any(|m| m.name == "<clinit>")
        || !callable(m, &child, class, &alloc::format!("({})V", class.descriptor))
    {
        return Err(Bad);
    }
    Ok((dst, local, child, id, def))
}

impl Instance {
    pub(crate) fn publishes(&self) -> bool {
        self.internal
            .as_ref()
            .is_some_and(|helper| helper.access.is_some())
    }
    pub(crate) fn pending(&self) -> u16 {
        if let Some(helper) = self.internal.as_ref() {
            return if self.publishes() {
                self.delay
            } else {
                helper.load
            };
        }
        if self.arrays.is_some() {
            self.helper_ctor
        } else {
            self.clinit
        }
    }
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        class: &DexClass,
        def: usize,
        base: &Class,
        g: &glyph::Setup,
        f: &singleton::Factory,
        delay: u16,
        sdk: u16,
        object_init: u16,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let d = s.d;
        let m = declared(class, f.constructor, &[0x10002])?;
        let mut fields = Fields::read(s, class, def)?;
        if !same_package(&class.descriptor, &base.class.descriptor) || base.fields.len() != 9 {
            return Err(Bad);
        }
        let mut c = Cursor::straight(d, class, m, 2, 2, 112)?;
        if c.invoke(0x70, &[c.this])? != object_init {
            return Err(Bad);
        }
        let (dst, lock, lock_init) = c.new_object(s, LOCK)?;
        let lock_field = fields.take(s, glyph::store(&mut c, 0x5b, dst)?, 0x12, API)?;
        let src = c.local_number(3)?;
        let state = fields.take(s, glyph::store(&mut c, 0x59, src)?, 0x42, "I")?;
        let mut pairs = [(0, 0); 8];
        for (i, (op, access, expected, source, flags)) in [
            (0x55, 0x10, "Z", None, 0),
            (0x55, 0x10, "Z", None, 0),
            (0x54, 0x10, "[I", None, 0),
            (0x55, 0x12, "Z", None, 0),
            (0x52, 0x12, "I", Some(g.color), 0),
            (0x54, 0x10, "", Some(g.loader_field), 0x10),
            (0x52, 0x12, "I", Some(g.strategy), 0),
            (0x54, 0x12, "", Some(g.checker_field), 0),
        ]
        .into_iter()
        .enumerate()
        {
            let (src, id) = fetch(&mut c, op)?;
            let item = base.field(id)?;
            let ty = s.ty(usize::from(item.ty))?;
            if item.access != flags
                || source.is_some_and(|n| n != id)
                || !expected.is_empty() && ty != expected
                || pairs[..i].iter().any(|&(k, _)| k == id)
            {
                return Err(Bad);
            }
            pairs[i] = (
                id,
                fields.take(s, glyph::store(&mut c, op + 7, src)?, access, &ty)?,
            );
        }
        let (dst, handler) = allocation(&mut c)?;
        if s.ty(usize::from(handler))? != HANDLER {
            return Err(Bad);
        }
        let main = c.public_call(
            s,
            0x71,
            &[],
            LOOPER,
            "getMainLooper",
            "()Landroid/os/Looper;",
        )?;
        let queue = c.result()?;
        if dst == queue {
            return Err(Bad);
        }
        let handler_init = c.public_call(
            s,
            0x70,
            &[dst, queue],
            HANDLER,
            "<init>",
            "(Landroid/os/Looper;)V",
        )?;
        let handler_field = fields.take(s, glyph::store(&mut c, 0x5b, dst)?, 0x12, HANDLER)?;
        let (set, collection) = allocation(&mut c)?;
        let ctor = c.invoke(0x70, &[set])?;
        let (collection_def, local, callbacks_class) = open(s, class, ctor, true, locate)?;
        let clinit = callbacks_class.method("<clinit>", "()V").ok_or(Bad)?;
        if local.ty != collection
            || callbacks_class
                .interfaces
                .iter()
                .map(String::as_str)
                .ne([COLLECTION, SET])
            || !callable(
                declared(&callbacks_class, ctor, &[0x10001])?,
                &callbacks_class,
                class,
                "()V",
            )
            || !clinit.direct
            || clinit.access != 0x10008
            || clinit.code_offset.is_none()
        {
            return Err(Bad);
        }
        let clinit = clinit.id;
        let callbacks_field = fields.take(s, glyph::store(&mut c, 0x5b, set)?, 0x12, SET)?;
        let source = callbacks(&mut c, s, base, set)?;
        let (version, jump) = c.sdk_branch(19, 0x35)?;
        if sdk != version {
            return Err(Bad);
        }
        let (dst, plain, older, parent, parent_def) = helper(&mut c, s, class, locate)?;
        let merge = c.short_jump()?;
        c.target(jump)?;
        let (other, newer, child, helper_ctor, child_def) = helper(&mut c, s, class, locate)?;
        if older.parent.as_deref() != Some(OBJECT)
            || older.access & 0x10 != 0
            || child.parent.as_ref() != Some(&older.descriptor)
            || other != dst
        {
            return Err(Bad);
        }
        c.target(merge)?;
        let field = fields.take(s, glyph::store(&mut c, 0x5b, dst)?, 0x12, &older.descriptor)?;
        let load = c.invoke(0x70, &[c.this])?;
        let method = declared(class, load, &[2])?;
        if !fields.0.is_empty()
            || !method.direct
            || !valid_identifier(&method.name)
            || method.signature != "()V"
            || c.next()? != 0xe
        {
            return Err(Bad);
        }
        c.ops.push(Op::Return(None));
        let arrays =
            arrays::Arrays::capture(s, &callbacks_class, collection_def, ctor, object_init).ok();
        let internal = arrays.as_ref().and_then(|_| {
            internal::Helper::capture(
                s,
                class,
                (&older, parent, parent_def),
                (&child, helper_ctor, child_def),
                field,
                method,
                object_init,
                lock_field,
                state,
                pairs[6].1,
            )
            .ok()
        });
        Ok(Self {
            internal,
            delay,
            arrays,
            callbacks: callbacks_field,
            source,
            helper: newer.ty,
            helper_ctor,
            helper_name: child.descriptor,
            helper_signature: alloc::format!("({})V", class.descriptor),
            method: Some(c.finish(2)?),
            classes: [local, plain, newer],
            slot: 0,
            lock,
            lock_init,
            lock_field,
            state,
            pairs,
            handler,
            main,
            handler_init,
            handler_field,
            collection,
            clinit,
            owner: callbacks_class.descriptor,
        })
    }

    pub(super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<usize> {
        if slot >= Discovery::MAX_METHODS
            || [LOCK, API, HANDLER, LOOPER, SET, COLLECTION]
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
        let method = self.method.take()?;
        let mut allowance = method.ops.len();
        edges.trace(slot, &method.ops, None).ok()?;
        self.slot = slot;
        start.methods.push(Some(method));
        if let Some(mut arrays) = self.arrays.take()
            && let Some(extra) = arrays.install(start, slot + 1, edges)
        {
            allowance += extra;
            self.arrays = Some(arrays);
        }
        if let Some(mut internal) = self.internal.take()
            && let Some(arrays) = self.arrays.as_ref()
            && let Some(extra) = internal.install(start, arrays.slot + 3, edges)
        {
            allowance += extra;
            self.internal = Some(internal);
        }
        Some(allowance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_instance_fetch_keeps_configuration_and_this_distinct() {
        for (word, ok) in [
            (0x3055, true),
            (0x3155, true),
            (0x2055, false),
            (0x3255, false),
            (0x3054, false),
            (0x4055, false),
        ] {
            let words = [word, 19u16].map(u16::to_le_bytes);
            let mut c = Cursor {
                words: &words,
                pc: 0,
                ops: Vec::new(),
                registers: 4,
                outs: 2,
                this: 2,
            };
            assert_eq!(fetch(&mut c, 0x55).is_ok(), ok);
            if ok {
                assert!(matches!(
                    c.ops.as_slice(),
                    [Op::Field {
                        actor: 3,
                        store: false,
                        field: 19,
                        ..
                    }]
                ));
            }
        }
    }
}
