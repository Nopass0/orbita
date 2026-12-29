//! Use the production document, broker, indexer and event queue together.
use super::*;

const CLIP: &str = "https://example.test/test.mov";
const PAIR: &str = "<video src=/test.mov></video><video src=./test.mov></video>";

fn finish(tab: &mut Tab, sys: &mut Broker) {
    for _ in 0..32 {
        // Reconciliation between polls must neither enqueue the same element
        // twice nor forget the still-admitted second one.
        tab.resources.scan(&mut tab.document, BASE, tab.prefs);
        tab.resources.poll(sys, &mut tab.document, BASE);
        if !tab.resources.busy() {
            return;
        }
    }
    panic!("media request stalled");
}

#[test]
fn one_get_through_indexing_keeps_ownership_and_the_second_elements_error() {
    let mut tab = start(PAIR);
    let mut sys = Broker {
        busy: 3,
        ..Broker::default()
    };
    finish(&mut tab, &mut sys);
    assert_eq!(sys.requests, [CLIP]);
    assert_eq!(sys.workers, 1);
    let (key, url, clip) = tab.resources.loaded_movie().unwrap();
    assert_eq!(url, CLIP);
    assert!(!clip.playing());
    assert_eq!(tab.resources.failures, 1);
    assert_eq!(tab.resources.images.len(), 1);
    let event = &tab.resources.images[0];
    assert_eq!(event.kind, "mediaerror");
    assert_ne!(event.target, key);
    assert_eq!(event.value.as_deref(), Some(CLIP));
}

#[test]
fn bad_first_media_index_leaves_an_independent_fallback_get() {
    let mut tab = start(PAIR);
    let mut sys = Broker::default();
    tab.resources.scan(&mut tab.document, BASE, tab.prefs);
    tab.resources.poll(&mut sys, &mut tab.document, BASE);
    assert_eq!(sys.requests, [CLIP]);
    // The first request follows a permitted same-origin redirect. Its
    // successful text response has no valid movie container.
    *sys.routes.values_mut().next().unwrap() = "https://example.test/answer".into();
    finish(&mut tab, &mut sys);
    assert_eq!(sys.requests, [CLIP, CLIP]);
    assert_eq!(sys.workers, 2);
    let (key, url, _) = tab.resources.loaded_movie().unwrap();
    assert_eq!(url, CLIP);
    assert_eq!(tab.resources.failures, 1);
    assert_eq!(tab.resources.images.len(), 1);
    assert_ne!(tab.resources.images[0].target, key);
}

#[test]
fn duplicate_does_not_delay_other_urls_and_cancel_revokes_all_candidates() {
    let mut tab = start(
        "<video src=/test.mov></video><video src=/test.mov></video><video src=/chart.mp4></video>",
    );
    let mut sys = Broker::default();
    tab.resources.scan(&mut tab.document, BASE, tab.prefs);
    tab.resources.poll(&mut sys, &mut tab.document, BASE);
    assert_eq!(sys.requests, [CLIP, "https://example.test/chart.mp4"]);
    tab.cancel(&mut sys);
    assert!(!tab.resources.busy());
    assert!(!tab.resources.poll(&mut sys, &mut tab.document, BASE));
    assert!(sys.routes.is_empty());
    assert_eq!(sys.requests.len(), 2);
    assert_eq!(sys.workers, 0);
}
