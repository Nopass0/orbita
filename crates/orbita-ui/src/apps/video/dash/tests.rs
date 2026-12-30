use super::*;
use crate::apps::video::{Movie, pcm::Sound};
use alloc::{borrow::Cow, format};

const MPD: &str = include_str!("../fixtures/dash/playlist.mpd");
const VIDEO: &str = r#"<MPD mediaPresentationDuration="PT2S"><Period>
<AdaptationSet mimeType="video/mp4">
<SegmentTemplate timescale="100" duration="100" initialization="init-$RepresentationID$.m4s" media="p-$Number%05d$-$Time$-$Bandwidth$.m4s"/>
<Representation id="v1" width="320" height="180" codecs="avc1" bandwidth="120000"/>
<Representation id="v2" width="1280" height="720" codecs="avc1" bandwidth="800000"/>
</AdaptationSet></Period></MPD>"#;

fn track(data: &str) -> Option<Plan> {
    Plan::parse(data.as_bytes(), "a", (480, 1040), 4 << 20, &|_, v| {
        (!v.contains(':') && !v.starts_with("//")).then(|| String::from(v))
    })
}

fn chunks() -> Vec<Arc<Vec<u8>>> {
    [
        include_bytes!("../fixtures/dash/init-0.m4s") as &[u8],
        include_bytes!("../fixtures/dash/init-1.m4s"),
        include_bytes!("../fixtures/dash/part-0-1.m4s"),
        include_bytes!("../fixtures/dash/part-1-1.m4s"),
        include_bytes!("../fixtures/dash/part-1-2.m4s"),
        include_bytes!("../fixtures/dash/part-0-2.m4s"),
        include_bytes!("../fixtures/dash/part-1-3.m4s"),
    ]
    .into_iter()
    .map(|v| Arc::new(v.to_vec()))
    .collect()
}

#[test]
fn separate_fragment_clocks_reconstruct_the_original_movie() {
    let p = track(MPD).unwrap();
    let chunks = chunks();
    assert_eq!(p.seconds, 2.);
    assert_eq!(
        p.urls.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "init-0.m4s",
            "init-1.m4s",
            "part-0-1.m4s",
            "part-1-1.m4s",
            "part-1-2.m4s",
            "part-0-2.m4s",
            "part-1-3.m4s",
        ]
    );
    for n in [0, 1, 2, 3, 4, 6, 8] {
        assert!(p.ready(n).is_none());
    }
    let first = p.ready(5).unwrap().index(&chunks[..5]).unwrap().0;
    assert_eq!(first.duration(), 1.);
    assert_eq!(first.frames.len(), 6);
    assert!(first.has_audio());
    let movie = p.ready(7).unwrap().index(&chunks).unwrap().0;
    let original = Movie::parse(Cow::Borrowed(include_bytes!("../fixtures/chart.mp4"))).unwrap();
    assert_eq!(movie.timeline.as_deref(), original.timeline.as_deref());
    assert_eq!(movie.frames.len(), original.frames.len());
    for (a, b) in movie.frames.iter().zip(original.frames.iter()) {
        assert_eq!(&movie.data[a.clone()], &original.data[b.clone()]);
    }
    let Some(Sound::Aac(t)) = &movie.audio else {
        panic!("missing sound")
    };
    assert_eq!(
        (t.rate, t.skip, t.silence, t.frames),
        (44100, 1024, 0, 89224)
    );
}

#[test]
fn independent_track_indices_reject_cross_file_ranges_gaps_and_substitution() {
    let w = track(MPD).unwrap().ready(7).unwrap();
    for i in 0..7 {
        let mut parts = chunks();
        parts.remove(i);
        assert!(w.index(&parts).is_none());
        let mut parts = chunks();
        let bytes = Arc::make_mut(&mut parts[i]);
        bytes.truncate(bytes.len() - 1);
        assert!(w.index(&parts).is_none());
    }
    for (i, j) in [(0, 1), (2, 3), (4, 6), (2, 5)] {
        let mut parts = chunks();
        parts.swap(i, j);
        assert!(w.index(&parts).is_none());
    }
    let mut parts = chunks();
    let sample = Arc::make_mut(&mut parts[3]);
    let at = sample.windows(4).position(|v| v == b"trun").unwrap() + 12;
    sample[at..at + 4].copy_from_slice(&(-4000i32).to_be_bytes());
    assert!(w.index(&parts).is_none());
}

#[test]
fn full_hd_avc_representation_respects_dash_size_limits() {
    for (height, expected) in [("1080", "init-v2.m4s"), ("1082", "init-v1.m4s")] {
        let manifest = VIDEO.replace("1280", "1920").replace("720", height);
        let plan = Plan::parse(manifest.as_bytes(), "a", (1920, 1080), 200_000, &|_, v| {
            Some(String::from(v))
        })
        .unwrap();
        assert_eq!(plan.urls[0], expected);
    }
}

#[test]
fn time_and_number_templates_choose_an_affordable_rendition() {
    let p = track(VIDEO).unwrap();
    assert_eq!(p.urls[0], "init-v1.m4s");
    assert_eq!(p.urls[1], "p-00001-0-120000.m4s");
    assert_eq!(p.urls[2], "p-00002-100-120000.m4s");
    let choose = |bytes| {
        Plan::parse(VIDEO.as_bytes(), "a", (1920, 1080), bytes, &|_, v| {
            Some(String::from(v))
        })
    };
    assert_eq!(choose(200_000).unwrap().urls[0], "init-v2.m4s");
    assert_eq!(choose(40_000).unwrap().urls[0], "init-v1.m4s");
    assert!(choose(25_000).is_none());
    assert!(track(&VIDEO.replace("$Time$", "$Time%031d$")).is_none());
    assert!(track(&VIDEO.replace("$Time$", "$QueryString$")).is_none());
    assert!(track(&VIDEO.replace("v1", "../outside")).is_none());
    let p = track(&VIDEO.replace("$Time$", "$$-$Time$")).unwrap();
    assert_eq!(p.urls[2], "p-00002-$-100-120000.m4s");
}

#[test]
fn finite_segment_list_and_negative_repeat_end_at_the_period() {
    let list = r#"<MPD><Period duration="PT0H0M2S">
    <AdaptationSet contentType="video"><Representation mimeType="video/mp4" bandwidth="12000">
    <SegmentList timescale="10"><Initialization sourceURL="v.init"/>
    <SegmentTimeline><S d="10" r="-1"/></SegmentTimeline>
    <SegmentURL media="v1"/><SegmentURL media="v2"/>
    </SegmentList></Representation></AdaptationSet></Period></MPD>"#;
    let p = track(list).unwrap();
    assert_eq!(p.urls.len(), 3);
    let c = chunks();
    let clip = p
        .ready(3)
        .unwrap()
        .index(&[c[0].clone(), c[2].clone(), c[5].clone()])
        .unwrap()
        .0;
    assert_eq!(clip.duration(), 2.);
    assert!(!clip.has_audio());
    for (a, b) in [
        ("v2", "v1"),
        ("v2", "https://foreign/v"),
        ("v.init", "//foreign/m"),
        ("media=", "mediaRange=\"4-5\" media="),
        ("d=\"10\"", "d=\"0\""),
        ("d=\"10\"", "d=\"1\""),
        ("r=\"-1\"", "r=\"999999999\""),
        ("r=\"-1\"", "t=\"1234\""),
        ("r=\"-1\"", "r=\"-2\""),
        ("PT0H0M2S", "PT600.001S"),
        ("PT0H0M2S", "PT.1S"),
    ] {
        assert!(track(&list.replace(a, b)).is_none(), "{b}");
    }
}

#[test]
fn no_external_links_protection_dynamic_mpd_or_unbounded_documents() {
    for (a, b) in [
        ("static", "dynamic"),
        ("<Period ", "<Period xlink:href=\"https://other.test/\" "),
        ("<Period ", "<Period/><Period "),
        ("<Representation ", "<ContentProtection/><Representation "),
        ("<Representation ", "<EssentialProperty/><Representation "),
        (
            "<Representation ",
            "<BaseURL>https://foreign/</BaseURL><Representation ",
        ),
        ("<Representation ", "<Representation dependencyId=\"2\" "),
        ("<Representation ", "<SegmentBase/><Representation "),
        ("mp4a.40.2", "mp4a.40.5"),
        ("part-", "https://other.test/part-"),
        ("r=\"1\"", "r=\"16\""),
        ("d=\"45056\"", "t=\"0\" d=\"45056\""),
        ("startNumber=\"1\"", "startNumber=\"9999999999\""),
    ] {
        assert!(track(&MPD.replace(a, b)).is_none(), "{b}");
    }
    for xml in [
        format!("<!DOCTYPE MPD [<!ENTITY x 'expanded'>]>{VIDEO}"),
        format!("<!DOCTYPE MPD SYSTEM 'https://foreign/a'>{VIDEO}"),
        VIDEO.replace("<Period>", &format!("<Period>{}", "<X/>".repeat(530))),
        VIDEO.replace("<Period>", &format!("<Period>{}", " ".repeat(MAX_MPD))),
    ] {
        assert!(track(&xml).is_none());
    }
}

#[test]
fn audio_and_video_share_one_budget_before_either_group_is_requested() {
    let audio = r#"<AdaptationSet mimeType="audio/mp4" codecs="mp4a.40.2">
    <SegmentTemplate timescale="1" duration="1" initialization="audio-$Bandwidth$" media="a-$Number$"/>
    <Representation bandwidth="128000"/>
    <Representation bandwidth="64000"/>
    </AdaptationSet></Period>"#;
    let xml = VIDEO.replace("</Period>", audio);
    let select = |bytes| {
        Plan::parse(xml.as_bytes(), "a", (320, 180), bytes, &|_, v| {
            Some(v.into())
        })
    };
    assert!(select(45_999).is_none());
    let compact = select(46_000).unwrap();
    assert_eq!(compact.urls[0], "init-v1.m4s");
    assert_eq!(compact.urls[1], "audio-64000");
    let ordinary = select(62_000).unwrap();
    assert_eq!(ordinary.urls[1], "audio-128000");
    assert!(track(&xml.replace("avc1", "avc1,mp4a.40.2")).is_none());
}

#[test]
fn multiplexed_representations_need_exact_aac_and_avc_track_agreement() {
    let packets = [
        Arc::new(include_bytes!("../fixtures/hls/init.mp4").to_vec()),
        Arc::new(include_bytes!("../fixtures/hls/part0.m4s").to_vec()),
        Arc::new(include_bytes!("../fixtures/hls/part1.m4s").to_vec()),
    ];
    for codecs in ["avc1.64000a,mp4a.40.2", "mp4a.40.2, avc3"] {
        let plan = track(&VIDEO.replace("avc1", codecs)).unwrap();
        assert_eq!(plan.urls.len(), 3);
        for n in 2..=3 {
            let movie = plan.ready(n).unwrap().index(&packets[..n]).unwrap().0;
            assert!(movie.has_audio());
            assert_eq!(movie.frames.len(), (n - 1) * 6);
            if n == 2 {
                let audible = (30. * 1024. - 1015.) / 44100.;
                assert!((movie.duration() - audible).abs() < 0.000_001);
                assert_eq!(movie.time(6), 1.);
            } else {
                assert_eq!(movie.duration(), 2.);
            }
        }
        let separate = chunks();
        assert!(
            plan.ready(2)
                .unwrap()
                .index(&[separate[0].clone(), separate[2].clone()])
                .is_none()
        );
    }
    assert!(
        track(VIDEO)
            .unwrap()
            .ready(3)
            .unwrap()
            .index(&packets)
            .is_none()
    );
    for value in [
        "avc1.",
        "avc1.avc3",
        "mp4a.40.2",
        "avc1,mp4a.40.5",
        "vp09,mp4a",
        "avc3,avc1",
        "avc1,,mp4a",
        "avc1,mp4a,mp4a",
    ] {
        assert!(track(&VIDEO.replace("avc1", value)).is_none());
    }
}
