//! Static signatures for the Android camera intent and the single runtime
//! permission supported by this profile. No API can return a device handle.
use super::*;

pub(super) const IMAGE: &str = "Landroid/widget/ImageView;";
pub(super) const BITMAP: &str = "Landroid/graphics/Bitmap;";
pub(super) const PERMISSIONS: &str = "(I[Ljava/lang/String;[I)V";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CameraOp {
    Check,
    Names,
    Request,
    Extras,
    Get,
    Extra,
    Display,
    Width,
    Height,
    Pixel,
    Decode,
    Uri,
}

pub(super) fn resolve(owner: &str, own: bool, name: &str, p: &Proto) -> Option<Target> {
    use CameraOp::*;
    let op = match (owner, name, p.descriptor.as_str()) {
        (_, "checkSelfPermission", "(Ljava/lang/String;)I")
            if own || matches!(owner, ACTIVITY | CONTEXT) =>
        {
            Check
        }
        (_, "requestPermissions", "([Ljava/lang/String;I)V") if own || owner == ACTIVITY => Request,
        (intents::INTENT, "getExtras", "()Landroid/os/Bundle;") => Extras,
        ("Landroid/os/Bundle;", "get", "(Ljava/lang/String;)Ljava/lang/Object;")
        | ("Landroid/os/Bundle;", "getParcelable", "(Ljava/lang/String;)Landroid/os/Parcelable;") => {
            Get
        }
        (intents::INTENT, "getParcelableExtra", "(Ljava/lang/String;)Landroid/os/Parcelable;") => {
            Extra
        }
        (IMAGE, "setImageURI", "(Landroid/net/Uri;)V") => Uri,
        (
            "Landroid/graphics/BitmapFactory;",
            "decodeStream",
            "(Ljava/io/InputStream;)Landroid/graphics/Bitmap;",
        ) => Decode,
        (IMAGE, "setImageBitmap", "(Landroid/graphics/Bitmap;)V") => Display,
        (BITMAP, "getWidth", "()I") => Width,
        (BITMAP, "getHeight", "()I") => Height,
        (BITMAP, "getPixel", "(II)I") => Pixel,
        _ => return None,
    };
    Some(Target {
        call: Call::Camera(op),
        argc: p.count + u8::from(op != Decode),
        is_static: op == Decode,
        returns: !p.descriptor.ends_with(")V"),
    })
}
