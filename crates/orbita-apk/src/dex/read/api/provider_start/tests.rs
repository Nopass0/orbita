use super::*;

fn compile(name: &str, words: &[u16], field_ty: &str, shared: bool, owner: &str) -> Result<Method> {
    // A local code_item, symbol tables and one typed field. The production
    // reader only calls lower after checking the whole member and class.
    let mut data = vec![0; 320];
    let put =
        |data: &mut Vec<u8>, at: usize, n: u32| data[at..at + 4].copy_from_slice(&n.to_le_bytes());
    for (at, count, offset) in [(56, 8, 112), (64, 5, 144), (72, 1, 164), (88, 2, 176)] {
        put(&mut data, at, count);
        put(&mut data, at + 4, offset);
    }
    put(&mut data, 108, 192);
    for (i, s) in [owner, "V", MAP, STRINGS, STRING, "<init>", "a", "b"]
        .iter()
        .enumerate()
    {
        let at = data.len();
        put(&mut data, 112 + 4 * i, at as u32);
        data.push(s.len() as u8);
        data.extend(s.bytes());
        data.push(0);
    }
    for i in 0..5 {
        put(&mut data, 144 + 4 * i, i as u32);
    }
    put(&mut data, 164, 1);
    put(&mut data, 168, 1);
    put(&mut data, 180, 5);
    put(&mut data, 184, 2);
    put(&mut data, 188, 5);
    put(&mut data, 192, if name == "<clinit>" { 2 } else { 0x10002 });
    put(&mut data, 196, 2);
    put(&mut data, 204, words.len() as u32);
    for (i, word) in words.iter().enumerate() {
        data[208 + 2 * i..210 + 2 * i].copy_from_slice(&word.to_le_bytes());
    }
    let file = File(&data);
    let mut budget = 4096;
    let mut symbols = Symbols::checked(&file, &mut budget)?;
    let mut scope = Scope::default();
    scope.fields.insert(
        7,
        Field {
            name: "member".into(),
            kind: field_ty.into(),
            shared,
            value: Initial::Null,
        },
    );
    lower::compile(
        &mut symbols,
        &mut scope,
        &DexMethod {
            id: 3,
            name: name.into(),
            signature: if name == "onCreate" {
                "()Z".into()
            } else {
                "()V".into()
            },
            direct: name != "onCreate",
            access: 1,
            code_offset: Some(192),
            code_units: words.len(),
        },
    )
}

#[test]
fn provider_initialization_checks_object_identity_and_field_ownership() {
    let words = [0x0022, 2, 0x1070, 1, 0, 0x0069, 7, 0x000e];
    let body = compile("<clinit>", &words, MAP, true, PROVIDER).unwrap();
    assert_eq!(body.ops.len(), 4);
    for (index, bad) in [(1, 0), (3, 0), (4, 1), (5, 0x0169), (6, 9), (7, 0x0000)] {
        let mut modified = words;
        modified[index] = bad;
        assert!(compile("<clinit>", &modified, MAP, true, PROVIDER).is_err());
    }
    assert!(compile("<clinit>", &words, PATH, true, PROVIDER).is_err());
    assert!(compile("<clinit>", &words, MAP, false, PROVIDER).is_err());
    assert!(compile("<clinit>", &[0x22, 2, 0x69, 7, 0xe], MAP, true, PROVIDER).is_err());
    assert!(compile("<clinit>", &[0x22, 2, 0xe], MAP, true, PROVIDER).is_err());
}

#[test]
fn provider_initialization_rejects_non_string_elements_and_missing_results() {
    let words = [
        0x001a, 6, 0x011a, 7, 0x2024, 3, 0x0010, 0x000c, 0x0069, 7, 0x000e,
    ];
    let body = compile("<clinit>", &words, STRINGS, true, PROVIDER).unwrap();
    assert_eq!(body.ops.len(), 6);
    for (index, bad) in [
        (1, 8),
        (2, 0x001a),
        (4, 0x6024),
        (5, 4),
        (6, 0x0020),
        (6, 0x0110),
        (7, 0x000e),
    ] {
        let mut modified = words;
        modified[index] = bad;
        assert!(compile("<clinit>", &modified, STRINGS, true, PROVIDER).is_err());
    }
    assert!(compile("<clinit>", &words, STRING, true, PROVIDER).is_err());
}

#[test]
fn provider_initialization_needs_exact_super_and_a_complete_boolean_callback() {
    let words = [0x1070, 0, 1, 0x0012, 0x1059, 7, 0x000e];
    let body = compile("<init>", &words, "I", false, PROVIDER).unwrap();
    assert_eq!(body.ops.len(), 4);
    assert!(compile("<init>", &words, "I", true, PROVIDER).is_err());
    assert!(compile("<init>", &words, "I", false, "Lother/Provider;").is_err());
    assert!(compile("<init>", &words[3..], "I", false, PROVIDER).is_err());
    for (index, bad) in [
        (1, 1),
        (2, 0),
        (3, 0x0112),
        (4, 0x0059),
        (5, 8),
        (6, 0x000f),
    ] {
        let mut modified = words;
        modified[index] = bad;
        assert!(compile("<init>", &modified, "I", false, PROVIDER).is_err());
    }
    for value in [0, 1] {
        let words = [0x12 | value << 12, 0x0f];
        let body = compile("onCreate", &words, "I", false, PROVIDER).unwrap();
        assert!(
            matches!(body.ops.as_slice(),[Op::Const(0,n),Op::Return(Some(0))] if *n==i32::from(value))
        );
    }
    for bad in [
        &[0x2012, 0x0f][..],
        &[0x12],
        &[0x0f],
        &[0x1012, 0x0f, 0x0e],
        &[0x1012, 0x010f],
    ] {
        assert!(compile("onCreate", bad, "I", false, PROVIDER).is_err());
    }
}

#[test]
fn provider_initialization_preserves_large_string_ids_and_rejects_truncation() {
    let mut cursor = 0;
    assert_eq!(
        Scope::encoded_string(&File(&[0x57, 0x60, 1, 1]), &mut cursor),
        Ok(65888)
    );
    assert_eq!(cursor, 4);
    for bytes in [
        &[0x57, 0x60, 1][..],
        &[0x97, 0, 0, 0, 0, 0],
        &[0x56, 0x60, 1, 1],
    ] {
        assert!(Scope::encoded_string(&File(bytes), &mut 0).is_err());
    }
    for high in [0, 1] {
        let words = [0x001b, 6, high, 0x0069, 7, 0x000e];
        assert_eq!(
            compile("<clinit>", &words, STRING, true, PROVIDER).is_ok(),
            high == 0
        );
    }
}

impl ProviderStart {
    // Service-only tests use no APK, generated entry points or special
    // production class names. The signed test exercises the reader itself.
    pub(crate) fn test_bindings() -> Self {
        let mut scope = Scope {
            strings: vec![(70000, String::from("/")), (70001, String::from("entry"))],
            ..Default::default()
        };
        for (id, kind, shared, value) in [
            (1, MAP, true, Initial::Null),
            (2, PATH, true, Initial::Null),
            (3, STRINGS, true, Initial::Null),
            (4, "I", false, Initial::Int(0)),
            (5, STRING, true, Initial::Text(1)),
        ] {
            scope.fields.insert(
                id,
                Field {
                    name: alloc::format!("field{id}"),
                    kind: kind.into(),
                    shared,
                    value,
                },
            );
        }
        scope.constructors.insert(10, Service::File);
        scope.constructors.insert(11, Service::Map);
        Self {
            file: 2,
            ty: 1,
            owner: "Llocal/Example;".into(),
            ids: [20, 21, 22],
            methods: provider_slots(),
            binding: None,
            cache: None,
            parser: None,
            following: None,
            plain: Vec::new(),
            discovery: None,
            scope,
            attach: 23,
        }
    }
}

impl ProviderStart {
    pub(crate) fn test_parser(&mut self, link: Override) {
        self.binding = Some(link);
        self.test_cache();
        self.parser = Some(Parser::fixture());
        self.methods[5] = Some(Method {
            registers: 3,
            params: 2,
            pairs: 0,
            ops: vec![],
            guard: None,
        });
    }

    pub(crate) fn test_strategy_slot(&mut self) {
        self.scope.fields.insert(
            6,
            Field {
                name: "strategy".into(),
                kind: "Lapp/Strategy;".into(),
                shared: false,
                value: Initial::Null,
            },
        );
    }
    pub(crate) fn test_cache(&mut self) {
        self.cache = Some(Cache::fixture());
    }

    pub(crate) fn test_separator(&mut self) -> u16 {
        let id = self.scope.strings.len();
        self.scope.strings.push((70002, ";".into()));
        id as u16
    }
}

#[test]
fn provider_initialization_synchronized_return_stops_before_the_verified_catch_all() {
    use crate::dex::StartupOp;
    let unlock = Op::Monitor {
        register: 0,
        enter: false,
    };
    let method = [
        Op::Const(1, 0),
        unlock,
        Op::Return(Some(1)),
        Op::Startup(StartupOp::Catch(1)),
        unlock,
        Op::Startup(StartupOp::Throw(1, 14)),
    ];
    for next in 0..=method.len() + 1 {
        assert_eq!(ProviderStart::valid_return(21, &method, next), next == 3);
        assert_eq!(
            ProviderStart::valid_return(20, &method, next),
            next == method.len()
        );
    }
    for (i, op) in [
        (1, Op::Nop),
        (2, Op::Return(None)),
        (3, Op::Startup(StartupOp::Catch(0))),
        (
            4,
            Op::Monitor {
                register: 1,
                enter: false,
            },
        ),
        (
            4,
            Op::Monitor {
                register: 0,
                enter: true,
            },
        ),
        (5, Op::Startup(StartupOp::Throw(2, 14))),
    ] {
        let mut bad = method;
        bad[i] = op;
        assert!(!ProviderStart::valid_return(21, &bad, 3));
    }
}
