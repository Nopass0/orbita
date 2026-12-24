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
        (
            "https://site.example/find?q=%D1%8F+%2B%26&flag=on&country=b&send=1".into(),
            None
        )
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

#[test]
fn form_post_keeps_query_separate_and_allows_passwords_only_over_https() {
    let t = Tree::parse(
        r#"
        <form action="/save?view=compact" method=post>
        <input name=name value="A & B">
        <input type=password name=pw value="T+4">
        <button type=submit id=send name=save value=yes>Submit</button>
        <button type=submit formmethod=get id=bad>Link</button>
        <button type=submit formenctype=multipart/form-data id=file>Upload</button>
        </form>"#,
    )
    .unwrap();
    let f = Forms::default();
    let form = t.nodes.iter().position(|n| n.tag == "form").unwrap();
    let button = |id: &str| t.nodes.iter().find(|n| n.get("id") == id).unwrap().key;
    let base = "https://site.example/p";
    let (url, post) = f.destination(&t, form, button("send"), base).unwrap();
    assert_eq!(url, "https://site.example/save?view=compact");
    assert_eq!(post.unwrap().bytes(), b"name=A+%26+B&pw=T%2B4&save=yes");
    assert_eq!(
        f.destination(&t, form, button("send"), "http://site.example/"),
        Err(Status::Password)
    );
    assert_eq!(
        f.destination(&t, form, button("bad"), base),
        Err(Status::Password)
    );
    assert_eq!(
        f.destination(&t, form, button("file"), base),
        Err(Status::Unsupported)
    );
}
