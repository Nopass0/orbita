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
    Files,
    Cache,
    StreamPath,
    Remove,
    OpenInput,
    OpenOutput,
    Init,
    Child,
    ParentName,
    Parent,
    Name,
    Absolute,
    SameFile,
    Exists,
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
        (_, "getFilesDir", "()Ljava/io/File;") if context => Files,
        (_, "getCacheDir", "()Ljava/io/File;") if context => Cache,
        (_, "getFileStreamPath", "(Ljava/lang/String;)Ljava/io/File;") if context => StreamPath,
        (_, "deleteFile", "(Ljava/lang/String;)Z") if context => Remove,
        (_, "openFileInput", "(Ljava/lang/String;)Ljava/io/FileInputStream;") if context => {
            OpenInput
        }
        (_, "openFileOutput", "(Ljava/lang/String;I)Ljava/io/FileOutputStream;") if context => {
            OpenOutput
        }
        (FILE, "<init>", "(Ljava/lang/String;)V") => Init,
        (
            FILE,
            "<init>",
            "(Ljava/io/File;Ljava/lang/String;)V" | "(Ljava/lang/String;Ljava/lang/String;)V",
        ) => Child,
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
