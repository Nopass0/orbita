//! The mutation checks operate on a private decoder input only. There
//! is no installer, image entry or signature replacement on these paths.
use super::*;

#[test]
fn inherited_application_callback_edges_allow_only_the_wide_result_pair() {
    let ops = [Op::Long(Long::Math(1, 2, 2, 4)), Op::Return(None)];
    let mut edges = early::Edges::default();
    edges.trace_handlers(1, &ops, &[]).unwrap();
    assert!(edges.allows(1, 0, 1, 2, 0b1100));
    assert!(!edges.allows(1, 0, 1, 1, 0));
    assert!(!edges.allows(1, 0, 1, 2, 0b10000));
    assert!(!edges.allows(1, 0, 1, 2, 1));
    assert!(edges.trace_handlers(2, &ops, &[2]).is_err());
}

pub(in crate::dex::read::api::directory::bootstrap) fn check(
    index: &DexIndex<'_>,
    unit: &Tables<'_>,
    chain: &[&StartupClass],
    bindings: &[Binding],
) {
    let owner = chain.last().unwrap();
    let callback = owner
        .methods
        .iter()
        .find(|m| m.name == "onCreate" && m.signature == "()V")
        .unwrap();
    let link = |t: &Tables<'_>| Inherited::link(index, t, chain, &owner.owner, callback, bindings);
    let body = link(unit).unwrap();
    assert_eq!(
        (body.method, body.units, body.body().unwrap().ops.len()),
        (9446, 273, 126)
    );
    assert_eq!(
        body.regions.map(|r| r.kind),
        [None, Some(EXCEPTION), Some(LINK_ERROR), Some(EXCEPTION)]
    );
    assert_eq!((body.loader.method, body.native.method), (12133, 13016));
    let last = body.body().unwrap().ops.len() - 1;
    assert!(matches!(
        body.body().unwrap().ops[last],
        Op::Startup(StartupOp::Throw(_, 272))
    ));
    for region in &body.regions {
        assert!(
            body.edges
                .allows(9446, region.handler, region.handler, 1, 0)
        );
        assert!(
            !body
                .edges
                .allows(9446, region.handler, region.handler + 1, 1, 0)
        );
        assert!(
            !body
                .edges
                .allows(9446, region.handler, region.handler, 1, 1)
        );
    }
    let code = body.at + 16;
    let mut bytes = unit.d.0.to_vec();
    let check = |data: &[u8]| {
        let changed = namespace(data, "", chain).unwrap();
        link(&changed).is_err()
    };
    // Wrong owner fields, receiver, short jump, wide source, imports,
    // native argument, package read, setup and exceptional return.
    for (pc, word) in [
        (1, 772u16),
        (4, 5),
        (8, 0x0128),
        (10, 0x106e),
        (14, 771),
        (17, 70),
        (31, 0x060b),
        (36, 0x0220),
        (55, 772),
        (72, 0x2071),
        (100, 13016),
        (102, 0x1070),
        (104, 0),
        (110, 0x0600),
        (131, 0x32bc),
        (146, 0x106f),
        (154, 771),
        (156, 772),
        (159, 2),
        (185, 7),
        (186, 0x2107),
        (214, 8990),
        (229, 0x046e),
        (234, 0),
        (249, 7),
        (259, 12133),
        (272, 0x000e),
    ] {
        let at = code + 2 * pc;
        let original = &unit.d.0[at..at + 2];
        bytes[at..at + 2].copy_from_slice(&word.to_le_bytes());
        assert!(check(&bytes), "accepted altered code unit {pc}");
        bytes[at..at + 2].copy_from_slice(original);
    }
    let settings = index
        .class(body.settings_owner().unwrap())
        .unwrap()
        .unwrap();
    let at = settings
        .method("<clinit>", "()V")
        .unwrap()
        .code_offset
        .unwrap();
    let code_at = at + 16;
    // The delegated method is also closed over both branches of the
    // initializer. Changing a field, class import, context, mode, invoke
    // receiver or an otherwise skipped query must invalidate the link.
    for (pc, word) in [
        (2, 806u16),
        (12, 802),
        (35, 802),
        (43, 774),
        (44, 0x0139),
        (47, 806),
        (50, 0x3072),
        (51, 148),
        (52, 0x0031),
        (53, 0x010a),
        (60, 0x306e),
        (61, 105),
        (62, 0x0340),
        (63, 0x030c),
        (69, 771),
        (70, 0x000f),
    ] {
        let offset = code_at + pc * 2;
        let original = &unit.d.0[offset..offset + 2];
        bytes[offset..offset + 2].copy_from_slice(&word.to_le_bytes());
        assert!(check(&bytes), "accepted changed settings word {pc}");
        bytes[offset..offset + 2].copy_from_slice(original);
    }
    let log = index.class(body.logging_owner().unwrap()).unwrap().unwrap();
    // Primary verification alone must not publish the cross-file methods.
    assert!(body.delivery.bound.is_none());
    assert_eq!(body.methods.len(), 3);
    assert!(!body.delivery.allows(9902, 0, 0, 1, 0));
    for (id, mutations) in [
        (
            9902,
            &[
                (1, 801u16),
                (3, 4),
                (4, 0x000f),
                (6, 9913),
                (8, 0x021a),
                (11, 345),
                (12, 0),
                (14, 9910),
                (16, 0x000a),
                (18, 965),
                (20, 15),
                (22, 9910),
                (26, 969),
                (27, 0x0022),
                (30, 9757),
                (31, 0x0012),
                (33, 9889),
                (34, 0x0001),
                (35, 0x0011),
            ][..],
        ),
        (
            9910,
            &[
                (1, 9910),
                (3, 0x000a),
                (4, 0x1071),
                (5, 9910),
                (6, 1),
                (7, 0x0011),
            ][..],
        ),
    ] {
        let start = log
            .methods
            .iter()
            .find(|m| m.id == id)
            .unwrap()
            .code_offset
            .unwrap()
            + 16;
        for &(pc, word) in mutations {
            let at = start + 2 * pc;
            let old = &unit.d.0[at..at + 2];
            bytes[at..at + 2].copy_from_slice(&word.to_le_bytes());
            assert!(check(&bytes), "accepted changed message word {id} at {pc}");
            bytes[at..at + 2].copy_from_slice(old);
        }
    }
    for (id, mutations) in [
        (
            9913,
            &[
                (0, 0x0063u16),
                (1, 957),
                (3, 22),
                (5, 2297),
                (6, 0x011e),
                (8, 957),
                (9, 0x1007),
                (11, 9),
                (13, 2297),
                (15, 9910),
                (16, 1),
                (17, 0x1007),
                (18, 0x0069),
                (19, 957),
                (20, 0x021e),
                (21, 0x0328),
                (22, 0x010d),
                (23, 0x021e),
                (24, 0x0127),
                (25, 0x0111),
            ][..],
        ),
        (
            9898,
            &[
                (0, 0x106e),
                (1, 9898),
                (2, 0),
                (3, 0x1012),
                (4, 0x005b),
                (5, 958),
                (17, 964),
                (22, 0x0062),
                (23, 957),
                (25, 2),
                (26, 0x000f),
                (27, 0x1070),
                (28, 9910),
                (29, 0),
                (30, 0x0011),
            ][..],
        ),
    ] {
        let start = log
            .methods
            .iter()
            .find(|m| m.id == id)
            .unwrap()
            .code_offset
            .unwrap()
            + 16;
        for &(pc, word) in mutations {
            let at = start + 2 * pc;
            let old = &unit.d.0[at..at + 2];
            bytes[at..at + 2].copy_from_slice(&word.to_le_bytes());
            assert!(
                check(&bytes),
                "accepted changed singleton word {id} at {pc}"
            );
            bytes[at..at + 2].copy_from_slice(old);
        }
        if id == 9913 {
            for i in 0..11 {
                let at = start + 2 * 26 + i;
                bytes[at] ^= 1;
                assert!(
                    check(&bytes),
                    "accepted changed monitor protection byte {i}"
                );
                bytes[at] ^= 1;
            }
        }
    }
    let init = log
        .methods
        .iter()
        .find(|m| m.id == 9916)
        .unwrap()
        .code_offset
        .unwrap()
        + 16;
    for (pc, word) in [
        (0, 0x071au16),
        (4, 0x6255),
        (5, 955),
        (7, 2),
        (8, 0x000f),
        (10, 220),
        (14, 12854),
        (15, 0x0032),
        (16, 0x000a),
        (18, 961),
        (20, 220),
        (24, 12854),
        (28, 958),
        (30, 345),
        (32, 0x060b),
        (34, 12856),
        (35, 0x0332),
        (38, 9910),
        (42, 2),
        (43, 0x000f),
        (45, 923),
        (50, 4),
        (58, 0x0025),
        (65, 0x0434),
        (67, 971),
        (91, 956),
        (92, 0x0428),
        (93, 0x020d),
        (95, 345),
        (98, 2297),
        (102, 9889),
        (105, 969),
        (107, 971),
        (109, 345),
        (114, 971),
        (117, 0x0034),
        (122, 0x0043),
        (124, 972),
        (138, 0x0015),
        (144, 345),
        (147, 972),
        (149, 345),
        (154, 956),
        (159, 0x0622),
        (164, 969),
        (187, 969),
        (191, 0x0428),
        (192, 0x010d),
        (195, 1),
        (196, 0x0012),
        (198, 957),
        (199, 0x000f),
    ] {
        let at = init + 2 * pc;
        let old = &unit.d.0[at..at + 2];
        bytes[at..at + 2].copy_from_slice(&word.to_le_bytes());
        assert!(
            check(&bytes),
            "accepted changed log initialization word {pc}"
        );
        bytes[at..at + 2].copy_from_slice(old);
    }
    for i in 0..26 {
        let at = init + 2 * 200 + i;
        bytes[at] ^= 1;
        assert!(check(&bytes), "accepted changed log handler byte {i}");
        bytes[at] ^= 1;
    }
    let start = log.method("<clinit>", "()V").unwrap().code_offset.unwrap() + 16;
    for (pc, word) in [
        (0, 0x2012u16),
        (1, 0x0067),
        (2, 963),
        (3, 0x1012),
        (4, 0x0169),
        (5, 959),
        (6, 0x0011),
    ] {
        let offset = start + pc * 2;
        let old = &unit.d.0[offset..offset + 2];
        bytes[offset..offset + 2].copy_from_slice(&word.to_le_bytes());
        assert!(check(&bytes), "accepted logger word {pc}");
        bytes[offset..offset + 2].copy_from_slice(old);
    }
    let def = index
        .find(body.logging_owner().unwrap())
        .unwrap()
        .offset(&unit.d)
        .unwrap();
    let pos = unit.d.word(def + 28).unwrap();
    for (n, bad) in [(0, 10u8), (1, 0x1f), (2, 0x1e), (7, 0x57), (9, 0xff)] {
        let old = bytes[pos + n];
        bytes[pos + n] = bad;
        assert!(check(&bytes), "accepted logger constant byte {n}");
        bytes[pos + n] = old;
    }
    let tries = code + 2 * body.units.next_multiple_of(2);
    for at in [
        tries - 2,
        tries,
        tries + 4,
        tries + 6,
        tries + 10,
        tries + 20,
        tries + 30,
        tries + 32,
        tries + 33,
        tries + 39,
        tries + 41,
        body.end - 1,
    ] {
        bytes[at] ^= 1;
        assert!(check(&bytes), "accepted altered handler byte {at}");
        bytes[at] ^= 1;
    }
}
