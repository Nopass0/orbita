//! Local calls require an accessible declaration in the same DEX.
//! Secondary references are provisional until bound to the signed catalog.
//! Platform imports bind by owner, prototype and opcode.
use super::*;
use Dispatch::*;

impl Cursor<'_, '_> {
    pub(super) fn class(&mut self, ty: u16) -> Result<&DexClass> {
        if !self.classes.contains_key(&ty) {
            let name = self.unit.class(usize::from(ty))?;
            let class = self.index.class(name)?.ok_or(Bad)?;
            if class.file != 1
                || class.descriptor != name
                || !matches!(class.access, 0 | 1 | 0x11 | 0x1011 | 0x601)
                || (class.access & 1 == 0
                    && name.rsplit_once('/').map(|x| x.0)
                        != self.callback.rsplit_once('/').map(|x| x.0))
            {
                return Err(Bad);
            }
            self.names.owners.insert(ty, name.into());
            self.classes.insert(ty, class);
        }
        self.classes.get(&ty).ok_or(Bad)
    }
    fn declaration(
        &mut self,
        target: Target,
        name: &str,
        descriptor: &str,
        opcode: u8,
    ) -> Result<()> {
        let class = self.unit.class(usize::from(target.owner))?;
        match target.kind {
            Platform(owner, member)
                if owner == class
                    && name == member
                    && self.index.find(owner).is_none()
                    && match opcode {
                        0x6f => owner == APPLICATION && name == "onCreate",
                        0x70 => name == "<init>",
                        0x71 => {
                            owner == CLOCK
                                || (owner == SYSTEM
                                    && member == "currentTimeMillis"
                                    && descriptor == "()J")
                                || (owner == PLATFORM_LOG
                                    && member == "d"
                                    && descriptor == "(Ljava/lang/String;Ljava/lang/String;)I")
                        }
                        0x6e => name != "<init>",
                        _ => false,
                    } =>
            {
                return Ok(());
            }
            Inherited(member) if class == self.callback && opcode == 0x6e && member == name => {
                return Ok(());
            }
            ExternalTask(ty)
                if opcode == 0x70
                    && ty == target.owner
                    && name == "<init>"
                    && descriptor == "(Ljava/lang/String;)V"
                    && self.index.find(class).is_none() =>
            {
                return Ok(());
            }
            ExternalPost(ty)
                if opcode == 0x6e
                    && ty == target.owner
                    && valid_identifier(name)
                    && descriptor == "(Ljava/lang/Runnable;)Z"
                    && self.index.find(class).is_none() =>
            {
                return Ok(());
            }
            ExternalFactory(ty)
                if target.owner == ty
                    && opcode == 0x71
                    && valid_identifier(name)
                    && descriptor.strip_prefix("(Ljava/lang/String;Ljava/util/Locale;)")
                        == Some(class)
                    && self.index.find(class).is_none() =>
            {
                return Ok(());
            }
            ExternalFormat(ty)
                if target.owner == ty
                    && opcode == 0x6e
                    && valid_identifier(name)
                    && descriptor == "(J)Ljava/lang/String;"
                    && self.index.find(class).is_none() =>
            {
                return Ok(());
            }
            ExternalFormat(_) | ExternalFactory(_) | ExternalTask(_) | ExternalPost(_)
            | Platform(..) | Inherited(..) => return Err(Bad),
            _ => {}
        }
        let same_package =
            class.rsplit_once('/').map(|x| x.0) == self.callback.rsplit_once('/').map(|x| x.0);
        let record = self.class(target.owner)?;
        let method = record.method(name, descriptor).ok_or(Bad)?;
        if method.id != target.method {
            return Err(Bad);
        }
        match target.kind {
            Static
                if opcode == 0x71
                    && valid_identifier(name)
                    && method.direct
                    && matches!(method.access, 9 | 0x20009)
                    && method.code_offset.is_some() =>
            {
                Ok(())
            }
            Native
                if opcode == 0x71
                    && valid_identifier(name)
                    && method.direct
                    && method.access == 0x109
                    && method.code_offset.is_none() =>
            {
                Ok(())
            }
            Construct(ty)
                if opcode == 0x70
                    && ty == target.owner
                    && name == "<init>"
                    && method.direct
                    && method.code_offset.is_some()
                    && (method.access == 0x10001 || (method.access == 0x10000 && same_package)) =>
            {
                Ok(())
            }
            Virtual(ty)
                if opcode == 0x6e
                    && ty == target.owner
                    && valid_identifier(name)
                    && !method.direct
                    && matches!(method.access, 1 | 0x11)
                    && method.code_offset.is_some() =>
            {
                Ok(())
            }
            Interface(ty)
                if opcode == 0x72
                    && ty == target.owner
                    && valid_identifier(name)
                    && !method.direct
                    && record.access == 0x601
                    && method.access == 0x401
                    && method.code_offset.is_none() =>
            {
                Ok(())
            }
            _ => Err(Bad),
        }
    }
    pub(super) fn invoke(
        &mut self,
        opcode: u8,
        kind: Dispatch,
        operands: &[Operand],
        descriptor: &str,
    ) -> Result<Target> {
        if operands.len() > 3 || self.take(opcode)? != ((operands.len() as u8) << 4) {
            return Err(Bad);
        }
        let method = self.word()?;
        let mut packed = self.word()?;
        let mut args = [0; 5];
        for (slot, &value) in args.iter_mut().zip(operands) {
            *slot = (packed & 15) as u8;
            self.check(*slot, value)?;
            packed >>= 4;
        }
        if packed != 0 {
            return Err(Bad);
        }
        let at = self.symbols.methods.at(usize::from(method))?;
        let owner = self.unit.d.u16(at)? as u16;
        let (name, proto) = self.symbols.signature(at)?;
        if proto.descriptor != descriptor {
            return Err(Bad);
        }
        let target = Target {
            kind,
            owner,
            method,
        };
        self.declaration(target, &name, descriptor, opcode)?;
        if self
            .names
            .imports
            .insert(method, target)
            .is_some_and(|old| old != target)
        {
            return Err(Bad);
        }
        self.ops.push(Op::Invoke {
            target: Call::Local(usize::from(method)),
            argc: operands.len() as u8,
            args,
        });
        Ok(target)
    }
    pub(super) fn platform(
        &mut self,
        owner: &'static str,
        name: &'static str,
        operands: &[Operand],
        desc: &str,
    ) -> Result<Target> {
        let opcode = match (owner, name) {
            (APPLICATION, "onCreate") => 0x6f,
            (_, "<init>") => 0x70,
            (CLOCK, _) | (PLATFORM_LOG, "d") | (SYSTEM, "currentTimeMillis") => 0x71,
            _ => 0x6e,
        };
        self.invoke(opcode, Platform(owner, name), operands, desc)
    }
    pub(super) fn new_platform(&mut self, owner: &'static str) -> Result<Operand> {
        let (value, ty) = self.allocate()?;
        if self.unit.class(usize::from(ty))? != owner {
            return Err(Bad);
        }
        Ok(value)
    }
    pub(super) fn field(&mut self, id: u16, class: &str, kind: &str, access: usize) -> Result<()> {
        let d = &self.unit.d;
        let row = self.fields.at(usize::from(id))?;
        let ty = d.u16(row)?;
        if self.unit.class(ty)? != class
            || self.unit.class(d.u16(row + 2)?)? != kind
            || !valid_identifier(&self.symbols.symbol(d.word(row + 4)?)?)
        {
            return Err(Bad);
        }
        let location = self.index.find(class).ok_or(Bad)?.offset(d)?;
        if d.word(location)? != ty || d.word(location + 28)? != 0 {
            return Err(Bad);
        }
        let mut pos = d.word(location + 24)?;
        let count = d.leb(&mut pos)?;
        for _ in 0..3 {
            d.leb(&mut pos)?;
        }
        if count != self.class(ty as u16)?.static_fields || count > 64 {
            return Err(Bad);
        }
        let mut at = 0;
        for n in 0..count {
            at = next_id(d, &mut pos, at, n)?;
            let flags = d.leb(&mut pos)?;
            if at == usize::from(id) {
                return (flags == access).then_some(()).ok_or(Bad);
            }
        }
        Err(Bad)
    }
    pub(super) fn imported_field(
        &mut self,
        id: u16,
        class: &str,
        member: &str,
        ty: &str,
    ) -> Result<()> {
        let d = &self.unit.d;
        let row = self.fields.at(usize::from(id))?;
        if self.unit.class(d.u16(row)?)? != class
            || self.index.find(class).is_some()
            || self.unit.class(d.u16(row + 2)?)? != ty
            || self.symbols.symbol(d.word(row + 4)?)? != member
        {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn store(
        &mut self,
        value: Operand,
        opcode: u8,
        kind: &str,
        access: usize,
    ) -> Result<u16> {
        let src = self.take(opcode)?;
        self.check(src, value)?;
        let field = self.word()?;
        self.field(field, self.callback, kind, access)?;
        self.ops
            .push(Op::Startup(StartupOp::Store { src, field, opcode }));
        Ok(field)
    }
    pub(super) fn read(&mut self, opcode: u8) -> Result<(Operand, u16)> {
        let dst = self.take(opcode)?;
        let field = self.word()?;
        self.ops
            .push(Op::Startup(StartupOp::ReadStatic { dst, field, opcode }));
        Ok((self.write(dst)?, field))
    }
    pub(super) fn read_known(&mut self, opcode: u8, expected: u16) -> Result<Operand> {
        let (v, id) = self.read(opcode)?;
        if id != expected {
            return Err(Bad);
        }
        Ok(v)
    }
    pub(super) fn pair(&mut self, low: Operand) -> Result<Operand> {
        let high = self.write(low.reg + 1)?;
        if high.generation != low.generation {
            return Err(Bad);
        }
        Ok(high)
    }
    pub(super) fn member(
        &mut self,
        opcode: u8,
        object: Operand,
        member: &str,
        ty: &str,
    ) -> Result<Operand> {
        let pair = self.take(opcode)?;
        let receiver = pair >> 4;
        let dst = pair & 15;
        self.check(receiver, object)?;
        let field = self.word()?;
        self.imported_field(field, INFO, member, ty)?;
        self.ops.push(Op::Startup(StartupOp::ReadMember {
            dst,
            receiver,
            field,
        }));
        self.write(dst)
    }
}
