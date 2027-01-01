//! The first parent is pushed by the registry's private helper. The
//! signed event selector lives in the primary file with its own ID space.
use super::*;

pub(crate) struct Draft {
    body: Method,
    add: u16,
    up: u16,
    pub name: String,
    pub signature: String,
    dispatch: u16,
    invoke: String,
    descriptor: String,
}
pub(crate) struct Binding {
    pub slot: usize,
    pub allowance: usize,
    pub add: u16,
    pub up: u16,
    pub rise: activation::Rise,
    pub dispatch: u16,
    pub invoke: String,
    pub descriptor: String,
}
impl Draft {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        owner: &DexClass,
        t: &calculate::Target,
        up: u16,
        name: String,
        signature: String,
        callback: &DexMethod,
    ) -> Result<Self> {
        let push = declared(owner, t.push, &[2])?;
        let mut c = Cursor::straight(s.d, owner, push, 2, 2, 6)?;
        reg(c.this, 1)?;
        read(&mut c, 0x54, 0, 1, t.parents)?;
        let add = c.public_call(
            s,
            0x6e,
            &[0, 2],
            "Ljava/util/ArrayList;",
            "add",
            "(Ljava/lang/Object;)Z",
        )?;
        done(&mut c)?;
        Ok(Self {
            body: c.finish(2)?,
            add,
            up,
            name,
            signature,
            dispatch: callback.id,
            invoke: callback.name.clone(),
            descriptor: callback.signature.clone(),
        })
    }

    pub(in crate::dex::read::api::directory::bootstrap) fn install(
        self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        (event, rise): (Method, activation::Rise),
    ) -> Option<Binding> {
        if slot + 2 > Discovery::MAX_METHODS {
            return None;
        }
        let allowance = self.body.ops.len() + event.ops.len();
        edges.trace(slot, &self.body.ops, None).ok()?;
        edges.trace(slot + 1, &event.ops, None).ok()?;
        start.methods.extend([Some(self.body), Some(event)]);
        Some(Binding {
            slot,
            allowance,
            add: self.add,
            up: self.up,
            rise,
            dispatch: self.dispatch,
            invoke: self.invoke,
            descriptor: self.descriptor,
        })
    }
}
