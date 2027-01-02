//! Instruction decoder with register bounds and exact branch destinations.
//! No bytecode offset, memory address or host method is resolved at runtime.
use super::*;
use Error::Dex as Bad;
use alloc::vec;
mod switch;

pub(super) struct Compiler<'a> {
    pub owner: usize,
    pub application: Option<&'a str>,
    pub listeners: &'a alloc::collections::BTreeMap<usize, listeners::Definition>,
    pub instances: &'a alloc::collections::BTreeMap<&'a str, u8>,
    pub method: usize,
    pub client: Option<usize>,
    pub client_init: Option<usize>,
    pub launcher: usize,
    pub file_callback: bool,
    pub screens: &'a alloc::collections::BTreeMap<usize, usize>,
    pub methods: &'a [Ref],
    pub field_owners: &'a [usize],
    pub inherited: Option<read::fields::Access<'a>>,
    pub words: &'a [u8],
    pub registers: u8,
    pub outs: u8,
    pub types: &'a [&'a str],
    pub targets: &'a [Target],
    pub fields: &'a [Field],
    pub strings: &'a [String],
    pub returns: bool,
    pub wide_return: bool,
    pub widths: &'a [Widths],
}
impl Compiler<'_> {
    // A checked constructor target exists only in the DEX that declared
    // this class. A similarly named external type has no such target.
    fn is_custom_view(&self, owner: usize) -> bool {
        self.methods.iter().zip(self.targets).any(|(method, target)| {
            method.class == owner && matches!(target.call, Call::CustomView(ViewCall::Init(_)))
        })
    }

    fn reg(&self, n: u16) -> Result<u8> {
        if n >= u16::from(self.registers) {
            return Err(Bad);
        }
        Ok(n as u8)
    }

    pub fn compile(self, guard: Option<read::io::Pending>) -> Result<(Vec<Op>, Option<Guard>)> {
        self.decode(guard, None, None, false, None)
    }

    // Additional operations require a separate, complete method check by
    // the primary-DEX linker. They are never enabled by the regular loader.
    #[cfg(any(test, feature = "stream-launch"))]
    pub(in crate::dex) fn startup(self, slots: &[u16]) -> Result<(Vec<Op>, Option<Guard>)> {
        if slots.len() != self.methods.len() {
            return Err(Bad);
        }
        self.decode(None, Some(slots), None, false, None)
    }

    pub(super) fn linked(
        mut self,
        guard: Option<read::io::Pending>,
        scope: Option<read::monitor::Pending>,
        literal: &dyn Fn(usize) -> Result<ClassId>,
    ) -> Result<(Vec<Op>, Option<Guard>)> {
        if let Some(region) = &scope {
            // Remove only the proven monitor cleanup. Shortening the code
            // extent also rejects all jumps into the handler.
            self.words = self.words.get(..region.handler * 2).ok_or(Bad)?;
        }
        self.decode(guard, None, scope, false, Some(literal))
    }

    pub(super) fn selector(self) -> Result<(Vec<Op>, Option<Guard>)> {
        self.decode(None, None, None, true, None)
    }

    fn decode(
        self,
        guard: Option<read::io::Pending>,
        startup: Option<&[u16]>,
        scope: Option<read::monitor::Pending>,
        selector: bool,
        linked: Option<&dyn Fn(usize) -> Result<ClassId>>,
    ) -> Result<(Vec<Op>, Option<Guard>)> {
        let _startup = startup.is_some();
        let lookup_target = |id: u16| {
            let index = usize::from(id);
            let slot = match startup {
                Some(slots) => usize::from(*slots.get(index).ok_or(Bad)?),
                None => index,
            };
            self.targets.get(slot).ok_or(Bad)
        };
        let relocated = self.listeners.get(&self.owner).filter(|h| h.relocated);
        let count = self.words.len() / 2;
        let mut starts = vec![u16::MAX; count];
        let mut ops = Vec::new();
        let mut p = 0;
        let mut has_result = None;
        let mut string_arrays = false;
        let mut tables = switch::Tables::default();
        let member = self
            .types
            .get(self.owner)
            .and_then(|name| self.instances.get(name));
        while p < tables.code_end(count) {
            let base = p;
            starts[p] = ops.len() as u16;
            let mut take = || -> Result<u16> {
                let b = self.words.get(p * 2..p * 2 + 2).ok_or(Bad)?;
                p += 1;
                Ok(u16::from_le_bytes([b[0], b[1]]))
            };
            let word = take()?;
            let code = word as u8;
            // Do not inherit the enclosing class privileges of a nested
            // listener. A fragment listener may allocate only the Intent
            // checked below and in its complete method verifier.
            if relocated.is_some_and(|h| h.kind == ListenerKind::Activity || code != 0x22)
                && matches!(code, 0x1c | 0x20 | 0x22..=0x25 | 0x60..=0x6d)
            {
                return Err(Error::Framework);
            }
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
            let long = |value: Long| value.checked(self.registers).map(Op::Long);
            let op = match code {
                0x00 if high == 0 => Op::Nop,
                0x1d | 0x1e if scope.is_some() || _startup => Op::Monitor {
                    enter: code == 0x1d,
                    register: a()?,
                },
                0x01 | 0x07 => Op::Move(x()?, y()?),
                0x02 | 0x08 => Op::Move(a()?, self.reg(take()?)?),
                0x03 | 0x09 if high == 0 => Op::Move(self.reg(take()?)?, self.reg(take()?)?),
                0x04 => long(Long::Move(x()?, y()?))?,
                0x05 => long(Long::Move(a()?, self.reg(take()?)?))?,
                0x06 if high == 0 => long(Long::Move(self.reg(take()?)?, self.reg(take()?)?))?,
                0x0a | 0x0c if matches!(
                    ops.last(), Some(Op::Invoke { target: Call::Install(op), .. })
                    if op.object_result() != (code == 0x0c)
                ) => return Err(Bad),
                0x0c if matches!(
                    ops.last(),
                    Some(Op::Invoke { target: Call::SelectedPosition | Call::SpinnerCount, .. })
                ) => return Err(Bad),
                0x0a | 0x0c if matches!(
                    ops.last(), Some(Op::Invoke { target: Call::Window(op), .. })
                    if (*op == WindowOp::Get) != (code == 0x0c)
                ) => return Err(Bad),
                0x0a if matches!(
                    ops.last(), Some(Op::Invoke { target: Call::GetWindowAttributes, .. })
                ) => return Err(Bad),
                0x0a | 0x0c if matches!(
                    ops.last(), Some(Op::Invoke { target: Call::Regex(op), .. })
                    if op.object() != (code == 0x0c)
                ) => return Err(Bad),
                0x0a | 0x0c if matches!(
                    ops.last(), Some(Op::Invoke { target: Call::Drawing(op), .. })
                    if op.object() != (code == 0x0c)
                ) => return Err(Bad),
                0x0c if matches!(
                    ops.last(), Some(Op::Invoke {
                        target: Call::Camera(CameraOp::Width | CameraOp::Height | CameraOp::Pixel)
                            | Call::CustomView(ViewCall::Width | ViewCall::Height
                                | ViewCall::ParentTouch | ViewCall::Motion(_)), ..
                    })
                ) => return Err(Bad),
                0x0a | 0x0c if matches!(
                    ops.last(), Some(Op::Invoke { target: Call::JavaUri(op), .. })
                    if op.object() != (code == 0x0c)
                ) => return Err(Bad),
                0x0a | 0x0c if matches!(
                    ops.last(), Some(Op::Invoke { target: Call::Sensor(op), .. })
                    if matches!(op, SensorOp::Default | SensorOp::StringType | SensorOp::Name) != (code == 0x0c)
                ) => return Err(Bad),
                0x0a | 0x0c if matches!(
                    ops.last(), Some(Op::Invoke { target: Call::Vector(op), .. })
                    if op.object() != (code == 0x0c)
                ) => return Err(Bad),
                0x0a | 0x0c if matches!(
                    ops.last(), Some(Op::Invoke { target: Call::Decimal(op), .. })
                    if op.object() != (code == 0x0c)
                ) => return Err(Bad),
                0x0a | 0x0c if matches!(
                    ops.last(), Some(Op::Invoke { target: Call::Character(op), .. })
                    if op.object() != (code == 0x0c)
                ) => return Err(Bad),
                0x0a | 0x0c if matches!(ops.last(), Some(Op::Invoke { target:Call::Haptic(op), .. }) if op.object() != (code == 0x0c)) =>
                {
                    return Err(Bad);
                }
                0x0a | 0x0c if matches!(ops.last(), Some(Op::Invoke { target: Call::Civil(op), .. }) if op.object() != (code == 0x0c)) => {
                    return Err(Bad);
                }
                0x0a | 0x0c if matches!(ops.last(), Some(Op::Invoke { target:Call::Looper(op), .. }) if op.object_result() != (code == 0x0c)) =>
                {
                    return Err(Bad);
                }
                0x0a | 0x0c if matches!(
                    ops.last(),
                    Some(Op::Invoke {
                        target: Call::Group(op),
                        ..
                    }) if op.object_result() != (code == 0x0c)
                ) => return Err(Bad),
                0x0a if matches!(
                    ops.last(),
                    Some(
                        Op::Query(_) | Op::OpenWrite(_)
                            | Op::Invoke {
                                target: Call::GetClass
                                    | Call::Integer
                                    | Call::ClassName
                                    | Call::GetClassLoader
                                    | Call::LoadClass
                                    | Call::Strings(StringOp::AppendLong)
                                    | Call::Catalog(
                                        CatalogOp::Manager | CatalogOp::FindPackage | CatalogOp::At
                                    )
                                    | Call::GetPackageName
                                    | Call::Fragment(
                                        FragmentOp::Manager
                                            | FragmentOp::Begin
                                            | FragmentOp::Replace
                                            | FragmentOp::GetArguments
                                            | FragmentOp::HostActivity
                                            | FragmentOp::HostResources
                                            | FragmentOp::Defaults
                                            | FragmentOp::FindPreference
                                            | FragmentOp::FindItem
                                            | FragmentOp::ShowItem
                                    )
                                    | Call::GetInflater
                                    | Call::InflateDetached
                                    | Call::FindDescendant
                                    | Call::Preferences(
                                        Access::Open
                                            | Access::DefaultStore
                                            | Access::DefaultName
                                            | Access::Text
                                            | Access::Edit
                                            | Access::PutText
                                            | Access::PutInt
                                            | Access::PutFlag
                                            | Access::Erase
                                            | Access::Clear
                                    )
                                    | Call::FilledInts
                                    | Call::FilledArray
                                    | Call::FilledStrings
                                    | Call::Camera(CameraOp::Names)
                                    | Call::File(
                                        FileOp::ContextList | FileOp::List | FileOp::ListFiles
                                    )
                                    | Call::Drop(
                                        DropOp::Projection | DropOp::Cursor(CursorOp::Text)
                                    ),
                                ..
                            }
                    )
                ) =>
                {
                    return Err(Bad);
                }
                0x0c if matches!(
                    ops.last(),
                    Some(Op::Invoke {
                        target: Call::Instance(..)
                            | Call::IntegerValue
                            | Call::Catalog(CatalogOp::Size)
                            | Call::Fragment(
                                FragmentOp::Commit
                                    | FragmentOp::ItemId
                                    | FragmentOp::RemovePreference
                            )
                            | Call::DebugLog
                            | Call::ContentEquals
                            | Call::Strings(StringOp::ParseDecimal)
                            | Call::Preferences(Access::Int | Access::Flag | Access::Contains)
                            | Call::File(
                                FileOp::Rename
                                    | FileOp::CanRead
                                    | FileOp::CanWrite
                                    | FileOp::IsHidden
                            )
                            | Call::Drop(DropOp::Cursor(
                                CursorOp::First
                                    | CursorOp::Count
                                    | CursorOp::Column
                                    | CursorOp::Int
                            )),
                        ..
                    })
                ) =>
                {
                    return Err(Bad);
                }
                0x11 if member.is_some() || selector => return Err(Bad),
                0x0a | 0x0c if previous == Some(false) => Op::Result(a()?),
                0x0b if previous == Some(true) => {
                    self.reg(high + 1)?;
                    Op::WideResult(a()?)
                }
                0x0d if guard.is_some_and(|g| g.handler == base) => Op::DiscardException(a()?),
                0x0e if high == 0 && !self.returns => Op::Return(None),
                0x0f | 0x11 if self.returns && !self.wide_return => Op::Return(Some(a()?)),
                0x10 if self.returns && self.wide_return => {
                    self.reg(high + 1)?;
                    Op::WideReturn(a()?)
                }
                0x12 => Op::Const(x()?, i32::from((word as i16) >> 12)),
                0x13 => Op::Const(a()?, i32::from(take()? as i16)),
                0x14 => Op::Const(a()?, i32::from(take()?) | (i32::from(take()?) << 16)),
                0x15 => Op::Const(a()?, i32::from(take()?) << 16),
                0x16 => long(Long::Const(a()?, i64::from(take()? as i16)))?,
                0x17 => {
                    let low = i64::from(take()?);
                    long(Long::Const(a()?, low | (i64::from(take()? as i16) << 16)))?
                }
                0x18 => {
                    let mut bits = 0i64;
                    for shift in [0, 16, 32, 48] {
                        bits |= i64::from(take()?) << shift;
                    }
                    long(Long::Const(a()?, bits))?
                }
                0x19 => long(Long::Const(a()?, i64::from(take()?) << 48))?,
                0x31 => {
                    let pair = take()?;
                    long(Long::Compare(
                        a()?,
                        self.reg(pair & 255)?,
                        self.reg(pair >> 8)?,
                    ))?
                }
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
                    } else if self.types.get(target).copied() == Some(sensors::MANAGER) {
                        Op::SensorClass(a()?)
                    } else if let Some(k) = haptics::kind(self.types.get(target).ok_or(Bad)?) {
                        Op::HapticClass(a()?, k)
                    } else if self.types.get(target).copied() == Some(network::MANAGER) {
                        Op::ConnectivityClass(a()?)
                    } else if self.types.get(target).copied() == Some(download::MANAGER) {
                        Op::DownloadClass(a()?)
                    } else if self.types.get(target).copied() == Some(notifications::MANAGER) {
                        Op::NotificationClass(a()?)
                    } else {
                        let class = match *self.types.get(target).ok_or(Bad)? {
                            STRING => ClassId::String,
                            "Ljava/lang/Class;" => ClassId::Class,
                            "Ljava/lang/Integer;" => ClassId::Integer,
                            APPLICATION => ClassId::FrameworkApplication,
                            name if Some(name) == self.application => ClassId::Application,
                            _ => match self.screens.get(&target) {
                                Some(&screen) => ClassId::Activity(screen),
                                None => linked.ok_or(Error::Framework)?(target)?,
                            },
                        };
                        Op::Class(a()?, class)
                    }
                }
                0x20 => {
                    let interface = take()?;
                    let ty = *self.types.get(usize::from(interface)).ok_or(Bad)?;
                    let dst = x()?;
                    let object = y()?;
                    match LoaderClass::resolve(ty) {
                        Some(class) => Op::LoaderTest { dst, object, class },
                        #[cfg(any(test, feature = "stream-launch"))]
                        None if _startup => Op::Startup(StartupOp::Implements {
                            dst,
                            object,
                            interface,
                        }),
                        None => return Err(Error::Framework),
                    }
                }
                #[cfg(any(test, feature = "stream-launch"))]
                0x67..=0x6a if _startup => {
                    let src = a()?;
                    if code == 0x68 {
                        self.reg(high + 1)?;
                    }
                    Op::Startup(StartupOp::Store {
                        src,
                        field: take()?,
                        opcode: code,
                    })
                }
                #[cfg(any(test, feature = "stream-launch"))]
                // A two-register Set call uses the standard resolver below.
                // A factory interface getter still has exactly one receiver.
                0x72 | 0x78 if _startup && !(code == 0x72 && high == 0x20) => {
                    if self.outs < 1 || high != if code == 0x72 { 0x10 } else { 1 } {
                        return Err(Bad);
                    }
                    let method = take()?;
                    self.methods.get(usize::from(method)).ok_or(Bad)?;
                    let object = self.reg(take()?)?;
                    if code == 0x72 && object >= 16 {
                        return Err(Bad);
                    }
                    has_result = Some(false);
                    Op::Startup(StartupOp::Getter { object, method })
                }
                0x1f => {
                    let index = take()?;
                    let target = *self.types.get(usize::from(index)).ok_or(Bad)?;
                    if matches!(
                        target,
                        "Landroid/text/ClipboardManager;" | "Landroid/content/ClipboardManager;"
                    ) {
                        Op::ClipboardCast(a()?)
                    } else if matches!(target, STRING | CHAR_SEQUENCE) {
                        Op::StringCast(a()?)
                    } else if !_startup && target == "[F" {
                        Op::FloatArrayCast(a()?)
                    } else if !_startup && target == STRING_ARRAY {
                        Op::StringArrayCast(a()?)
                    } else if !_startup && target == collections::LINKED_MAP {
                        Op::GroupCast(a()?, GroupKind::LinkedHashMap)
                    } else if !_startup && matches!(target, collections::MAP | collections::HASH_MAP) {
                        Op::GroupCast(a()?, GroupKind::HashMap)
                    } else if !_startup && target == collections::LINKED_SET {
                        Op::GroupCast(a()?, GroupKind::LinkedHashSet)
                    } else if !_startup && target == collections::HASH_SET {
                        Op::GroupCast(a()?, GroupKind::HashSet)
                    } else if !_startup && target == collections::ENTRY {
                        Op::MapEntryCast(a()?)
                    } else if !_startup && matches!(target, "Ljava/lang/Integer;" | "Ljava/lang/Number;") {
                        Op::IntegerCast(a()?)
                    } else if target == power::MANAGER {
                        Op::BatteryCast(a()?)
                    } else if target == sensors::MANAGER {
                        Op::SensorCast(a()?)
                    } else if let Some(k) = haptics::kind(target) {
                        Op::HapticCast(a()?, k)
                    } else if target == network::MANAGER {
                        Op::ConnectivityCast(a()?)
                    } else if target == download::MANAGER {
                        Op::DownloadCast(a()?)
                    } else if target == notifications::MANAGER {
                        Op::NotificationCast(a()?)
                    } else if target == "Landroid/preference/PreferenceCategory;" {
                        Op::CategoryCast(a()?)
                    } else if target == catalog::INFO {
                        Op::PackageCast(a()?)
                    } else if target == camera::BITMAP {
                        Op::BitmapCast(a()?)
                    } else if !_startup && self.is_custom_view(usize::from(index)) {
                        Op::CustomCast(a()?)
                    } else if let Some(kind) = Graphic::class(target) {
                        Op::GraphicCast(a()?, kind)
                    } else if let Some(kind) = Component::from_class(target) {
                        Op::ComponentCast(a()?, kind)
                    } else {
                        #[cfg(any(test, feature = "stream-launch"))]
                        if _startup {
                            ops.push(Op::Startup(StartupOp::Cast {
                                object: a()?,
                                interface: index,
                            }));
                            continue;
                        }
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
                #[cfg(any(test, feature = "stream-launch"))]
                0x0d if _startup && guard.is_none() => Op::Startup(StartupOp::Catch(a()?)),
                #[cfg(any(test, feature = "stream-launch"))]
                0x22 if _startup => {
                    let kind = take()?;
                    self.types.get(usize::from(kind)).ok_or(Bad)?;
                    Op::Startup(StartupOp::Allocate { dst: a()?, kind })
                }
                #[cfg(any(test, feature = "stream-launch"))]
                0x27 if _startup => Op::Startup(StartupOp::Throw(
                    a()?,
                    u16::try_from(base).map_err(|_| Bad)?,
                )),
                #[cfg(any(test, feature = "stream-launch"))]
                0x60 | 0x62 | 0x63 if _startup => Op::Startup(StartupOp::ReadStatic {
                    dst: a()?,
                    field: take()?,
                    opcode: code,
                }),
                #[cfg(any(test, feature = "stream-launch"))]
                0x54 if _startup => Op::Startup(StartupOp::ReadMember {
                    dst: x()?,
                    receiver: y()?,
                    field: take()?,
                }),
                #[cfg(any(test, feature = "stream-launch"))]
                0x77 if _startup && high == 6 => {
                    if self.outs < 6 {
                        return Err(Bad);
                    }
                    let method = take()?;
                    let t = lookup_target(method)?;
                    if !t.is_static
                        || t.argc != 6
                        || t.returns
                        || t.call != Call::Local(usize::from(method))
                    {
                        return Err(Bad);
                    }
                    let first = take()?;
                    self.reg(first.checked_add(5).ok_or(Bad)?)?;
                    Op::Startup(StartupOp::Range {
                        first: self.reg(first)?,
                        method,
                    })
                }
                0x27 if matches!(
                    ops.last(),
                    Some(Op::Invoke {
                        target: Call::FailureInit(_),
                        ..
                    })
                ) =>
                {
                    Op::ThrowFailure(a()?)
                }
                0x22 => {
                    let index = usize::from(take()?);
                    let ty = *self.types.get(index).ok_or(Bad)?;
                    if relocated.is_some() && ty != intents::INTENT {
                        return Err(Error::Framework);
                    }
                    if let Some(handler) = self.listeners.get(&index) {
                        if !handler.constructible(index, self.owner, self.method) {
                            return Err(Error::Framework);
                        }
                        Op::NewListener(a()?, handler.init.ok_or(Bad)?)
                    } else if let Some(&class) = self.instances.get(ty) {
                        Op::NewInstance(a()?, class)
                    } else if self.client == Some(index) && self.owner == self.launcher {
                        Op::NewClient(a()?)
                    } else if let Some(kind) = ProviderFailure::of(ty) {
                        Op::NewFailure(a()?, kind)
                    } else if ty == looper::HANDLER {
                        Op::NewHandler(a()?)
                    } else if ty == collections::ARRAY {
                        Op::NewGroup(a()?, GroupKind::List)
                    } else if ty == collections::HASH_SET {
                        Op::NewGroup(a()?, GroupKind::HashSet)
                    } else if ty == collections::LINKED_SET {
                        Op::NewGroup(a()?, GroupKind::LinkedHashSet)
                    } else if ty == collections::HASH_MAP {
                        Op::NewGroup(a()?, GroupKind::HashMap)
                    } else if ty == collections::LINKED_MAP {
                        Op::NewGroup(a()?, GroupKind::LinkedHashMap)
                    } else if ty == collections::ATOMIC {
                        Op::NewGroup(a()?, GroupKind::Atomic)
                    } else if let Some(kind) = ScalarKind::of(ty) {
                        Op::NewGroup(a()?, GroupKind::Scalar(kind))
                    } else if ty == STRING {
                        Op::NewString(a()?)
                    } else if ty == bytes::BUFFER {
                        Op::NewBuffer(a()?)
                    } else if ty == files::FILE {
                        Op::NewPrivate(a()?, Flavor::File)
                    } else if ty == files::INPUT {
                        Op::NewPrivate(a()?, Flavor::Input)
                    } else if ty == files::OUTPUT {
                        Op::NewPrivate(a()?, Flavor::Output)
                    } else if ty == power::FILTER {
                        Op::NewFilter(a()?)
                    } else if ty == installer::PARAMS {
                        Op::NewSessionParams(a()?)
                    } else if ty == download::REQUEST {
                        Op::NewDownload(a()?)
                    } else if ty == java_uri::CLASS {
                        Op::NewJavaUri(a()?)
                    } else if !_startup && self.is_custom_view(index) {
                        Op::NewCustomView(a()?)
                    } else if let Some(kind) = Graphic::class(ty) {
                        if kind == Graphic::Bitmap {
                            return Err(Bad);
                        }
                        Op::NewGraphic(a()?, kind)
                    } else if ty == notifications::CHANNEL {
                        Op::NewChannel(a()?)
                    } else if ty == notifications::BUILDER {
                        Op::NewNotificationBuilder(a()?)
                    } else if ty == spans::TEXT_CLASS {
                        Op::NewStyled(a()?)
                    } else if ty == spans::COLOR_CLASS {
                        Op::NewColorSpan(a()?)
                    } else if ty == intents::bundle::CLASS {
                        Op::NewBundle(a()?)
                    } else if ty == intents::INTENT {
                        Op::NewIntent(a()?)
                    } else if ty == civil::DATE {
                        Op::NewTime(a()?, TimeKind::Date)
                    } else if ty == civil::GREGORIAN {
                        Op::NewTime(a()?, TimeKind::Calendar)
                    } else if ty == display::TYPED {
                        Op::NewTyped(a()?)
                    } else if ty == strings::BUILDER {
                        Op::NewBuilder(a()?)
                    } else if ty == LINEAR_PARAMS {
                        Op::NewLayout(a()?)
                    } else if ty == ADAPTER {
                        Op::NewAdapter(a()?)
                    } else if let Ok(class) = Node::from_class(ty) {
                        if matches!(
                            class,
                            Node::Compound
                                | Node::List
                                | Node::Grid
                                | Node::Auto
                                | Node::Progress
                                | Node::Radio
                                | Node::RadioGroup
                                | Node::ToggleButton
                        ) {
                            return Err(Error::Framework);
                        }
                        Op::New(a()?, class)
                    } else if !_startup
                        && self.owner == self.launcher
                        && self.methods.iter().zip(self.targets).any(|(m, t)| {
                            m.class == index && t.call == Call::Fragment(FragmentOp::Init)
                        })
                    {
                        // Only the verified local constructor creates this
                        // identity. An arbitrary descriptor supplies no class.
                        Op::NewFragment(a()?)
                    } else {
                        return Err(Error::Framework);
                    }
                }
                0x21 => Op::ArrayLength(x()?, y()?),
                0x23 => {
                    let ty = self.types.get(usize::from(take()?)).copied();
                    match ty {
                        Some("[B") => Op::NewBytes(x()?, y()?),
                        Some("[C") => Op::NewChars(x()?, y()?),
                        Some("[F") if linked.is_some() => Op::NewFloats(x()?, y()?),
                        Some("[I") if member.is_some() => Op::NewInts(x()?, y()?),
                        Some("[I") if linked.is_some() => Op::NewIntArray(x()?, y()?),
                        Some(STRING_ARRAY) => {
                            string_arrays = true;
                            Op::NewProjection(x()?, y()?)
                        }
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
                0x45 => {
                    let pair = take()?;
                    self.reg(high + 1)?;
                    Op::GetDouble(a()?, self.reg(pair & 255)?, self.reg(pair >> 8)?)
                }
                0x46 => {
                    let pair = take()?;
                    Op::GetObject(a()?, self.reg(pair & 255)?, self.reg(pair >> 8)?)
                }
                0x48 | 0x49 | 0x4f | 0x50 => {
                    let pair = take()?;
                    let array = self.reg(pair & 255)?;
                    let index = self.reg(pair >> 8)?;
                    match code {
                        0x48 => Op::GetByte(a()?, array, index),
                        0x49 => Op::GetChar(a()?, array, index),
                        0x4f => Op::PutByte(a()?, array, index),
                        _ => Op::PutChar(a()?, array, index),
                    }
                }
                0x4b if member.is_some() => {
                    let pair = take()?;
                    Op::PutInt(a()?, self.reg(pair & 255)?, self.reg(pair >> 8)?)
                }
                0x4b if linked.is_some() => {
                    let pair = take()?;
                    Op::PutArrayInt(a()?, self.reg(pair & 255)?, self.reg(pair >> 8)?)
                }
                0x4d => {
                    let pair = take()?;
                    Op::PutObject(a()?, self.reg(pair & 255)?, self.reg(pair >> 8)?)
                }
                0x60..=0x63 | 0x67..=0x6a => {
                    let index = take()?;
                    let field = self.fields.get(usize::from(index)).ok_or(Bad)?;
                    match (code, field) {
                        (0x62 | 0x69, Field::SharedTask) => {
                            let owner = *self.field_owners.get(usize::from(index)).ok_or(Bad)?;
                            self.listeners.get(&owner).ok_or(Bad)?.access(
                                owner,
                                self.owner,
                                self.method,
                                index,
                                a()?,
                                code == 0x69,
                            )?
                        }
                        (0x62 | 0x69, Field::ApplicationHandler(public)) => {
                            let store = code == 0x69;
                            let owner = *self.field_owners.get(usize::from(index)).ok_or(Bad)?;
                            if owner != self.owner && (store || !*public) {
                                return Err(Error::Framework);
                            }
                            Op::StaticHandler {
                                register: a()?,
                                field: index,
                                store,
                            }
                        }
                        (op, Field::ApplicationNumber(kind, public)) => {
                            let store = op == kind.read() + 7;
                            let own =
                                self.field_owners.get(usize::from(index)) == Some(&self.owner);
                            if (!store && op != kind.read()) || (!own && (store || !public)) {
                                return Err(Error::Framework);
                            }
                            let register = a()?;
                            if *kind == ApplicationNumber::Long {
                                self.reg(high + 1)?;
                            }
                            Op::ApplicationNumber {
                                store,
                                register,
                                field: index,
                            }
                        }
                        (0x62 | 0x69, Field::Constant(_))
                            if self.field_owners.get(usize::from(index)) == Some(&self.owner) =>
                        {
                            Op::Constant { store: code == 0x69, register: a()?, field: index }
                        }
                        (op, Field::Settings(kind, public)) => {
                            let store = op == kind.read() + 7;
                            if (!store && op != kind.read())
                                || (self.field_owners.get(usize::from(index)) != Some(&self.owner)
                                    && (store || !public))
                            {
                                return Err(Error::Framework);
                            }
                            Op::SettingsField {
                                store,
                                register: a()?,
                                field: index,
                            }
                        }
                        // Context field writes are always local. A settings
                        // class has a separate, verified read-only operation.
                        (0x62 | 0x69, Field::AppContext | Field::ApplicationSlot(_))
                            if self.field_owners.get(usize::from(index)) == Some(&self.owner) =>
                        {
                            Op::StaticContext {
                                store: code == 0x69,
                                register: a()?,
                                field: index,
                            }
                        }
                        (0x62, Field::ApplicationSlot(SlotType::Context)) => Op::SettingsContext {
                            register: a()?,
                            field: index,
                        },
                        (0x62 | 0x69, Field::ProviderRecord(_) | Field::ProviderFlag)
                            if self.field_owners.get(usize::from(index)) == Some(&self.owner) =>
                        {
                            Op::ProviderField {
                                register: a()?,
                                field: index,
                                store: code == 0x69,
                            }
                        }
                        (0x60, Field::Static(n)) => Op::Const(a()?, *n),
                        (0x61, Field::StaticLong(bits))
                            if self.field_owners.get(usize::from(index)) == Some(&self.owner) =>
                        {
                            long(Long::Const(a()?, *bits))?
                        }
                        (0x63, Field::StaticBoolean(n)) => Op::Const(a()?, i32::from(*n)),
                        (0x62, Field::Strings(Some(slot))) => Op::StaticArray(a()?, *slot),
                        (0x62, Field::Doubles(Some(slot)))
                            if self.field_owners.get(usize::from(index)) == Some(&self.owner) =>
                        {
                            Op::StaticDoubles(a()?, *slot)
                        }
                        (0x62, Field::Literal(index)) => Op::Label(a()?, *index),
                        (0x62, Field::Device(field)) => Op::Device(a()?, *field),
                        (0x62, Field::Utf8) => Op::Utf8(a()?),
                        (0x62, Field::RootLocale) => Op::RootLocale(a()?),
                        (0x62, Field::UsLocale) => Op::UsLocale(a()?),
                        (0x62, Field::DrawingConstant(k)) => Op::DrawingConstant(a()?, *k),
                        (0x62, Field::Label(s)) => Op::Platform(a()?, s),
                        _ => return Err(Bad),
                    }
                }
                0x28 => Op::Goto(dest(i32::from(high as i8))?),
                0x29 if high == 0 => Op::Goto(dest(i32::from(take()? as i16))?),
                0x2a if high == 0 => {
                    Op::Goto(dest(i32::from(take()?) | (i32::from(take()?) << 16))?)
                }
                0x2b | 0x2c => {
                    let delta = i32::from(take()?) | (i32::from(take()?) << 16);
                    let offset = usize::from(dest(delta)?);
                    // This profile accepts D8's aligned tail tables. A
                    // real instruction must follow the switch (default).
                    if offset <= base + 3 {
                        return Err(Bad);
                    }
                    tables.lower(self.words, offset, code == 0x2b, a()?, dest, &mut ops)?;
                    continue;
                }
                0x2d | 0x2e => {
                    let pair = take()?;
                    Op::CompareFloat {
                        dst: a()?,
                        left: self.reg(pair & 255)?,
                        right: self.reg(pair >> 8)?,
                        nan_greater: code == 0x2e,
                    }
                }
                0x2f | 0x30 => {
                    let pair = take()?;
                    DecimalOp::Compare(
                        code == 0x30,
                        a()?,
                        self.reg(pair & 255)?,
                        self.reg(pair >> 8)?,
                    ).checked(self.registers)?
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
                0x53 | 0x5a => {
                    let field = take()?;
                    if let Some(&Field::SensorEvent(member)) = self.fields.get(usize::from(field)) {
                        if code != member.opcode() {
                            return Err(Bad);
                        }
                        self.reg(u16::from(x()?) + 1)?;
                        ops.push(Op::SensorRead { dst: x()?, actor: y()?, member });
                        continue;
                    }
                    if self.field_owners.get(usize::from(field)) != Some(&self.owner) {
                        return Err(Bad);
                    }
                    match self.fields.get(usize::from(field)) {
                        Some(Field::MemberLong(class, _)) if member == Some(class) => {}
                        Some(Field::Wide) if member.is_none() => {}
                        _ => return Err(Bad),
                    }
                    self.reg(u16::from(x()?) + 1)?;
                    Op::Field {
                        store: code == 0x5a,
                        register: x()?,
                        actor: y()?,
                        field,
                    }
                }
                0x52 | 0x54 | 0x55 | 0x59 | 0x5b | 0x5c => {
                    let field = take()?;
                    if relocated.is_some()
                        && self.field_owners.get(usize::from(field)) != Some(&self.owner)
                    {
                        return Err(Error::Framework);
                    }
                    let ty = self.fields.get(usize::from(field)).ok_or(Bad)?;
                    if *ty == Field::LayoutTopMargin {
                        if !matches!(code, 0x52 | 0x59) {
                            return Err(Bad);
                        }
                        Op::LayoutTopMargin { reg: x()?, actor: y()?, write: code == 0x59 }
                    } else if *ty == Field::WindowBrightness {
                        if !matches!(code, 0x52 | 0x59) {
                            return Err(Bad);
                        }
                        Op::Field {
                            store: code == 0x59,
                            register: x()?,
                            actor: y()?,
                            field,
                        }
                    } else if let Field::GraphicMember(member) = *ty {
                        if !matches!(code, 0x52 | 0x59) {
                            return Err(Bad);
                        }
                        Op::GraphicAccess {
                            reg: x()?,
                            actor: y()?,
                            member,
                            write: code == 0x59,
                        }
                    } else if let Field::SensorEvent(member) = *ty {
                        if code != member.opcode() {
                            return Err(Bad);
                        }
                        Op::SensorRead { dst: x()?, actor: y()?, member }
                    } else if let Field::Configuration(member) = *ty {
                        // Reject writes and wrong-width or object accesses.
                        if code != member.opcode() {
                            return Err(Bad);
                        }
                        Op::DisplayRead {
                            dst: x()?,
                            actor: y()?,
                            member,
                        }
                    } else if let Field::ProviderAuthority = *ty {
                        if code != 0x54 {
                            return Err(Bad);
                        }
                        Op::ProviderAuthority {
                            dst: x()?,
                            actor: y()?,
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
                        // Check inherited aliases even when D8 names the
                        // caller itself as the symbolic field owner.
                        let inherited = match &self.inherited {
                            Some(access) => access.check(field, code)?,
                            None => false,
                        };
                        if (*owner != self.owner
                            && !client_callback
                            && !captured_screen
                            && !inherited)
                            || (*ty == Field::WebCallback && !self.file_callback)
                            || matches!(
                                ty,
                                Field::Static(_)
                                    | Field::StaticLong(_)
                                    | Field::MemberLong(..)
                                    | Field::ProviderRecord(_)
                                    | Field::ProviderFlag
                                    | Field::StaticBoolean(_)
                                    | Field::AppContext
                                    | Field::ApplicationSlot(_)
                                    | Field::ApplicationNumber(..)
                                    | Field::ApplicationHandler(_)
                                    | Field::SharedTask
                                    | Field::Constant(_)
                                    | Field::Settings(..)
                                    | Field::Utf8
                                    | Field::RootLocale
                                    | Field::UsLocale
                                    | Field::DrawingConstant(_)
                                    | Field::GraphicMember(_)
                                    | Field::Device(_)
                                    | Field::Label(_)
                                    | Field::Literal(_)
                                    | Field::Strings(_)
                                    | Field::Doubles(_)
                                    | Field::Wide
                            )
                            || match ty {
                                Field::MemberInt(..) | Field::MutableInt(..) => !matches!(code, 0x52 | 0x59),
                                Field::Int => matches!(code, 0x54 | 0x5b),
                                Field::Float => !matches!(code, 0x52 | 0x59),
                                _ => !matches!(code, 0x54 | 0x5b),
                            }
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
                    let mut info = if array {
                        let call = match self.types.get(usize::from(method)).copied() {
                            Some("[Ljava/lang/Object;") => Call::FilledArray,
                            Some("[I") if member.is_some() => Call::FilledInts,
                            Some(STRING_ARRAY) if argc == 1 => {
                                string_arrays = true;
                                Call::Camera(CameraOp::Names)
                            }
                            Some(STRING_ARRAY) if (2..=3).contains(&argc) => {
                                string_arrays = true;
                                Call::Drop(DropOp::Projection)
                            }
                            Some(STRING_ARRAY) if !_startup => Call::FilledStrings,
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
                        let target = *lookup_target(method)?;
                        if target.call == Call::ObjectInit {
                            let base = self.listeners.get(&self.owner).and_then(|h| h.parent);
                            if let Some(class) = base {
                                if m.class != class || self.listeners[&self.owner].init != Some(self.method) {
                                    return Err(Error::Framework);
                                }
                            } else if self.types.get(m.class) != Some(&"Ljava/lang/Object;") {
                                return Err(Error::Framework);
                            }
                        }
                        // Only public framework UI operations in the callback.
                        // Object.<init> belongs exclusively to the constructor.
                        if let Some(handler) = relocated
                            && ((handler.init == Some(self.method))
                                != (target.call == Call::ObjectInit)
                                || !handler.permits(
                                    self.types.get(m.class).copied().ok_or(Bad)?,
                                    m.class,
                                    target.call,
                                    code,
                                ))
                        {
                            return Err(Error::Framework);
                        }
                        // A base without onCreate can inherit the framework
                        // body. Check the symbolic owner before reducing the
                        // invoke to BaseCreate. Lineage then checks its opcode,
                        // arguments, position and absence of repeat calls.
                        if target.call == Call::BaseCreate {
                            let owner = *self.types.get(m.class).ok_or(Bad)?;
                            if !matches!(owner, ACTIVITY | LIST_ACTIVITY)
                                && !self
                                    .inherited
                                    .as_ref()
                                    .is_some_and(|a| a.direct_parent(owner))
                            {
                                return Err(Error::Framework);
                            }
                        }
                        if let Some(handler) = self.listeners.get(&m.class)
                            && (!handler.constructible(m.class, self.owner, self.method)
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
                    if _startup
                        && code == 0x72
                        && !matches!(
                            info.call,
                            Call::Group(GroupOp::SetInterface(SetOp::Add | SetOp::Contains))
                        )
                    {
                        return Err(Bad);
                    }
                    // WebChromeClient file callbacks and onActivityResult may
                    // still type-check a chooser but cannot initiate a share.
                    if self.file_callback && info.call == Call::Navigate(Navigation::CreateChooser)
                    {
                        info.call = Call::Web(WebCall::Denied);
                    }
                    if (info.call == Call::Web(WebCall::Denied) && !self.file_callback)
                        || (info.call == Call::Web(WebCall::ClientInit)
                            && self.client != Some(self.owner))
                    {
                        return Err(Error::Framework);
                    }
                    if match info.call {
                        Call::Character(op) => !op.accepts(code),
                        Call::Decimal(_) => !matches!(code, 0x71 | 0x77),
                        Call::Vector(op) => !op.accepts(code),
                        Call::Bytes(ByteOp::BufferInit) => !matches!(code, 0x70 | 0x76),
                        Call::Bytes(
                            ByteOp::BufferWriteByte
                            | ByteOp::BufferWrite
                            | ByteOp::BufferArray
                            | ByteOp::BufferReset
                            | ByteOp::BufferSize
                            | ByteOp::BufferClose,
                        ) => !matches!(code, 0x6e | 0x74),
                        Call::FactoryInit
                        | Call::ProviderInit
                        | Call::FailureInit(_)
                        | Call::TypedInit
                        | Call::File(FileOp::Init | FileOp::Child | FileOp::ChildText) => {
                            !matches!(code, 0x70 | 0x76)
                        }
                        Call::Display(
                            DisplayOp::Theme
                            | DisplayOp::ResolveAttribute
                            | DisplayOp::Dimension
                            | DisplayOp::PixelSize
                            | DisplayOp::PixelOffset,
                        ) => !matches!(code, 0x6e | 0x74),
                        Call::Catalog(
                            CatalogOp::Owner | CatalogOp::Manager | CatalogOp::FindPackage,
                        )
                        | Call::File(
                            FileOp::Files
                            | FileOp::Cache
                            | FileOp::Absolute
                            | FileOp::Name
                            | FileOp::Exists
                            | FileOp::IsFile
                            | FileOp::IsDirectory,
                        ) => !matches!(code, 0x6e | 0x74),
                        Call::Fragment(op) => !op.accepts(code),
                        Call::SelectPosition | Call::SelectedPosition | Call::SpinnerCount
                        | Call::OnSelected | Call::Window(_) | Call::Sensor(_) | Call::IntegerValue
                        | Call::SetAllCaps | Call::GetWindowAttributes | Call::SetWindowAttributes => {
                            !matches!(code, 0x6e | 0x74)
                        }
                        Call::ProviderContext => !matches!(code, 0x6e | 0x74),
                        Call::BasePhase(_) | Call::FactorySuper(_) | Call::ProviderAttach => {
                            !matches!(code, 0x6f | 0x75)
                        }
                        Call::Drop(DropOp::Cursor(_)) => !matches!(code, 0x72 | 0x78),
                        Call::Drop(DropOp::Close) => {
                            let owner = self.methods.get(usize::from(method)).ok_or(Bad)?.class;
                            if self.types.get(owner) == Some(&drops::CLOSEABLE) {
                                !matches!(code, 0x72 | 0x78)
                            } else {
                                !matches!(code, 0x6e | 0x74)
                            }
                        }
                        Call::CustomView(op) => !op.accepts(code),
                        Call::Drawing(op) => !op.accepts(code),
                        Call::Camera(CameraOp::Display | CameraOp::Width | CameraOp::Height | CameraOp::Pixel) => {
                            !matches!(code, 0x6e | 0x74)
                        }
                        Call::Install(op) => !op.accepts(code),
                        Call::Drop(DropOp::Query) => code != 0x74 || argc != 6,
                        Call::Instance(_, _, InstanceResult::RecordInit) => {
                            code != 0x76 || argc != 7
                        }
                        Call::Instance(_, _, InstanceResult::Init | InstanceResult::Marker)
                        | Call::ObjectInit => !matches!(code, 0x70 | 0x76),
                        Call::GetInflater
                        | Call::InflateDetached
                        | Call::FindDescendant
                        | Call::Instance(..) => !matches!(code, 0x6e | 0x74),
                        _ => false,
                    } {
                        return Err(Bad);
                    }
                    if matches!(info.call, Call::Regex(op) if !op.accepts(code)) {
                        return Err(Bad);
                    }
                    if matches!(info.call, Call::JavaUri(op) if !op.accepts(code)) {
                        return Err(Bad);
                    }
                    if matches!(info.call, Call::Haptic(op) if !op.accepts(code)) {
                        return Err(Bad);
                    }
                    if matches!(info.call, Call::Looper(op) if !op.accepts(code)) {
                        return Err(Bad);
                    }
                    if matches!(info.call, Call::Preferences(op) if !op.accepts_invoke(code)) {
                        return Err(Bad);
                    }
                    if matches!(info.call, Call::Group(op) if !op.accepts_invoke(code)) {
                        return Err(Bad);
                    }
                    if matches!(info.call, Call::Catalog(CatalogOp::Size | CatalogOp::At))
                        && !matches!(code, 0x72 | 0x78)
                    {
                        return Err(Bad);
                    }
                    if matches!(
                        info.call,
                        Call::File(
                            FileOp::Length
                                | FileOp::DataDir
                                | FileOp::CodePath
                                | FileOp::CanRead
                                | FileOp::CanWrite
                                | FileOp::IsHidden
                                | FileOp::Rename
                                | FileOp::ContextList
                                | FileOp::List
                                | FileOp::ListFiles
                                | FileOp::Read
                                | FileOp::ReadBlock
                                | FileOp::CloseInput
                                | FileOp::Available
                        ) | Call::Drop(
                            DropOp::OpenAsset
                                | DropOp::AssetLength
                                | DropOp::AssetInput
                                | DropOp::CloseAsset
                                | DropOp::Read
                                | DropOp::ReadBlock
                                | DropOp::Available
                        )
                    ) && !matches!(code, 0x6e | 0x74)
                    {
                        return Err(Bad);
                    }
                    if info.call == Call::Initializer
                        || (matches!(
                            info.call,
                            Call::GetApplication
                                | Call::GetClass
                                | Call::ClassName
                                | Call::GetClassLoader
                                | Call::LoadClass
                                | Call::ContentEquals
                                | Call::Strings(StringOp::AppendLong)
                        ) && !matches!(code, 0x6e | 0x74))
                        || (info.call == Call::AppInit && !matches!(code, 0x70 | 0x76))
                        || (matches!(info.call, Call::AppAttach | Call::AppCreate)
                            && !matches!(code, 0x6f | 0x75))
                        || (info.call == Call::BaseConfiguration && !matches!(code, 0x6f | 0x75))
                        || (argc > 5
                            && !matches!(
                                info.call,
                                Call::Drop(DropOp::Query)
                                    | Call::Install(InstallOp::OpenWrite)
                                    | Call::Instance(_, _, InstanceResult::RecordInit)
                            )
                            && !matches!(info.call, Call::Drawing(op) if op.range() == Some(argc)))
                        || argc != info.argc
                        || (!array && argc > self.outs)
                        || info.is_static != (array || matches!(code, 0x71 | 0x77))
                    {
                        return Err(Bad);
                    }
                    // Range-only Canvas calls stay separate from the
                    // general five-register invocation and local method ABI.
                    if let Call::Drawing(op) = info.call
                        && let Some(words) = op.range()
                    {
                        let first = self.reg(packed)?;
                        self.reg(packed.checked_add(u16::from(words - 1)).ok_or(Bad)?)?;
                        let width = self
                            .widths
                            .get(self.methods[usize::from(method)].signature)
                            .ok_or(Bad)?;
                        if code != 0x74 || argc != words || width.result
                            || width.pairs(false) != 0 || info.returns
                        {
                            return Err(Bad);
                        }
                        Op::DrawRange(first, op)
                    } else if info.call == Call::Install(InstallOp::OpenWrite) {
                        // Six contiguous words. Session, name, offset and length.
                        // The two adjacent pairs must both be genuine longs.
                        let first = self.reg(packed)?;
                        self.reg(packed.checked_add(5).ok_or(Bad)?)?;
                        let width = self.widths
                            .get(self.methods[usize::from(method)].signature)
                            .ok_or(Bad)?;
                        if code != 0x74 || argc != 6 || !info.returns
                            || width.result || width.pairs(false) != 0b010100
                        {
                            return Err(Bad);
                        }
                        has_result = Some(false);
                        Op::OpenWrite(first)
                    } else if info.call == Call::Drop(DropOp::Query) {
                        let first = self.reg(packed)?;
                        self.reg(packed.checked_add(5).ok_or(Bad)?)?;
                        let width = self
                            .widths
                            .get(self.methods[usize::from(method)].signature)
                            .ok_or(Bad)?;
                        if width.result || width.pairs(false) != 0 || !info.returns {
                            return Err(Bad);
                        }
                        has_result = Some(false);
                        Op::Query(first)
                    } else if let Call::Instance(class, slot, InstanceResult::RecordInit) =
                        info.call
                    {
                        let first = self.reg(packed)?;
                        self.reg(packed.checked_add(6).ok_or(Bad)?)?;
                        let width = self
                            .widths
                            .get(self.methods[usize::from(method)].signature)
                            .ok_or(Bad)?;
                        if width.result || width.pairs(false) != 0b0101010 || info.returns {
                            return Err(Bad);
                        }
                        Op::RecordInit {
                            first,
                            class,
                            method: slot,
                        }
                    } else {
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
                        let width = if array {
                            Widths::default()
                        } else {
                            *self
                                .widths
                                .get(self.methods[usize::from(method)].signature)
                                .ok_or(Bad)?
                        };
                        width.check_words(info.is_static, &args[..usize::from(argc)])?;
                        if let Call::Decimal(op) = info.call
                            && (width.result != op.wide() || width.pairs(true) != op.pairs())
                        {
                            return Err(Bad);
                        }
                        if let Call::Haptic(op) = info.call
                            && (width.result
                                || !op.accepts_words(
                                    width.pairs(info.is_static),
                                    &args[..usize::from(argc)],
                                ))
                        {
                            return Err(Bad);
                        }
                        if let Call::Civil(op) = info.call
                            && (!op.accepts(code)
                                || width.result != op.wide()
                                || width.pairs(info.is_static) != op.pairs()
                                || op.pairs() != 0 && (argc != 3 || args[1..3].contains(&args[0])))
                        {
                            return Err(Bad);
                        }
                        if let Call::Looper(op) = info.call
                            && (width.result
                                || width.pairs(false) != op.pairs()
                                || !op.valid_words(&args[..usize::from(argc)]))
                        {
                            return Err(Bad);
                        }
                        if info.call == Call::Strings(StringOp::AppendLong)
                            && (argc != 3
                                || width.pairs(false) != 0b10
                                || width.result
                                || !info.returns
                                || args[1..3].contains(&args[0]))
                        {
                            return Err(Bad);
                        }
                        has_result = info.returns.then_some(width.result);
                        Op::Invoke {
                            target: info.call,
                            argc,
                            args,
                        }
                    }
                }
                0x7d => long(Long::Neg(x()?, y()?))?,
                0x7e => long(Long::Not(x()?, y()?))?,
                0x81 => long(Long::FromInt(x()?, y()?))?,
                0x84 => long(Long::ToInt(x()?, y()?))?,
                0x9b..=0xa5 => {
                    let pair = take()?;
                    long(Long::Math(
                        code - 0x9b,
                        a()?,
                        self.reg(pair & 255)?,
                        self.reg(pair >> 8)?,
                    ))?
                }
                0xbb..=0xc5 => long(Long::Math(code - 0xbb, x()?, x()?, y()?))?,
                0x80 | 0x83 | 0x85 | 0x86 | 0x88..=0x8c => {
                    DecimalOp::Convert(code, x()?, y()?).checked(self.registers)?
                }
                0xab..=0xaf => {
                    let pair = take()?;
                    DecimalOp::Math(
                        code - 0xab,
                        a()?,
                        self.reg(pair & 255)?,
                        self.reg(pair >> 8)?,
                    ).checked(self.registers)?
                }
                0xcb..=0xcf => {
                    DecimalOp::Math(code - 0xcb, x()?, x()?, y()?).checked(self.registers)?
                }
                0x7b..=0x8f => {
                    let operation = match code {
                        0x7b => Unary::NegInt,
                        0x7c => Unary::NotInt,
                        0x7f => Unary::NegFloat,
                        0x82 => Unary::IntToFloat,
                        0x87 => Unary::FloatToInt,
                        0x8d => Unary::IntToByte,
                        0x8e => Unary::IntToChar,
                        0x8f => Unary::IntToShort,
                        _ => return Err(Error::Opcode),
                    };
                    Op::Unary(operation, x()?, y()?)
                }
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
        tables.finish(p, &mut starts, &mut ops)?;
        if !_startup && string_arrays {
            collections::ordinary_arrays(&mut ops);
        }
        for i in 0..ops.len() {
            let Some(word) = ops[i].branch_target() else {
                continue;
            };
            let index = starts[usize::from(word)];
            // Never skip the producer of a reference or a pending result.
            // A delegate can merge paths just before its own this(...).
            if index == u16::MAX {
                return Err(Bad);
            }
            match ops[usize::from(index)] {
                Op::Result(_) | Op::WideResult(_) | Op::RecordInit { .. } => return Err(Bad),
                Op::Invoke {
                    target: Call::Instance(class, _, result),
                    ..
                } if !result.constructor() || member != Some(&class) => {
                    // A saved-state branch may merge at a private object's
                    // constructor. The screen verifier checks the complete
                    // allocation region, both incoming paths and the store.
                    if linked.is_none() || result != InstanceResult::Init
                        || !self.fields.contains(&Field::CreatedInstance(class))
                    {
                        return Err(Bad);
                    }
                }
                _ => {}
            }
            match &mut ops[i] {
                Op::Goto(to) | Op::If { target: to, .. } | Op::Case { target: to, .. } => {
                    *to = index
                }
                _ => return Err(Bad),
            }
        }
        if let Some(scope) = scope {
            scope.resolve(&starts, &ops, self.fields, self.registers, self.words)?;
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
        decode(code, fields, &[], &[])
    }

    fn decode(
        code: &[u16],
        fields: &[Field],
        methods: &[Ref],
        targets: &[Target],
    ) -> Result<Vec<Op>> {
        decode_with_owners(code, fields, methods, targets, &[])
    }

    fn decode_with_owners(
        code: &[u16],
        fields: &[Field],
        methods: &[Ref],
        targets: &[Target],
        owners: &[usize],
    ) -> Result<Vec<Op>> {
        typed(
            code,
            fields,
            methods,
            targets,
            owners,
            &[Widths::default()],
            None,
        )
    }

    fn typed(
        code: &[u16],
        fields: &[Field],
        methods: &[Ref],
        targets: &[Target],
        owners: &[usize],
        widths: &[Widths],
        wide_return: Option<bool>,
    ) -> Result<Vec<Op>> {
        let bytes = code
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>();
        Compiler {
            owner: 0,
            listeners: &Default::default(),
            instances: &Default::default(),
            method: 0,
            client: None,
            client_init: None,
            launcher: 0,
            file_callback: false,
            screens: &Default::default(),
            application: None,
            methods,
            field_owners: owners,
            inherited: None,
            words: &bytes,
            registers: 4,
            outs: 2,
            types: &["[Ljava/lang/Object;"],
            targets,
            fields,
            strings: &[],
            returns: wide_return.is_some(),
            wide_return: wide_return == Some(true),
            widths,
        }
        .compile(None)
        .map(|(ops, _)| ops)
    }

    #[test]
    fn window_and_activity_supers_have_distinct_invocation_modes() {
        let method = [Ref { class: 0, name: 0, signature: 0 }];
        for (name, descriptor, opcode) in [
            ("onPause", "()V", 0x106f),
            ("onResume", "()V", 0x106f),
            ("onRestart", "()V", 0x106f),
            ("getWindow", "()Landroid/view/Window;", 0x106e),
        ] {
            let p = Proto { descriptor: descriptor.into(), count: 0 };
            let t = Target::framework(ACTIVITY, false, name, &p).unwrap();
            for code in [0x106e, 0x106f, 0x1070, 0x1071, 0x1072] {
                assert_eq!(decode(&[code, 0, 0, 0x0e], &[], &method, &[t]).is_ok(), code == opcode);
            }
            for op in [0x0a, 0x0b, 0x0c] {
                let words = [opcode, 0, 0, op, 0x0e];
                assert_eq!(decode(&words, &[], &method, &[t]).is_ok(), op == 0x0c && name == "getWindow");
            }
            assert!(Target::framework("Landroid/view/View;", false, name, &p).is_err());
        }
    }

    #[test]
    fn character_results_methods_and_locale_use_exact_opcodes() {
        let method = [Ref { class: 0, name: 0, signature: 0 }];
        let character = "Ljava/lang/Character;";
        for (owner, name, desc, count, code, result) in [
            (character, "toChars", "(I)[C", 1, 0x1071, 0x0c),
            (character, "charCount", "(I)I", 1, 0x1071, 0x0a),
            (STRING, "codePointAt", "(I)I", 1, 0x206e, 0x0a),
            (STRING, "toCharArray", "()[C", 0, 0x106e, 0x0c),
        ] {
            let p = Proto { descriptor: desc.into(), count };
            let t = Target::framework(owner, false, name, &p).unwrap();
            for move_result in [0x0a, 0x0b, 0x0c] {
                let words = [code, 0, 0, move_result, 0x0e];
                assert_eq!(decode(&words, &[], &method, &[t]).is_ok(), move_result == result);
            }
        }
        let fields = [Field::RootLocale];
        for code in [0x60, 0x62, 0x69, 0x54, 0x5b] {
            assert_eq!(
                decode_with_owners(&[code, 0, 0x0e], &fields, &[], &[], &[0]).is_ok(),
                code == 0x62
            );
        }
        let code = [0x0249, 0x0100, 0x0250, 0x0100, 0x0e];
        let ops = decode(&code, &[], &[], &[]).unwrap();
        assert!(matches!(ops[0], Op::GetChar(2, 0, 1)));
        assert!(matches!(ops[1], Op::PutChar(2, 0, 1)));
    }

    #[test]
    fn map_and_boxed_results_require_their_original_call_and_move_forms() {
        let method = [Ref {
            class: 0,
            name: 0,
            signature: 0,
        }];
        for (owner, name, descriptor, argc, invoke, object) in [
            (
                collections::MAP,
                "get",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                2,
                0x72,
                true,
            ),
            (
                collections::HASH_MAP,
                "remove",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                2,
                0x6e,
                true,
            ),
            (
                collections::MAP,
                "containsKey",
                "(Ljava/lang/Object;)Z",
                2,
                0x72,
                false,
            ),
            (collections::HASH_MAP, "size", "()I", 1, 0x6e, false),
            (collections::LINKED_MAP, "size", "()I", 1, 0x6e, false),
            (
                "Ljava/util/Arrays;",
                "asList",
                "([Ljava/lang/Object;)Ljava/util/List;",
                1,
                0x71,
                true,
            ),
            (
                collections::MAP,
                "entrySet",
                "()Ljava/util/Set;",
                1,
                0x72,
                true,
            ),
            (
                collections::ARRAY,
                "iterator",
                "()Ljava/util/Iterator;",
                1,
                0x6e,
                true,
            ),
            (
                collections::LIST,
                "listIterator",
                "(I)Ljava/util/ListIterator;",
                2,
                0x72,
                true,
            ),
            ("Ljava/util/Iterator;", "hasNext", "()Z", 1, 0x72, false),
            (
                collections::LINKED_SET,
                "add",
                "(Ljava/lang/Object;)Z",
                2,
                0x6e,
                false,
            ),
            (collections::ARRAY, "size", "()I", 1, 0x6e, false),
            (collections::LIST, "size", "()I", 1, 0x72, false),
            (
                collections::ARRAY,
                "get",
                "(I)Ljava/lang/Object;",
                2,
                0x6e,
                true,
            ),
            (
                collections::LIST,
                "get",
                "(I)Ljava/lang/Object;",
                2,
                0x72,
                true,
            ),
            (
                collections::ARRAY,
                "add",
                "(Ljava/lang/Object;)Z",
                2,
                0x6e,
                false,
            ),
            (
                collections::LIST,
                "add",
                "(Ljava/lang/Object;)Z",
                2,
                0x72,
                false,
            ),
            (
                collections::LIST,
                "remove",
                "(I)Ljava/lang/Object;",
                2,
                0x72,
                true,
            ),
            (
                collections::ARRAY,
                "remove",
                "(Ljava/lang/Object;)Z",
                2,
                0x6e,
                false,
            ),
            (
                collections::ATOMIC,
                "get",
                "()Ljava/lang/Object;",
                1,
                0x6e,
                true,
            ),
            (
                "Ljava/util/ListIterator;",
                "previous",
                "()Ljava/lang/Object;",
                1,
                0x72,
                true,
            ),
            (
                collections::ENTRY,
                "getKey",
                "()Ljava/lang/Object;",
                1,
                0x72,
                true,
            ),
            (
                collections::LIST,
                "toArray",
                "()[Ljava/lang/Object;",
                1,
                0x72,
                true,
            ),
            (
                collections::LIST,
                "retainAll",
                "(Ljava/util/Collection;)Z",
                2,
                0x72,
                false,
            ),
            ("Ljava/lang/Integer;", "intValue", "()I", 1, 0x6e, false),
            ("Ljava/lang/Number;", "intValue", "()I", 1, 0x6e, false),
            (
                "Ljava/lang/Integer;",
                "valueOf",
                "(I)Ljava/lang/Integer;",
                1,
                0x71,
                true,
            ),
        ] {
            let proto = Proto {
                descriptor: descriptor.into(),
                count: u8::from(argc == 2 || invoke == 0x71),
            };
            let target = Target::framework(owner, false, name, &proto).unwrap();
            for code in 0x6e..=0x72 {
                for result in [0x0a, 0x0b, 0x0c] {
                    let expected = code == invoke && result == if object { 0x0c } else { 0x0a };
                    for (opcode, args) in [
                        (argc << 12 | code, if argc == 2 { 0x10 } else { 0 }),
                        (argc << 8 | (code + 6), 0),
                    ] {
                        let words = [opcode, 0, args, result, 0x0e];
                        assert_eq!(
                            decode(&words, &[], &method, &[target]).is_ok(),
                            expected,
                            "{owner}->{name} {words:x?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn detached_tree_requires_view_dispatch_exact_owner_and_object_results() {
        let lookup = |owner: &str, name: &str, signature: &str, count| {
            Target::framework(
                owner,
                false,
                name,
                &Proto {
                    descriptor: signature.into(),
                    count,
                },
            )
        };
        let method = [Ref {
            class: 0,
            name: 0,
            signature: 0,
        }];
        let signature = "(I)Landroid/view/View;";
        let target = lookup(VIEW, "findViewById", signature, 1).unwrap();
        assert_eq!(target.call, Call::FindDescendant);
        assert_eq!(
            lookup(ACTIVITY, "findViewById", signature, 1).unwrap().call,
            Call::FindView
        );
        let read =
            |opcode, result| decode(&[opcode, 0, 0x10, result, 0xe], &[], &method, &[target]);
        assert!(read(0x206e, 0x20c).is_ok());
        for op in [0x206f, 0x2070, 0x2071, 0x2072] {
            assert!(read(op, 0x20c).is_err());
        }
        assert!(read(0x206e, 0x20a).is_err());
        assert!(
            lookup(
                VIEW,
                "getLayoutInflater",
                "()Landroid/view/LayoutInflater;",
                0
            )
            .is_err()
        );
        assert!(
            lookup(
                ACTIVITY,
                "inflate",
                "(ILandroid/view/ViewGroup;Z)Landroid/view/View;",
                3
            )
            .is_err()
        );
        assert!(
            lookup(
                "Landroid/view/LayoutInflater;",
                "inflate",
                "(ILandroid/view/ViewGroup;I)Landroid/view/View;",
                3
            )
            .is_err()
        );
    }

    #[test]
    fn query_and_drawing_six_word_calls_require_a_checked_virtual_range() {
        let proto = Proto {
            descriptor: "(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;".into(),
            count: 5,
        };
        let owner = "Landroid/content/ContentResolver;";
        let query = Target::framework(owner, false, "query", &proto).unwrap();
        assert_eq!(query.call, Call::Drop(DropOp::Query));
        assert_eq!(query.argc, 6);
        assert!(Target::framework(owner, false, "delete", &proto).is_err());
        assert!(Target::framework("Landroid/content/Context;", false, "query", &proto).is_err());
        let compile = |target: Target, outs, words: &[u16]| {
            let bytes = words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>();
            Compiler {
                owner: 0,
                listeners: &Default::default(),
                instances: &Default::default(),
                method: 0,
                client: None,
                client_init: None,
                launcher: 0,
                file_callback: false,
                screens: &Default::default(),
                application: None,
                methods: &[Ref {
                    class: 0,
                    name: 0,
                    signature: 0,
                }],
                field_owners: &[],
                inherited: None,
                words: &bytes,
                registers: 8,
                outs,
                types: &[match target.call {
                    Call::Drawing(_) => "Landroid/graphics/Canvas;",
                    _ => owner,
                }],
                targets: &[target],
                fields: &[],
                strings: &[],
                returns: false,
                wide_return: false,
                widths: &[Widths::default()],
            }
            .compile(None)
            .map(|(ops, _)| ops)
        };
        let valid = [0x0674, 0, 2, 0x010c, 0x0e];
        assert!(matches!(
            compile(query, 6, &valid).unwrap().as_slice(),
            [Op::Query(2), Op::Result(1), Op::Return(None)]
        ));
        for first in [
            0x066e, 0x0474, 0x0574, 0x0774, 0x0675, 0x0676, 0x0677, 0x0678,
        ] {
            assert!(compile(query, 6, &[first, 0, 2, 0x010c, 0x0e]).is_err());
        }
        for register in [3, u16::MAX] {
            assert!(compile(query, 6, &[0x0674, 0, register, 0x010c, 0x0e]).is_err());
        }
        for result in [0x010a, 0x010b, 0x080c] {
            assert!(compile(query, 6, &[0x0674, 0, 2, result, 0x0e]).is_err());
        }
        assert!(compile(query, 5, &valid).is_err());
        let shape = Proto {
            descriptor: "(FFFFLandroid/graphics/Paint;)V".into(),
            count: 5,
        };
        for name in ["drawLine", "drawRect", "drawOval"] {
            let t = Target::framework("Landroid/graphics/Canvas;", false, name, &shape).unwrap();
            assert!(Target::framework(owner, false, name, &shape).is_err());
            assert!(matches!(
                compile(t, 6, &[0x0674, 0, 2, 0x0e]).unwrap().as_slice(),
                [Op::DrawRange(2, op), Op::Return(None)] if Call::Drawing(*op) == t.call
            ));
            for opcode in [0x606e, 0x0574, 0x0774, 0x0675, 0x0676, 0x0677, 0x0678] {
                assert!(compile(t, 6, &[opcode, 0, 2, 0x0e]).is_err());
            }
            for first in [3, u16::MAX] {
                assert!(compile(t, 6, &[0x0674, 0, first, 0x0e]).is_err());
            }
            assert!(compile(t, 5, &[0x0674, 0, 2, 0x0e]).is_err());
            assert!(compile(t, 6, &valid).is_err());
        }
        for (method, signature, count) in [
            ("drawArc", "(Landroid/graphics/RectF;FFZLandroid/graphics/Paint;)V", 5),
            ("drawText", "(Ljava/lang/String;IIFFLandroid/graphics/Paint;)V", 6),
            ("drawRoundRect", "(FFFFFFLandroid/graphics/Paint;)V", 7),
        ] {
            let proto = Proto { descriptor: signature.into(), count };
            let target = Target::framework("Landroid/graphics/Canvas;", false, method, &proto).unwrap();
            let argc = count + 1;
            let opcode = u16::from(argc) << 8 | 0x74;
            let first = u16::from(8 - argc);
            let words = [opcode, 0, first, 0x0e];
            assert!(matches!(
                compile(target, argc, &words).unwrap().as_slice(),
                [Op::DrawRange(start, op), Op::Return(None)]
                    if u16::from(*start) == first && op.range() == Some(argc)
            ));
            assert!(compile(target, argc - 1, &words).is_err());
            for bad in [opcode - 256, opcode + 256, opcode + 1, opcode + 2] {
                assert!(compile(target, argc, &[bad, 0, first, 0x0e]).is_err());
            }
            assert!(compile(target, argc, &[opcode, 0, first + 1, 0x0e]).is_err());
            assert!(compile(target, argc, &[opcode, 0, first, 0x0a, 0x0e]).is_err());
        }
        assert!(
            compile(
                Target {
                    call: Call::Resolver,
                    ..query
                },
                6,
                &valid
            )
            .is_err()
        );
    }

    #[test]
    fn cursor_uses_interface_invokes_with_the_declared_result_kind() {
        let methods = [Ref {
            class: 0,
            name: 0,
            signature: 0,
        }];
        for (name, sig, result) in [
            ("getInt", "(I)I", 0x010a),
            ("getString", "(I)Ljava/lang/String;", 0x010c),
        ] {
            let target = Target::framework(
                "Landroid/database/Cursor;",
                false,
                name,
                &Proto {
                    descriptor: sig.into(),
                    count: 1,
                },
            )
            .unwrap();
            let test = |op, arg, r| decode(&[op, 0, arg, r, 0x0e], &[], &methods, &[target]);
            assert!(test(0x2072, 0x10, result).is_ok());
            assert!(test(0x0278, 0, result).is_ok());
            assert!(test(0x206e, 0x10, result).is_err());
            assert!(test(0x2072, 0x10, result ^ 6).is_err());
        }
    }

    #[test]
    fn instance_invokes_require_the_right_opcode_and_no_secondary_edge() {
        let methods = [Ref {
            class: 0,
            name: 0,
            signature: 0,
        }];
        for result in [
            InstanceResult::Init,
            InstanceResult::Marker,
            InstanceResult::Int,
            InstanceResult::Boolean,
        ] {
            let init = result.constructor();
            let targets = [Target {
                call: Call::Instance(0, 2, result),
                argc: 1,
                is_static: false,
                returns: !init,
            }];
            let direct = if init { 0x1070 } else { 0x106e };
            let range = if init { 0x0176 } else { 0x0174 };
            for opcode in [
                0x106e, 0x106f, 0x1070, 0x1071, 0x1072, 0x0174, 0x0175, 0x0176, 0x0177, 0x0178,
            ] {
                assert_eq!(
                    decode(&[opcode, 0, 0], &[], &methods, &targets).is_ok(),
                    opcode == direct || opcode == range
                );
            }
            assert!(decode(&[0x0128, direct, 0, 0], &[], &methods, &targets).is_err());
            assert!(decode(&[direct, 0, 0, 0x000c], &[], &methods, &targets).is_err());
        }
        let fields = [Field::MemberInt(1, 0)];
        for opcode in [0x52, 0x54, 0x55, 0x59, 0x5b, 0x5c] {
            assert_eq!(
                decode_with_owners(&[opcode, 0], &fields, &[], &[], &[0]).is_ok(),
                matches!(opcode, 0x52 | 0x59)
            );
        }
    }

    #[test]
    fn long_constants_moves_conversions_comparison_and_arithmetic_check_both_words() {
        use Long::*;
        for (code, expected) in [
            (&[0x0216, 0xffff][..], Const(2, -1)),
            (
                &[0x0117, 0x4321, 0x8000],
                Const(1, i64::from(i32::MIN) + 0x4321),
            ),
            (
                &[0x0018, 0x3210, 0x7654, 0xba98, 0xfedc],
                Const(0, 0xfedc_ba98_7654_3210u64 as i64),
            ),
            (&[0x0019, 0x8000], Const(0, i64::MIN)),
            (&[0x1204], Move(2, 1)),
            (&[0x0105, 2], Move(1, 2)),
            (&[0x0006, 0, 2], Move(0, 2)),
            (&[0x207d], Neg(0, 2)),
            (&[0x027e], Not(2, 0)),
            (&[0x3281], FromInt(2, 3)),
            (&[0x2384], ToInt(3, 2)),
            (&[0x0331, 0x0200], Compare(3, 0, 2)),
        ] {
            assert!(matches!(read(code).unwrap().as_slice(), [Op::Long(op)] if *op == expected));
            if code.len() > 1 {
                assert!(read(&code[..code.len() - 1]).is_err());
            }
        }
        for i in 0..=10u16 {
            let expected = Math(i as u8, 0, 0, 2);
            for code in [&[0x009b + i, 0x0200][..], &[0x20bb + i]] {
                assert!(
                    matches!(read(code).unwrap().as_slice(), [Op::Long(op)] if *op == expected)
                );
            }
            assert_eq!(read(&[0x30bb + i]).is_ok(), i >= 8);
            assert_eq!(read(&[0x009b + i, 0x0300]).is_ok(), i >= 8);
        }
        for bad in [
            &[0x0316, 0][..],
            &[0x1304],
            &[0x3004],
            &[0x0105, 3],
            &[0x0006, 3, 0],
            &[0x037d],
            &[0x307e],
            &[0x0381],
            &[0x3084],
            &[0x31, 0x0300],
            &[0x039b, 0],
            &[0x009b, 3],
            &[0x030b],
            &[0x0310],
            // A branch may never enter the middle of a const-wide literal.
            &[0x0228, 0x0018, 0, 0, 0, 0, 0x0e],
        ] {
            assert!(read(bad).is_err(), "{bad:x?}");
        }
    }

    #[test]
    fn append_long_requires_the_exact_overload_and_receiver_then_a_pair() {
        let resolve = |owner: &str, desc: &str| {
            Target::framework(
                owner,
                false,
                "append",
                &Proto {
                    descriptor: desc.into(),
                    count: 2,
                },
            )
        };
        let signature = "(J)Ljava/lang/StringBuilder;";
        let target = resolve(strings::BUILDER, signature).unwrap();
        assert_eq!(target.call, Call::Strings(StringOp::AppendLong));
        assert!(!target.is_static && target.returns && target.argc == 3);
        assert!(resolve("Ljava/lang/StringBuffer;", signature).is_err());
        for bad in [
            "(J)V",
            "([J)Ljava/lang/StringBuilder;",
            "(D)Ljava/lang/StringBuilder;",
        ] {
            assert!(resolve(strings::BUILDER, bad).is_err());
        }
        let mut width = Widths::new(strings::BUILDER);
        assert_eq!(width.argument(0, "J").unwrap(), 2);
        let compile = |invoke: u16, packed: u16, result: u16, layout, outs| {
            let bytes = [invoke, 0, packed, result, 0x0011]
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            Compiler {
                owner: 0,
                application: None,
                listeners: &Default::default(),
                instances: &Default::default(),
                method: 0,
                client: None,
                client_init: None,
                launcher: 0,
                file_callback: false,
                screens: &Default::default(),
                methods: &[Ref {
                    class: 1,
                    name: 0,
                    signature: 0,
                }],
                field_owners: &[],
                inherited: None,
                words: &bytes,
                registers: 4,
                outs,
                types: &["Ltest;", strings::BUILDER],
                targets: &[target],
                fields: &[],
                strings: &[],
                returns: true,
                wide_return: false,
                widths: &[layout],
            }
            .compile(None)
        };
        for (invoke, packed) in [(0x306e, 0x0320), (0x0374, 1)] {
            assert!(compile(invoke, packed, 0x0c, width, 3).is_ok());
            for (result, layout, outs) in [
                (0x0a, width, 3),
                (0x0b, width, 3),
                (0x0c, width, 2),
                (0x0c, Widths::default(), 3),
            ] {
                assert!(compile(invoke, packed, result, layout, outs).is_err());
            }
        }
        for (invoke, packed) in [
            (0x306e, 0x0310),
            (0x306e, 0x0322),
            (0x306e, 0x0323),
            (0x306f, 0x0320),
            (0x3070, 0x0320),
            (0x3071, 0x0320),
            (0x3072, 0x0320),
            (0x0374, 2),
            (0x0378, 0),
        ] {
            assert!(compile(invoke, packed, 0x0c, width, 3).is_err());
        }
    }

    #[test]
    fn static_handler_prevents_foreign_writes_and_non_object_access() {
        let decode = |word, public, owner| {
            typed(
                &[word, 0, 0x0e],
                &[Field::ApplicationHandler(public)],
                &[],
                &[],
                &[owner],
                &[],
                None,
            )
        };
        for public in [false, true] {
            for (op, store) in [(0x62, false), (0x69, true)] {
                assert!(matches!(decode(op,public,0).unwrap()[0],
                    Op::StaticHandler {register:0,field:0,store:s} if s == store));
                assert_eq!(decode(op, public, 1).is_ok(), public && !store);
            }
            for bad in [0x60, 0x61, 0x63, 0x67, 0x68, 0x6a, 0x54, 0x5b] {
                assert!(decode(bad, public, 0).is_err());
            }
        }
    }

    #[test]
    fn main_queue_requires_exact_signature_opcode_and_result_kind() {
        let resolve = |owner, name, desc: &str, count| {
            Target::framework(
                owner,
                false,
                name,
                &Proto {
                    descriptor: desc.into(),
                    count,
                },
            )
        };
        let methods = [Ref {
            class: 1,
            name: 0,
            signature: 0,
        }];
        let compile = |target, words: &[u16]| {
            typed(
                words,
                &[],
                &methods,
                &[target],
                &[],
                &[Widths::default()],
                None,
            )
        };
        let looper = "()Landroid/os/Looper;";
        let main = resolve(looper::LOOPER, "getMainLooper", looper, 0).unwrap();
        for valid in [0x71, 0x77] {
            assert!(compile(main, &[valid, 0, 0, 0x0c, 0x0e]).is_ok());
            assert!(compile(main, &[valid, 0, 0, 0x0a, 0x0e]).is_err());
        }
        assert!(compile(main, &[0x106e, 0, 0, 0x0c, 0x0e]).is_err());
        let init = resolve(looper::HANDLER, "<init>", "(Landroid/os/Looper;)V", 1).unwrap();
        for (op, packed) in [(0x2070, 0x10), (0x0276, 0)] {
            assert!(compile(init, &[op, 0, packed, 0x0e]).is_ok());
            assert!(compile(init, &[op, 0, packed, 0x0c, 0x0e]).is_err());
        }
        assert!(compile(init, &[0x206e, 0, 0x10, 0x0e]).is_err());
        let run = resolve(looper::RUNNABLE, "run", "()V", 0).unwrap();
        for opcode in [0x1072, 0x0178] {
            assert!(compile(run, &[opcode, 0, 0, 0x0e]).is_ok());
            assert!(compile(run, &[opcode, 0, 0, 0x0a, 0x0e]).is_err());
        }
        for wrong in [0x106e, 0x1070, 0x1071, 0x1072 + 0x1000, 0x0174, 0x0176] {
            assert!(compile(run, &[wrong, 0, 0, 0x0e]).is_err());
        }
        assert!(resolve(looper::RUNNABLE, "run", "()I", 0).is_err());
        assert!(resolve(looper::RUNNABLE, "run", "(I)V", 1).is_err());
        assert!(resolve("Lx/Runnable;", "run", "()V", 0).is_err());
        let signature = "(Ljava/lang/Runnable;)Z";
        let post = resolve(looper::HANDLER, "post", signature, 1).unwrap();
        for (op, packed) in [(0x206e, 0x10), (0x0274, 0)] {
            assert!(compile(post, &[op, 0, packed, 0x0a, 0x0e]).is_ok());
            assert!(compile(post, &[op, 0, packed, 0x0c, 0x0e]).is_err());
        }
        assert!(compile(post, &[0x2070, 0, 0x10, 0x0e]).is_err());
        assert!(resolve(looper::HANDLER, "post", signature, 2).is_err());
        assert!(resolve("Lx/Handler;", "post", signature, 1).is_err());
        for malformed in [
            "(Ljava/lang/Object;)Z",
            "(Ljava/lang/Runnable;)I",
            "(Ljava/lang/Runnable;)V",
        ] {
            assert!(resolve(looper::HANDLER, "post", malformed, 1).is_err());
        }
        for invalid in ["(Ljava/lang/Runnable;I)Z", "(JLjava/lang/Runnable;)Z"] {
            assert!(resolve(looper::HANDLER, "postDelayed", invalid, 3).is_err());
        }
    }

    #[test]
    fn runtime_processors_require_exact_owner_static_getter_and_virtual_receiver() {
        let owner = "Ljava/lang/Runtime;";
        let lookup = |owner: &str, name: &str, desc: &str| {
            Target::framework(
                owner,
                false,
                name,
                &Proto {
                    descriptor: desc.into(),
                    count: 0,
                },
            )
        };
        let get = lookup(owner, "getRuntime", "()Ljava/lang/Runtime;").unwrap();
        let count = lookup(owner, "availableProcessors", "()I").unwrap();
        assert!(get.is_static && get.returns && get.argc == 0);
        assert!(!count.is_static && count.returns && count.argc == 1);
        assert!(lookup("Ldev/sample/Runtime;", "availableProcessors", "()I").is_err());
        assert!(lookup(owner, "availableProcessors", "()J").is_err());
        assert!(lookup(owner, "getRuntime", "()Ljava/lang/Object;").is_err());
        let methods = [
            Ref {
                class: 1,
                name: 0,
                signature: 0,
            },
            Ref {
                class: 1,
                name: 1,
                signature: 1,
            },
        ];
        let resolve = |words: &[u16]| {
            typed(
                words,
                &[],
                &methods,
                &[get, count],
                &[],
                &[Widths::default(); 2],
                Some(false),
            )
        };
        let code = [0x0071, 0, 0, 0x010c, 0x106e, 1, 1, 0x000a, 0x000f];
        let ops = resolve(&code).unwrap();
        assert!(matches!(
            ops.as_slice(),
            [
                Op::Invoke {
                    target: Call::GetRuntime,
                    argc: 0,
                    ..
                },
                Op::Result(1),
                Op::Invoke {
                    target: Call::AvailableProcessors,
                    argc: 1,
                    ..
                },
                Op::Result(0),
                Op::Return(Some(0))
            ]
        ));
        for (i, word) in [
            (0, 0x006e),
            (4, 0x1071),
            (4, 0x006e),
            (4, 0x206e),
            (7, 0x000b),
        ] {
            let mut bad = code;
            bad[i] = word;
            assert!(resolve(&bad).is_err());
        }
    }

    #[test]
    fn clocks_require_exact_static_targets_and_a_wide_result() {
        use crate::native::Clock::*;
        let system = "Ljava/lang/System;";
        let android = "Landroid/os/SystemClock;";
        let resolve = |owner: &str, name: &str, descriptor: &str, count| {
            Target::framework(
                owner,
                false,
                name,
                &Proto {
                    descriptor: descriptor.into(),
                    count,
                },
            )
        };
        let methods = [Ref {
            class: 1,
            name: 0,
            signature: 0,
        }];
        for (owner, name, expected) in [
            (system, "currentTimeMillis", Call::Millis(Unix)),
            (system, "nanoTime", Call::Nanos(Awake)),
            (android, "elapsedRealtime", Call::Millis(Elapsed)),
            (android, "elapsedRealtimeNanos", Call::Nanos(Elapsed)),
            (android, "uptimeMillis", Call::Millis(Awake)),
        ] {
            let target = resolve(owner, name, "()J", 0).unwrap();
            assert_eq!(target.call, expected);
            assert!(target.is_static && target.returns && target.argc == 0);
            assert!(resolve("Ldev/example/Clock;", name, "()J", 0).is_err());
            assert!(resolve(owner, name, "()I", 0).is_err());
            assert!(resolve(owner, name, "(I)J", 1).is_err());
            let compile = |words: &[u16]| {
                typed(
                    words,
                    &[],
                    &methods,
                    &[target],
                    &[],
                    &[Widths::new("J")],
                    Some(true),
                )
            };
            for opcode in [0x71, 0x77] {
                assert!(matches!(
                    compile(&[opcode, 0, 0, 0x020b, 0x0210]).unwrap().as_slice(),
                    [
                        Op::Invoke { argc: 0, .. },
                        Op::WideResult(2),
                        Op::WideReturn(2)
                    ]
                ));
            }
            for bad in [
                [0x006e, 0, 0, 0x000b, 0x0010],
                [0x1071, 0, 0, 0x000b, 0x0010],
                [0x0071, 0, 0, 0x000a, 0x0010],
                [0x0071, 0, 0, 0x030b, 0x0010],
            ] {
                assert!(compile(&bad).is_err(), "{bad:x?}");
            }
        }
    }

    #[test]
    fn wide_invocation_arguments_results_and_returns_match_the_prototype() {
        let methods = [Ref {
            class: 1,
            name: 0,
            signature: 0,
        }];
        let length = Target::framework(
            "Ljava/io/File;",
            false,
            "length",
            &Proto {
                descriptor: "()J".into(),
                count: 0,
            },
        )
        .unwrap();
        let compile = |code: &[u16]| {
            typed(
                code,
                &[],
                &methods,
                &[length],
                &[],
                &[Widths::new("J")],
                Some(true),
            )
        };
        for opcode in [0x106e, 0x0174] {
            assert!(matches!(
                compile(&[opcode, 0, 3, 0x020b, 0x0210]).unwrap().as_slice(),
                [Op::Invoke { .. }, Op::WideResult(2), Op::WideReturn(2)]
            ));
        }
        for bad in [
            &[0x1070, 0, 3, 0x000b, 0x0010][..],
            &[0x106e, 0, 3, 0x000a, 0x0010],
            &[0x106e, 0, 3, 0x000c, 0x0010],
            &[0x106e, 0, 3, 0x030b, 0x0010],
            &[0x106e, 0, 3, 0x000b, 0x000f],
            &[0x106e, 0, 3, 0x000b, 0x0310],
            &[0x106e, 0, 3, 0, 0x000b, 0x0010],
            &[0x0428, 0x106e, 0, 3, 0x000b, 0x0010],
        ] {
            assert!(compile(bad).is_err(), "{bad:x?}");
        }
        let mut words = Widths::new(STRING);
        assert_eq!(words.argument(0, "J"), Ok(2));
        let target = Target::framework(
            "Ljava/lang/Long;",
            false,
            "toString",
            &Proto {
                descriptor: "(J)Ljava/lang/String;".into(),
                count: 2,
            },
        )
        .unwrap();
        let string = |opcode, args, result| {
            typed(
                &[opcode, 0, args, result, 0x0e],
                &[],
                &methods,
                &[target],
                &[],
                &[words],
                None,
            )
        };
        assert!(string(0x2071, 0x21, 0x000c).is_ok());
        assert!(string(0x0277, 2, 0x000c).is_ok());
        for (opcode, args, result) in [
            (0x2071, 0x20, 0x0c),
            (0x2071, 0x12, 0x0c),
            (0x0277, 3, 0x0c),
            (0x2071, 0x21, 0x0b),
            (0x1071, 0, 0x0c),
        ] {
            assert!(string(opcode, args, result).is_err());
        }
    }

    #[test]
    fn logbook_and_editor_validate_static_interface_and_result_kinds() {
        let log = "Landroid/util/Log;";
        let debug = "(Ljava/lang/String;Ljava/lang/String;)I";
        let target = |class, name, sig: &str| {
            Target::framework(
                class,
                false,
                name,
                &Proto {
                    descriptor: sig.into(),
                    count: 2,
                },
            )
        };
        assert!(target("Ldev/Log;", "d", debug).is_err());
        assert!(target(log, "d", "(Ljava/lang/String;Ljava/lang/Throwable;)I").is_err());
        assert!(target(log, "d", "(Ljava/lang/String;Ljava/lang/String;)V").is_err());
        let invoke = |receiver, opcode, args, result| {
            decode(
                &[opcode, 0, args, result, 0x0e],
                &[],
                &[Ref {
                    class: 1,
                    name: 0,
                    signature: 0,
                }],
                &[receiver],
            )
        };
        let d = target(log, "d", debug).unwrap();
        assert_eq!(d.call, Call::DebugLog);
        assert!(d.returns && d.is_static && d.argc == 2);
        for (op, args) in [(0x2071, 0x10), (0x0277, 0)] {
            assert!(invoke(d, op, args, 0x020a).is_ok());
            assert!(invoke(d, op, args, 0x020b).is_err());
            assert!(invoke(d, op, args, 0x020c).is_err());
        }
        for op in [0x206e, 0x2072, 0x2070, 0x1071] {
            assert!(invoke(d, op, 0, 0x020a).is_err());
        }
        let iface = |owner, name, signature: &str, count| {
            Target::framework(
                owner,
                false,
                name,
                &Proto {
                    descriptor: signature.into(),
                    count,
                },
            )
            .unwrap()
        };
        let store = "Landroid/content/SharedPreferences;";
        let edit = iface(
            store,
            "edit",
            "()Landroid/content/SharedPreferences$Editor;",
            0,
        );
        let has = iface(store, "contains", "(Ljava/lang/String;)Z", 1);
        for (op, args) in [(0x1072, 0), (0x0178, 0)] {
            assert!(invoke(edit, op, args, 0x030c).is_ok());
            assert!(invoke(edit, op, args, 0x030a).is_err());
        }
        for (op, args) in [(0x2072, 0x0010), (0x0278, 0)] {
            assert!(invoke(has, op, args, 0x030a).is_ok());
            assert!(invoke(has, op, args, 0x030c).is_err());
        }
        for op in [0x106e, 0x1070, 0x0174, 0x0176] {
            assert!(invoke(edit, op, 0, 0x030c).is_err());
        }
    }

    #[test]
    fn guarded_decimal_and_string_equality_require_their_exact_call_modes_and_results() {
        let call = |owner, name, signature: &str, code, result| {
            let target = Target::framework(
                owner,
                false,
                name,
                &Proto {
                    descriptor: signature.into(),
                    count: 1,
                },
            )
            .unwrap();
            decode(
                &[code, 0, 0, result, 0x0e],
                &[],
                &[Ref {
                    class: 1,
                    name: 0,
                    signature: 0,
                }],
                &[target],
            )
        };
        let parse = |op, result| {
            call(
                "Ljava/lang/Integer;",
                "parseInt",
                "(Ljava/lang/String;)I",
                op,
                result,
            )
        };
        let equals = |op, result| call(STRING, "equals", "(Ljava/lang/Object;)Z", op, result);
        for op in [0x1071, 0x0177] {
            assert!(parse(op, 0x020a).is_ok());
            assert!(parse(op, 0x020c).is_err());
        }
        for op in [0x206e, 0x0274] {
            assert!(equals(op, 0x020a).is_ok());
            assert!(equals(op, 0x020c).is_err());
        }
        for op in [0x206f, 0x2070, 0x2071, 0x2072, 0x0278] {
            assert!(equals(op, 0x020a).is_err());
        }
        assert!(parse(0x106e, 0x020a).is_err());
    }

    #[test]
    fn tune_listener_methods_are_exact_void_interface_calls() {
        let signature = "(Landroid/content/SharedPreferences$OnSharedPreferenceChangeListener;)V";
        for (name, expected) in [
            ("registerOnSharedPreferenceChangeListener", Access::Register),
            (
                "unregisterOnSharedPreferenceChangeListener",
                Access::Unregister,
            ),
        ] {
            let resolve = |owner, descriptor: &str| {
                Target::framework(
                    owner,
                    false,
                    name,
                    &Proto {
                        descriptor: descriptor.into(),
                        count: 1,
                    },
                )
            };
            let target = resolve(preferences::STORE, signature).unwrap();
            assert_eq!(target.call, Call::Preferences(expected));
            assert!(!target.is_static && !target.returns && target.argc == 2);
            assert!(resolve(preferences::STORE, "(Ljava/lang/Object;)V").is_err());
            assert!(resolve("Lfoo/SharedPreferences;", signature).is_err());
            let invoke = |op, result| {
                decode(
                    &[op, 0, 0, result, 0x0e],
                    &[],
                    &[Ref {
                        class: 1,
                        name: 0,
                        signature: 0,
                    }],
                    &[target],
                )
            };
            for op in [0x2072, 0x0278] {
                assert!(invoke(op, 0x0000).is_ok());
                assert!(invoke(op, 0x020a).is_err());
                assert!(invoke(op, 0x020c).is_err());
            }
            for op in [0x206e, 0x2070, 0x2071, 0x0274, 0x0277] {
                assert!(invoke(op, 0x0000).is_err());
            }
        }
    }

    #[test]
    fn default_preferences_require_one_context_static_call_and_reference_result() {
        let owner = "Landroid/preference/PreferenceManager;";
        for (name, signature, operation) in [
            (
                "getDefaultSharedPreferences",
                "(Landroid/content/Context;)Landroid/content/SharedPreferences;",
                Access::DefaultStore,
            ),
            (
                "getDefaultSharedPreferencesName",
                "(Landroid/content/Context;)Ljava/lang/String;",
                Access::DefaultName,
            ),
        ] {
            let resolve = |class, descriptor: &str| {
                Target::framework(
                    class,
                    false,
                    name,
                    &Proto {
                        descriptor: descriptor.into(),
                        count: 1,
                    },
                )
            };
            let target = resolve(owner, signature).unwrap();
            assert_eq!(target.call, Call::Preferences(operation));
            assert!(target.is_static && target.returns && target.argc == 1);
            for wrong in [
                "Landroidx/preference/PreferenceManager;",
                "Landroid/content/Context;",
                "Ldev/PreferenceManager;",
            ] {
                assert!(resolve(wrong, signature).is_err());
            }
            assert!(resolve(owner, "(Landroid/content/Context;)Ljava/lang/Object;").is_err());
            let invoke = |op, result| {
                decode(
                    &[op, 0, 2, result, 0x0e],
                    &[],
                    &[Ref {
                        class: 1,
                        name: 0,
                        signature: 0,
                    }],
                    &[target],
                )
            };
            for op in [0x1071, 0x0177] {
                assert!(matches!(invoke(op,0x010c).unwrap().as_slice(), [
                    Op::Invoke {target: Call::Preferences(x),argc: 1,args:[2,..]},
                    Op::Result(1), Op::Return(None)
                ] if *x == operation));
                for wrong in [0x010a, 0x010b] {
                    assert!(invoke(op, wrong).is_err());
                }
            }
            for op in [0x106e, 0x1070, 0x1072, 0x0174, 0x0178, 0x2071, 0x0277] {
                assert!(invoke(op, 0x010c).is_err());
            }
        }
    }

    #[test]
    fn loader_tests_bind_exact_descriptors_and_bounded_registers() {
        let decode = |class: &str, code: &[u16]| -> Result<Vec<Op>> {
            let bytes: Vec<_> = code.iter().flat_map(|w| w.to_le_bytes()).collect();
            Compiler {
                owner: 0,
                application: None,
                listeners: &Default::default(),
                instances: &Default::default(),
                method: 0,
                client: None,
                client_init: None,
                launcher: 0,
                file_callback: false,
                screens: &Default::default(),
                methods: &[],
                field_owners: &[],
                inherited: None,
                words: &bytes,
                registers: 2,
                outs: 0,
                types: &["Lapp/Query;", class],
                targets: &[],
                fields: &[],
                strings: &[],
                returns: true,
                wide_return: false,
                widths: &[],
            }
            .compile(None)
            .map(|(ops, _)| ops)
        };
        let code = [0x1020, 1, 0x000f];
        for (descriptor, expected) in [
            ("Ljava/lang/ClassLoader;", LoaderClass::Java),
            ("Ldalvik/system/BaseDexClassLoader;", LoaderClass::BaseDex),
            ("Ldalvik/system/DexClassLoader;", LoaderClass::Dex),
            ("Ldalvik/system/PathClassLoader;", LoaderClass::Path),
        ] {
            let ops = decode(descriptor, &code).unwrap();
            assert!(
                matches!(&ops[..], [Op::LoaderTest {dst:0,object:1,class},Op::Return(Some(0))] if *class == expected)
            );
            #[cfg(any(unix, windows))]
            crate::native::method_sizes(
                Method {
                    registers: 2,
                    params: 1,
                    pairs: 0,
                    guard: None,
                    ops,
                },
                vec![true, true],
            );
        }
        for wrong in [
            "Lapp/ClassLoader;",
            "Ldalvik/system/InMemoryDexClassLoader;",
            "Ljava/lang/Class;",
            "[Ljava/lang/ClassLoader;",
        ] {
            assert!(decode(wrong, &code).is_err());
        }
        for bad in [
            &[0x1020][..],
            &[0x1020, 2, 0xf],
            &[0x1220, 1, 0xf],
            &[0x2020, 1, 0xf],
            &[0x0228, 0x1020, 1, 0xf],
        ] {
            assert!(decode("Ljava/lang/ClassLoader;", bad).is_err());
        }
    }

    #[test]
    fn signed_class_path_load_class_requires_exact_virtual_string_import() {
        let owner = "Ljava/lang/ClassLoader;";
        let resolve = |owner, sig: &str| {
            Target::framework(
                owner,
                false,
                "loadClass",
                &Proto {
                    descriptor: sig.into(),
                    count: 1,
                },
            )
        };
        let sig = "(Ljava/lang/String;)Ljava/lang/Class;";
        let target = resolve(owner, sig).unwrap();
        assert_eq!(target.call, Call::LoadClass);
        assert!(target.returns && !target.is_static && target.argc == 2);
        assert!(resolve("Lfoo/ClassLoader;", sig).is_err());
        assert!(resolve(owner, "(Ljava/lang/String;Z)Ljava/lang/Class;").is_err());
        assert!(resolve(owner, "(Ljava/lang/String;)Ljava/lang/Object;").is_err());
        let compile = |opcode, regs, result| {
            decode(
                &[opcode, 0, regs, result, 0x0e],
                &[],
                &[Ref {
                    class: 1,
                    name: 0,
                    signature: 0,
                }],
                &[target],
            )
        };
        for (op, regs) in [(0x206e, 0x0010), (0x0274, 0)] {
            assert!(matches!(
                &compile(op, regs, 0x020c).unwrap()[..],
                [
                    Op::Invoke {
                        target: Call::LoadClass,
                        argc: 2,
                        ..
                    },
                    Op::Result(2),
                    Op::Return(None)
                ]
            ));
            assert!(compile(op, regs, 0x020a).is_err());
            assert!(compile(op, regs, 0x020b).is_err());
        }
        for wrong in [
            0x106e, 0x206f, 0x2070, 0x2071, 0x2072, 0x0174, 0x0275, 0x0276, 0x0277, 0x0278,
        ] {
            assert!(compile(wrong, 0, 0x020c).is_err());
        }
    }

    #[test]
    fn class_queries_require_exact_owners_and_virtual_reference_results() {
        for (owner, name, signature, call) in [
            (
                "Landroid/content/Context;",
                "getClassLoader",
                "()Ljava/lang/ClassLoader;",
                Call::GetClassLoader,
            ),
            (
                "Ljava/lang/Object;",
                "getClass",
                "()Ljava/lang/Class;",
                Call::GetClass,
            ),
            (
                "Ljava/lang/Class;",
                "getName",
                "()Ljava/lang/String;",
                Call::ClassName,
            ),
        ] {
            let proto = Proto {
                descriptor: signature.into(),
                count: 0,
            };
            let target = Target::framework(owner, false, name, &proto).unwrap();
            assert_eq!(target.call, call);
            assert!(target.returns && !target.is_static && target.argc == 1);
            for wrong in [
                "Lfoo/Object;",
                "Ljava/lang/ClassLoader;",
                "Landroid/content/Context;",
            ] {
                if wrong != owner {
                    assert!(Target::framework(wrong, false, name, &proto).is_err());
                }
            }
            let integer = Proto {
                descriptor: "()I".into(),
                count: 0,
            };
            assert!(Target::framework(owner, false, name, &integer).is_err());
            let compile = |words: &[u16]| {
                decode(
                    words,
                    &[],
                    &[Ref {
                        class: 1,
                        name: 0,
                        signature: 0,
                    }],
                    &[target],
                )
            };
            for opcode in [0x106e, 0x0174] {
                assert!(matches!(&compile(&[opcode, 0, 2, 0x0e]).unwrap()[..],
                    [Op::Invoke { target, argc: 1, .. }, Op::Return(None)] if *target == call));
                assert!(matches!(
                    &compile(&[opcode, 0, 2, 0x10c, 0x0e]).unwrap()[..],
                    [Op::Invoke { .. }, Op::Result(1), Op::Return(None)]
                ));
                assert!(compile(&[opcode, 0, 2, 0x10a, 0x0e]).is_err());
                assert!(compile(&[opcode, 0, 4, 0x0e]).is_err());
            }
            for wrong in [
                0x106f, 0x1070, 0x1071, 0x1072, 0x0175, 0x0176, 0x0177, 0x0178, 0x206e,
            ] {
                assert!(compile(&[wrong, 0, 0, 0x0e]).is_err());
            }
        }
    }

    #[test]
    fn static_context_accepts_only_typed_object_access_in_the_owning_class() {
        let read =
            |op, field, owner| decode_with_owners(&[op, 0, 0x0e], &[field], &[], &[], &[owner]);
        for op in [0x362, 0x369] {
            assert!(matches!(&read(op, Field::AppContext, 0).unwrap()[..],
                [Op::StaticContext { register: 3, field: 0, store }, Op::Return(None)] if *store == (op == 0x369)));
            assert_eq!(read(op, Field::AppContext, 1).err(), Some(Bad));
            assert_eq!(read(op, Field::Int, 0).err(), Some(Bad));
        }
        for op in [0x60, 0x63, 0x54, 0x5b, 0x462, 0x469] {
            assert_eq!(read(op, Field::AppContext, 0).err(), Some(Bad));
        }
        for field in [
            Field::Static(0),
            Field::Literal(0),
            Field::View,
            Field::Utf8,
        ] {
            assert_eq!(read(0x69, field, 0).err(), Some(Bad));
        }
    }

    #[test]
    fn get_application_requires_a_virtual_activity_call_and_exact_result_type() {
        let resolve = |owner, own, result: &str| {
            Target::framework(
                owner,
                own,
                "getApplication",
                &Proto {
                    descriptor: result.into(),
                    count: 0,
                },
            )
        };
        let result = "()Landroid/app/Application;";
        let reference = Ref {
            class: 1,
            name: 0,
            signature: 0,
        };
        for (owner, own) in [
            (ACTIVITY, false),
            (LIST_ACTIVITY, false),
            ("Ldev/Screen;", true),
        ] {
            let target = resolve(owner, own, result).unwrap();
            assert_eq!(target.call, Call::GetApplication);
            assert!(!target.is_static && target.returns && target.argc == 1);
            let invoke = |op| {
                decode(
                    &[op, 0, 2, 0x010c, 0x000e],
                    &[],
                    core::slice::from_ref(&reference),
                    &[target],
                )
            };
            for op in [0x106e, 0x0174] {
                assert!(matches!(
                    invoke(op).unwrap().as_slice(),
                    [
                        Op::Invoke {
                            target: Call::GetApplication,
                            argc: 1,
                            args: [2, ..]
                        },
                        Op::Result(1),
                        Op::Return(None)
                    ]
                ));
            }
            for op in [
                0x106f, 0x1070, 0x1071, 0x1072, 0x0175, 0x0176, 0x0177, 0x0178, 0x206e,
            ] {
                assert!(invoke(op).is_err());
            }
        }
        for owner in [
            CONTEXT,
            APPLICATION,
            "Landroid/app/Service;",
            "Ldev/Screen;",
        ] {
            assert!(resolve(owner, false, result).is_err());
        }
        assert!(resolve(ACTIVITY, false, "()Landroid/content/Context;").is_err());
    }

    #[test]
    fn margin_screen_accepts_only_typed_constructor_and_instance_reads() {
        let reference = Ref {
            class: 1,
            name: 0,
            signature: 0,
        };
        let proto = |descriptor: &str, count| Proto {
            descriptor: descriptor.into(),
            count,
        };
        let ctor = display::resolve(display::TYPED, "<init>", &proto("()V", 0)).unwrap();
        let invoke = |op, target| {
            decode(
                &[op, 0, 2, 0x000e],
                &[],
                core::slice::from_ref(&reference),
                &[target],
            )
        };
        assert_eq!(ctor.call, Call::TypedInit);
        assert!(!ctor.is_static && !ctor.returns);
        let theme = display::resolve(
            CONTEXT,
            "getTheme",
            &proto("()Landroid/content/res/Resources$Theme;", 0),
        )
        .unwrap();
        for op in [0x1070, 0x0176] {
            assert!(invoke(op, ctor).is_ok());
            assert!(invoke(op, theme).is_err());
        }
        for op in [0x106e, 0x0174] {
            assert!(invoke(op, ctor).is_err());
            assert!(invoke(op, theme).is_ok());
        }
        for op in [0x106f, 0x1071, 0x1072, 0x0175, 0x0177, 0x0178, 0x2070] {
            assert!(invoke(op, ctor).is_err());
            assert!(invoke(op, theme).is_err());
        }
        assert!(display::resolve(CONTEXT, "<init>", &proto("()V", 0)).is_none());
        assert!(display::resolve(display::TYPED, "<init>", &proto("(I)V", 1)).is_none());
        let field = display::field(display::TYPED, "resourceId", "I").unwrap();
        assert!(display::field(CONTEXT, "resourceId", "I").is_none());
        assert!(display::field(display::TYPED, "resourceId", "J").is_none());
        assert!(display::field(display::TYPED, "data", "I").is_none());
        assert!(matches!(
            with_fields(&[0x1052, 0, 0x0e], &[field]).unwrap()[0],
            Op::DisplayRead {
                member: Attribute::ResourceId,
                ..
            }
        ));
        for op in [0x1054, 0x1059, 0x0060, 0x0067] {
            assert!(with_fields(&[op, 0, 0x0e], &[field]).is_err());
        }
    }

    #[test]
    fn android_geometry_fields_require_exact_float_instance_access() {
        for (owner, name) in [
            ("Landroid/graphics/RectF;", "left"),
            ("Landroid/graphics/Paint$FontMetrics;", "ascent"),
        ] {
            let field = graphics::field(owner, name, "F").unwrap();
            assert!(graphics::field(owner, name, "I").is_none());
            assert!(graphics::field("Lexample/RectF;", name, "F").is_none());
            for (opcode, writing) in [(0x1052, false), (0x1059, true)] {
                assert!(matches!(
                    with_fields(&[opcode, 0, 0x0e], &[field]).unwrap()[0],
                    Op::GraphicAccess { reg: 0, actor: 1, write, .. } if write == writing
                ));
            }
            for bad in [0x1053, 0x1054, 0x105a, 0x105b, 0x0060, 0x0067] {
                assert!(with_fields(&[bad, 0, 0x0e], &[field]).is_err());
            }
        }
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
    fn wide_fields_and_double_literals_require_an_owned_slot_and_two_words() {
        let field = |opcode, kind, owner| {
            decode_with_owners(&[opcode, 0, 0x000e], &[kind], &[], &[], &[owner])
        };
        for (opcode, writing) in [(0x3053, false), (0x305a, true)] {
            let ops = field(opcode, Field::Wide, 0).unwrap();
            assert!(matches!(ops[0], Op::Field { actor:3, register:0, field:0, store } if store == writing));
            assert!(field(opcode, Field::Wide, 1).is_err());
            assert!(field(opcode | 0x0300, Field::Wide, 0).is_err());
            assert!(field(opcode, Field::Float, 0).is_err());
        }
        for opcode in [0x3052, 0x3054, 0x3055, 0x3059, 0x305b, 0x305c, 0x0062] {
            assert!(field(opcode, Field::Wide, 0).is_err());
        }
        let constant = Field::StaticLong(i64::MIN);
        assert!(matches!(field(0x61, constant, 0).unwrap()[0], Op::Long(Long::Const(0, i64::MIN))));
        assert!(field(0x61, constant, 1).is_err());
        for bad in [0x0361, 0x60, 0x62, 0x68, 0x52, 0x54, 0x53, 0x5a, 0x5b] {
            assert!(field(bad, constant, 0).is_err());
        }
        let literal = Field::Doubles(Some(1));
        assert!(matches!(field(0x0062, literal, 0).unwrap()[0], Op::StaticDoubles(0, 1)));
        assert!(field(0x0062, literal, 1).is_err());
        assert!(field(0x0062, Field::Doubles(None), 0).is_err());
        assert!(field(0x0069, literal, 0).is_err());
        let fetch = |opcode, source| decode_with_owners(&[opcode, source, 0x000e], &[], &[], &[], &[]);
        assert!(matches!(fetch(0x0045, 0x0302).unwrap()[0], Op::GetDouble(0, 2, 3)));
        assert!(fetch(0x0345, 0x0302).is_err());
        assert!(fetch(0x0045, 0x0402).is_err());
        assert!(fetch(0x0045, 0x0304).is_err());
        assert!(fetch(0x004c, 0x0302).is_err());
    }

    #[test]
    fn unary_12x_checks_both_nibbles_and_both_words_of_wide_conversions() {
        for (opcode, expected) in [
            (0x7b, Unary::NegInt),
            (0x7c, Unary::NotInt),
            (0x7f, Unary::NegFloat),
            (0x82, Unary::IntToFloat),
            (0x87, Unary::FloatToInt),
            (0x8d, Unary::IntToByte),
            (0x8e, Unary::IntToChar),
            (0x8f, Unary::IntToShort),
        ] {
            // B|A|op occupies one code unit. The low nibble A is the destination.
            let code = [0x1300 | opcode, 0x3300 | opcode, 0x000e];
            assert!(matches!(
                read(&code).unwrap().as_slice(),
                [Op::Unary(a, 3, 1), Op::Unary(b, 3, 3), Op::Return(None)]
                    if *a == expected && *b == expected
            ));
            for bad in [0x0400, 0x4000, 0xff00] {
                assert_eq!(read(&[bad | opcode]).unwrap_err(), Bad);
            }
        }
        for opcode in [0x80, 0x83, 0x85, 0x86, 0x88, 0x89, 0x8a, 0x8b, 0x8c] {
            assert!(matches!(
                read(&[0x2000 | opcode]).unwrap().as_slice(),
                [Op::Decimal(DecimalOp::Convert(c, 0, 2))] if u16::from(*c) == opcode
            ));
            // At least one input or output must span two registers.
            assert_eq!(read(&[0x3300 | opcode]).unwrap_err(), Bad);
        }
    }

    #[test]
    fn float_comparisons_validate_all_three_registers_and_the_instruction_boundary() {
        for opcode in [0x2d, 0x2e] {
            let code = [0x0300 | opcode, 0x0201, 0x0338, 2, 0x000e];
            assert!(matches!(
                read(&code).unwrap().as_slice(),
                [
                    Op::CompareFloat { dst: 3, left: 1, right: 2, nan_greater },
                    Op::If { left: 3, target: 2, .. },
                    Op::Return(None),
                ] if *nan_greater == (opcode == 0x2e)
            ));
            for bad in [
                &[opcode][..],
                &[0x0400 | opcode, 0x0201],
                &[opcode, 0x0204],
                &[opcode, 0x0401],
                &[0x0228, opcode, 0x0201, 0x000e], // goto into the second word
            ] {
                assert_eq!(read(bad).unwrap_err(), Bad);
            }
        }
        for opcode in 0x2f..=0x30 {
            assert!(matches!(
                read(&[opcode, 0x0200]).unwrap().as_slice(),
                [Op::Decimal(DecimalOp::Compare(gt, 0, 0, 2))] if *gt == (opcode == 0x30)
            ));
            assert_eq!(read(&[opcode, 0x0300]).unwrap_err(), Bad);
        }
        for n in 0..5 {
            for code in [&[0x00ab+n, 0x0200][..], &[0x20cb+n]] {
                assert!(matches!(
                    read(code).unwrap().as_slice(),
                    [Op::Decimal(DecimalOp::Math(op, 0, 0, 2))] if u16::from(*op) == n
                ));
            }
            assert_eq!(read(&[0x30cb+n]).unwrap_err(), Bad);
            assert_eq!(read(&[0x03ab+n, 0x0200]).unwrap_err(), Bad);
        }
    }

    #[test]
    fn switch_targets_are_relative_to_the_opcode_including_back_edges_and_default() {
        let packed = [
            0x1012, 0x022b, 5, 0, 0x0e, 0, // default, then alignment
            0x0100, 2, 0xffff, 0xffff, 0xffff, 0xffff, 3, 0,
        ];
        assert!(matches!(
            read(&packed).unwrap().as_slice(),
            [
                Op::Const(0, 1),
                Op::Case {
                    register: 2,
                    key: -1,
                    target: 0
                },
                Op::Case {
                    register: 2,
                    key: 0,
                    target: 3
                },
                Op::Return(None),
            ]
        ));
        let sparse = [
            0x012c, 6, 0, 0x0228, 0x0e, 0x0e, 0x0200, 2, 0, 0x8000, 0xffff, 0x7fff, 4, 0, 5, 0,
        ];
        assert!(matches!(
            read(&sparse).unwrap().as_slice(),
            [
                Op::Case {
                    register: 1,
                    key: i32::MIN,
                    target: 3
                },
                Op::Case {
                    register: 1,
                    key: i32::MAX,
                    target: 4
                },
                Op::Goto(4),
                Op::Return(None),
                Op::Return(None),
            ]
        ));
    }

    #[test]
    fn switch_rejects_bad_keys_offsets_alignment_fallthrough_and_truncation() {
        let packed = [
            0x012b, 6, 0, 0x0128, 0x0e, 0, 0x0100, 2, 0xfffe, 0x7fff, 3, 0, 4, 0,
        ];
        assert!(read(&packed).is_ok());
        for end in 1..packed.len() {
            assert!(read(&packed[..end]).is_err(), "prefix {end}");
        }
        for (offset, bad) in [
            (0, 0x042b), // register outside this frame
            (1, 0),
            (1, 3),
            (2, 0x8000), // invalid payload pointer
            (3, 0x0228),
            (3, 0x0328), // goto padding or data
            (4, 0x0012), // default falls through to data
            (6, 0x0200),
            (7, 0),
            (7, u16::MAX),
            (8, 0xffff), // packed range overflows i32
            (10, 1),
            (10, 2), // switch operands
            (10, 5),
            (10, 6),
            (10, 13), // padding and data
            (10, 14),
            (11, 0x8000),
            (11, 0x7fff),
        ] {
            let mut input = packed;
            input[offset] = bad;
            assert!(read(&input).is_err(), "{offset} {bad}");
        }
        let mut odd = packed.to_vec();
        odd.remove(5);
        odd[1] = 5;
        assert!(read(&odd).is_err());
        let mut sparse = [0x2c, 4, 0, 0x0e, 0x0200, 2, 1, 0, 2, 0, 3, 0, 3, 0];
        assert!(read(&sparse).is_ok());
        for key in [0, 1] {
            sparse[8] = key;
            assert!(read(&sparse).is_err());
        }
    }

    #[test]
    fn switch_cannot_enter_move_result_without_its_producer() {
        let mut input = [0x2b, 8, 0, 0x24, 0, 0, 0x010c, 0x0e, 0x0100, 1, 0, 0, 3, 0];
        assert!(read(&input).is_ok());
        input[12] = 6;
        assert_eq!(read(&input).err(), Some(Bad));
    }

    #[test]
    fn switch_payloads_are_disjoint_and_cover_the_exact_tail_in_any_order() {
        let code = [
            0x2b, 14, 0, 0x2c, 5, 0, 0x0e, 0, 0x0200, 1, 3, 0, 3, 0, 0x0100, 1, 4, 0, 3, 0,
        ];
        assert!(read(&code).is_ok());
        let mut alias = code.to_vec();
        alias[0] = 0x2c;
        alias[1] = 8;
        alias.truncate(14);
        assert!(read(&alias).is_err());
        let mut overlap = code.to_vec();
        overlap[1] = 10;
        overlap[10] = 0x0100;
        overlap[11] = 1;
        overlap[14] = 3;
        overlap[15] = 0;
        overlap.truncate(16);
        assert!(read(&overlap).is_err());
        let mut gap = code.to_vec();
        gap.splice(14..14, [0, 0]);
        gap[1] = 16;
        assert!(read(&gap).is_err());
        let mut trailing = code.to_vec();
        trailing.push(0x0e);
        assert!(read(&trailing).is_err());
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
