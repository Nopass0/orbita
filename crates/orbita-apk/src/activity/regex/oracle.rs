use super::{Error, engine::*};
const CANDIDATE: &str = r"(?i)(?<![\w.@-])(?:(?:https?)://)?(?:(?:www|m|music)\.)?(?:youtube\.com|youtu\.be|youtube-nocookie\.com)(?::\d+)?(?:/[^\s]*)?";
#[test]
fn url_normalizer_candidate_is_not_a_subdomain_or_an_address() {
    let mut work = WORK;
    let mut scratch = Scratch::default();
    let re = Program::compile(CANDIDATE, &mut work).unwrap();
    let mut m=Matcher::new("a.youtube.com friend@youtu.be badm.youtube.com not-youtube.com Z 🙌 https://M.YOUTUBE.COM:8080/watch?v=KkFjW7lU6YM youtu.be/123#foo\nmusic.youtube.com:12/Привет").unwrap();
    for expected in [
        "https://M.YOUTUBE.COM:8080/watch?v=KkFjW7lU6YM",
        "youtu.be/123#foo",
        "music.youtube.com:12/Привет",
    ] {
        assert!(m.run(&re, Mode::Find, &mut scratch, &mut work).unwrap());
        let span = m.span().unwrap();
        assert_eq!(m.text(span).unwrap(), expected);
    }
    assert!(!m.run(&re, Mode::Find, &mut scratch, &mut work).unwrap());
    assert_eq!(m.span(), Err(Error::Framework));
}
#[test]
fn identifier_ranges_obey_both_bounds_on_full_matches() {
    let mut work = WORK;
    let mut scratch = Scratch::default();
    for (pattern, ok, bad) in [
        ("[A-Za-z0-9_-]{11}", "KkFjW7lU6YM", "KkFjW7lU6Y!"),
        ("[A-Za-z0-9_-]{2,100}", "a-", "z"),
        ("[A-Za-z0-9_-]{10,80}", "abcdefghij", "abc"),
        ("@[A-Za-z0-9._-]{2,60}", "@friend.x", "friend.x"),
        ("[0-9A-Za-z]{1,12}", "1h22m", "1234567890abc"),
    ] {
        let p = Program::compile(pattern, &mut work).unwrap();
        for (text, result) in [(ok, true), (bad, false)] {
            let mut m = Matcher::new(text).unwrap();
            assert_eq!(
                m.run(&p, Mode::Matches, &mut scratch, &mut work),
                Ok(result)
            );
        }
    }
}
#[test]
fn ordered_alternation_greediness_and_utf16_offsets() {
    let mut work = WORK;
    let mut scratch = Scratch::default();
    for (pattern, text, want, start, end) in [
        ("a|aa", "aa", "a", 0, 1),
        ("aa|a", "aa", "aa", 0, 2),
        ("(?:|a)*", "aa", "", 0, 0),
        ("a+?a", "aaaaa", "aa", 0, 2),
        ("a+a", "aaaaa", "aaaaa", 0, 5),
        ("a{2,4}?a", "aaaaa", "aaa", 0, 3),
        ("(?:cat|car)", "кар car", "car", 4, 7),
        ("🙌+", "℉🙌🙌", "🙌🙌", 1, 5),
        (r"\d+", "🙌🙌12", "12", 4, 6),
        ("x$", "rx\r\n", "x", 1, 2),
        ("(?<=[A-Z])[a-z]+", "ABCdef", "def", 3, 6),
    ] {
        let p = Program::compile(pattern, &mut work).unwrap();
        let mut m = Matcher::new(text).unwrap();
        assert_eq!(m.run(&p, Mode::Find, &mut scratch, &mut work), Ok(true));
        assert_eq!(m.span(), Ok(Span { start, end }));
        assert_eq!(m.text(m.span().unwrap()).unwrap(), want);
    }
    let p = Program::compile("a|aa", &mut work).unwrap();
    let mut m = Matcher::new("aa").unwrap();
    assert_eq!(m.run(&p, Mode::Matches, &mut scratch, &mut work), Ok(true));
    assert_eq!(m.text(m.span().unwrap()).unwrap(), "aa");
}
#[test]
fn zero_width_find_advances_by_a_single_utf16_code_unit() {
    let mut work = WORK;
    let p = Program::compile("", &mut work).unwrap();
    let mut m = Matcher::new("🙌ø").unwrap();
    let mut scratch = Scratch::default();
    for i in 0..=3 {
        assert!(m.run(&p, Mode::Find, &mut scratch, &mut work).unwrap());
        assert_eq!(m.span(), Ok(Span { start: i, end: i }));
    }
    assert!(!m.run(&p, Mode::Find, &mut scratch, &mut work).unwrap());
    m.reset(1).unwrap();
    assert!(m.run(&p, Mode::LookingAt, &mut scratch, &mut work).unwrap());
    assert_eq!(m.span().unwrap().start, 0);
}
#[test]
fn explicit_limits_and_unsupported_java_operators_fail_closed() {
    let mut work = WORK;
    for p in [
        r"(?=z)",
        r"(?!z)",
        r"(?<![ab][cd])",
        r"(?u)",
        r".++",
        r"\b",
        r"(x)\1",
        r"\p{Lu}",
        r"[a&&b]",
        r"[z-a]",
        "a{4,3}",
        "[",
        "(",
        "?",
        "a{257}",
        "(ab){256}",
        "((?:){255}){255}",
    ] {
        assert!(Program::compile(p, &mut work).is_err(), "{p}");
    }
    assert!(Program::compile(&"(".repeat(4096), &mut work).is_err());
    assert!(Matcher::new(&"a".repeat(MAX_INPUT + 1)).is_err());
    let p = Program::compile(r"(a+)+$", &mut work).unwrap();
    let input = "a".repeat(4096) + "!";
    let mut m = Matcher::new(&input).unwrap();
    let mut scratch = Scratch::default();
    assert_eq!(m.run(&p, Mode::Find, &mut scratch, &mut work), Ok(false));
    let mut tiny = 100;
    m.reset(0).unwrap();
    assert_eq!(
        m.run(&p, Mode::Matches, &mut scratch, &mut tiny),
        Err(Error::Budget)
    );
}
