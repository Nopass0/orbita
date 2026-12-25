#![no_std]
#![no_main]

use orbita_sdk::keyboard_layout::{LayoutError, OwnedLayout, OwnedLayoutError, OwnedLayoutReadError, OwnedRegistry, OwnedRegistryError};
use orbita_sdk::println;
use orbita_sdk::sys::file::{FileError, ReadFile};

/// Read one existing fixture from its own descriptor, explicitly closing it.
fn load(path: &str) -> Result<OwnedLayout, OwnedLayoutReadError> {
    let mut descriptor = ReadFile::open(path).map_err(OwnedLayoutReadError::Read)?;
    let layout = OwnedLayout::read_from(&mut descriptor);
    descriptor.close().map_err(OwnedLayoutReadError::Read)?;
    layout
}

/// Check the fixture after the persistent filesystem is available.
fn verify() -> i32 {
    let valid = match load("/home/user/!layout-probe/valid.orblayout") {
        Ok(layout) => layout,
        Err(error) => {
            println!("layout read SDK: valid fixture error {:?}", error);
            return 21;
        }
    };
    if valid.id() != "fr-demo" || valid.label() != "Français"
        || valid.text_for(0x1f, false) != Some('é') || valid.text_for(0x1f, true) != Some('É')
        || valid.text_for(0x28, false).is_some()
    {
        return 22;
    }
    if !matches!(load("/home/user/!layout-probe/oversize.orblayout"),
        Err(OwnedLayoutReadError::Layout(OwnedLayoutError::Invalid(LayoutError::TooLarge))))
    {
        return 23;
    }
    if !matches!(load("/home/user/!layout-probe/malformed.orblayout"),
        Err(OwnedLayoutReadError::Layout(OwnedLayoutError::Invalid(LayoutError::Mapping(4)))))
    {
        return 24;
    }
    if !matches!(load("/home/user/!layout-probe/missing.orblayout"),
        Err(OwnedLayoutReadError::Read(FileError::NotFound)))
    {
        return 25;
    }
    println!("layout read SDK: closed-file mapping, oversize, malformed and missing verified");
    let Ok(es) = load("/home/user/!layout-probe/es.orblayout") else { return 31 };
    let mut layouts = OwnedRegistry::new();
    let active = |list: &OwnedRegistry, key, shift| list.active().and_then(|layout| layout.text_for(key, shift));
    if layouts.register(valid).is_err() || layouts.register(es).is_err()
        || layouts.select("fr-demo").is_err()
        || !matches!(load("/home/user/!layout-probe/valid.orblayout").map(|copy| layouts.register(copy)),
            Ok(Err(OwnedRegistryError::Duplicate)))
        || layouts.move_to("fr-demo", 1).is_err()
        || layouts.entries().next().map(OwnedLayout::id) != Some("es-demo")
        || active(&layouts, 0x1f, false) != Some('é')
    {
        return 32;
    }
    if layouts.remove("fr-demo").is_err()
        || active(&layouts, 0x33, true) != Some('Ñ')
        || layouts.remove("es-demo").is_err()
        || layouts.active().is_some()
    {
        return 33;
    }
    println!("layout registry SDK: reorder, duplicate guard and fallback verified");
    0
}

orbita_sdk::entry! {
    fn main() -> i32 { verify() }
}
