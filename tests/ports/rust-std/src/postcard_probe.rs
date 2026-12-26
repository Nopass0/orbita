//! Check Postcard's wire bytes with standard owned collections in the guest.

use serde::{Deserialize, Serialize};
use std::{collections::HashMap, hash::{BuildHasherDefault, DefaultHasher}};

#[derive(Debug, Deserialize, PartialEq, Eq, Serialize)]
struct Record {
    label: String,
    values: HashMap<String, Vec<i32>, BuildHasherDefault<DefaultHasher>>,
}

/// Assert the expected wire bytes, owned round-trip and truncated-input error.
/// A fixed hasher keeps this fixture independent of operating-system entropy.
pub(super) fn verify() {
    const KNOWN: &[u8] =
        b"\x0c\xd0\x9e\xd1\x80\xd0\xb1\xd0\xb8\xd1\x82\xd0\xb0\x01\x01x\x03\x0d\x00\x54";
    let mut values = HashMap::with_hasher(BuildHasherDefault::default());
    values.insert(String::from("x"), vec![-7, 0, 42]);
    let expected = Record { label: String::from("Орбита"), values };
    assert_eq!(postcard::to_allocvec(&expected).unwrap(), KNOWN);
    let (decoded, remaining) = postcard::take_from_bytes::<Record>(KNOWN).unwrap();
    assert_eq!(decoded, expected);
    assert!(remaining.is_empty());
    assert!(postcard::from_bytes::<Record>(&KNOWN[..KNOWN.len() - 1]).is_err());
    println!("upstream std: Postcard exact bytes and truncated-input rejection passed");
}
