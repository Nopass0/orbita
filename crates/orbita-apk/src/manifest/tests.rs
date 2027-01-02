use super::*;

fn attrs(entries: &[(&'static str, &'static str)]) -> Attrs<'static> {
    Attrs(
        entries
            .iter()
            .map(|&(key, value)| (key, Value::String(value)))
            .collect(),
    )
}

fn context(app: &[(&'static str, &'static str)]) -> Context {
    let mut c = Context::default();
    c.enter("", "manifest", attrs(&[("package", "dev.local")]), 0)
        .unwrap();
    c.enter("manifest", "application", attrs(app), 1).unwrap();
    c
}

fn target(c: &mut Context, extra: &[(&'static str, &'static str)]) -> Result<()> {
    let mut a = attrs(&[("name", ".Main"), ("exported", "true")]);
    a.0.extend(attrs(extra).0);
    c.enter("application", "activity", a, 2)?;
    c.leave("activity", 2);
    Ok(())
}

fn alias(c: &mut Context, extra: &[(&'static str, &'static str)]) -> Result<()> {
    let mut a = attrs(&[
        ("name", ".Icon"),
        ("targetActivity", ".Main"),
        ("exported", "true"),
    ]);
    a.0.extend(attrs(extra).0);
    c.enter("application", "activity-alias", a, 2)?;
    c.enter("activity-alias", "intent-filter", attrs(&[]), 3)?;
    c.enter(
        "intent-filter",
        "action",
        attrs(&[("name", "android.intent.action.MAIN")]),
        4,
    )?;
    c.enter(
        "intent-filter",
        "category",
        attrs(&[("name", "android.intent.category.LAUNCHER")]),
        4,
    )?;
    c.leave("intent-filter", 3);
    c.leave("activity-alias", 2);
    Ok(())
}

#[test]
fn activity_theme_inherits_only_for_missing_values_and_real_enabled_screens() {
    let mut c = Context::default();
    c.enter("", "manifest", attrs(&[("package", "dev.local")]), 0)
        .unwrap();
    let mut application = attrs(&[]);
    application.0.insert("theme", Value::Reference(0x0103_0224));
    c.enter("manifest", "application", application, 1).unwrap();
    target(&mut c, &[]).unwrap();
    alias(&mut c, &[("theme", "no new slot")]).unwrap();
    for (name, enabled, theme) in [
        (".Skipped", "false", Value::Reference(0x0103_0238)),
        (".Override", "true", Value::Reference(0x0103_0237)),
        (".Unresolved", "true", Value::Integer(0x0103_0237)),
    ] {
        let mut a = attrs(&[("name", name), ("enabled", enabled)]);
        a.0.insert("theme", theme);
        c.enter("application", "activity", a, 2).unwrap();
        c.leave("activity", 2);
    }
    assert_eq!(c.info.activities.len(), 3);
    assert_eq!(
        c.info.activity_themes,
        [Some(0x0103_0224), Some(0x0103_0237), None]
    );
}

#[test]
fn protected_disabled_and_private_components_cannot_be_exposed_by_an_alias() {
    for (key, value) in [
        ("permission", "dev.local.PRIVATE"),
        ("enabled", "false"),
        ("exported", "false"),
    ] {
        let attr = [(key, value)];
        for (i, (app, class, child)) in [
            (&attr[..], &[][..], &[][..]),
            (&[][..], &attr[..], &[][..]),
            (&[][..], &[][..], &attr[..]),
        ]
        .into_iter()
        .enumerate()
        {
            if i == 0 && key == "exported" {
                continue;
            }
            let mut c = context(app);
            target(&mut c, class).unwrap();
            alias(&mut c, child).unwrap();
            assert!(c.info.launcher.is_none());
            assert!(c.info.launcher_alias.is_none());
        }
    }
}

#[test]
fn aliases_cannot_chain_collide_reference_external_targets_or_look_forward() {
    for name in [".Icon", ".Other", "outside.Main"] {
        let mut c = context(&[]);
        target(&mut c, &[]).unwrap();
        alias(&mut c, &[("targetActivity", name)]).unwrap();
        assert!(c.info.launcher.is_none());
    }
    let mut c = context(&[]);
    alias(&mut c, &[]).unwrap();
    target(&mut c, &[]).unwrap();
    alias(&mut c, &[("name", ".Other"), ("targetActivity", ".Icon")]).unwrap();
    assert!(c.info.launcher.is_none());
    assert_eq!(alias(&mut c, &[("name", ".Main")]), Err(Bad));
    let mut c = context(&[]);
    target(&mut c, &[]).unwrap();
    alias(&mut c, &[]).unwrap();
    assert_eq!(c.info.launcher.as_deref(), Some("dev.local.Main"));
    assert_eq!(c.info.launcher_alias.as_deref(), Some("dev.local.Icon"));
    assert_eq!(alias(&mut c, &[]), Err(Bad));
}

#[test]
fn text_share_needs_one_enabled_exported_default_filter_without_uri_constraints() {
    for variant in [
        "ok",
        "private",
        "implicit",
        "protected",
        "split",
        "mime",
        "uri",
        "disabled",
    ] {
        let mut c = context(&[]);
        let mut activity = attrs(&[("name", ".Receive")]);
        if variant != "implicit" {
            let flag = if variant == "private" {
                "false"
            } else {
                "true"
            };
            activity.0.insert("exported", Value::String(flag));
        }
        if variant == "protected" {
            activity
                .0
                .insert("permission", Value::String("local.PRIVATE"));
        }
        if variant == "disabled" {
            activity.0.insert("enabled", Value::String("false"));
        }
        c.enter("application", "activity", activity, 2).unwrap();
        c.enter("activity", "intent-filter", attrs(&[]), 3).unwrap();
        c.enter(
            "intent-filter",
            "action",
            attrs(&[("name", "android.intent.action.SEND")]),
            4,
        )
        .unwrap();
        if variant == "split" {
            c.leave("intent-filter", 3);
            c.enter("activity", "intent-filter", attrs(&[]), 3).unwrap();
        }
        c.enter(
            "intent-filter",
            "category",
            attrs(&[("name", "android.intent.category.DEFAULT")]),
            4,
        )
        .unwrap();
        let mime = if variant == "mime" {
            "image/*"
        } else {
            "text/*"
        };
        c.enter("intent-filter", "data", attrs(&[("mimeType", mime)]), 4)
            .unwrap();
        if variant == "uri" {
            c.enter("intent-filter", "data", attrs(&[("scheme", "content")]), 4)
                .unwrap();
        }
        c.leave("intent-filter", 3);
        c.leave("activity", 2);
        assert_eq!(c.info.text_receiver.is_some(), variant == "ok", "{variant}");
        assert_eq!(c.info.text_entry().is_some(), variant == "ok", "{variant}");
        assert_eq!(c.info.entry_activity(), c.info.text_entry());
        assert_eq!(c.info.launcher, None);
    }
}

#[test]
fn a_separate_send_activity_is_not_the_selected_entry() {
    let info = Info {
        launcher: Some(String::from("dev.local.Main")),
        text_receiver: Some(String::from("dev.local.Receive")),
        ..Info::default()
    };
    assert_eq!(info.entry_activity(), Some("dev.local.Main"));
    assert_eq!(info.text_entry(), None);
}

#[test]
fn implicit_send_is_limited_to_the_same_legacy_launcher_and_an_independent_filter() {
    for (sdk, option, ok) in [
        (None, "normal", true),
        (Some("30"), "reverse", true),
        (Some("31"), "normal", false),
        (Some("preview"), "normal", false),
        (None, "private", false),
        (None, "protected", false),
        (None, "other", false),
        (None, "combined", false),
        (None, "send_only", false),
        (None, "uri", false),
    ] {
        let mut c = context(&[]);
        if let Some(version) = sdk {
            c.enter(
                "manifest",
                "uses-sdk",
                attrs(&[("targetSdkVersion", version)]),
                1,
            )
            .unwrap();
        }
        let mut activity = attrs(&[("name", ".Main")]);
        match option {
            "private" => {
                activity.0.insert("exported", Value::String("false"));
            }
            "protected" => {
                activity
                    .0
                    .insert("permission", Value::String("dev.local.PRIVATE"));
            }
            _ => {}
        }
        c.enter("application", "activity", activity, 2).unwrap();
        let begin = |c: &mut Context| c.enter("activity", "intent-filter", attrs(&[]), 3).unwrap();
        let launch = |c: &mut Context| {
            c.enter(
                "intent-filter",
                "action",
                attrs(&[("name", "android.intent.action.MAIN")]),
                4,
            )
            .unwrap();
            c.enter(
                "intent-filter",
                "category",
                attrs(&[("name", "android.intent.category.LAUNCHER")]),
                4,
            )
            .unwrap();
        };
        if option == "reverse" {
            begin(&mut c);
            launch(&mut c);
            c.leave("intent-filter", 3);
        }
        begin(&mut c);
        c.enter(
            "intent-filter",
            "action",
            attrs(&[("name", "android.intent.action.SEND")]),
            4,
        )
        .unwrap();
        c.enter(
            "intent-filter",
            "category",
            attrs(&[("name", "android.intent.category.DEFAULT")]),
            4,
        )
        .unwrap();
        c.enter(
            "intent-filter",
            "data",
            attrs(&[("mimeType", "text/plain")]),
            4,
        )
        .unwrap();
        if option == "uri" {
            c.enter("intent-filter", "data", attrs(&[("scheme", "file")]), 4)
                .unwrap();
        }
        if option == "combined" {
            launch(&mut c);
        }
        c.leave("intent-filter", 3);
        if option == "other" {
            c.leave("activity", 2);
            c.enter("application", "activity", attrs(&[("name", ".Other")]), 2)
                .unwrap();
        }
        if !matches!(option, "reverse" | "combined" | "send_only") {
            begin(&mut c);
            launch(&mut c);
            c.leave("intent-filter", 3);
        }
        c.leave("activity", 2);
        c.finish_text();
        assert_eq!(c.info.text_receiver.is_some(), ok, "{sdk:?} {option}");
    }
}

#[test]
fn one_explicit_exported_launcher_must_contain_the_entire_exact_view_filter() {
    for fault in 0..=11 {
        let mut c = context(&[]);
        let mut declaration = attrs(&[("name", ".Main"), ("exported", "true")]);
        match fault {
            1 => {
                declaration.0.remove("exported");
            }
            2 => {
                declaration
                    .0
                    .insert("permission", Value::String("dev.local.SECRET"));
            }
            3 => {
                declaration.0.insert("enabled", Value::String("false"));
            }
            _ => {}
        }
        c.enter("application", "activity", declaration, 2).unwrap();
        c.info.launcher = Some("dev.local.Main".into());
        c.enter("activity", "intent-filter", attrs(&[]), 3).unwrap();
        for (tag, name) in [
            ("action", "android.intent.action.VIEW"),
            ("category", "android.intent.category.BROWSABLE"),
            ("category", "android.intent.category.DEFAULT"),
        ] {
            if fault == 4 && name.ends_with("DEFAULT") {
                continue;
            }
            c.enter("intent-filter", tag, attrs(&[("name", name)]), 4)
                .unwrap();
        }
        if fault == 5 {
            c.leave("intent-filter", 3);
            c.enter("activity", "intent-filter", attrs(&[]), 3).unwrap();
        }
        let data = || {
            attrs(&[
                ("scheme", if fault == 6 { "dev.other" } else { "dev.local" }),
                ("host", if fault == 7 { "*.example" } else { "app" }),
                (
                    if fault == 8 { "pathPrefix" } else { "path" },
                    if fault == 9 { "/../stuff" } else { "/answer" },
                ),
            ])
        };
        c.enter("intent-filter", "data", data(), 4).unwrap();
        if fault == 10 {
            c.enter("intent-filter", "data", data(), 4).unwrap();
        }
        if fault == 11 {
            c.info.launcher_alias = Some("dev.local.Icon".into());
        }
        c.leave("intent-filter", 3);
        c.leave("activity", 2);
        let result = c.returns.endpoint(&c.info);
        assert_eq!(
            result.as_deref(),
            (fault == 0).then_some("dev.local://app/answer")
        );
    }
}

#[test]
fn factory_names_are_qualified_and_only_explicitly_disabled_providers_are_inert() {
    let mut c = context(&[("appComponentFactory", ".Local")]);
    assert_eq!(
        c.info.components[0],
        ("AppComponentFactory", "dev.local.Local".into())
    );
    for (name, enabled) in [
        ("One", Value::Integer(0)),
        ("Two", Value::String("false")),
        ("Three", Value::Reference(0x7f010001)),
        ("Four", Value::Integer(1)),
    ] {
        let mut a = attrs(&[("name", name)]);
        a.0.insert("enabled", enabled);
        c.enter("application", "provider", a, 2).unwrap();
        c.leave("provider", 2);
    }
    assert_eq!(c.info.components[1].0, "Disabled provider");
    assert_eq!(c.info.components[2].0, "Disabled provider");
    assert_eq!(c.info.components[3].0, "Provider");
    assert_eq!(c.info.components[4].0, "Provider");
    let mut c = Context::default();
    c.enter("", "manifest", attrs(&[("package", "dev.local")]), 0)
        .unwrap();
    let mut a = attrs(&[]);
    a.0.insert("appComponentFactory", Value::Reference(0x7f010001));
    assert_eq!(c.enter("manifest", "application", a, 1), Err(Bad));
}

#[test]
fn only_one_explicit_local_provider_without_grants_or_rules_is_eligible() {
    let provider = || {
        attrs(&[
            ("name", ".Sync"),
            ("authorities", "dev.local.sync.provider"),
            ("exported", "false"),
        ])
    };
    let mut c = context(&[]);
    c.enter("application", "provider", provider(), 2).unwrap();
    assert_eq!(
        c.info.private_provider,
        Some(("dev.local.Sync".into(), "dev.local.sync.provider".into()))
    );
    c.enter("provider", "path-permission", attrs(&[]), 3)
        .unwrap();
    assert_eq!(c.info.private_provider, None);
    let mut c = context(&[]);
    for _ in 0..2 {
        c.enter("application", "provider", provider(), 2).unwrap();
        c.leave("provider", 2);
    }
    assert_eq!(c.info.private_provider, None);
    for (name, value) in [
        ("authorities", "dev.local"),
        ("authorities", "dev.local.other;dev.local.second"),
        ("authorities", "dev.locale.spoof"),
        ("authorities", "dev.local../other"),
        ("authorities", "dev.local..missing"),
        ("authorities", "other.local.sync"),
        ("exported", "true"),
        ("grantUriPermissions", "true"),
        ("readPermission", "dev.local.SECRET"),
        ("writePermission", "dev.local.SECRET"),
        ("permission", "dev.local.SECRET"),
        ("process", ":remote"),
        ("directBootAware", "true"),
        ("multiprocess", "true"),
        ("initOrder", "1"),
    ] {
        let mut a = provider();
        a.0.insert(name, Value::String(value));
        let mut c = context(&[]);
        c.enter("application", "provider", a, 2).unwrap();
        assert_eq!(c.info.private_provider, None, "{name} {value}");
        assert_eq!(c.info.components[0].0, "Provider");
    }
    for name in ["enabled", "exported", "authorities"] {
        let mut a = provider();
        a.0.insert(name, Value::Reference(0x7f010000));
        assert!(private_authority(&a, "dev.local").is_none());
    }
    let mut a = provider();
    a.0.remove("exported");
    assert!(private_authority(&a, "dev.local").is_none());
    for app in [
        ("enabled", "false"),
        ("permission", "dev.local.S"),
        ("process", ":remote"),
        ("directBootAware", "true"),
    ] {
        let mut c = context(&[app]);
        c.enter("application", "provider", provider(), 2).unwrap();
        assert!(c.info.private_provider.is_none());
    }
}
