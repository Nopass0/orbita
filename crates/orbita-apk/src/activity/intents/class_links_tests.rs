use super::*;
use crate::dex::Op;
const APK: &[u8] = include_bytes!("../../../tests/classlinks/ClassLinks.apk");

#[test]
fn signed_class_links_loader_literals_and_event_arrays_have_distinct_identities() {
    let pkg = crate::Package::inspect(APK.to_vec()).unwrap();
    pkg.installable().unwrap();
    let p = pkg.program.as_ref().unwrap();
    let name = "dev.orbita.classlinks.Helper";
    let id = p.load_class(name).unwrap();
    assert!(matches!(id, ClassId::Defined(_)));
    assert_eq!(p.load_class(name), Ok(id));
    assert_eq!(id.name(p), Ok(name));
    assert_ne!(id, ClassId::Activity(p.entry));
    let literals = p
        .methods
        .iter()
        .flatten()
        .flat_map(|m| m.ops.iter())
        .filter(|op| matches!(op, Op::Class(_, c) if *c==id))
        .count();
    assert_eq!(literals, 2);
    let s =
        State::initial_state(p, Intent::new(p.entry), Preferences::default(), None, None).unwrap();
    let mut b = Budget::new(&s).unwrap();
    use Value::{Int, IntArray};
    let bytes = b.new_bytes(Int(0)).unwrap();
    let integers = b.new_int_array(Int(3)).unwrap();
    assert_eq!(integers, IntArray(0));
    assert_ne!(integers, bytes);
    for (slot, masks, value, wrong) in
        [(18, (1, 0, 0), bytes, integers), (19, (0, 1, 0), integers, bytes)]
    {
        assert_eq!(p.array_inputs.get(&slot), Some(&masks));
        assert_eq!(b.array_arguments(masks, &[value]), Ok(()));
        assert_eq!(b.array_arguments(masks, &[Int(0)]), Ok(()));
        for bad in [
            wrong,
            Value::Ints(0),
            Int(1),
            IntArray(90),
            Value::Bytes(95),
        ] {
            assert!(b.array_arguments(masks, &[bad]).is_err());
        }
    }
    assert!(b.array_arguments((1, 1, 0), &[Int(0)]).is_err());
    assert!(b.array_arguments((2, 0, 0), &[bytes]).is_err());
    assert_eq!(b.int_array(0), Ok(&[0; 3][..]));
    b.put_array_int(integers, Int(1), Int(42)).unwrap();
    assert_eq!(b.int_array(0), Ok(&[0, 42, 0][..]));
    for bad in [bytes, Value::Ints(0), Value::Array(0), IntArray(1), Int(0)] {
        assert!(b.put_array_int(bad, Int(0), Int(1)).is_err());
    }
    assert!(b.put_byte(integers, Int(0), Int(1)).is_err());
    for bad in [Int(-1), Int(3), Value::This] {
        assert!(b.put_array_int(integers, bad, Int(0)).is_err());
    }
    assert_eq!(b.int_array(0), Ok(&[0, 42, 0][..]));
    assert!(b.new_int_array(Int(-1)).is_err());
    assert!(b.new_int_array(Int(4097)).is_err());
    b.text_bytes = 3;
    assert_eq!(b.new_int_array(Int(1)), Err(Error::Budget));
    assert!(b.int_array(1).is_err());
    assert!(Budget::new(&s).unwrap().int_array(0).is_err());
    for _ in 0..14 {
        b.new_int_array(Int(0)).unwrap();
    }
    assert_eq!(b.new_bytes(Int(0)), Err(Error::Budget));
    assert_eq!(b.new_int_array(Int(0)), Err(Error::Budget));
}

#[test]
fn signed_class_links_buttons_reach_both_overloads_in_repeated_events() {
    let pkg = crate::Package::inspect(APK.to_vec()).unwrap();
    let mut app = pkg.launch().unwrap();
    assert_eq!(app.views()[0].text, "Choose an array");
    for _ in 0..2 {
        for (index, text) in [(1, "No bytes"), (2, "Three integers")] {
            app.click(index).unwrap();
            assert_eq!(app.views()[0].text, text);
        }
    }
}
