use super::*;
use alloc::{format, vec::Vec};

fn pack(id: &str) -> OwnedLayout {
    let mut data = format!("orbita-keyboard-layout-v1\n{id}\nLabel\n1E\t0031\t0021\n").into_bytes();
    let pack = OwnedLayout::parse(&data).unwrap();
    data.fill(0);
    pack
}

#[test]
fn order_selection_and_removal_remain_stable() {
    let mut list = OwnedRegistry::new();
    for id in ["first", "second", "third", "last"] {
        list.register(pack(id)).unwrap();
    }
    assert!(list.active().is_none());
    list.select("second").unwrap();
    list.move_to("first", 3).unwrap();
    list.move_to("last", 0).unwrap();
    assert_eq!(list.entries().map(OwnedLayout::id).collect::<Vec<_>>(),
               ["last", "second", "third", "first"]);
    assert_eq!(list.active().unwrap().id(), "second");
    list.move_to("second", 3).unwrap();
    assert_eq!(list.remove("third").unwrap().id(), "third");
    assert_eq!(list.active().unwrap().id(), "second");
    assert_eq!(list.remove("second").unwrap().id(), "second");
    assert_eq!(list.active().unwrap().id(), "last");
    list.remove("last").unwrap();
    assert_eq!(list.active().unwrap().id(), "first");
    list.remove("first").unwrap();
    assert!(list.active().is_none());
}

#[test]
fn rejects_reserved_duplicate_and_out_of_range_without_state_change() {
    let mut list = OwnedRegistry::new();
    for i in 0..MAX_LAYOUTS {
        list.register(pack(&format!("pack-{i}"))).unwrap();
    }
    list.select("pack-3").unwrap();
    assert_eq!(list.register(pack("en")), Err(OwnedRegistryError::BuiltIn));
    assert_eq!(list.register(pack("ru")), Err(OwnedRegistryError::BuiltIn));
    assert_eq!(list.register(pack("pack-1")), Err(OwnedRegistryError::Duplicate));
    assert_eq!(list.register(pack("pack-new")), Err(OwnedRegistryError::Full));
    assert_eq!(list.move_to("pack-0", MAX_LAYOUTS), Err(OwnedRegistryError::Position));
    assert_eq!(list.move_to("missing", 0), Err(OwnedRegistryError::Unknown));
    assert_eq!(list.select("missing"), Err(OwnedRegistryError::Unknown));
    assert!(matches!(list.remove("missing"), Err(OwnedRegistryError::Unknown)));
    assert_eq!(list.entries().len(), MAX_LAYOUTS);
    assert_eq!(list.entries().next().unwrap().id(), "pack-0");
    assert_eq!(list.active().unwrap().text_for(0x1e, true), Some('!'));
    assert_eq!(list.active().unwrap().id(), "pack-3");
    list.clear_selection();
    list.remove("pack-2").unwrap();
    list.register(pack("en-alt")).unwrap();
    assert!(list.active().is_none());
}
