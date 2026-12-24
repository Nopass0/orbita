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

#[test]
fn forms_use_the_first_base_except_for_empty_actions_and_reject_foreign_authority() {
    let url = "https://example.test/login/page";
    for (href, expected) in [
        ("../check/", "https://example.test/check/auth"),
        ("//other.test/", "https://example.test/login/auth"),
        ("file:///secret/", "https://example.test/login/auth"),
        (
            "https://user@example.test/new/",
            "https://example.test/login/auth",
        ),
        ("http://example.test/", "https://example.test/login/auth"),
    ] {
        let t = Tree::parse(&alloc::format!(
            r#"<base href="{href}"><base href="/ignored/"><form action="auth"></form><form></form>"#
        ))
        .unwrap();
        let mut forms = t
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| (n.tag == "form").then_some(i));
        let f = Forms::default();
        let first = forms.next().unwrap();
        assert_eq!(f.destination(&t, first, 0, url).unwrap().0, expected);
        assert_eq!(
            f.destination(&t, forms.next().unwrap(), 0, url).unwrap().0,
            url
        );
        assert_eq!(
            f.destination(&t, first, 0, "/home/user/local.html"),
            Err(Status::Offline)
        );
    }
}

#[test]
fn composed_slot_controls_still_submit_only_in_their_own_tree() {
    let rows: Vec<serde_json::Value> = serde_json::from_str(
        r#"[
            [1,0,"html",[],""],[2,1,"head",[],""],[3,1,"body",[],""],
            [4,3,"form",[["action","/public"]],""],
            [5,4,"x-panel",[],"",1],
            [6,5,"form",[["action","/internal"]],""],
            [7,6,"slot",[],""],
            [8,7,"input",[["name","outer"],["value","one"]],"",2],
            [9,6,"input",[["name","inner"],["value","two"]],""],
            [10,6,"button",[["formaction","/internal-action"]],""]
        ]"#,
    )
    .unwrap();
    let tree = Tree::replace(&rows).unwrap();
    let f = Forms::default();
    let base = "https://site.example/";
    let submit = |form, button| {
        f.destination(&tree, tree.index(form).unwrap(), button, base)
            .unwrap()
            .0
    };
    assert_eq!(
        ancestor(&tree, tree.index(8).unwrap(), "form"),
        tree.index(4)
    );
    assert_eq!(
        ancestor(&tree, tree.index(9).unwrap(), "form"),
        tree.index(6)
    );
    assert_eq!(submit(4, 10), "https://site.example/public?outer=one");
    assert_eq!(submit(6, 0), "https://site.example/internal?inner=two");
    assert_eq!(
        submit(6, 10),
        "https://site.example/internal-action?inner=two"
    );
}
