use super::*;

fn named(raw: &str) -> Person {
    Person {
        name: "Лена".into(),
        favorite: true,
        ..Person::new(Number::parse(raw).unwrap())
    }
}

#[test]
fn normalized_unique_contacts_and_anonymous_blocks_round_trip() {
    let contact = named("+7 (999) 01-23");
    let saved = Book::default()
        .replaced(None, Some(contact.clone()))
        .unwrap();
    assert!(saved.find(contact.number).unwrap().matches("лен"));
    assert!(saved.find(contact.number).unwrap().matches("999 01"));
    assert!(matches!(
        saved.replaced(None, Some(named("+79990123"))),
        Err(Problem::Duplicate)
    ));
    let mut unknown = Person::new(Number::parse("555").unwrap());
    assert!(matches!(
        saved.replaced(None, Some(unknown.clone())),
        Err(Problem::Invalid)
    ));
    unknown.blocked = true;
    let blocked = saved.replaced(None, Some(unknown.clone())).unwrap();
    assert!(Book::parse(blocked.encode().as_bytes()).unwrap() == blocked);
    assert!(blocked.replaced(Some(unknown.number), None).unwrap() == saved);
    let mut known = contact.clone();
    known.blocked = true;
    let blocked = saved.replaced(Some(contact.number), Some(known)).unwrap();
    assert!(matches!(
        blocked.replaced(Some(contact.number), Some(named("111"))),
        Err(Problem::Blocked)
    ));
    assert!(matches!(
        blocked.replaced(Some(contact.number), None),
        Err(Problem::Blocked)
    ));
}

#[test]
fn malformed_books_are_never_partially_accepted() {
    for raw in [
        "",
        "orbita-contacts-v2\n",
        "orbita-contacts-v1\n1\t1\t1\tДаша",
    ] {
        assert!(Book::parse(raw.as_bytes()).is_none());
    }
    for row in [
        "1\t2\t1\tA",
        "1\t0\t1\tA\tB",
        "1\t0\t0\t",
        "1\t1\t1\t",
        "1\t0\t1\t ",
        "1\t0\t1\t\u{202e}Tom",
        "+7 (1)\t0\t0\tA",
        "1\t0\t1\tA\n1\t0\t0\tB",
        "1\t0\t1\tA\r",
        "1;ATH\t0\t0\tA",
        "\t0\t1\tA",
        "\n",
    ] {
        assert!(Book::parse(format!("{VERSION}{row}\n").as_bytes()).is_none());
    }
    let mut raw = String::from(VERSION);
    for i in 0..LIMIT {
        raw.push_str(&format!("{i}\t1\t0\t{}\n", "я".repeat(64)));
    }
    let full = Book::parse(raw.as_bytes()).unwrap();
    assert!(matches!(
        full.replaced(None, Some(named("555"))),
        Err(Problem::Full)
    ));
    raw.push_str("555\t1\t0\tЯ\n");
    assert!(Book::parse(raw.as_bytes()).is_none());
}

#[test]
#[cfg(feature = "system")]
fn stale_editor_and_unsafe_files_never_replace_user_data() {
    let mut sys = crate::system::ShellPort::demo("Phone", "test");
    let mut old = Book::read(&mut sys).unwrap();
    let mut edited = old.clone();
    let mut contact = named("+12025550123");
    contact.blocked = true;
    edited
        .change(&mut sys, None, Some(contact.clone()))
        .unwrap();
    assert!(blocked(&mut sys, contact.number));
    assert!(!blocked(&mut sys, Number::parse("2025550123").unwrap()));
    assert_eq!(
        old.change(&mut sys, None, Some(named("555"))),
        Err(Problem::Changed)
    );
    assert!(Book::read(&mut sys).unwrap() == edited);
    sys.write_file(PATH, b"backup").unwrap();
    assert_eq!(
        edited.change(&mut sys, Some(contact.number), Some(named("+12025550123"))),
        Err(Problem::Invalid)
    );
    assert_eq!(sys.read_file(PATH).unwrap(), b"backup");
    sys.remove(PATH).unwrap();
    let other = "/home/user/not-a-contact";
    sys.write_file(other, VERSION.as_bytes()).unwrap();
    sys.fs.create_symlink_path(PATH, other).unwrap();
    assert_eq!(
        old.change(&mut sys, None, Some(contact.clone())),
        Err(Problem::Read)
    );
    sys.remove(PATH).unwrap();
    sys.fs.create_hard_link_path(other, PATH).unwrap();
    assert_eq!(
        old.change(&mut sys, None, Some(contact)),
        Err(Problem::Read)
    );
    assert_eq!(sys.read_file(other).unwrap(), VERSION.as_bytes());
}

#[test]
#[cfg(feature = "system")]
fn a_new_desktop_home_cannot_inherit_a_rule_or_an_unsaved_edit() {
    let mut sys = crate::system::ShellPort::demo("Phone", "test");
    sys.fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let mut owner = Book::read(&mut sys).unwrap();
    let mut person = named("+12025550123");
    person.blocked = true;
    sys.fs.select_desktop_home(1001, [1; 16], false).unwrap();
    assert_eq!(
        owner.change(&mut sys, None, Some(person.clone())),
        Err(Problem::Changed)
    );
    assert!(Book::read(&mut sys).unwrap().list().is_empty());
    sys.fs.select_desktop_home(1000, [0; 16], false).unwrap();
    owner.change(&mut sys, None, Some(person.clone())).unwrap();
    assert!(blocked(&mut sys, person.number));
    sys.fs.select_desktop_home(1001, [1; 16], false).unwrap();
    assert!(!blocked(&mut sys, person.number));
    assert!(Book::read(&mut sys).unwrap().list().is_empty());
}
