use super::*;
use crate::Package;
use RegexOp::*;
use Value::{Int, Platform as Text};

fn fixture() -> Activity {
    Package::inspect(include_bytes!("../../../tests/notices/Notices.apk").to_vec())
        .unwrap()
        .launch()
        .unwrap()
}

#[test]
fn pattern_slots_follow_only_live_fields_and_matchers_stay_event_local() {
    let mut app = fixture();
    let p = &app.program;
    let s = &mut app.state;
    let mut b = Budget::new(s).unwrap();
    let saved = s.regex_call(p, Compile, &[Text("a+")], &mut b).unwrap();
    let unused = s.regex_call(p, Compile, &[Text("b+")], &mut b).unwrap();
    assert_ne!(saved, unused);
    let m = s
        .regex_call(p, MatchInput, &[saved, Text("🙌aa")], &mut b)
        .unwrap();
    s.fields.push(saved);
    let mut next = Budget::new(s).unwrap();
    assert!(s.regex_call(p, Find, &[m], &mut next).is_err());
    assert!(
        s.regex_call(p, MatchInput, &[unused, Text("b")], &mut next)
            .is_err()
    );
    let reclaimed = s
        .regex_call(p, Compile, &[Text("other")], &mut next)
        .unwrap();
    assert_eq!(unused, reclaimed);
    let m = s
        .regex_call(p, MatchInput, &[saved, Text("🙌aa")], &mut next)
        .unwrap();
    assert_eq!(s.regex_call(p, Find, &[m], &mut next), Ok(Int(1)));
    assert_eq!(s.regex_call(p, Start, &[m], &mut next), Ok(Int(2)));
    assert_eq!(s.regex_call(p, End, &[m], &mut next), Ok(Int(4)));
    let result = s.regex_call(p, Group, &[m], &mut next).unwrap();
    assert_eq!(result.string_ref(p, s).unwrap(), "aa");
    assert_eq!(s.regex_call(p, Find, &[m], &mut next), Ok(Int(0)));
    assert!(s.regex_call(p, Group, &[m], &mut next).is_err());
    s.fields.push(Value::Pattern(255));
    assert!(Budget::new(s).is_err());
}

#[test]
fn changing_region_preserves_identity_and_rebases_utf16_without_changing_the_input() {
    let mut app = fixture();
    let s = &mut app.state;
    let p = &app.program;
    let mut b = Budget::new(s).unwrap();
    let pat = s.regex_call(p, Compile, &[Text("^a+$")], &mut b).unwrap();
    let m = s
        .regex_call(p, MatchInput, &[pat, Text("🍃aaa!")], &mut b)
        .unwrap();
    let other = s
        .regex_call(p, MatchInput, &[pat, Text("x")], &mut b)
        .unwrap();
    assert_eq!(s.regex_call(p, Full, &[m], &mut b), Ok(Int(0)));
    assert_eq!(s.regex_call(p, Region, &[m, Int(2), Int(5)], &mut b), Ok(m));
    assert_eq!(s.regex_call(p, RegionStart, &[m], &mut b), Ok(Int(2)));
    assert_eq!(s.regex_call(p, RegionEnd, &[m], &mut b), Ok(Int(5)));
    assert_eq!(s.regex_call(p, RegionEnd, &[other], &mut b), Ok(Int(1)));
    assert_eq!(s.regex_call(p, LookingAt, &[m], &mut b), Ok(Int(1)));
    assert_eq!(s.regex_call(p, Start, &[m], &mut b), Ok(Int(2)));
    assert_eq!(s.regex_call(p, End, &[m], &mut b), Ok(Int(5)));
    let token = s.regex_call(p, Group, &[m], &mut b).unwrap();
    assert_eq!(token.string_ref(p, s).unwrap(), "aaa");
    for (lo, hi) in [(-1, 5), (1, -1), (6, 4), (0, 7), (i32::MAX, i32::MAX)] {
        assert!(
            s.regex_call(p, Region, &[m, Int(lo), Int(hi)], &mut b)
                .is_err()
        );
        assert_eq!(s.regex_call(p, Start, &[m], &mut b), Ok(Int(2)));
    }
    assert_eq!(s.regex_call(p, Region, &[m, Int(4), Int(4)], &mut b), Ok(m));
    assert!(s.regex_call(p, Group, &[m], &mut b).is_err());
    assert_eq!(s.regex_call(p, Find, &[m], &mut b), Ok(Int(0)));
    assert_eq!(s.regex_call(p, FindAt, &[m, Int(2)], &mut b), Ok(Int(0)));
    assert_eq!(s.regex_call(p, RegionStart, &[m], &mut b), Ok(Int(0)));
    assert_eq!(s.regex_call(p, RegionEnd, &[m], &mut b), Ok(Int(6)));
    assert_eq!(s.regex_call(p, ResetInput, &[m, Text("aa")], &mut b), Ok(m));
    assert_eq!(s.regex_call(p, Full, &[m], &mut b), Ok(Int(1)));
    assert_eq!(s.regex_call(p, RegionEnd, &[m], &mut b), Ok(Int(2)));
    assert_eq!(s.regex_call(p, Reset, &[m], &mut b), Ok(m));
    assert!(s.regex_call(p, End, &[m], &mut b).is_err());
    assert!(
        s.regex_call(p, ResetInput, &[m, Value::This], &mut b)
            .is_err()
    );
}

#[test]
fn split_preserves_java_limits_and_does_not_create_permission_arrays() {
    let mut app = fixture();
    let p = &app.program;
    let s = &mut app.state;
    let mut b = Budget::new(s).unwrap();
    for (value, regex, limit, parts) in [
        (",a,,b,,", ",", 0, &["", "a", "", "b"][..]),
        ("a,,,", ",", -1, &["a", "", "", ""][..]),
        ("a,b,c", ",", 2, &["a", "b,c"][..]),
        ("a,b", ",", 1, &["a,b"][..]),
        ("abc", "", 0, &["a", "b", "c"][..]),
        ("", ",", 0, &[""][..]),
        ("///", "/", 0, &[][..]),
    ] {
        let value = s
            .regex_call(
                p,
                SplitString,
                &[Text(value), Text(regex), Int(limit)],
                &mut b,
            )
            .unwrap();
        let Value::StringArray(id) = value else {
            panic!()
        };
        let out = b.arrays[usize::from(id)]
            .iter()
            .map(|v| v.string_ref(p, s).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(out, parts);
    }
}

#[test]
fn invalid_groups_flags_handles_and_resource_exhaustion_fail_closed() {
    let mut app = fixture();
    let p = &app.program;
    let s = &mut app.state;
    let mut b = Budget::new(s).unwrap();
    let pattern = s.regex_call(p, Compile, &[Text("a")], &mut b).unwrap();
    assert!(s.regex_call(p, Find, &[pattern], &mut b).is_err());
    assert!(s.regex_call(p, Compile, &[Value::This], &mut b).is_err());
    let m = s
        .regex_call(p, MatchInput, &[pattern, Text("a")], &mut b)
        .unwrap();
    assert_eq!(s.regex_call(p, Full, &[m], &mut b), Ok(Int(1)));
    assert!(s.regex_call(p, Group, &[m, Int(1)], &mut b).is_err());
    assert!(s.regex_call(p, FindAt, &[m, Int(-1)], &mut b).is_err());
    assert!(s.regex_call(p, FindAt, &[m, Int(2)], &mut b).is_err());
    for _ in 1..PATTERNS {
        s.regex_call(p, Compile, &[Text("a")], &mut b).unwrap();
    }
    assert_eq!(
        s.regex_call(p, Compile, &[Text("b")], &mut b),
        Err(Error::Budget)
    );
    for _ in 1..MATCHERS {
        s.regex_call(p, MatchInput, &[pattern, Text("a")], &mut b)
            .unwrap();
    }
    assert_eq!(
        s.regex_call(p, MatchInput, &[pattern, Text("a")], &mut b),
        Err(Error::Budget)
    );
}

#[test]
fn signed_dex_finds_and_validates_user_data_without_network_requests() {
    let package =
        Package::inspect(include_bytes!("../../../tests/extract/Extract.apk").to_vec()).unwrap();
    package.installable().unwrap();
    let mut app = package.launch().unwrap();
    app.click(2).unwrap();
    assert_eq!(app.views()[0].text, "ORD-204");
    for (source, result) in [
        (
            "user@docs.example/XE-26 bad.docs.example/XE-38",
            "No ticket",
        ),
        ("docs.example/MISSING then HtTp://DOCS.EXAMPLE/ID-4", "ID-4"),
        ("docs.example/tooLong-1234567", "No ticket"),
        ("задача docs.example/BUG-709", "BUG-709"),
    ] {
        app.replace_text(1, source).unwrap();
        assert!(app.click_for_handoff(2).unwrap().is_none());
        assert_eq!(app.views()[0].text, result);
    }
}
