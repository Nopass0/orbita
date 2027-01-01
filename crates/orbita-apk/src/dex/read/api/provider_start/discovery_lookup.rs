//! Complete metadata lookup including both DEX try ranges. The primary
//! and cleanup paths must end the same section and rethrow the same cause.
use super::*;
use crate::dex::ClassId;

pub(crate) struct Sites {
    pub section: String,
    pub trace: String,
    pub begin: u16,
    pub end: u16,
    pub component: u16,
    pub package_name: u16,
    pub class_name: u16,
    pub construct: u16,
    pub manager: u16,
    pub info: u16,
    pub metadata: u16,
    pub target: u16,
    pub name: String,
}

fn field(symbols: &mut Symbols<'_, '_>, id: u16) -> Result<()> {
    let d = symbols.d;
    let row = Table::read(d, 80, 8)?.at(usize::from(id))?;
    if symbols.ty(d.u16(row)?)? != INFO
        || symbols.ty(d.u16(row + 2)?)? != BUNDLE
        || symbols.symbol(d.word(row + 4)?)? != "metaData"
    {
        return Err(Bad);
    }
    Ok(())
}

impl Cursor<'_> {
    pub(super) fn end_call(&mut self) -> Result<u16> {
        if self.next()? != 0x71 {
            return Err(Bad);
        }
        let id = self.next()?;
        if self.next()? != 0 {
            return Err(Bad);
        }
        self.ops.push(Op::Invoke {
            target: Call::Local(usize::from(id)),
            argc: 0,
            args: [0; 5],
        });
        Ok(id)
    }
    pub(super) fn catch_register(&mut self) -> Result<u8> {
        let register = self.local(0xd)?;
        self.ops.push(Op::Startup(StartupOp::Catch(register)));
        Ok(register)
    }
    fn context_member(&mut self, field: u16) -> Result<u8> {
        let (dst, id) = self.member(0x54, self.this)?;
        if field != id {
            return Err(Bad);
        }
        Ok(dst)
    }
    fn flags_literal(&mut self) -> Result<u8> {
        let dst = self.local(0x13)?;
        let flags = i32::from(self.next()? as i16);
        if flags != 0x80 {
            return Err(Bad);
        }
        self.ops.push(Op::Const(dst, flags));
        Ok(dst)
    }
}

pub(super) fn read(
    symbols: &mut Symbols<'_, '_>,
    class: &DexClass,
    run: &DexMethod,
    context: u16,
    provider: usize,
    error: &DexClass,
) -> Result<(Method, Sites, [usize; 2])> {
    let d = symbols.d;
    let at = run.code_offset.ok_or(Bad)?;
    let n = run.code_units;
    let registers = d.u16(at)?;
    if !(1..=96).contains(&n)
        || !(4..=16).contains(&registers)
        || d.u16(at + 2)? != 1
        || d.u16(at + 4)? != 3
        || d.u16(at + 6)? != 2
        || d.word(at + 12)? != n
    {
        return Err(Bad);
    }
    let mut c = Cursor {
        words: d.at(at + 16, n * 2)?.as_chunks::<2>().0,
        pc: 0,
        ops: Vec::new(),
        registers,
        outs: 3,
        this: (registers - 1) as u8,
    };
    let mut scope = Scope::default();
    let (label, id) = c.string(symbols, &mut scope)?;
    let section = scope.strings.get(usize::from(id)).ok_or(Bad)?.1.clone();
    if id != 0 || section.encode_utf16().count() > 127 {
        return Err(Bad);
    }
    let begin = c.invoke(0x71, &[label])?;
    let trace = body::owner(symbols, begin)?;
    body::ordinary(symbols, begin, "(Ljava/lang/String;)V")?;
    let item = c.local(0x22)?;
    let component = c.next()?;
    if symbols.ty(usize::from(component))? != COMPONENT {
        return Err(Bad);
    }
    c.ops.push(Op::Startup(StartupOp::Allocate {
        dst: item,
        kind: component,
    }));
    let receiver = c.context_member(context)?;
    if receiver == item {
        return Err(Bad);
    }
    let package_name = c.invoke(0x6e, &[receiver])?;
    import(
        symbols,
        package_name,
        CONTEXT,
        "getPackageName",
        "()Ljava/lang/String;",
    )?;
    let package = c.result()?;
    let ty = c.local(0x1c)?;
    if usize::from(c.next()?) != provider || item == package || [item, package].contains(&ty) {
        return Err(Bad);
    }
    c.ops.push(Op::Class(ty, ClassId::Defined(2)));
    let class_name = c.invoke(0x6e, &[ty])?;
    import(
        symbols,
        class_name,
        CLASS,
        "getName",
        "()Ljava/lang/String;",
    )?;
    let name = c.result()?;
    if [item, package].contains(&name) {
        return Err(Bad);
    }
    let construct = c.invoke(0x70, &[item, package, name])?;
    import(
        symbols,
        construct,
        COMPONENT,
        "<init>",
        "(Ljava/lang/String;Ljava/lang/String;)V",
    )?;
    let receiver = c.context_member(context)?;
    if receiver == item {
        return Err(Bad);
    }
    let manager = c.invoke(0x6e, &[receiver])?;
    import(
        symbols,
        manager,
        CONTEXT,
        "getPackageManager",
        "()Landroid/content/pm/PackageManager;",
    )?;
    let pm = c.result()?;
    let flags = c.flags_literal()?;
    if pm == item || [pm, item].contains(&flags) {
        return Err(Bad);
    }
    let info = c.invoke(0x6e, &[pm, item, flags])?;
    import(
        symbols,
        info,
        PM,
        "getProviderInfo",
        "(Landroid/content/ComponentName;I)Landroid/content/pm/ProviderInfo;",
    )?;
    let row = c.result()?;
    let (bundle, metadata) = c.member(0x54, row)?;
    field(symbols, metadata)?;
    let target = c.invoke(0x6e, &[c.this, bundle])?;
    let called = declared(class, target, &[0, 1, 0x10, 0x11])?;
    if called.direct
        || called.signature != "(Landroid/os/Bundle;)V"
        || body::owner(symbols, target)? != class.descriptor
    {
        return Err(Bad);
    }
    let limit = c.pc;
    let end = c.end_call()?;
    if body::owner(symbols, end)? != trace {
        return Err(Bad);
    }
    body::ordinary(symbols, end, "()V")?;
    if c.next()? != 0 || c.next()? != 0xe {
        return Err(Bad);
    }
    c.ops.extend([Op::Nop, Op::Return(None)]);
    let cleanup = c.pc;
    let generic = c.ops.len();
    let exception = c.catch_register()?;
    let jump = c.short_jump()?;
    let typed = c.pc;
    let special = c.ops.len();
    let missing = c.catch_register()?;
    if missing != exception {
        return Err(Bad);
    }
    let second = c.pc;
    let wrapper = c.local(0x22)?;
    let kind = c.next()?;
    if wrapper == exception || symbols.ty(usize::from(kind))? != error.descriptor {
        return Err(Bad);
    }
    c.ops
        .push(Op::Startup(StartupOp::Allocate { dst: wrapper, kind }));
    let init = c.invoke(0x70, &[wrapper, exception])?;
    import(
        symbols,
        init,
        &error.descriptor,
        "<init>",
        "(Ljava/lang/Throwable;)V",
    )?;
    declared(error, init, &[0x10001])?;
    c.throw(wrapper)?;
    c.target(jump)?;
    let last = c.pc;
    if c.end_call()? != end {
        return Err(Bad);
    }
    c.throw(exception)?;
    let table = at + 16 + n * 2;
    let aligned = table.next_multiple_of(4);
    // Handler 2 starts after the signed catch count, type and both targets.
    let tail = aligned + 16;
    let mut p = tail;
    if d.leb(&mut p)? != 2 || d.at(p, 1)? != [0x7f] {
        return Err(Bad);
    }
    p += 1;
    if symbols.ty(d.leb(&mut p)?)? != MISSING
        || d.leb(&mut p)? != typed
        || d.leb(&mut p)? != cleanup
    {
        return Err(Bad);
    }
    let offset = p - tail;
    if d.leb(&mut p)? != 0 || d.leb(&mut p)? != cleanup {
        return Err(Bad);
    }
    if try_items(d, table, [(0, limit, 1), (second, last, offset)])? != tail {
        return Err(Bad);
    }
    isolated(class, run, p)?;
    let sites = Sites {
        section,
        trace,
        begin,
        end,
        component,
        package_name,
        class_name,
        construct,
        manager,
        info,
        metadata,
        target,
        name: called.name.clone(),
    };
    Ok((c.finish(1)?, sites, [generic, special]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_metadata_flags_cannot_replace_the_receiver() {
        for (word, flags, accepted) in [
            (0x213u16, 0x80u16, true),
            (0x313, 0x80, false),
            (0x213, 0, false),
            (0x213, 0x81, false),
            (0x213, 0xff80, false),
        ] {
            let words = [word.to_le_bytes(), flags.to_le_bytes()];
            let mut c = Cursor {
                words: &words,
                pc: 0,
                ops: Vec::new(),
                registers: 4,
                outs: 3,
                this: 3,
            };
            assert_eq!(c.flags_literal().is_ok(), accepted);
        }
    }
}
