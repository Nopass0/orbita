//! Only after the verified super edge. Package metadata belongs to the
//! attached Context. Private names are validated again by files::Location.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Kind {
    #[default]
    Other,
    Context,
    Null,
    Literal,
    Loader,
    Class,
    MainLooper,
    NewHandler,
    Handler,
    Info,
    Manager,
    OwnName,
    OwnPackage,
    Data,
    Source,
    NewFile,
    File,
    Path,
    NewInput,
    Input,
    Count,
    Bytes,
    Names,
    FileList,
    Length,
}

// Accept one checked file exception with a terminal discard. The ordinary
// path (including all stream calls) is still checked by Methods::validate.
// The handler can neither intercept super nor continue with a stale value.
pub(super) fn guarded_input(kind: Call, prefix: usize, ops: &[Op], guard: Guard) -> Result<&[Op]> {
    let first = usize::from(guard.first);
    let end = usize::from(guard.limit);
    let catch = usize::from(guard.handler);
    if !matches!(kind, Call::AppAttach | Call::AppCreate)
        || !matches!(guard.kind, Fault::Io | Fault::Missing)
        || first <= prefix
        || end > catch
        || !ops.get(first..end).is_some_and(io::private_streams)
        || !matches!(
            ops.get(catch..),
            Some([Op::DiscardException(_), Op::Return(None)])
        )
    {
        return Err(Error::Framework);
    }
    Ok(&ops[..catch])
}

pub(super) fn verify(op: Op, values: &mut [Kind; MAX_REGISTERS]) -> Result<Kind> {
    use Error::Framework as Unsupported;
    use Kind::*;
    let mut result = Other;
    match op {
        Op::PackageRead { dst, actor, member } if values[usize::from(actor)] == Info => {
            values[usize::from(dst)] = match member {
                Member::SourceDir => Source,
                Member::DataDir => Data,
                _ => return Err(Unsupported),
            };
        }
        Op::NewPrivate(dst, Flavor::File) => values[usize::from(dst)] = NewFile,
        Op::NewPrivate(dst, Flavor::Input) => values[usize::from(dst)] = NewInput,
        // Only local arrays of a known integer size. The common event
        // allocator checks the byte and slot budgets before allocation.
        Op::NewBytes(dst, n) if matches!(values[usize::from(n)], Null | Count) => {
            values[usize::from(dst)] = Bytes;
        }
        Op::ArrayLength(dst, array)
            if matches!(values[usize::from(array)], Bytes | Names | FileList) =>
        {
            values[usize::from(dst)] = Count;
        }
        // Directory arrays are immutable and last only for this event.
        // A String returned by list() is neither a literal nor a path.
        Op::GetObject(dst, array, index) if matches!(values[usize::from(index)], Count | Null) => {
            values[usize::from(dst)] = match values[usize::from(array)] {
                FileList => File,
                Names => Other,
                _ => return Err(Unsupported),
            };
        }
        Op::GetByte(dst, bytes, index)
            if values[usize::from(bytes)] == Bytes
                && matches!(values[usize::from(index)], Count | Null) =>
        {
            values[usize::from(dst)] = Other;
        }
        Op::Invoke { target, argc, args } => {
            let receiver = usize::from(args[0]);
            let mut kinds = [Other; 4];
            let params = kinds.get_mut(..usize::from(argc)).ok_or(Unsupported)?;
            for (kind, register) in params.iter_mut().zip(args) {
                *kind = values[usize::from(register)];
            }
            // java.io.InputStream dispatch shares the URI service in the
            // general decoder. Admit only calls proven to receive an
            // initialized FileInputStream. No URI or grant is introduced.
            let target = match target {
                Call::Drop(op) => Call::File(FileOp::input(op).ok_or(Unsupported)?),
                other => other,
            };
            match (target, &*params) {
                (Call::Catalog(CatalogOp::Owner), [Context]) => result = Info,
                (Call::File(FileOp::CodePath), [Context]) => result = Source,
                (Call::File(FileOp::Files | FileOp::Cache | FileOp::DataDir), [Context]) => {
                    result = File
                }
                (Call::File(FileOp::ContextList), [Context])
                | (Call::File(FileOp::List), [File]) => result = Names,
                (Call::File(FileOp::ListFiles), [File]) => result = FileList,
                (Call::File(FileOp::StreamPath), [Context, Literal]) => result = File,
                (Call::File(FileOp::OpenInput), [Context, Literal]) => result = Input,
                (Call::File(FileOp::Init), [NewFile, Data | Source | Path])
                | (Call::File(FileOp::ChildText), [NewFile, Data | Path, Literal])
                | (Call::File(FileOp::Child), [NewFile, File, Literal]) => values[receiver] = File,
                (Call::File(FileOp::StartInput), [NewInput, File | Path | Source]) => {
                    values[receiver] = Input
                }
                (Call::File(FileOp::Available), [Input]) => result = Count,
                (Call::File(FileOp::Read), [Input])
                | (Call::File(FileOp::ReadBlock), [Input, Bytes])
                | (Call::File(FileOp::ReadBlock), [Input, Bytes, Count | Null, Count | Null]) => {}
                (Call::File(FileOp::CloseInput), [Input]) => values[receiver] = Other,
                (Call::File(FileOp::Absolute), [File]) => result = Path,
                (Call::File(FileOp::SameFile), [File]) => result = File,
                (Call::File(FileOp::Length), [File]) => result = Length,
                // These observations cannot create, truncate or mutate a file.
                // Their results are neither Context handles nor path capabilities.
                (
                    Call::File(
                        FileOp::Name
                        | FileOp::IsDirectory
                        | FileOp::IsFile
                        | FileOp::Exists
                        | FileOp::CanRead
                        | FileOp::CanWrite,
                    ),
                    [File],
                ) => {}
                _ => return Err(Unsupported),
            }
        }
        _ => return Err(Unsupported),
    }
    Ok(result)
}

#[test]
fn apkpaths_screen_accepts_only_owner_metadata_and_read_only_file_observations() {
    use Call::{AppAttach, AppCreate, AppInit, Catalog, File};
    let call = |target, args: &[u8]| {
        let mut regs = [0; 5];
        regs[..args.len()].copy_from_slice(args);
        Op::Invoke {
            target,
            argc: args.len() as u8,
            args: regs,
        }
    };
    let read = |actor, member| Op::PackageRead {
        dst: 1,
        actor,
        member,
    };
    let body = [
        Op::NewPrivate(0, Flavor::File),
        call(Catalog(CatalogOp::Owner), &[3]),
        Op::Result(1),
        read(1, Member::DataDir),
        Op::Label(2, 0),
        call(File(FileOp::ChildText), &[0, 1, 2]),
        call(File(FileOp::Absolute), &[0]),
        Op::Result(2),
    ];
    let check = |kind, ops: &[Op]| {
        body_ops(
            kind,
            4,
            if kind == AppAttach { 2 } else { 1 },
            ops,
            no_helpers,
        )
    };
    for kind in [AppAttach, AppCreate] {
        check(kind, &body).unwrap();
        for (position, forged) in [
            (0, Op::NewPrivate(0, Flavor::Output)),
            (1, call(Catalog(CatalogOp::Installed), &[3])),
            (1, call(Catalog(CatalogOp::Owner), &[0])),
            (2, Op::Move(1, 0)),
            (3, read(3, Member::DataDir)),
            (3, read(1, Member::SourceDir)),
            (3, read(1, Member::AppId)),
            (3, Op::Label(1, 0)),
            (4, Op::Move(2, 1)),
            (5, call(File(FileOp::Child), &[0, 1, 2])),
            (5, call(File(FileOp::StartOutput), &[0, 1])),
            (5, call(File(FileOp::Name), &[0])),
            (6, call(File(FileOp::MakeDirs), &[0])),
            (6, call(File(FileOp::Delete), &[0])),
            (6, call(File(FileOp::ListFiles), &[1])),
            (6, call(File(FileOp::Init), &[0, 1])),
            (6, call(Call::GetClassLoader, &[0])),
        ] {
            let mut candidate = body;
            candidate[position] = forged;
            assert!(check(kind, &candidate).is_err());
        }
    }
    assert!(check(AppInit, &body).is_err());
}

#[test]
fn only_proven_private_or_source_inputs_can_feed_local_byte_buffers_after_super() {
    use Call::{AppAttach, AppCreate, AppInit, Drop, File};
    use FileOp::*;
    let call = |target, args: &[u8]| {
        let mut regs = [0; 5];
        regs[..args.len()].copy_from_slice(args);
        Op::Invoke {
            target,
            argc: args.len() as u8,
            args: regs,
        }
    };
    let body = [
        call(File(Files), &[8]),
        Op::Result(0),
        Op::NewPrivate(1, Flavor::File),
        Op::Label(2, 0),
        call(File(Child), &[1, 0, 2]),
        call(File(Length), &[1]),
        Op::WideResult(3),
        call(File(Absolute), &[1]),
        Op::Result(3),
        Op::NewPrivate(4, Flavor::Input),
        call(File(StartInput), &[4, 3]),
        call(Drop(DropOp::Available), &[4]),
        Op::Result(5),
        Op::NewBytes(5, 5),
        Op::Const(6, 0),
        Op::ArrayLength(7, 5),
        call(Drop(DropOp::ReadBlock), &[4, 5, 6, 7]),
        Op::GetByte(7, 5, 6),
        call(File(Read), &[4]),
        call(File(CloseInput), &[4]),
    ];
    let check = |kind, ops: &[Op]| {
        body_ops(
            kind,
            9,
            if kind == AppAttach { 2 } else { 1 },
            ops,
            no_helpers,
        )
    };
    for kind in [AppAttach, AppCreate] {
        check(kind, &body).unwrap();
        let mut from_file = body;
        from_file[10] = call(File(StartInput), &[4, 1]);
        from_file[16] = call(File(ReadBlock), &[4, 5]);
        check(kind, &from_file).unwrap();
        for (index, forgery) in [
            (0, call(File(Files), &[1])),
            (4, call(File(Child), &[1, 0, 8])),
            (5, call(File(Delete), &[1])),
            (6, Op::WideResult(7)),
            (6, Op::Result(3)),
            (7, call(File(Name), &[1])),
            (9, Op::NewPrivate(4, Flavor::Output)),
            (10, Op::Move(3, 4)),
            (10, call(File(StartInput), &[4, 2])),
            (10, call(File(StartInput), &[4, 8])),
            (10, call(File(StartOutput), &[4, 1])),
            (11, call(Drop(DropOp::Open), &[4])),
            (11, call(Drop(DropOp::Available), &[8])),
            (13, Op::NewBytes(5, 8)),
            (14, Op::Move(6, 4)),
            (16, call(File(ReadBlock), &[4, 8])),
            (16, call(File(ReadBlock), &[4, 5, 8, 7])),
            (16, call(File(WriteBlock), &[4, 5])),
            (17, Op::GetByte(7, 8, 6)),
            (18, call(File(CloseInput), &[4])),
        ] {
            let mut candidate = body;
            candidate[index] = forgery;
            assert!(check(kind, &candidate).is_err(), "forgery at {index}");
        }
        check(
            kind,
            &[
                Op::Label(1, 0),
                call(File(StreamPath), &[8, 1]),
                Op::Result(2),
                call(File(OpenInput), &[8, 1]),
                Op::Result(3),
                call(Drop(DropOp::Read), &[3]),
                call(Drop(DropOp::Close), &[3]),
                call(File(CodePath), &[8]),
                Op::Result(2),
                Op::NewPrivate(3, Flavor::Input),
                call(File(StartInput), &[3, 2]),
                call(File(CloseInput), &[3]),
            ],
        )
        .unwrap();
        assert!(check(kind, &[Op::Const(1, 1), call(File(OpenInput), &[8, 1])]).is_err());
    }
    assert!(check(AppInit, &body).is_err());
}

#[test]
fn a_file_catch_never_masks_super_or_resumes_with_the_failed_result() {
    use Call::{AppAttach, AppCreate, AppInit};
    let ops = [
        Op::Invoke {
            target: AppCreate,
            argc: 1,
            args: [1, 0, 0, 0, 0],
        },
        Op::Invoke {
            target: Call::File(FileOp::Read),
            argc: 1,
            args: [0; 5],
        },
        Op::Result(0),
        Op::Return(None),
        Op::DiscardException(0),
        Op::Return(None),
    ];
    let g = Guard {
        first: 1,
        limit: 3,
        handler: 4,
        kind: Fault::Io,
    };
    for kind in [AppCreate, AppAttach] {
        for grant in [
            g,
            Guard {
                kind: Fault::Missing,
                ..g
            },
        ] {
            assert_eq!(guarded_input(kind, 0, &ops, grant).unwrap().len(), 4);
        }
        for bad in [
            Guard { first: 0, ..g },
            Guard { limit: 5, ..g },
            Guard { first: 3, ..g },
            Guard { handler: 3, ..g },
            Guard { handler: 9, ..g },
            Guard {
                kind: Fault::NoActivity,
                ..g
            },
        ] {
            assert!(guarded_input(kind, 0, &ops, bad).is_err());
        }
        assert!(guarded_input(kind, 1, &ops, g).is_err());
        let mut altered = ops;
        altered[5] = Op::Goto(3);
        assert!(guarded_input(kind, 0, &altered, g).is_err());
    }
    assert!(guarded_input(AppInit, 0, &ops, g).is_err());
}

#[test]
fn directory_snapshots_distinguish_file_objects_names_and_input_bytes() {
    use Call::{AppAttach, AppCreate, AppInit, File};
    use FileOp::*;
    let get = |op, receiver| Op::Invoke {
        target: File(op),
        argc: 1,
        args: [receiver, 0, 0, 0, 0],
    };
    let code = [
        get(Files, 8),
        Op::Result(0),
        get(ListFiles, 0),
        Op::Result(1),
        Op::ArrayLength(2, 1),
        Op::Const(3, 0),
        Op::GetObject(4, 1, 3),
        get(IsDirectory, 4),
        get(List, 0),
        Op::Result(5),
        Op::ArrayLength(6, 5),
        Op::GetObject(4, 5, 3),
        get(ContextList, 8),
        Op::Result(5),
        Op::ArrayLength(6, 5),
    ];
    let check = |kind, ops: &[Op]| {
        body_ops(
            kind,
            9,
            if kind == AppAttach { 2 } else { 1 },
            ops,
            no_helpers,
        )
    };
    for kind in [AppAttach, AppCreate] {
        check(kind, &code).unwrap();
        for (position, wrong) in [
            (0, get(Files, 1)),
            (2, get(List, 0)),
            (2, get(ListFiles, 8)),
            (2, get(ContextList, 0)),
            (4, Op::ArrayLength(2, 0)),
            (5, Op::Const(3, -1)),
            (6, Op::GetObject(4, 0, 3)),
            (6, Op::GetObject(4, 1, 8)),
            (6, Op::GetByte(4, 1, 3)),
            (7, get(Delete, 4)),
            (7, get(MakeDirs, 4)),
            (8, get(List, 1)),
            (10, Op::GetByte(6, 5, 3)),
            (12, get(IsDirectory, 4)),
            (12, get(Absolute, 4)),
            (12, get(ListFiles, 5)),
            (12, get(ContextList, 4)),
        ] {
            let mut candidate = code;
            candidate[position] = wrong;
            assert!(check(kind, &candidate).is_err(), "op {position}");
        }
    }
    assert!(check(AppInit, &code).is_err());
}
