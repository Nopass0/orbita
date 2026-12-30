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
    Info,
    Manager,
    OwnName,
    OwnPackage,
    Data,
    Source,
    NewFile,
    File,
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
        Op::Invoke { target, argc, args } => {
            let receiver = usize::from(args[0]);
            let mut kinds = [Other; 3];
            let params = kinds.get_mut(..usize::from(argc)).ok_or(Unsupported)?;
            for (kind, register) in params.iter_mut().zip(args) {
                *kind = values[usize::from(register)];
            }
            match (target, &*params) {
                (Call::Catalog(CatalogOp::Owner), [Context]) => result = Info,
                (Call::File(FileOp::CodePath), [Context]) => result = Source,
                (Call::File(FileOp::Files | FileOp::Cache | FileOp::DataDir), [Context]) => {
                    result = File
                }
                (Call::File(FileOp::Init), [NewFile, Data | Source])
                | (Call::File(FileOp::ChildText), [NewFile, Data, Literal])
                | (Call::File(FileOp::Child), [NewFile, File, Literal]) => values[receiver] = File,
                // These observations cannot create, truncate, mutate or list a file.
                // Their results are neither Context handles nor path capabilities.
                (
                    Call::File(
                        FileOp::Name
                        | FileOp::Absolute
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
            (6, call(File(FileOp::ListFiles), &[0])),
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
