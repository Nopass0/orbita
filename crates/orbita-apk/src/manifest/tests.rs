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
