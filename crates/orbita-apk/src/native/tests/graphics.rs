//! The signed sample's path and Bitmap.getPixel checks must reach the
//! same native service gates on both targets.
use super::*;

#[test]
fn signed_plot_uses_opaque_bitmap_handles_on_both_processors() {
    let bytes = include_bytes!("../../../tests/plot/Plot.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let count = bounded_event_counter(program, &sites, 384);
    let home = &program.screens[&program.entry];
    let click = home.click.unwrap();
    let soft = [true, true, true, true, true, false, false, true, true];
    let bright = [false, false, false, false, false, false, false, true, false];
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &soft), (177, 253));
    assert_eq!(count(click, &bright), (151, 224));
    assert_eq!(count(click, &soft), (151, 221));
}

#[test]
fn signed_dial_ranges_have_identical_native_service_boundaries() {
    let bytes = include_bytes!("../../../tests/dial/Dial.apk");
    let package = crate::Package::inspect(bytes.to_vec()).unwrap();
    package.installable().unwrap();
    let program = package.program.as_ref().unwrap();
    let sites = inherited_services(program);
    let count = bounded_event_counter(program, &sites, 192);
    let home = &program.screens[&program.entry];
    let click = home.click.unwrap();
    let quarter = [true, true, true, false, false, false, true, true];
    let advanced = [false, false, false, false, false, false, false, true];
    assert_eq!(count(home.init, &[]), (2, 2));
    assert_eq!(count(home.create, &quarter), (117, 173));
    assert_eq!(count(click, &advanced), (89, 138));
    assert_eq!(count(click, &quarter), (89, 134));
}
