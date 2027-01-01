//! Verified fields of a lazily initialized, synchronized singleton.
//! Keep the encoded string distinct from every other DEX text table.
use super::*;

pub(super) struct Layout {
    pub(super) section: (u16, String),
    pub(super) instance: u16,
    pub(super) lock: u16,
    pub(super) context: u16,
    pub(super) set: u16,
    pub(super) map: u16,
}

impl Layout {
    pub(super) fn read(
        symbols: &mut Symbols<'_, '_>,
        def: usize,
        class: &DexClass,
    ) -> Result<Self> {
        let d = symbols.d;
        let mut code = d.word(def + 24)?;
        let mut values = d.word(def + 28)?;
        if class.static_fields != 3
            || class.instance_fields != 3
            || code == 0
            || values == 0
            || d.leb(&mut code)? != 3
            || d.leb(&mut code)? != 3
            || d.leb(&mut values)? != 1
        {
            return Err(Bad);
        }
        d.leb(&mut code)?;
        d.leb(&mut code)?;
        let section = Scope::encoded_string(d, &mut values)?;
        let text = symbols.symbol(section as usize)?;
        if !crate::xml::visible(&text, 256) {
            return Err(Bad);
        }
        let table = Table::read(d, 80, 8)?;
        let mut names = BTreeSet::new();
        let mut keys = [None; 6];
        for shared in [true, false] {
            let mut key = 0;
            for n in 0..3 {
                key = next_id(d, &mut code, key, n)?;
                let flags = d.leb(&mut code)?;
                let row = table.at(key)?;
                let name = symbols.symbol(d.word(row + 4)?)?;
                if d.u16(row)? != d.word(def)? || !names.insert(name) {
                    return Err(Bad);
                }
                let kind = symbols.ty(d.u16(row + 2)?)?;
                let role = match (shared, flags, kind.as_str()) {
                    (true, 0x1a, STRING) if n == 0 => 0,
                    (true, 0x4a, t) if t == class.descriptor => 1,
                    (true, 0x1a, OBJECT) => 2,
                    (false, 0x10, CONTEXT) => 3,
                    (false, 0x10, SET) => 4,
                    (false, 0x10, TABLE) => 5,
                    _ => return Err(Error::Framework),
                };
                if keys[role]
                    .replace(u16::try_from(key).map_err(|_| Bad)?)
                    .is_some()
                {
                    return Err(Bad);
                }
            }
        }
        let [
            Some(label),
            Some(instance),
            Some(lock),
            Some(context),
            Some(set),
            Some(map),
        ] = keys
        else {
            return Err(Bad);
        };
        Ok(Self {
            section: (label, text),
            instance,
            lock,
            context,
            set,
            map,
        })
    }
}

impl Cursor<'_> {
    pub(super) fn new_object(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        kind: &str,
    ) -> Result<(u8, u16, u16)> {
        let dst = self.local(0x22)?;
        let ty = self.next()?;
        if symbols.ty(usize::from(ty))? != kind {
            return Err(Bad);
        }
        self.ops
            .push(Op::Startup(StartupOp::Allocate { dst, kind: ty }));
        let constructor = self.invoke(0x70, &[dst])?;
        import(symbols, constructor, kind, "<init>", "()V")?;
        Ok((dst, ty, constructor))
    }
    pub(super) fn shared_lock(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        field: u16,
    ) -> Result<(u16, u16)> {
        let (dst, ty, constructor) = self.new_object(symbols, OBJECT)?;
        self.store_shared(dst, field)?;
        if self.next()? != 0xe {
            return Err(Bad);
        }
        self.ops.push(Op::Return(None));
        Ok((ty, constructor))
    }
    pub(super) fn store_shared(&mut self, src: u8, field: u16) -> Result<()> {
        if self.take(0x69)? != src || self.next()? != field {
            return Err(Bad);
        }
        self.ops.push(Op::Startup(StartupOp::Store {
            src,
            field,
            opcode: 0x69,
        }));
        Ok(())
    }
    fn store_member(&mut self, register: u8, field: u16) -> Result<()> {
        if self.take(0x5b)? != register | (self.this << 4) || self.next()? != field {
            return Err(Bad);
        }
        self.ops.push(Op::ProviderField {
            register,
            field,
            store: true,
        });
        Ok(())
    }
    pub(super) fn initializer_members(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        layout: &Layout,
        application: u16,
        object_init: u16,
    ) -> Result<[(u16, u16, u16); 2]> {
        if self.invoke(0x70, &[self.this])? != object_init
            || self.invoke(0x6e, &[self.this + 1])? != application
        {
            return Err(Bad);
        }
        let context = self.result()?;
        self.store_member(context, layout.context)?;
        let mut members = [(0, 0, 0); 2];
        for (index, (class, field)) in [(HASH_SET, layout.set), (MAP, layout.map)]
            .into_iter()
            .enumerate()
        {
            let (dst, ty, id) = self.new_object(symbols, class)?;
            self.store_member(dst, field)?;
            members[index] = (ty, id, field);
        }
        if self.next()? != 0xe {
            return Err(Bad);
        }
        self.ops.push(Op::Return(None));
        Ok(members)
    }
}
