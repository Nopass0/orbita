use super::*;

#[test]
fn utf8_form_values_are_bound_to_the_site_and_never_include_passwords() {
    let base = "https://site.example/login/index.html";
    let mut tree=Tree::parse(r#"<form action="/find"><input name=q required><input name=flag type=checkbox checked><select name=country><option value=a>A</option><option value=b selected>B</option></select><button name=send value=1>Go</button></form>"#).unwrap();
    let idx = |tag: &str| tree.nodes.iter().position(|n| n.tag == tag).unwrap();
    let (form, input, button) = (idx("form"), idx("input"), idx("button"));
    let mut f = Forms::default();
    assert_eq!(f.destination(&tree, form, 0, base), Err(Status::Required));
    f.write(&tree, tree.nodes[input].key, "я +&", false);
    assert_eq!(
        f.destination(&tree, form, tree.nodes[button].key, base)
            .unwrap(),
        "https://site.example/find?q=%D1%8F+%2B%26&flag=on&country=b&send=1"
    );
    tree.nodes[input]
        .attrs
        .push(("type".into(), "password".into()));
    assert_eq!(f.destination(&tree, form, 0, base), Err(Status::Password));
    tree.nodes[form].attrs[0].1 = "//elsewhere.example/".into();
    assert_eq!(f.destination(&tree, form, 0, base), Err(Status::Offline));
    assert_eq!(
        f.destination(&tree, form, 0, "/home/user/page.html"),
        Err(Status::Offline)
    );
}

#[test]
fn radio_group_excludes_other_forms() {
    let t=Tree::parse("<form><input type=radio name=a checked><input type=radio name=a></form><form><input type=radio name=a checked></form>").unwrap();
    let mut f = Forms::default();
    let fields: Vec<_> = t
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.tag == "input")
        .map(|v| v.0)
        .collect();
    f.toggle(&t, fields[1]);
    assert!(!f.checked(&t.nodes[fields[0]]));
    assert!(f.checked(&t.nodes[fields[1]]));
    assert!(f.checked(&t.nodes[fields[2]]));
}
