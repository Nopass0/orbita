//! Compare native gates and branch counts of the signed Android fixture.
use super::*;

#[test]
fn signed_notifications_have_matching_service_paths_on_both_targets() {
    let source = include_bytes!("../../../tests/notices/Notices.apk");
    let package = crate::Package::inspect(source.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let count = event_counter(program, &sites);
    let home = &program.screens[&program.entry];
    let click = home.click.unwrap();
    let result = home.permission_result.unwrap();
    // The callback's own send() method is a local DEX call. Its calls and
    // returns count toward the event that invoked it on both native targets.
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[]), (28, 35));
    // Post before consent, denial and retry.
    assert_eq!(count(click, &[true, true, true, true]), (13, 21));
    assert_eq!(count(result, &[false, false, false, true]), (11, 17));
    assert_eq!(
        count(result, &[false, false, false, false, true, true, true]),
        (32, 46)
    );
    // Update, Cancel, Post after permission, Cancel all.
    assert_eq!(
        count(click, &[true, true, false, false, true, false]),
        (34, 49)
    );
    assert_eq!(count(click, &[false]), (11, 15));
    assert_eq!(
        count(click, &[true, true, false, true, true, true]),
        (34, 47)
    );
    assert_eq!(count(click, &[true, false]), (11, 17));
}

#[test]
fn notification_tap_is_not_an_inline_launch_on_either_native_target() {
    let source = include_bytes!("../../../tests/pending/Pending.apk");
    let package = crate::Package::inspect(source.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let count = event_counter(program, &sites);
    let home = &program.screens[&program.entry];
    let click = home.click.unwrap();
    let result = home.permission_result.unwrap();
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[]), (10, 13));
    assert_eq!(count(click, &[true]), (7, 9));
    assert_eq!(count(result, &[false, false, true]), (6, 12));
    assert_eq!(count(result, &[false, false, false]), (40, 52));
    assert_eq!(count(click, &[false]), (41, 48));
    let detail = program
        .screens
        .values()
        .find(|s| s.init != home.init)
        .unwrap();
    assert_eq!(count(detail.init, &[]), (2, 2));
    assert_eq!(count(detail.create, &[]), (3, 4));
}
