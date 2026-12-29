//! Bounded byte arrays and explicit Android UTF-8 conversion.
use super::*;
pub(super) const BUFFER: &str = "Ljava/io/ByteArrayOutputStream;";
const CHARSET: &str = "Ljava/nio/charset/Charset;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Encoding {
    Platform,
    Charset,
    Named,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ByteOp {
    Default,
    ForName,
    IsSupported,
    Name,
    Equals,
    Encode(Encoding),
    Decode(Encoding),
    BufferInit,
    BufferWrite,
    BufferWriteByte,
    BufferArray,
    BufferReset,
    BufferSize,
    BufferClose,
}

pub(super) fn field(owner: &str, name: &str, ty: &str) -> Option<Field> {
    (owner == "Ljava/nio/charset/StandardCharsets;" && name == "UTF_8" && ty == CHARSET)
        .then_some(Field::Utf8)
}

pub(super) fn resolve(owner: &str, name: &str, p: &Proto) -> Option<Target> {
    use ByteOp::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (BUFFER, "<init>", "()V" | "(I)V") => BufferInit,
        (BUFFER, "write", "(I)V") => BufferWriteByte,
        (BUFFER, "write", "([B)V" | "([BII)V") => BufferWrite,
        (BUFFER, "toByteArray", "()[B") => BufferArray,
        (BUFFER, "size", "()I") => BufferSize,
        (BUFFER, "reset", "()V") => BufferReset,
        (BUFFER, "close", "()V") => BufferClose,
        (CHARSET, "defaultCharset", "()Ljava/nio/charset/Charset;") => Default,
        (CHARSET, "forName", "(Ljava/lang/String;)Ljava/nio/charset/Charset;") => ForName,
        (CHARSET, "isSupported", "(Ljava/lang/String;)Z") => IsSupported,
        (CHARSET, "name", "()Ljava/lang/String;") => Name,
        (CHARSET, "equals", "(Ljava/lang/Object;)Z") => Equals,
        (STRING, "getBytes", "()[B") => Encode(Encoding::Platform),
        (STRING, "getBytes", "(Ljava/lang/String;)[B") => Encode(Encoding::Named),
        (STRING, "getBytes", "(Ljava/nio/charset/Charset;)[B") => Encode(Encoding::Charset),
        (STRING, "<init>", "([B)V" | "([BII)V") => Decode(Encoding::Platform),
        (STRING, "<init>", "([BLjava/lang/String;)V" | "([BIILjava/lang/String;)V") => {
            Decode(Encoding::Named)
        }
        (
            STRING,
            "<init>",
            "([BLjava/nio/charset/Charset;)V" | "([BIILjava/nio/charset/Charset;)V",
        ) => Decode(Encoding::Charset),
        _ => return None,
    };
    let is_static = matches!(op, Default | ForName | IsSupported);
    Some(Target {
        call: Call::Bytes(op),
        argc: p.count + u8::from(!is_static),
        is_static,
        returns: !p.descriptor.ends_with(")V"),
    })
}
