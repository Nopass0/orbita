//! Typed terminal exceptions for content streams and Android intents.
//! Decimal parsing also permits one straight-line recovery with a forward join.
//! No general throw, rethrow or nested try. A single discard handler
//! for proven local Application references is decoded separately.
use super::*;

#[derive(Clone, Copy)]
pub(in crate::dex) struct Pending {
    first: usize,
    limit: usize,
    pub(in crate::dex) handler: usize,
    kind: Fault,
}

pub(super) fn parse(d: &File<'_>, code: usize, words: usize, types: &[&str]) -> Result<Pending> {
    parse_table(d, code, words, types, false)
}

pub(super) fn parse_screen(
    d: &File<'_>,
    code: usize,
    words: usize,
    types: &[&str],
) -> Result<Pending> {
    parse_table(d, code, words, types, true)
}

fn parse_table(
    d: &File<'_>,
    code: usize,
    words: usize,
    types: &[&str],
    screen: bool,
) -> Result<Pending> {
    let mut at = code
        .checked_add(words.checked_mul(2).ok_or(Bad)?)
        .ok_or(Bad)?;
    if words % 2 != 0 {
        if d.u16(at)? != 0 {
            return Err(Bad);
        }
        at += 2;
    }
    // Exactly one try_item and one list. No extra catch-all. An Activity
    // may share its normal finish tail with an empty discard handler.
    d.at(at, 10)?;
    let first = d.word(at)?;
    let limit = first.checked_add(d.u16(at + 4)?).ok_or(Bad)?;
    if first >= limit || limit >= words || d.u16(at + 6)? != 1 {
        return Err(Bad);
    }
    let completion = screen && d.at(at + 8, 2)? == [1, 0];
    let paired = match d.at(at + 8, 2)? {
        [1, 0] if completion => false,
        [1, 1] => false,
        [1, 2] => true,
        _ => return Err(Error::Version),
    };
    at += 10;
    let leb = |p: &mut usize| -> Result<usize> {
        let start = *p;
        let value = d.leb(p)?;
        if *p - start > 1 && d.0[*p - 1] == 0 {
            return Err(Bad);
        }
        Ok(value)
    };
    if completion {
        if leb(&mut at)? != limit {
            return Err(Error::Version);
        }
        return Ok(Pending {
            first,
            limit,
            handler: limit,
            kind: Fault::Finish,
        });
    }
    let kind = match *types.get(leb(&mut at)?).ok_or(Bad)? {
        "Ljava/net/URISyntaxException;" if !paired => Fault::UriSyntax,
        "Ljava/lang/NumberFormatException;" if !paired => Fault::Number,
        "Ljava/io/IOException;" if !paired => Fault::Io,
        "Ljava/io/FileNotFoundException;" if !paired => Fault::Missing,
        "Landroid/content/ActivityNotFoundException;" => Fault::NoActivity,
        "Landroid/content/pm/PackageManager$NameNotFoundException;" if !paired => Fault::NoPackage,
        _ => return Err(Error::Version),
    };
    let handler = leb(&mut at)?;
    // D8 may combine ActivityNotFoundException and SecurityException
    // in one terminal catch. A denial from Orbita's trusted UI is never
    // reflected back as a Java exception.
    if paired
        && (types.get(leb(&mut at)?).copied() != Some("Ljava/lang/SecurityException;")
            || leb(&mut at)? != handler)
    {
        return Err(Error::Version);
    }
    if handler < limit || handler >= words {
        return Err(Bad);
    }
    Ok(Pending {
        first,
        limit,
        handler,
        kind,
    })
}

pub(super) fn private_streams(ops: &[Op]) -> bool {
    let mut has_stream = false;
    for op in ops {
        match op {
            Op::Invoke {
                target: Call::File(kind),
                ..
            } => has_stream |= kind.stream(),
            Op::Invoke {
                target: Call::Drop(kind),
                ..
            } if FileOp::input(*kind).is_some() => has_stream = true,
            Op::Invoke {
                target: Call::Bytes(_),
                ..
            }
            | Op::NewBytes(..)
            | Op::GetByte(..)
            | Op::PutByte(..)
            | Op::Unary(Unary::IntToByte, ..)
            | Op::ArrayLength(..)
            | Op::NewString(..)
            | Op::NewBuffer(..)
            | Op::Utf8(..)
            | Op::Move(..)
            | Op::Const(..)
            | Op::Label(..)
            | Op::Result(..)
            | Op::WideResult(..)
            | Op::Long(..)
            | Op::NewPrivate(..)
            | Op::Math { .. }
            | Op::Literal { .. }
            | Op::Nop => (),
            Op::Field { .. } => (),
            _ => return false,
        }
    }
    has_stream
}

impl Guard {
    /// A non-terminal catch is safe only with a single protected call,
    /// a normal path skipping the handler, and no other path into it.
    /// The application verifier checks the types on both incoming edges.
    pub(in crate::dex::read) fn decimal_join(self, ops: &[Op]) -> Result<usize> {
        let first = usize::from(self.first);
        let limit = usize::from(self.limit);
        let handler = usize::from(self.handler);
        let Some(&Op::Goto(join)) = ops.get(limit) else {
            return Err(Error::Version);
        };
        let join = usize::from(join);
        if self.kind != Fault::Number
            || limit != first + 1
            || handler != limit + 1
            || handler >= join
            || join >= ops.len()
            || !matches!(
                ops.get(first),
                Some(Op::Invoke {
                    target: Call::Strings(StringOp::ParseDecimal),
                    argc: 1,
                    ..
                })
            )
            || matches!(ops[handler], Op::Result(_) | Op::WideResult(_))
            || matches!(ops[join], Op::Result(_) | Op::WideResult(_))
            || ops[handler..join].iter().enumerate().any(|(index, op)| {
                op.branch_target().is_some()
                    || matches!(op, Op::Return(_))
                    || (index != 0 && matches!(op, Op::DiscardException(_)))
            })
            || ops
                .iter()
                .filter_map(|op| op.branch_target())
                .any(|to| (limit..join).contains(&usize::from(to)))
        {
            return Err(Error::Version);
        }
        Ok(join)
    }
}

impl Pending {
    pub(super) fn file_io(self) -> bool {
        matches!(self.kind, Fault::Io | Fault::Missing)
    }

    pub(super) fn decimal(self) -> bool {
        self.kind == Fault::Number
    }

    pub(super) fn lookup(self) -> bool {
        self.kind == Fault::NoPackage
    }

    pub(super) fn own_package(mut self) -> Result<Self> {
        if !self.lookup() {
            return Err(Error::Version);
        }
        self.kind = Fault::OwnPackage;
        Ok(self)
    }

    pub(super) fn uri(self) -> bool {
        self.kind == Fault::UriSyntax
    }

    pub(super) fn finish(self) -> bool {
        self.kind == Fault::Finish
    }

    pub(super) fn dispatch(self) -> bool {
        self.kind == Fault::NoActivity
    }
    // Only the manifest Application's verifier may request this shape.
    // Exactly one catch-all, with no typed alternatives. The handler must
    // immediately rejoin after discarding the exception register. The
    // typed pre-super verifier proves every protected operation separately.
    pub(super) fn context_setup(d: &File<'_>, code: usize, words: usize) -> Result<Self> {
        Self::first_context_handler(d, code, words, 1)
    }

    // The executable linker always requires exactly one try_item. Static
    // inspection may inspect the first item in a method with more handlers.
    pub(super) fn first_context_handler(
        d: &File<'_>,
        code: usize,
        words: usize,
        tries: usize,
    ) -> Result<Self> {
        if !(1..=16).contains(&tries) {
            return Err(Bad);
        }
        let mut at = code
            .checked_add(words.checked_mul(2).ok_or(Bad)?)
            .ok_or(Bad)?;
        if words % 2 != 0 {
            if d.u16(at)? != 0 {
                return Err(Bad);
            }
            at += 2;
        }
        let first = d.word(at)?;
        let limit = first.checked_add(d.u16(at + 4)?).ok_or(Bad)?;
        let list = at + 8 * tries;
        if first >= limit
            || limit >= words
            || d.u16(at + 6)? != 1
            || d.at(list, 2)? != [tries as u8, 0]
        {
            return Err(Error::Framework);
        }
        let handler = usize::from(d.at(list + 2, 1)?[0]);
        if handler >= 128 || handler != limit + 1 || handler + 1 >= words {
            return Err(Error::Framework);
        }
        Ok(Self {
            first,
            limit,
            handler,
            kind: Fault::ContextSetup,
        })
    }

    pub(in crate::dex) fn resolve(self, starts: &[u16], ops: &[Op]) -> Result<Guard> {
        let start = |index: usize| {
            starts
                .get(index)
                .copied()
                .filter(|&v| v != u16::MAX)
                .ok_or(Bad)
        };
        let first = start(self.first)?;
        let limit = start(self.limit)?;
        let handler = start(self.handler)?;
        let id = usize::from(handler);
        if self.finish() {
            // The handler is the unconditionally reached final cleanup,
            // never a second path to a privileged operation. It can't turn
            // a runtime or policy failure into a successful share.
            if first != 1
                || handler != limit
                || id != 4
                || !matches!(ops, [
                    Op::Invoke {target:Call::BaseCreate, argc:2, args:base},
                    Op::Invoke {target:Call::Navigate(Navigation::Current), argc:1, args:current},
                    Op::Result(intent),
                    Op::Invoke {target:Call::Local(_), argc:2, args:local},
                    Op::Invoke {target:Call::Navigate(Navigation::Finish), argc:1, args:finish},
                    Op::Return(None)
                ] if base[0] == current[0] && current[0] == local[0]
                    && local[0] == finish[0] && *intent == local[1] && *intent != base[0])
            {
                return Err(Error::Framework);
            }
            return Ok(Guard {
                first,
                limit,
                handler,
                kind: self.kind,
            });
        }
        if first >= limit
            || limit > handler
            || id == 0
            || !matches!(ops.get(id - 1), Some(Op::Return(_) | Op::Goto(_)))
        {
            return Err(Bad);
        }
        if self.uri() {
            // Only the constructor can transfer to this handler. D8 may
            // omit move-exception and reuse an earlier null register.
            let region = ops.get(usize::from(first)..usize::from(limit)).ok_or(Bad)?;
            if !matches!(region,
                [Op::NewJavaUri(object), Op::Invoke {target: Call::JavaUri(JavaUriOp::Init), argc:2, args}]
                    if *object == args[0] && args[0] != args[1])
            {
                return Err(Error::Framework);
            }
            let tail = ops.get(id..).ok_or(Bad)?;
            let tail = if let [Op::DiscardException(_), more @ ..] = tail {
                more
            } else {
                tail
            };
            if !matches!(tail, [Op::Return(Some(_))])
                && !matches!(tail, [Op::Const(a,0), Op::Return(Some(b))] if a==b)
            {
                return Err(Error::Framework);
            }
            // The final return may be shared with ordinary early exits. No
            // edge can jump into construction, discard or fallback writes.
            if ops.iter().any(|op| {
                op.branch_target().is_some_and(|pc| {
                    pc > first && pc < limit
                        || pc >= handler
                            && !matches!(ops.get(usize::from(pc)), Some(Op::Return(Some(_))))
                })
            }) {
                return Err(Error::Framework);
            }
            return Ok(Guard {
                first,
                limit,
                handler,
                kind: self.kind,
            });
        }
        if self.kind == Fault::OwnPackage {
            // Only Java's checked NameNotFoundException declaration on
            // the exact lookup and version read. No alternate user code.
            let region = ops.get(usize::from(first)..usize::from(limit)).ok_or(Bad)?;
            if !matches!(region, [
                Op::Invoke{ target:Call::Catalog(CatalogOp::FindPackage),argc:3,.. },
                Op::Result(info),
                Op::PackageRead{actor,member:Member::Code,..}
            ] if actor == info)
                || !matches!(
                    ops.get(id - 1..),
                    Some([Op::Return(None), Op::DiscardException(_), Op::Return(None)])
                )
                || ops.iter().any(|op| op.branch_target().is_some())
            {
                return Err(Error::Framework);
            }
            return Ok(Guard {
                first,
                limit,
                handler,
                kind: self.kind,
            });
        }
        if self.kind == Fault::ContextSetup {
            if limit + 1 != handler
                || !matches!(ops.get(usize::from(limit)), Some(Op::Goto(target)) if *target==handler+1)
                || !matches!(ops.get(id), Some(Op::DiscardException(_)))
            {
                return Err(Error::Framework);
            }
            return Ok(Guard {
                first,
                limit,
                handler,
                kind: self.kind,
            });
        }
        if self.decimal() {
            let guard = Guard {
                first,
                limit,
                handler,
                kind: self.kind,
            };
            guard.decimal_join(ops)?;
            return Ok(guard);
        }
        if self.dispatch() {
            // This path uses a pre-existing false register, like a D8
            // multi-catch with no move-exception instruction. Check its
            // value again at the fault site before entering the handler.
            if !matches!(
                ops.get(usize::from(first)..usize::from(limit)),
                Some([Op::Invoke {
                    target: Call::Navigate(Navigation::Start),
                    ..
                }])
            ) || !matches!(ops.get(id), Some(Op::Return(Some(_))))
                || ops.iter().any(|op| op.branch_target() == Some(handler))
            {
                return Err(Error::Version);
            }
            return Ok(Guard {
                first,
                limit,
                handler,
                kind: self.kind,
            });
        }
        let Some(Op::DiscardException(dst)) = ops.get(id) else {
            return Err(Bad);
        };
        let width = match (ops.get(id + 1), ops.get(id + 2)) {
            // D8 often keeps false in an existing register. It is checked
            // for the exact integer value before returning at runtime.
            // A void Activity result callback may discard the exception
            // and return immediately, with no additional side effects.
            (Some(Op::Return(None)), _)
                if !ops.iter().any(|op| matches!(op, Op::Return(Some(_)))) =>
            {
                2
            }
            // A void callback can recover from an IOException by showing a
            // status on one of its own TextViews. Only a normal goto over
            // this exact sequence may share the final return. A discarded
            // exception is never an object usable by application code.
            (
                Some(Op::Field { store: false, register, actor, .. }),
                Some(Op::Invoke { target: Call::TextResource, argc: 2, args }),
            ) if self.kind == Fault::Io
                && id == usize::from(limit) + 1
                && !ops.iter().any(|op| matches!(op, Op::Return(Some(_))))
                && actor != dst
                && args[0] == *register
                && args[1] != *register && args[1] != *dst
                && matches!(ops.get(id + 3), Some(Op::Return(None)))
                && matches!(ops[id - 1], Op::Goto(pc) if usize::from(pc) == id + 3) =>
            {
                4
            }
            (Some(Op::Return(Some(reg))), _) if reg != dst => 2,
            (Some(Op::Const(reg, 0)), Some(Op::Return(Some(value)))) if reg == value => 3,
            _ => return Err(Error::Version),
        };
        // D8 can share a final return between ordinary early exits and
        // an I/O handler. Only that one instruction is shared. The early
        // edge cannot be inside the protected region, enter the exception
        // prologue or skip a constant written by it. On the exceptional
        // edge DiscardException still consumes a real pending fault and
        // verifies that the live register contains integer zero.
        let shared_return = matches!(self.kind, Fault::Io | Fault::Missing)
            && width == 2
            && id + width == ops.len()
            && matches!(ops.get(id + 1), Some(Op::Return(Some(reg))) if reg != dst);
        for (from, op) in ops.iter().enumerate() {
            if let Some(to) = op.branch_target()
                && (id..id + width).contains(&usize::from(to))
                && !(shared_return && from < usize::from(first) && usize::from(to) == id + 1)
                && !(width == 4 && from == id - 1 && usize::from(to) == id + 3)
            {
                return Err(Bad);
            }
        }
        let protected = ops.get(usize::from(first)..usize::from(limit)).ok_or(Bad)?;
        if self.lookup() {
            // Only a single lookup + move-result-object, with a terminal
            // catch block that discards the exception and returns null.
            let [
                Op::Invoke {
                    target: Call::Catalog(kind),
                    ..
                },
                Op::Result(value),
            ] = protected
            else {
                return Err(Error::Version);
            };
            if !kind.lookup()
                || width != 3
                || !matches!(ops.get(usize::from(limit)), Some(Op::Return(Some(r))) if r == value)
            {
                return Err(Error::Version);
            }
        } else if !private_streams(protected)
            && !protected.iter().any(|op| {
                matches!(
                    op,
                    Op::Invoke {
                        target: Call::Drop(
                            DropOp::Open
                                | DropOp::OpenAsset
                                | DropOp::AssetInput
                                | DropOp::CloseAsset
                                | DropOp::Read
                                | DropOp::ReadBlock
                                | DropOp::Available
                                | DropOp::Close
                        ),
                        ..
                    }
                )
            })
        {
            return Err(Error::Version);
        }
        Ok(Guard {
            first,
            limit,
            handler,
            kind: self.kind,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const IO: &str = "Ljava/io/IOException;";
    const MISSING: &str = "Ljava/io/FileNotFoundException;";

    fn table() -> [u8; 20] {
        // 4 code units followed by one [0,1) try and a handler at code unit 2.
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 1, 0, 2]
    }

    #[test]
    fn bootslots_screen_handler_is_local_and_cannot_swallow_a_service_error() {
        // 21 units, 2-byte zero padding, [2,10), a single untyped
        // handler at 11. This shape is not a general IO catch.
        let mut raw = [0u8; 55];
        raw[44..].copy_from_slice(&[2, 0, 0, 0, 8, 0, 1, 0, 1, 0, 11]);
        let pending = Pending::context_setup(&File(&raw), 0, 21).unwrap();
        assert!(parse(&File(&raw), 0, 21, &[IO]).is_err());
        let mut starts = [u16::MAX; 21];
        for (pc, ip) in [(2, 1), (10, 5), (11, 6), (12, 7)] {
            starts[pc] = ip;
        }
        let mut ops = [Op::Nop; 8];
        ops[5] = Op::Goto(7);
        ops[6] = Op::DiscardException(0);
        let guard = pending.resolve(&starts, &ops).unwrap();
        for error in [Fault::Io, Fault::NoActivity, Fault::ContextSetup] {
            assert!(!guard.catches(2, error));
        }
        for (ip, op) in [(5, Op::Goto(6)), (5, Op::Return(None)), (6, Op::Nop)] {
            let mut bad = ops;
            bad[ip] = op;
            assert!(pending.resolve(&starts, &bad).is_err());
        }
        for (at, value) in [
            (42, 1),
            (44, 20),
            (48, 0),
            (50, 2),
            (52, 2),
            (53, 1),
            (54, 10),
            (54, 128),
        ] {
            let mut bad = raw;
            bad[at] = value;
            assert!(Pending::context_setup(&File(&bad), 0, 21).is_err());
        }
        for n in 0..raw.len() {
            assert!(Pending::context_setup(&File(&raw[..n]), 0, 21).is_err());
        }
    }

    #[test]
    fn only_a_single_canonical_typed_forward_handler_is_accepted() {
        let raw = table();
        let io = parse(&File(&raw), 0, 4, &[IO]).unwrap();
        assert!(io.kind == Fault::Io);
        assert!(parse(&File(&raw), 0, 4, &[MISSING]).unwrap().kind == Fault::Missing);
        for ty in [
            "Ljava/lang/Exception;",
            "Ljava/lang/Throwable;",
            "Llocal/IOException;",
            "I",
            "",
        ] {
            assert!(parse(&File(&raw), 0, 4, &[ty]).is_err());
        }
        for end in 0..raw.len() {
            assert!(parse(&File(&raw[..end]), 0, 4, &[IO]).is_err());
        }
        for (offset, value) in [
            (8, 2),
            (8, 4),
            (12, 0),
            (12, 4),
            (14, 0),
            (14, 2),
            (16, 2),
            (16, 0),
            (17, 0),
            (17, 2),
            (17, 127),
            (18, 1),
            (19, 0),
            (19, 4),
        ] {
            let mut bytes = table();
            bytes[offset] = value;
            assert!(
                parse(&File(&bytes), 0, 4, &[IO]).is_err(),
                "{offset} {value}"
            );
        }
        let mut overlong = raw.to_vec();
        overlong.splice(18..19, [128, 0]);
        assert!(parse(&File(&overlong), 0, 4, &[IO]).is_err());
        let mut odd = raw.to_vec();
        odd.splice(8..8, [0, 0, 1, 0]);
        assert!(parse(&File(&odd), 0, 5, &[IO]).is_err());
    }

    fn invoke() -> Op {
        Op::Invoke {
            target: Call::Drop(DropOp::Read),
            argc: 1,
            args: [0; 5],
        }
    }

    fn service(target: Call, args: &[u8]) -> Op {
        let mut regs = [0; 5];
        regs[..args.len()].copy_from_slice(args);
        Op::Invoke {
            target,
            argc: args.len() as u8,
            args: regs,
        }
    }

    #[test]
    fn finish_only_accepts_the_same_receiver_and_cannot_suppress_an_error() {
        let pending = Pending {
            first: 1,
            limit: 4,
            handler: 4,
            kind: Fault::Finish,
        };
        let starts = [0, 1, 2, 3, 4, 5];
        let code = [
            service(Call::BaseCreate, &[3, 4]),
            service(Call::Navigate(Navigation::Current), &[3]),
            Op::Result(0),
            service(Call::Local(5), &[3, 0]),
            service(Call::Navigate(Navigation::Finish), &[3]),
            Op::Return(None),
        ];
        let g = pending.resolve(&starts, &code).unwrap();
        for kind in [
            Fault::Finish,
            Fault::NoPackage,
            Fault::UriSyntax,
            Fault::Missing,
            Fault::Io,
        ] {
            assert!(!g.catches(2, kind));
        }
        for (at, op) in [
            (1, service(Call::Navigate(Navigation::Current), &[4])),
            (2, Op::Result(4)),
            (3, service(Call::Local(5), &[3, 1])),
            (3, Op::Goto(4)),
            (4, service(Call::Navigate(Navigation::Finish), &[4])),
            (5, Op::Return(Some(1))),
        ] {
            let mut bad = code;
            bad[at] = op;
            assert!(pending.resolve(&starts, &bad).is_err());
        }
        let mut overwritten = code;
        overwritten[2] = Op::Result(3);
        overwritten[3] = service(Call::Local(5), &[3, 3]);
        assert!(pending.resolve(&starts, &overwritten).is_err());
        let mut bytes = table();
        bytes[17] = 0;
        bytes[18] = 1;
        assert!(parse_screen(&File(&bytes), 0, 4, &[]).unwrap().finish());
        assert!(parse(&File(&bytes), 0, 4, &[]).is_err());
        bytes[18] = 2;
        assert!(parse_screen(&File(&bytes), 0, 4, &[]).is_err());
    }

    #[test]
    fn uri_constructor_guard_does_not_admit_branches_into_handlers_or_invocation() {
        let pending = Pending {
            first: 1,
            limit: 3,
            handler: 4,
            kind: Fault::UriSyntax,
        };
        let starts = [0, 1, 2, 3, 4, 5, 6];
        let code = [
            Op::Goto(6),
            Op::NewJavaUri(2),
            service(Call::JavaUri(JavaUriOp::Init), &[2, 1]),
            Op::Return(Some(2)),
            Op::DiscardException(3),
            Op::Const(4, 0),
            Op::Return(Some(4)),
        ];
        let guard = pending.resolve(&starts, &code).unwrap();
        assert!(guard.catches(2, Fault::UriSyntax));
        assert!(!guard.catches(3, Fault::UriSyntax));
        assert!(!guard.catches(2, Fault::Io));
        let compact = [Op::Goto(4), code[1], code[2], code[3], code[6]];
        pending.resolve(&starts, &compact).unwrap();
        for (at, op) in [
            (0, Op::Goto(2)),
            (0, Op::Goto(4)),
            (0, Op::Goto(5)),
            (
                0,
                Op::Case {
                    register: 1,
                    key: 42,
                    target: 5,
                },
            ),
            (1, Op::NewJavaUri(3)),
            (2, service(Call::JavaUri(JavaUriOp::Init), &[2, 2])),
            (2, invoke()),
            (4, Op::Goto(6)),
            (5, Op::Const(4, 1)),
            (6, Op::Return(Some(2))),
        ] {
            let mut bad = code;
            bad[at] = op;
            assert!(pending.resolve(&starts, &bad).is_err());
        }
        let bytes = table();
        let name = "Ljava/net/URISyntaxException;";
        assert!(parse(&File(&bytes), 0, 4, &[name]).unwrap().uri());
        assert!(parse(&File(&bytes), 0, 4, &["Ljava/net/UnknownHostException;"]).is_err());
    }

    #[test]
    fn stream_handlers_still_only_allow_byte_narrowing_among_unary_ops() {
        let accepts = |op| private_streams(&[invoke(), Op::Result(0), Op::Unary(op, 0, 0)]);
        assert!(accepts(Unary::IntToByte));
        for op in [
            Unary::NotInt,
            Unary::NegFloat,
            Unary::IntToChar,
            Unary::IntToShort,
        ] {
            assert!(!accepts(op));
        }
    }

    #[test]
    fn normal_control_flow_cannot_enter_or_fall_through_a_failure_handler() {
        let pending = parse(&File(&table()), 0, 4, &[IO]).unwrap();
        let starts = [0, 1, 2, 3];
        let valid = [
            invoke(),
            Op::Return(Some(0)),
            Op::DiscardException(1),
            Op::Return(Some(0)),
        ];
        let mut void_callback = valid;
        void_callback[1] = Op::Return(None);
        void_callback[3] = Op::Return(None);
        assert!(pending.resolve(&starts, &void_callback).is_ok());
        let guard = pending.resolve(&starts, &valid).unwrap();
        let branch = |target| {
            let mut code = valid.to_vec();
            code.insert(
                1,
                Op::Case {
                    register: 0,
                    key: 7,
                    target,
                },
            );
            pending.resolve(&[0, 1, 3, 4], &code)
        };
        assert!(branch(2).is_ok());
        assert!(branch(3).is_err());
        assert!(branch(4).is_err());
        assert!(guard.catches(0, Fault::Io));
        assert!(guard.catches(0, Fault::Missing));
        assert!(!guard.catches(1, Fault::Io));
        assert!(!guard.catches(2, Fault::Missing));
        for (index, op) in [
            (0, Op::Nop),
            (1, Op::Nop),
            (1, Op::Goto(2)),
            (1, Op::Goto(3)),
            (2, Op::Const(0, 0)),
            (2, Op::DiscardException(0)),
            (3, Op::Return(None)),
            (3, Op::Goto(1)),
            (3, Op::Const(0, 1)),
        ] {
            let mut code = valid;
            code[index] = op;
            assert!(pending.resolve(&starts, &code).is_err());
        }
        for word in 0..3 {
            let mut bad = starts;
            bad[word] = u16::MAX;
            assert!(pending.resolve(&bad, &valid).is_err());
        }
    }

    #[test]
    fn terminal_stream_handler_can_only_set_a_status_resource_then_return() {
        let starts = [0, 1, 2, 3, 4, 5, 6, 7];
        let handler = Pending {
            first: 1,
            limit: 2,
            handler: 3,
            kind: Fault::Io,
        };
        let ops = [
            Op::Nop,
            invoke(),
            Op::Goto(6),
            Op::DiscardException(2),
            Op::Field { store: false, register: 2, actor: 3, field: 0 },
            service(Call::TextResource, &[2, 1]),
            Op::Return(None),
        ];
        let checked = handler.resolve(&starts, &ops).unwrap();
        assert!(checked.catches(1, Fault::Io));
        assert!(!checked.catches(5, Fault::Io));
        for (at, replacement) in [
            (0, Op::Goto(3)),
            (0, Op::Goto(4)),
            (0, Op::Goto(5)),
            (0, Op::Goto(6)),
            (1, Op::Nop),
            (2, Op::Goto(4)),
            (4, Op::Field { store: true, register: 2, actor: 3, field: 0 }),
            (4, Op::Field { store: false, register: 3, actor: 2, field: 0 }),
            (5, service(Call::TextResource, &[1, 2])),
            (5, service(Call::SetText, &[2, 1])),
            (5, service(Call::Install(InstallOp::Commit), &[2, 1])),
            (6, Op::Return(Some(1))),
        ] {
            let mut changed = ops;
            changed[at] = replacement;
            assert!(handler.resolve(&starts, &changed).is_err(), "{at} {replacement:?}");
        }
    }

    #[test]
    fn d8_can_share_only_the_terminal_return_with_a_pre_try_branch() {
        let starts = [0, 1, 2, 3, 4, 5];
        let pending = Pending {
            first: 1,
            limit: 2,
            handler: 3,
            kind: Fault::Io,
        };
        let ops = [
            Op::Goto(4),
            invoke(),
            Op::Return(Some(1)),
            Op::DiscardException(1),
            Op::Return(Some(0)),
        ];
        for kind in [Fault::Io, Fault::Missing] {
            let guard = Pending { kind, ..pending }.resolve(&starts, &ops).unwrap();
            assert!(!guard.catches(0, kind));
            assert!(guard.catches(1, kind));
            assert!(!guard.catches(4, kind));
        }
        let mut switch = ops;
        switch[0] = Op::Case {
            register: 0,
            key: 7,
            target: 4,
        };
        assert!(pending.resolve(&starts, &switch).is_ok());
        for (index, op) in [
            (0, Op::Goto(3)),
            (2, Op::Goto(4)),
            (4, Op::Return(Some(1))),
            (4, Op::Return(None)),
        ] {
            let mut changed = ops;
            changed[index] = op;
            assert!(pending.resolve(&starts, &changed).is_err());
        }
        let mut appended = ops.to_vec();
        appended.push(Op::Nop);
        assert!(pending.resolve(&starts, &appended).is_err());
        let mut explicit = ops.to_vec();
        explicit.insert(4, Op::Const(0, 0));
        for target in [3, 4, 5] {
            explicit[0] = Op::Goto(target);
            assert!(pending.resolve(&starts, &explicit).is_err());
        }
        // A branch inside the protected range is never an early exit.
        let mut inside = ops.to_vec();
        inside.insert(1, Op::Goto(5));
        inside[0] = Op::Goto(5);
        let extended = Pending {
            limit: 3,
            handler: 4,
            ..pending
        };
        assert!(extended.resolve(&starts, &inside).is_err());
    }

    #[test]
    fn application_version_guard_preserves_the_exact_read_and_terminal_handler() {
        let guard = Pending {
            first: 0,
            limit: 3,
            handler: 4,
            kind: Fault::NoPackage,
        }
        .own_package()
        .unwrap();
        let starts = [0, 1, 2, 3, 4, 5];
        let ops = [
            Op::Invoke {
                target: Call::Catalog(CatalogOp::FindPackage),
                argc: 3,
                args: [0, 1, 2, 0, 0],
            },
            Op::Result(1),
            Op::PackageRead {
                dst: 0,
                actor: 1,
                member: Member::Code,
            },
            Op::Return(None),
            Op::DiscardException(2),
            Op::Return(None),
        ];
        assert!(
            !guard
                .resolve(&starts, &ops)
                .unwrap()
                .catches(1, Fault::NoPackage)
        );
        assert!(guard.own_package().is_err());
        for (i, wrong) in [
            (0, invoke()),
            (1, Op::Result(0)),
            (
                2,
                Op::PackageRead {
                    dst: 0,
                    actor: 1,
                    member: Member::Version,
                },
            ),
            (3, Op::Goto(5)),
            (4, Op::Nop),
            (5, Op::Return(Some(0))),
        ] {
            let mut bad = ops;
            bad[i] = wrong;
            assert!(guard.resolve(&starts, &bad).is_err());
        }
    }

    #[test]
    fn lookup_catches_only_one_package_query_with_a_null_fallback() {
        let ty = "Landroid/content/pm/PackageManager$NameNotFoundException;";
        let mut bytes = table();
        bytes[12] = 2;
        bytes[19] = 3;
        let pending = parse(&File(&bytes), 0, 4, &[ty]).unwrap();
        let starts = [0, 1, 2, 3, 4, 5];
        let code = [
            Op::Invoke {
                target: Call::Catalog(CatalogOp::FindPackage),
                argc: 3,
                args: [0; 5],
            },
            Op::Result(1),
            Op::Return(Some(1)),
            Op::DiscardException(2),
            Op::Const(2, 0),
            Op::Return(Some(2)),
        ];
        let guard = pending.resolve(&starts, &code).unwrap();
        assert!(guard.catches(0, Fault::NoPackage));
        assert!(!guard.catches(2, Fault::NoPackage));
        assert!(!guard.catches(0, Fault::Io));
        assert!(!guard.catches(0, Fault::NoActivity));
        for (i, change) in [
            (0, invoke()),
            (1, Op::Result(0)),
            (2, Op::Return(None)),
            (3, Op::Nop),
            (4, Op::Const(2, 1)),
            (4, Op::Return(Some(1))),
            (5, Op::Goto(4)),
        ] {
            let mut bad = code;
            bad[i] = change;
            assert!(pending.resolve(&starts, &bad).is_err());
        }
        bytes[17] = 2;
        let mut paired = bytes.to_vec();
        paired.extend_from_slice(&[1, 3]);
        assert!(parse(&File(&paired), 0, 4, &[ty, "Ljava/lang/SecurityException;"]).is_err());
    }

    #[test]
    fn documents_guard_accepts_only_a_single_start_with_typed_terminal_fallback() {
        let names = [
            "Landroid/content/ActivityNotFoundException;",
            "Ljava/lang/SecurityException;",
        ];
        let mut bytes = table().to_vec();
        bytes[17] = 2;
        bytes.extend_from_slice(&[1, 2]);
        let pending = parse(&File(&bytes), 0, 4, &names).unwrap();
        let code = [
            Op::Invoke {
                target: Call::Navigate(Navigation::Start),
                argc: 2,
                args: [0; 5],
            },
            Op::Return(Some(1)),
            Op::Return(Some(0)),
        ];
        let starts = [0, 1, 2];
        let guard = pending.resolve(&starts, &code).unwrap();
        assert!(guard.catches(0, Fault::NoActivity));
        let mut branch = code.to_vec();
        branch.push(Op::Case {
            register: 0,
            key: -1,
            target: 2,
        });
        assert!(pending.resolve(&[0, 1, 2, 3], &branch).is_err());
        assert!(!guard.catches(0, Fault::Io));
        assert!(!guard.catches(1, Fault::NoActivity));
        assert!(
            !Guard {
                kind: Fault::Io,
                ..guard
            }
            .catches(0, Fault::NoActivity)
        );
        for (i, replace) in [
            (0, invoke()),
            (1, Op::Goto(2)),
            (2, Op::Nop),
            (2, Op::Return(None)),
        ] {
            let mut bad = code;
            bad[i] = replace;
            assert!(pending.resolve(&starts, &bad).is_err());
        }
        for (i, value) in [(17, 3), (18, 1), (20, 0), (21, 3)] {
            let mut bad = bytes.clone();
            bad[i] = value;
            assert!(parse(&File(&bad), 0, 4, &names).is_err());
        }
        for n in 0..bytes.len() {
            assert!(parse(&File(&bytes[..n]), 0, 4, &names).is_err());
        }
    }
}
