//! Link the wrapper dispatch against its original getter, shared minimum
//! and the one concrete implementation of the callback interface.
use super::*;
#[path = "discovery_callback.rs"]
mod callback;

pub(crate) struct Dispatch {
    body: Option<Method>,
    pub slot: usize,
    pub allowance: usize,
    pub notify: u16,
    pub target: u16,
    pub callback: Option<callback::Callback>,
    pub owner: String,
    pub name: String,
    pub signature: String,
}

fn store(c: &mut Cursor<'_>, src: u8, field: u16) -> Result<()> {
    if c.take(0x5b)? != src | (c.this << 4) || c.next()? != field {
        return Err(Bad);
    }
    c.ops.push(Op::Field {
        store: true,
        register: src,
        actor: c.this,
        field,
    });
    Ok(())
}

impl Dispatch {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        class: &DexClass,
        callback: &DexMethod,
        getter: u16,
        w: &wrap::Wrap,
        minimum: u16,
        source: &DexClass,
        event: &str,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let mut c = Cursor::straight(s.d, class, callback, 3, 3, 20)?;
        reg(c.this, 2)?;
        if c.invoke(0x6e, &[4])? != getter {
            return Err(Bad);
        }
        reg(c.result()?, 0)?;
        read(&mut c, 0x54, 1, 2, w.fields[1])?;
        if c.invoke(0x71, &[1, 0])? != minimum {
            return Err(Bad);
        }
        reg(c.result()?, 1)?;
        store(&mut c, 1, w.fields[1])?;
        read(&mut c, 0x54, 1, 2, w.fields[0])?;
        let notify = c.invoke(0x72, &[1, 3, 4])?;
        let interface = s.ty(usize::from(w.event))?;
        let (_, base) = definition(s, class, &interface, locate)?;
        let declaration = base.methods.iter().find(|m| m.id == notify).ok_or(Bad)?;
        if base.access != 0x601
            || declaration.access != 0x401
            || declaration.direct
            || declaration.signature != callback.signature
            || declaration.code_offset.is_some()
        {
            return Err(Bad);
        }
        let (_, local, adapter) = open(s, class, w.constructor, true, locate)?;
        let target = adapter
            .method(&declaration.name, &declaration.signature)
            .ok_or(Bad)?;
        if local.ty != w.adapter
            || adapter.interfaces.as_slice() != [interface]
            || target.direct
            || !matches!(target.access, 1 | 0x11)
            || target.code_offset.is_none()
        {
            return Err(Bad);
        }
        store(&mut c, 0, w.fields[1])?;
        done(&mut c)?;
        Ok(Self {
            body: Some(c.finish(3)?),
            slot: 0,
            allowance: 0,
            notify,
            target: target.id,
            callback: callback::Callback::capture(
                s, &adapter, target, source, w, event, notify, locate,
            )
            .ok(),
            owner: adapter.descriptor.clone(),
            name: target.name.clone(),
            signature: target.signature.clone(),
        })
    }
    pub(in crate::dex::read::api::directory::bootstrap) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        callee: [usize; 2],
    ) -> Option<()> {
        if slot >= Discovery::MAX_METHODS {
            return None;
        }
        let method = self.body.take()?;
        let mut allowance = method.ops.len();
        let first = start.methods.len().checked_sub(slot)?;
        for index in callee {
            if index >= slot {
                return None;
            }
            allowance =
                allowance.checked_add(start.methods.get(first + index)?.as_ref()?.ops.len())?;
        }
        edges.trace(slot, &method.ops, None).ok()?;
        self.slot = slot;
        self.allowance = allowance;
        start.methods.push(Some(method));
        Some(())
    }
}
