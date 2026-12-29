//! Private Context and java.io operations only. No descriptor, URI or content
//! grant can be turned into a private path or native file handle.
use super::*;

pub(super) const FILE: &str = "Ljava/io/File;";
pub(super) const INPUT: &str = "Ljava/io/FileInputStream;";
pub(super) const OUTPUT: &str = "Ljava/io/FileOutputStream;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flavor {
    File,
    Input,
    Output,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileOp {
    DataDir,
    CodePath,
    Files,
    Cache,
    StreamPath,
    Remove,
    OpenInput,
    OpenOutput,
    Init,
    Child,
    ChildText,
    ParentName,
    Parent,
    Name,
    Absolute,
    SameFile,
    Exists,
    CanRead,
    CanWrite,
    IsHidden,
    Rename,
    ContextList,
    List,
    ListFiles,
    Length,
    IsFile,
    IsDirectory,
    MakeDir,
    MakeDirs,
    Delete,
    StartInput,
    StartOutput,
    Read,
    ReadBlock,
    Write,
    WriteBlock,
    Available,
    CloseInput,
    CloseOutput,
    Flush,
}

impl FileOp {
    pub(crate) fn input(op: DropOp) -> Option<Self> {
        Some(match op {
            DropOp::Read => Self::Read,
            DropOp::ReadBlock => Self::ReadBlock,
            DropOp::Available => Self::Available,
            DropOp::Close => Self::CloseInput,
            _ => return None,
        })
    }

    pub(super) fn stream(self) -> bool {
        use FileOp::*;
        matches!(
            self,
            OpenInput
                | OpenOutput
                | StartInput
                | StartOutput
                | Read
                | ReadBlock
                | Write
                | WriteBlock
                | Available
                | CloseInput
                | CloseOutput
                | Flush
        )
    }
}

pub(super) fn resolve(owner: &str, own: bool, name: &str, p: &Proto) -> Option<Target> {
    use FileOp::*;
    let context = context_owner(owner, own);
    let op = match (owner, name, p.descriptor.as_str()) {
        (_, "getDataDir", "()Ljava/io/File;") if context => DataDir,
        (_, "getPackageCodePath", "()Ljava/lang/String;") if context => CodePath,
        (_, "getFilesDir", "()Ljava/io/File;") if context => Files,
        (_, "getCacheDir", "()Ljava/io/File;") if context => Cache,
        (_, "fileList", "()[Ljava/lang/String;") if context => ContextList,
        (_, "getFileStreamPath", "(Ljava/lang/String;)Ljava/io/File;") if context => StreamPath,
        (_, "deleteFile", "(Ljava/lang/String;)Z") if context => Remove,
        (_, "openFileInput", "(Ljava/lang/String;)Ljava/io/FileInputStream;") if context => {
            OpenInput
        }
        (_, "openFileOutput", "(Ljava/lang/String;I)Ljava/io/FileOutputStream;") if context => {
            OpenOutput
        }
        (FILE, "<init>", "(Ljava/lang/String;)V") => Init,
        (FILE, "<init>", "(Ljava/io/File;Ljava/lang/String;)V") => Child,
        (FILE, "<init>", "(Ljava/lang/String;Ljava/lang/String;)V") => ChildText,
        (FILE, "getName", "()Ljava/lang/String;") => Name,
        (FILE, "getParent", "()Ljava/lang/String;") => ParentName,
        (FILE, "getParentFile", "()Ljava/io/File;") => Parent,
        (
            FILE,
            "getPath" | "getAbsolutePath" | "getCanonicalPath" | "toString",
            "()Ljava/lang/String;",
        ) => Absolute,
        (FILE, "getAbsoluteFile" | "getCanonicalFile", "()Ljava/io/File;") => SameFile,
        (FILE, "exists", "()Z") => Exists,
        (FILE, "canRead", "()Z") => CanRead,
        (FILE, "canWrite", "()Z") => CanWrite,
        (FILE, "isHidden", "()Z") => IsHidden,
        (FILE, "renameTo", "(Ljava/io/File;)Z") => Rename,
        (FILE, "list", "()[Ljava/lang/String;") => List,
        (FILE, "listFiles", "()[Ljava/io/File;") => ListFiles,
        (FILE, "length", "()J") => Length,
        (FILE, "isFile", "()Z") => IsFile,
        (FILE, "isDirectory", "()Z") => IsDirectory,
        (FILE, "mkdir", "()Z") => MakeDir,
        (FILE, "mkdirs", "()Z") => MakeDirs,
        (FILE, "delete", "()Z") => Delete,
        (INPUT, "<init>", "(Ljava/io/File;)V" | "(Ljava/lang/String;)V") => StartInput,
        (
            OUTPUT,
            "<init>",
            "(Ljava/io/File;)V"
            | "(Ljava/lang/String;)V"
            | "(Ljava/io/File;Z)V"
            | "(Ljava/lang/String;Z)V",
        ) => StartOutput,
        (INPUT, "read", "()I") => Read,
        (INPUT, "read", "([B)I" | "([BII)I") => ReadBlock,
        (INPUT, "available", "()I") => Available,
        (INPUT, "close", "()V") => CloseInput,
        (OUTPUT | "Ljava/io/OutputStream;", "write", "(I)V") => Write,
        (OUTPUT | "Ljava/io/OutputStream;", "write", "([B)V" | "([BII)V") => WriteBlock,
        (OUTPUT | "Ljava/io/OutputStream;", "flush", "()V") => Flush,
        (OUTPUT | "Ljava/io/OutputStream;", "close", "()V") => CloseOutput,
        _ => return None,
    };
    Some(Target {
        call: Call::File(op),
        argc: p.count + 1,
        is_static: false,
        returns: !p.descriptor.ends_with(")V"),
    })
}

#[test]
fn file_dispatch_requires_exact_owner_and_descriptor_and_never_ignores_a_filter() {
    let link = |owner, name, proto: &str, count| {
        Target::framework(
            owner,
            false,
            name,
            &Proto {
                descriptor: proto.into(),
                count,
            },
        )
    };
    for (owner, name, sig, argc, op) in [
        (
            CONTEXT,
            "fileList",
            "()[Ljava/lang/String;",
            1,
            FileOp::ContextList,
        ),
        (
            ACTIVITY,
            "fileList",
            "()[Ljava/lang/String;",
            1,
            FileOp::ContextList,
        ),
        (
            APPLICATION,
            "fileList",
            "()[Ljava/lang/String;",
            1,
            FileOp::ContextList,
        ),
        (
            CONTEXT,
            "getDataDir",
            "()Ljava/io/File;",
            1,
            FileOp::DataDir,
        ),
        (
            ACTIVITY,
            "getDataDir",
            "()Ljava/io/File;",
            1,
            FileOp::DataDir,
        ),
        (
            APPLICATION,
            "getDataDir",
            "()Ljava/io/File;",
            1,
            FileOp::DataDir,
        ),
        (
            CONTEXT,
            "getPackageCodePath",
            "()Ljava/lang/String;",
            1,
            FileOp::CodePath,
        ),
        (
            ACTIVITY,
            "getPackageCodePath",
            "()Ljava/lang/String;",
            1,
            FileOp::CodePath,
        ),
        (
            APPLICATION,
            "getPackageCodePath",
            "()Ljava/lang/String;",
            1,
            FileOp::CodePath,
        ),
        (FILE, "list", "()[Ljava/lang/String;", 1, FileOp::List),
        (FILE, "listFiles", "()[Ljava/io/File;", 1, FileOp::ListFiles),
        (FILE, "renameTo", "(Ljava/io/File;)Z", 2, FileOp::Rename),
        (FILE, "isHidden", "()Z", 1, FileOp::IsHidden),
        (FILE, "canRead", "()Z", 1, FileOp::CanRead),
        (FILE, "canWrite", "()Z", 1, FileOp::CanWrite),
    ] {
        let target = link(owner, name, sig, argc - 1).unwrap();
        assert_eq!(target.call, Call::File(op));
        assert_eq!(target.argc, argc);
        assert!(target.returns && !target.is_static);
    }
    for (owner, name, sig, count) in [
        (
            FILE,
            "listFiles",
            "(Ljava/io/FileFilter;)[Ljava/io/File;",
            1,
        ),
        (
            FILE,
            "listFiles",
            "(Ljava/io/FilenameFilter;)[Ljava/io/File;",
            1,
        ),
        (
            FILE,
            "list",
            "(Ljava/io/FilenameFilter;)[Ljava/lang/String;",
            1,
        ),
        (FILE, "renameTo", "(Ljava/lang/String;)Z", 1),
        (FILE, "renameTo", "(Ljava/io/File;)V", 1),
        (INPUT, "canRead", "()Z", 0),
        (FILE, "fileList", "()[Ljava/lang/String;", 0),
        (CONTEXT, "listFiles", "()[Ljava/io/File;", 0),
        (FILE, "getPackageCodePath", "()Ljava/lang/String;", 0),
        (CONTEXT, "getPackageCodePath", "(I)Ljava/lang/String;", 1),
        (CONTEXT, "getPackageCodePath", "()Ljava/io/File;", 0),
        (FILE, "getDataDir", "()Ljava/io/File;", 0),
        (CONTEXT, "getDataDir", "(I)Ljava/io/File;", 1),
        (CONTEXT, "getDataDir", "()Ljava/lang/String;", 0),
    ] {
        assert!(link(owner, name, sig, count).is_err());
    }
}
