//! Native traces of the signed, offline ticket matcher.
use super::*;

#[test]
fn signed_regex_gates_and_dex_branch_counts_match_across_processors() {
    let source = include_bytes!("../../../tests/extract/Extract.apk");
    let package = crate::Package::inspect(source.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let count = event_counter(program, &sites);
    let home = &program.screens[&program.entry];
    let click = home.click.unwrap();
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &[]), (28, 29));
    // No match, one valid ticket, invalid then valid, invalid only.
    assert_eq!(count(click, &[true]), (19, 20));
    assert_eq!(count(click, &[false, false]), (29, 32));
    assert_eq!(count(click, &[false, true, false, false]), (42, 48));
    assert_eq!(count(click, &[false, true, true]), (32, 36));
}
