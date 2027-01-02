//! Bounded description of the first display rejection after launch.
//! No object IDs, strings from requests or application buffers leave the compositor.
use super::Object;

fn interface(object: &Object) -> u8 {
    use Object::*;
    match object {
        Display => 1,
        Registry => 2,
        Compositor => 3,
        Output(_) => 4,
        XdgOutputManager(_) => 5,
        XdgOutput => 6,
        Seat(_) => 7,
        Pointer(_) => 8,
        #[cfg(not(feature = "tools"))]
        Keyboard(_) => 9,
        Shm => 10,
        Pool(_) => 11,
        Buffer(_) => 12,
        Region => 13,
        Callback => 14,
        Surface(_) => 15,
        Shell => 16,
        ShellSurface(_) => 17,
        Toplevel(_) => 18,
        DecorationManager => 19,
        Decoration(_) => 20,
        Positioner(_) => 21,
        Popup(_) => 22,
        #[cfg(all(feature = "source-origin", not(feature = "tools")))]
        Data(data) => match data {
            super::selection::Data::Manager(_) => 23,
            super::selection::Data::Device(_) => 24,
            super::selection::Data::Source(_) => 25,
            super::selection::Data::Offer(_) => 26,
        },
    }
}

fn reason(error: &str) -> u8 {
    match error {
        "unknown object ID" => 1,
        "duplicate, reserved, or excessive object ID" => 2,
        "unsupported Wayland request" | "unsupported surface request"
        | "unsupported xdg_toplevel request" => 3,
        "unsupported xdg_surface request or stale serial" => 4,
        "unknown display global" | "unknown global" | "invalid global interface or version" => 5,
        "stream receive failed" => 6,
        "stream send failed" => 7,
        "Wayland reply limit" | "Wayland stream limit" => 8,
        "missing word" | "unexpected Wayland arguments" | "invalid Wayland header"
        | "invalid Wayland string length" | "invalid Wayland string terminator" => 9,
        "missing base surface" | "unknown shell surface" | "unknown parent window"
        | "missing action surface" => 10,
        "buffer attached before initial configure" => 11,
        "unknown surface buffer" | "missing shared file" | "missing committed shared file"
        | "shared buffer no longer backed" | "shared buffer crosses pool" => 12,
        "buffer has no complete readable shared mapping" | "buffer has no readable shared mapping" => 13,
        "shell role still alive" | "top-level decoration still alive" | "duplicate shell surface" => 14,
        "invalid xdg window bounds" | "invalid window geometry" | "inconsistent toplevel limits"
        | "invalid toplevel size" | "invalid positioner edge" | "invalid positioner size"
        | "invalid anchor rectangle" | "invalid positioner constraints"
        | "missing anchor rectangle" | "missing positioner size" | "popup origin overflow" => 15,
        _ => 0,
    }
}

pub(super) fn request(object: &Object, opcode: u16, error: &str) -> [u8; 3] {
    // All advertised interfaces have fewer than 32 methods.
    [interface(object), opcode.min(32) as u8, reason(error)]
}

pub(super) fn transport(error: &str) -> [u8; 3] {
    [0, 0, reason(error)]
}
