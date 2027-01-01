use super::*;

fn reader() -> Manifest<'static> {
    Manifest {
        package: "dev.local",
        rows: Vec::new(),
        current: None,
    }
}

fn provider(authority: &str) -> Attrs<'_> {
    Attrs(
        [
            ("name", Value::String(".Export")),
            ("authorities", Value::String(authority)),
            ("exported", Value::Integer(0)),
            ("grantUriPermissions", Value::Integer(u32::MAX)),
        ]
        .into(),
    )
}

#[test]
fn provider_info_binds_a_single_local_authority_and_typed_metadata() {
    let mut manifest = reader();
    manifest
        .enter("application", "provider", provider("dev.local.share"), 2)
        .unwrap();
    let item = |id| {
        Attrs(
            [
                ("name", Value::String(FILE_PATHS)),
                ("resource", Value::Reference(id)),
            ]
            .into(),
        )
    };
    manifest
        .enter("provider", "meta-data", item(0x7f020003), 3)
        .unwrap();
    let info = &manifest.rows[0];
    assert_eq!(info.name, "dev.local.Export");
    assert_eq!(info.authority, "dev.local.share");
    assert!(!info.exported && info.grants);
    assert_eq!(info.paths, Some(0x7f020003));
    assert_eq!(
        manifest.enter("provider", "meta-data", item(0x7f020004), 3),
        Err(Bad)
    );
    manifest.leave("provider", 2);
    let mut another = provider("dev.local.share");
    another.0.insert("name", Value::String("dev.local.Other"));
    assert_eq!(
        manifest.enter("application", "provider", another, 2),
        Err(Bad)
    );
}

#[test]
fn provider_parser_resolver_binds_the_own_authority_and_get_meta_data_only() {
    let mut manifest = reader();
    manifest
        .enter("application", "provider", provider("dev.local.share"), 2)
        .unwrap();
    let mut catalog = Catalog {
        rows: manifest.rows,
        initial: None,
        files: None,
    };
    let check = |c: &Catalog| c.resolve_paths("dev.local.share", 0x80);
    assert!(check(&catalog).is_err());
    catalog.rows[0].paths = Some(0x7f020003);
    assert_eq!(check(&catalog), Ok(0x7f020003));
    for name in [
        "dev.local",
        "dev.local.share2",
        "dev.other.share",
        "dev.local.SHARE",
    ] {
        assert!(catalog.resolve_paths(name, 0x80).is_err());
    }
    for flags in [0, 1, 0x81, -1, i32::MIN] {
        assert!(catalog.resolve_paths("dev.local.share", flags).is_err());
    }
    catalog.rows[0].exported = true;
    assert!(check(&catalog).is_err());
    catalog.rows[0].exported = false;
    catalog.rows[0].grants = false;
    assert!(check(&catalog).is_err());
}

#[test]
fn provider_info_rejects_implicit_flags_conflicting_metadata_and_unknown_processes() {
    for bad in [
        "dev.local.",
        "dev.local.att;dev.local.two",
        "dev.local.x/",
        "dev.local..x",
        "other.dev.local.x",
        "dev.local.x%2f",
        "dev.localEvil.share",
    ] {
        assert_eq!(
            reader().enter("application", "provider", provider(bad), 2),
            Err(Bad)
        );
    }
    for flag in ["exported", "enabled", "grantUriPermissions"] {
        let mut row = provider("dev.local.share");
        row.0.insert(flag, Value::Reference(0x7f100000));
        assert_eq!(reader().enter("application", "provider", row, 2), Err(Bad));
    }
    let mut row = provider("dev.local.share");
    row.0.remove("exported");
    assert_eq!(reader().enter("application", "provider", row, 2), Err(Bad));
    for attr in [
        "process",
        "permission",
        "directBootAware",
        "isolatedProcess",
    ] {
        let app = Attrs([(attr, Value::String("other"))].into());
        assert_eq!(reader().enter("manifest", "application", app, 1), Err(Bad));
    }
    let mut manifest = reader();
    manifest
        .enter("application", "provider", provider("dev.local.share"), 2)
        .unwrap();
    for (name, field, value) in [
        (FILE_PATHS, "value", Value::String("res/xml/fake.xml")),
        (FILE_PATHS, "resource", Value::Reference(0x01020000)),
        ("other", "resource", Value::Reference(0x7f020000)),
    ] {
        let metadata = Attrs([("name", Value::String(name)), (field, value)].into());
        assert_eq!(
            manifest.enter("provider", "meta-data", metadata, 3),
            Err(Bad)
        );
    }
    let extra = Attrs(
        [
            ("name", Value::String(FILE_PATHS)),
            ("resource", Value::Reference(0x7f040000)),
            ("value", Value::String("x")),
        ]
        .into(),
    );
    assert_eq!(manifest.enter("provider", "meta-data", extra, 3), Err(Bad));
    assert!(manifest.rows[0].paths.is_none());
}

#[test]
fn provider_xml_confines_virtual_roots_and_rejects_aliases_and_traversal() {
    fn rule<'a>(name: &'a str, path: &'a str) -> Attrs<'a> {
        Attrs([("name", Value::String(name)), ("path", Value::String(path))].into())
    }
    let mut paths = paths::Paths::default();
    for (tag, name, path) in [
        ("files-path", "safe", "/logs/"),
        ("external-path", "external", "."),
        ("root-path", "media", "/storage/"),
    ] {
        paths.enter("paths", tag, rule(name, path), 1).unwrap();
    }
    assert_eq!(paths.len(), 3);
    for (tag, name, path) in [
        ("files-path", "safe", "other"),
        ("files-path", "another", "logs"),
        ("data-path", "private", "."),
        ("files-path", "a/b", "logs2"),
        ("files-path", "bad", "../secret"),
        ("files-path", "bad", "a/../b"),
        ("root-path", "bad", "//home"),
        ("cache-path", "bad", "a//b"),
        ("cache-path", "bad", "a/./b"),
        ("files-path", "bad", "%2e%2e"),
        ("files-path", "bad", r"a\b"),
        ("files-path", "bad", "file:etc"),
        ("files-path", "bad", "/"),
        ("files-path", "bad", ""),
    ] {
        assert_eq!(paths.enter("paths", tag, rule(name, path), 1), Err(Bad));
    }
    assert_eq!(paths.len(), 3);
}

// Small AAPT-style chunks keep XML, configuration and resource-ID checks
// executable without a third-party APK, developer SDK or file access.
fn chunk(kind: u16, header: u16, data: &[u32], tail: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(kind.to_le_bytes());
    bytes.extend(header.to_le_bytes());
    bytes.extend(((8 + 4 * data.len() + tail.len()) as u32).to_le_bytes());
    bytes.extend(data.iter().flat_map(|n| n.to_le_bytes()));
    bytes.extend(tail);
    bytes
}

fn pool(values: &[&str]) -> Vec<u8> {
    let count = values.len() as u32;
    let mut meta = alloc::vec![count, 0, 256, 28 + 4 * count, 0];
    let mut bytes = Vec::new();
    for value in values {
        meta.push(bytes.len() as u32);
        bytes.extend([value.len() as u8; 2]);
        bytes.extend(value.bytes());
        bytes.push(0);
    }
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    chunk(1, 28, &meta, &bytes)
}

#[test]
fn provider_xml_only_accepts_unqualified_unique_string_attributes() {
    const N: u32 = u32::MAX;
    let doc = |ns, raw, ty, path, ids: &[u32]| {
        let data = [
            pool(&["name", "path", "paths", "files-path", "logs", "/logs/"]),
            chunk(0x180, 8, ids, &[]),
            chunk(0x102, 16, &[1, N, N, 2, 0x0014_0014, 0, 0], &[]),
            chunk(
                0x102,
                16,
                &[
                    1,
                    N,
                    N,
                    3,
                    0x0014_0014,
                    2,
                    0,
                    ns,
                    0,
                    raw,
                    ty,
                    4,
                    N,
                    path,
                    5,
                    0x0300_0008,
                    5,
                ],
                &[],
            ),
            chunk(0x103, 16, &[1, N, N, 3], &[]),
            chunk(0x103, 16, &[1, N, N, 2], &[]),
        ]
        .concat();
        chunk(3, 8, &[], &data)
    };
    let string = 0x0300_0008;
    for raw in [N, 4] {
        assert_eq!(
            paths::Paths::parse(&doc(N, raw, string, 1, &[]))
                .unwrap()
                .len(),
            1
        );
    }
    for malformed in [
        doc(0, 4, string, 1, &[]),
        doc(N, 5, string, 1, &[]),
        doc(N, 4, 0x0100_0008, 1, &[]),
        doc(N, 4, string, 0, &[]),
        doc(N, 4, string, 1, &[0x0101_0003]),
    ] {
        assert!(paths::Paths::parse(&malformed).is_err());
    }
}

#[test]
fn provider_xml_requires_one_unambiguous_xml_reference_in_the_same_package() {
    let provider_path = |bytes: &[u8], package: &str, id: u32| {
        provider_values(bytes, package, id, None).map(|v| v.0)
    };
    let table = |kind: &str, value: &str, offset: u32, flags: u32, repeat: u32, id: u32| {
        let types = pool(&[kind]);
        let mut pkg = [0u32; 70];
        pkg[0] = 0x7f;
        pkg[1] = b'a' as u32;
        pkg[65] = 288;
        pkg[67] = 288 + types.len() as u32;
        let items = [
            types,
            pool(&["paths"]),
            chunk(0x202, 16, &[1, 1, 0], &[]),
            chunk(
                0x201,
                28,
                &[1 | flags << 8, 1, 32, 8, 0, offset, 8, 0, 0x0300_0008, id],
                &[],
            ),
            chunk(
                0x201,
                28,
                &[1, 1, 32, 8, 22, repeat, 8, 0, 0x0300_0008, id],
                &[],
            ),
        ]
        .concat();
        chunk(
            2,
            12,
            &[1],
            &[pool(&[value]), chunk(0x200, 288, &pkg, &items)].concat(),
        )
    };
    let file = "res/xml/paths.xml";
    let none = u32::MAX;
    const ID: u32 = 0x7f01_0000;
    for flags in [0, 1, 2] {
        let bytes = table("xml", file, 0, flags, none, 0);
        assert_eq!(provider_path(&bytes, "a", ID).unwrap(), file);
        assert!(provider_path(&bytes, "b", ID).is_err());
        for other in [0x0101_0000, 0x7f00_0000, 0x7f02_0000, ID + 1] {
            assert!(provider_path(&bytes, "a", other).is_err());
        }
    }
    for bad in [
        table("xml", file, 0, 0, 0, 0),
        table("xml", file, 0, 0, none, 1),
        table("xml", file, none, 0, none, 0),
        table("xml", file, 1, 1, none, 0),
        table("xml", file, 4, 0, none, 0),
        table("layout", file, 0, 0, none, 0),
        table("xml", "res/xml/other.xml", 0, 0, none, 0),
        table("xml", "res/xml/../paths.xml", 0, 0, none, 0),
    ] {
        assert!(provider_path(&bad, "a", ID).is_err());
    }
}

#[test]
fn provider_xml_pull_parser_preserves_names_paths_order_and_boundaries() {
    let catalog = Catalog {
        rows: Vec::new(),
        files: None,
        initial: None,
    };
    let mut paths = paths::Paths::default();
    for (name, tag, raw) in [
        ("external", "external-path", "."),
        ("logs", "files-path", "/logs/"),
    ] {
        let attrs = Attrs([("name", Value::String(name)), ("path", Value::String(raw))].into());
        paths.enter("paths", tag, attrs, 1).unwrap();
    }
    let mut doc = Document {
        owner: &catalog,
        id: 3,
        name: "res/xml/paths.xml".into(),
        paths,
        cursor: 0,
        marker: None,
    };
    assert_eq!(doc.roots(), 2);
    assert_eq!(doc.tag(), None);
    for (event, tag, name, path) in [
        (0, None, None, None),
        (2, Some("paths"), None, None),
        (2, Some("external-path"), Some("external"), Some(".")),
        (3, Some("external-path"), None, None),
        (2, Some("files-path"), Some("logs"), Some("/logs/")),
        (3, Some("files-path"), None, None),
        (3, Some("paths"), None, None),
        (1, None, None, None),
        (1, None, None, None),
    ] {
        assert_eq!(doc.advance(), event);
        assert_eq!(doc.finished(), event == 1);
        assert_eq!(doc.tag(), tag);
        assert_eq!(doc.attribute("name"), name);
        assert_eq!(doc.attribute("path"), path);
        assert_eq!(doc.attribute("Name"), None);
    }
}

#[test]
fn provider_xml_and_own_string_use_one_signed_table_with_neither_alias_nor_qualifier() {
    let make = |repeat: u32| {
        let types = pool(&["xml", "string"]);
        let mut pkg = [0u32; 70];
        pkg[0] = 0x7f;
        pkg[1] = b'a' as u32;
        pkg[65] = 288;
        pkg[67] = 288 + types.len() as u32;
        let items = [
            types,
            pool(&["paths", "tag"]),
            chunk(0x202, 16, &[1, 1, 0], &[]),
            chunk(0x201, 28, &[1, 1, 32, 8, 0, 0, 8, 0, 0x0300_0008, 0], &[]),
            chunk(0x202, 16, &[2, 1, 0], &[]),
            chunk(0x201, 28, &[2, 1, 32, 8, 0, 0, 8, 1, 0x0300_0008, 1], &[]),
            chunk(
                0x201,
                28,
                &[2, 1, 32, 8, 22, repeat, 8, 1, 0x0300_0008, 1],
                &[],
            ),
        ]
        .concat();
        chunk(
            2,
            12,
            &[1],
            &[
                pool(&["res/xml/paths.xml", "from-application"]),
                chunk(0x200, 288, &pkg, &items),
            ]
            .concat(),
        )
    };
    let (xml, tag) = (0x7f01_0000, 0x7f02_0000);
    let table = make(u32::MAX);
    let pair = provider_values(&table, "a", xml, Some((tag, "tag"))).unwrap();
    assert_eq!(
        pair,
        (
            "res/xml/paths.xml".into(),
            Some((tag, "from-application".into()))
        )
    );
    for request in [
        (tag, "other"),
        (tag + 1, "tag"),
        (xml, "paths"),
        (0x0102_0000, "tag"),
    ] {
        assert!(provider_values(&table, "a", xml, Some(request)).is_err());
    }
    assert!(provider_values(&make(0), "a", xml, Some((tag, "tag"))).is_err());
    assert!(provider_values(&make(0), "a", xml, None).is_ok());
}
