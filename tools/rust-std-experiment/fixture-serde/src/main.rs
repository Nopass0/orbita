use std::io::{self, Read, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let items = Vec::from(["Строка", "Orbita"]);
    let rendered = items.join(" ");
    assert_eq!(rendered, String::from("Строка Orbita"));
    println!("std-probe stdout: {rendered}");
    io::stderr()
        .write_all("std-probe stderr shared\n".as_bytes())
        .unwrap();
    let bad = io::stderr().write(&[0xff]).unwrap_err();
    assert_eq!(bad.kind(), io::ErrorKind::InvalidData);
    let err = io::stdin().read(&mut [0u8; 1]).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Unsupported);
    prove_serde();
    ExitCode::from(37)
}

/// Exercise std-only Serde collection support without requiring OS entropy.
fn prove_serde() {
    use serde::{Deserialize, Serialize};
    use std::{
        collections::HashMap,
        hash::{BuildHasherDefault, DefaultHasher},
    };

    #[derive(Debug, Deserialize, PartialEq, Eq, Serialize)]
    struct Record {
        label: String,
        values: HashMap<String, Vec<i32>, BuildHasherDefault<DefaultHasher>>,
    }

    let mut values = HashMap::with_hasher(BuildHasherDefault::default());
    values.insert(String::from("x"), vec![-7, 0, 42]);
    let record = Record { label: String::from("Орбита"), values };
    let encoded = postcard::to_allocvec(&record).unwrap();
    let known = b"\x0c\xd0\x9e\xd1\x80\xd0\xb1\xd0\xb8\xd1\x82\xd0\xb0\x01\x01x\x03\x0d\x00\x54";
    assert_eq!(encoded, known);
    let (decoded, rest) = postcard::take_from_bytes::<Record>(known).unwrap();
    assert_eq!(decoded, record);
    assert!(rest.is_empty());
    assert!(postcard::from_bytes::<Record>(&known[..known.len() - 1]).is_err());
    println!("std-probe serde: std HashMap, exact UTF-8 round trip and rejected truncation");
}
