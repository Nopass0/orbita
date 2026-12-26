//! Instruction decoder with register bounds and exact branch destinations.
//! No bytecode offset, memory address or host method is resolved at runtime.
use super::*;
use Error::Dex as Bad;
use alloc::vec;

pub(super) struct Compiler<'a> {
    pub owner: usize,
    pub listeners: &'a alloc::collections::BTreeMap<usize, listeners::Definition>,
    pub method: usize,
    pub client: Option<usize>,
    pub client_init: Option<usize>,
    pub launcher: usize,
    pub file_callback: bool,
    pub screens: &'a alloc::collections::BTreeMap<usize, usize>,
    pub methods: &'a [Ref],
    pub field_owners: &'a [usize],
    pub words: &'a [u8],
    pub registers: u8,
    pub outs: u8,
    pub types: &'a [&'a str],
    pub targets: &'a [Target],
    pub fields: &'a [Field],
    pub strings: &'a [String],
    pub returns: bool,
}
impl Compiler<'_> {
    fn reg(&self, n: u16) -> Result<u8> {
        if n >= u16::from(self.registers) {
            return Err(Bad);
        }
        Ok(n as u8)
    }

    pub fn compile(self, guard: Option<read::io::Pending>) -> Result<(Vec<Op>, Option<Guard>)> {
        let count = self.words.len() / 2;
        let mut starts = vec![u16::MAX; count];
        let mut ops = Vec::new();
        let mut p = 0;
        let mut has_result = false;
        while p < count {
            let base = p;
            starts[p] = ops.len() as u16;
            let mut take = || -> Result<u16> {
                let b = self.words.get(p * 2..p * 2 + 2).ok_or(Bad)?;
                p += 1;
                Ok(u16::from_le_bytes([b[0], b[1]]))
            };
            let word = take()?;
            let code = word as u8;
            let high = word >> 8;
            let x = || self.reg(high & 15);
            let y = || self.reg(high >> 4);
            let a = || self.reg(high);
            let dest = |delta: i32| -> Result<u16> {
                let target = (base as i32).checked_add(delta).ok_or(Bad)?;
                if !(0..count as i32).contains(&target) {
                    return Err(Bad);
                }
                Ok(target as u16)
            };
            let previous = core::mem::take(&mut has_result);
            let op = match code {
                0x00 if high == 0 => Op::Nop,
                0x01 | 0x07 => Op::Move(x()?, y()?),
                0x02 | 0x08 => Op::Move(a()?, self.reg(take()?)?),
                0x03 | 0x09 if high == 0 => Op::Move(self.reg(take()?)?, self.reg(take()?)?),
                0x0a | 0x0c if previous => Op::Result(a()?),
                0x0d if guard.is_some_and(|g| g.handler == base) => Op::DiscardException(a()?),
                0x0e if high == 0 && !self.returns => Op::Return(None),
                0x0f | 0x11 if self.returns => Op::Return(Some(a()?)),
                0x12 => Op::Const(x()?, i32::from((word as i16) >> 12)),
                0x13 => Op::Const(a()?, i32::from(take()? as i16)),
                0x14 => Op::Const(a()?, i32::from(take()?) | (i32::from(take()?) << 16)),
                0x15 => Op::Const(a()?, i32::from(take()?) << 16),
                0x1a => {
                    let name = take()?;
                    let text = self.strings.get(usize::from(name)).ok_or(Bad)?;
                    if text.len() > 512 || text.chars().any(|c| c.is_control() && c != '\n') {
                        return Err(Error::Limit);
                    }
                    Op::Label(a()?, name)
                }
                0x1c => {
                    let target = usize::from(take()?);
                    if self.types.get(target).copied() == Some(power::MANAGER) {
                        Op::BatteryClass(a()?)
                    } else if self.types.get(target).copied() == Some(network::MANAGER) {
                        Op::ConnectivityClass(a()?)
                    } else if self.types.get(target).copied() == Some(download::MANAGER) {
                        Op::DownloadClass(a()?)
                    } else {
                        let screen = self.screens.get(&target).ok_or(Error::Framework)?;
                        Op::Class(a()?, *screen)
                    }
                }
                0x1f => {
                    let target = *self.types.get(usize::from(take()?)).ok_or(Bad)?;
                    if matches!(
                        target,
                        "Landroid/text/ClipboardManager;" | "Landroid/content/ClipboardManager;"
                    ) {
                        Op::ClipboardCast(a()?)
                    } else if matches!(target, STRING | CHAR_SEQUENCE) {
                        Op::StringCast(a()?)
                    } else if target == power::MANAGER {
                        Op::BatteryCast(a()?)
                    } else if target == network::MANAGER {
                        Op::ConnectivityCast(a()?)
                    } else if target == download::MANAGER {
                        Op::DownloadCast(a()?)
                    } else if target == catalog::INFO {
                        Op::PackageCast(a()?)
                    } else if target == camera::BITMAP {
                        Op::BitmapCast(a()?)
                    } else {
                        Op::Cast(
                            a()?,
                            if target == VIEW {
                                None
                            } else {
                                Some(Node::from_class(target)?)
                            },
                        )
                    }
                }
                0x22 => {
                    let index = usize::from(take()?);
                    let ty = *self.types.get(index).ok_or(Bad)?;
                    if let Some(handler) = self.listeners.get(&index) {
                        if handler.owner != self.owner {
                            return Err(Error::Framework);
                        }
                        Op::NewListener(a()?, handler.init.ok_or(Bad)?)
                    } else if self.client == Some(index) && self.owner == self.launcher {
                        Op::NewClient(a()?)
                    } else if ty == collections::ARRAY {
                        Op::NewGroup(a()?, GroupKind::List)
                    } else if ty == collections::ATOMIC {
                        Op::NewGroup(a()?, GroupKind::Atomic)
                    } else if ty == STRING {
                        Op::NewString(a()?)
                    } else if ty == files::FILE {
                        Op::NewPrivate(a()?, Flavor::File)
                    } else if ty == files::INPUT {
                        Op::NewPrivate(a()?, Flavor::Input)
                    } else if ty == files::OUTPUT {
                        Op::NewPrivate(a()?, Flavor::Output)
                    } else if ty == power::FILTER {
                        Op::NewFilter(a()?)
                    } else if ty == download::REQUEST {
                        Op::NewDownload(a()?)
                    } else if ty == spans::TEXT_CLASS {
                        Op::NewStyled(a()?)
                    } else if ty == spans::COLOR_CLASS {
                        Op::NewColorSpan(a()?)
                    } else if ty == intents::bundle::CLASS {
                        Op::NewBundle(a()?)
                    } else if ty == intents::INTENT {
                        Op::NewIntent(a()?)
                    } else if ty == strings::BUILDER {
                        Op::NewBuilder(a()?)
                    } else if ty == LINEAR_PARAMS {
                        Op::NewLayout(a()?)
                    } else if ty == ADAPTER {
                        Op::NewAdapter(a()?)
                    } else {
                        let class = Node::from_class(ty)?;
                        if matches!(
                            class,
                            Node::Compound
                                | Node::List
                                | Node::Grid
                                | Node::Auto
                                | Node::Spinner
                                | Node::Progress
                                | Node::Radio
                                | Node::RadioGroup
                                | Node::ToggleButton
                        ) {
                            return Err(Error::Framework);
                        }
                        Op::New(a()?, class)
                    }
                }
                0x21 => Op::ArrayLength(x()?, y()?),
                0x23 => {
                    let ty = self.types.get(usize::from(take()?)).copied();
                    match ty {
                        Some("[B") => Op::NewBytes(x()?, y()?),
                        Some("[Ljava/lang/Object;") => Op::NewArray(x()?, y()?),
                        Some("[Landroid/net/Uri;") if self.file_callback => {
                            Op::NewArray(x()?, y()?)
                        }
                        _ => return Err(Error::Framework),
                    }
                }
                0x44 => {
                    let pair = take()?;
                    Op::GetInt(a()?, self.reg(pair & 255)?, self.reg(pair >> 8)?)
                }
                0x46 => {
                    let pair = take()?;
                    Op::GetObject(a()?, self.reg(pair & 255)?, self.reg(pair >> 8)?)
                }
                0x48 | 0x4f => {
                    let pair = take()?;
                    let array = self.reg(pair & 255)?;
                    let index = self.reg(pair >> 8)?;
                    if code == 0x48 {
                        Op::GetByte(a()?, array, index)
                    } else {
                        Op::PutByte(a()?, array, index)
                    }
                }
                0x4d => {
                    let pair = take()?;
                    Op::PutObject(a()?, self.reg(pair & 255)?, self.reg(pair >> 8)?)
                }
                0x60 | 0x62 | 0x63 => {
                    let field = self.fields.get(usize::from(take()?)).ok_or(Bad)?;
                    match (code, field) {
                        (0x60, Field::Static(n)) => Op::Const(a()?, *n),
                        (0x63, Field::StaticBoolean(n)) => Op::Const(a()?, i32::from(*n)),
                        (0x62, Field::Strings(Some(slot))) => Op::StaticArray(a()?, *slot),
                        (0x62, Field::Literal(index)) => Op::Label(a()?, *index),
                        (0x62, Field::Device(field)) => Op::Device(a()?, *field),
                        (0x62, Field::Utf8) => Op::Utf8(a()?),
                        (0x62, Field::Label(s)) => Op::Platform(a()?, s),
                        _ => return Err(Bad),
                    }
                }
                0x28 => Op::Goto(dest(i32::from(high as i8))?),
                0x29 if high == 0 => Op::Goto(dest(i32::from(take()? as i16))?),
                0x2a if high == 0 => {
                    Op::Goto(dest(i32::from(take()?) | (i32::from(take()?) << 16))?)
                }
                0x32..=0x37 => Op::If {
                    condition: code - 0x32,
                    left: x()?,
                    right: Some(y()?),
                    target: dest(i32::from(take()? as i16))?,
                },
                0x38..=0x3d => Op::If {
                    condition: code - 0x38,
                    left: a()?,
                    right: None,
                    target: dest(i32::from(take()? as i16))?,
                },
                0x52 | 0x54 | 0x55 | 0x59 | 0x5b | 0x5c => {
                    let field = take()?;
                    let ty = self.fields.get(usize::from(field)).ok_or(Bad)?;
                    if let Field::Configuration(member) = *ty {
                        // Reject writes and wrong-width or object accesses.
                        if code != member.opcode() {
                            return Err(Bad);
                        }
                        Op::DisplayRead {
                            dst: x()?,
                            actor: y()?,
                            member,
                        }
                    } else if let Field::Package(member) = *ty {
                        // iget and iget-object are the only valid forms.
                        if code != if member == Member::Code { 0x52 } else { 0x54 } {
                            return Err(Bad);
                        }
                        Op::PackageRead {
                            dst: x()?,
                            actor: y()?,
                            member,
                        }
                    } else {
                        let owner = self.field_owners.get(usize::from(field)).ok_or(Bad)?;
                        let client_callback = *ty == Field::WebCallback
                            && self.file_callback
                            && self.client == Some(self.owner)
                            && *owner == self.launcher;
                        let listener = self.listeners.get(&self.owner);
                        let captured_screen = listener
                            .is_some_and(|h| h.owner == *owner && h.click == Some(self.method))
                            && matches!(ty, Field::String | Field::View | Field::Int);
                        if (*owner != self.owner && !client_callback && !captured_screen)
                            || (*ty == Field::WebCallback && !self.file_callback)
                            || matches!(
                                ty,
                                Field::Static(_)
                                    | Field::StaticBoolean(_)
                                    | Field::Utf8
                                    | Field::Device(_)
                                    | Field::Label(_)
                                    | Field::Literal(_)
                                    | Field::Strings(_)
                            )
                            || matches!(code, 0x54 | 0x5b) == (*ty == Field::Int)
                        {
                            return Err(Bad);
                        }
                        if let Some(handler) = listener
                            && !captured_screen
                            && handler.click == Some(self.method)
                        {
                            if code >= 0x59 {
                                return Err(Bad);
                            }
                            Op::ReadListener {
                                dst: x()?,
                                actor: y()?,
                                field,
                                init: handler.init.ok_or(Bad)?,
                            }
                        } else {
                            Op::Field {
                                store: code >= 0x59,
                                register: x()?,
                                actor: y()?,
                                field,
                            }
                        }
                    }
                }
                0x24 | 0x25 | 0x6e..=0x72 | 0x74..=0x78 => {
                    let array = matches!(code, 0x24 | 0x25);
                    let range = code == 0x25 || code >= 0x74;
                    let argc = if range { high as u8 } else { (high >> 4) as u8 };
                    let method = take()?;
                    let packed = take()?;
                    let info = if array {
                        let call = match self.types.get(usize::from(method)).copied() {
                            Some("[Ljava/lang/Object;") => Call::FilledArray,
                            Some(STRING_ARRAY) if argc == 1 => Call::Camera(CameraOp::Names),
                            _ => return Err(Error::Framework),
                        };
                        Target {
                            call,
                            is_static: true,
                            argc,
                            returns: true,
                        }
                    } else {
                        let m = self.methods.get(usize::from(method)).ok_or(Bad)?;
                        let target = *self.targets.get(usize::from(method)).ok_or(Bad)?;
                        if let Some(handler) = self.listeners.get(&m.class)
                            && (self.owner != handler.owner
                                || !matches!(code, 0x70 | 0x76)
                                || !matches!(target.call, Call::ListenerInit(_)))
                        {
                            return Err(Error::Framework);
                        }
                        let owning_callback =
                            self.listeners.get(&self.owner).is_some_and(|h| {
                                h.owner == m.class && h.click == Some(self.method)
                            }) && matches!(target.call, Call::Local(_));
                        if m.class != self.owner
                            && self.screens.contains_key(&m.class)
                            && !owning_callback
                        {
                            // Enter other Activity classes only through a checked explicit Intent.
                            return Err(Error::Framework);
                        }
                        if self.client == Some(m.class)
                            && (self.owner != self.launcher
                                || self.client_init != Some(usize::from(method))
                                || !matches!(code, 0x70 | 0x76))
                        {
                            return Err(Error::Framework);
                        }
                        target
                    };
                    if (info.call == Call::Web(WebCall::Denied) && !self.file_callback)
                        || (info.call == Call::Web(WebCall::ClientInit)
                            && self.client != Some(self.owner))
                    {
                        return Err(Error::Framework);
                    }
                    if matches!(info.call, Call::Group(op) if op.constructor() != matches!(code, 0x70 | 0x76))
                    {
                        return Err(Bad);
                    }
                    if info.call == Call::Initializer
                        || (info.call == Call::AppInit && !matches!(code, 0x70 | 0x76))
                        || (info.call == Call::AppCreate && !matches!(code, 0x6f | 0x75))
                        || (info.call == Call::BaseConfiguration && !matches!(code, 0x6f | 0x75))
                        || argc > 5
                        || argc != info.argc
                        || (!array && argc > self.outs)
                        || info.is_static != (array || matches!(code, 0x71 | 0x77))
                    {
                        return Err(Bad);
                    }
                    let mut args = [0; 5];
                    for (i, arg) in args.iter_mut().take(usize::from(argc)).enumerate() {
                        let index = if range {
                            packed.checked_add(i as u16).ok_or(Bad)?
                        } else if i == 4 {
                            high & 15
                        } else {
                            (packed >> (4 * i)) & 15
                        };
                        *arg = self.reg(index)?;
                    }
                    has_result = info.returns;
                    Op::Invoke {
                        target: info.call,
                        argc,
                        args,
                    }
                }
                0x7b => Op::Neg(x()?, y()?),
                0x82 => Op::ToFloat(x()?, y()?),
                0x87 => Op::FloatToInt(x()?, y()?),
                0x8d => Op::ToByte(x()?, y()?),
                0x90..=0x9a | 0xa6..=0xa9 => {
                    let pair = take()?;
                    Op::Math {
                        operation: code - 0x90,
                        dst: a()?,
                        left: self.reg(pair & 255)?,
                        right: self.reg(pair >> 8)?,
                    }
                }
                0xb0..=0xba | 0xc6..=0xc9 => Op::Math {
                    operation: code - 0xb0,
                    dst: x()?,
                    left: x()?,
                    right: y()?,
                },
                0xd0..=0xd7 => Op::Literal {
                    operation: code - 0xd0,
                    dst: x()?,
                    left: y()?,
                    right: i32::from(take()? as i16),
                },
                0xd8..=0xe2 => {
                    let pair = take()?;
                    Op::Literal {
                        operation: code - 0xd8,
                        dst: a()?,
                        left: self.reg(pair & 255)?,
                        right: i32::from((pair >> 8) as i8),
                    }
                }
                _ => return Err(Error::Opcode),
            };
            ops.push(op);
        }
        for op in &mut ops {
            if let Op::Goto(to) | Op::If { target: to, .. } = op {
                *to = starts[usize::from(*to)];
                if *to == u16::MAX {
                    return Err(Bad);
                }
            }
        }
        let guard = guard.map(|g| g.resolve(&starts, &ops)).transpose()?;
        Ok((ops, guard))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(code: &[u16]) -> Result<Vec<Op>> {
        with_fields(code, &[])
    }

    fn with_fields(code: &[u16], fields: &[Field]) -> Result<Vec<Op>> {
        let bytes = code
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>();
        Compiler {
            owner: 0,
            listeners: &Default::default(),
            method: 0,
            client: None,
            client_init: None,
            launcher: 0,
            file_callback: false,
            screens: &Default::default(),
            methods: &[],
            field_owners: &[],
            words: &bytes,
            registers: 4,
            outs: 2,
            types: &[],
            targets: &[],
            fields,
            strings: &[],
            returns: false,
        }
        .compile(None)
        .map(|(ops, _)| ops)
    }

    #[test]
    fn display_attributes_reject_writes_static_reads_and_mismatched_opcodes() {
        let density = Field::Configuration(Attribute::Density);
        let locale = Field::Configuration(Attribute::Locale);
        let fields = [density, locale];
        let read = |op, field| with_fields(&[op, field, 0x0e], &fields);
        assert!(matches!(
            read(0x1052, 0).unwrap()[0],
            Op::DisplayRead {
                dst: 0,
                actor: 1,
                member: Attribute::Density
            }
        ));
        assert!(matches!(
            read(0x1054, 1).unwrap()[0],
            Op::DisplayRead {
                member: Attribute::Locale,
                ..
            }
        ));
        for (opcode, field) in [
            (0x1052, 1),
            (0x1054, 0),
            (0x1055, 0),
            (0x1059, 0),
            (0x105b, 1),
            (0x0060, 0),
            (0x0062, 1),
            (0x1052, 2),
        ] {
            assert!(read(opcode, field).is_err());
        }
    }

    #[test]
    fn branch_offsets_are_words_not_bytes_or_instruction_indices() {
        assert!(matches!(
            read(&[0x0328, 0x13, 0x20, 0x0e]).unwrap()[0],
            Op::Goto(2)
        ));
        for input in [
            &[0x0228, 0x13, 0x20, 0xe][..],
            &[0xff28],
            &[0x7f28],
            &[0x0213],
            &[0x0412],
            &[0x1a, 0],
            &[0x1c, 0],
            &[0x6e, 1, 0],
            &[0x0c],
        ] {
            assert!(read(input).is_err(), "{input:?}");
        }
    }
}
