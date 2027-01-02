//! Complete the paired parent stack operation in the same registry.
//! Read the index using its own size, subtract and remove instructions.
use super::*;

pub(crate) struct Draft {
    body: Method,
    size: u16,
    remove: u16,
    sync: u16,
    name: String,
}
pub(crate) struct Cleanup {
    pub slot: usize,
    pub allowance: usize,
    pub size: u16,
    pub remove: u16,
    pub sync: u16,
    pub name: String,
    pub scan: Option<append::scan::Scan>,
}

impl Draft {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        class: &DexClass,
        method: u16,
        field: u16,
        sync: u16,
    ) -> Result<Self> {
        let m = declared(class, method, &[2])?;
        let next = declared(class, sync, &[2])?;
        if method == sync
            || !next.direct
            || next.signature != "()V"
            || !valid_identifier(&next.name)
        {
            return Err(Bad);
        }
        let mut c = Cursor::straight(s.d, class, m, 1, 2, 12)?;
        reg(c.this, 2)?;
        read(&mut c, 0x54, 0, 2, field)?;
        let list = "Ljava/util/ArrayList;";
        let size = c.public_call(s, 0x6e, &[0], list, "size", "()I")?;
        reg(c.int_result()?, 1)?;
        if c.take(0xd8)? != 1 || c.next()? != 0xff01 {
            return Err(Bad);
        }
        c.ops.push(Op::Literal {
            operation: 0,
            dst: 1,
            left: 1,
            right: -1,
        });
        let remove = c.public_call(s, 0x6e, &[0, 1], list, "remove", "(I)Ljava/lang/Object;")?;
        done(&mut c)?;
        Ok(Self {
            body: c.finish(1)?,
            size,
            remove,
            sync,
            name: next.name.clone(),
        })
    }

    pub(in crate::dex::read::api::directory::bootstrap) fn install(
        self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
    ) -> Option<Cleanup> {
        if slot >= Discovery::MAX_METHODS {
            return None;
        }
        let allowance = self.body.ops.len();
        edges.trace(slot, &self.body.ops, None).ok()?;
        start.methods.push(Some(self.body));
        Some(Cleanup {
            slot,
            allowance,
            size: self.size,
            remove: self.remove,
            sync: self.sync,
            name: self.name,
            scan: None,
        })
    }
}
