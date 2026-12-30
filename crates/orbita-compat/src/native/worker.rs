//! Negotiation for the direct V8 executable shared by the desktop and terminal.
//! The caller still has to authenticate its source. Protocol markers grant no rights.
use super::{Platform, Program, Region};

/// The optional protocols advertised by a static worker in its read-only data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScriptProtocols {
    /// Optional 8 MiB external classic sources on the browser channel only.
    pub wide_classic: bool,
    /// Additional browser-only 12 MiB grant. Requires both classic markers.
    pub large_classic: bool,
    /// ES module loading through the document broker.
    pub modules: bool,
    /// Interactive source inspection.
    pub inspector: bool,
    /// Optional step into/out on a suspended local inspector.
    pub stepping: bool,
    /// Optional, numeric exception counters for the initial browser batch.
    pub exception_kinds: bool,
    /// Per-batch kind, global and API codes after the initial publication.
    pub late_kinds: bool,
    /// Fixed thrown-value category and source ordinal for a late classic script.
    pub late_throw: bool,
    /// Per-phase numeric timings for the first browser batch only.
    pub timing: bool,
    /// A fixed, public Web API bitset on the diagnostic exception channel.
    pub globals: bool,
    /// A bounded script ordinal and standard API classification of each first failure.
    pub clues: bool,
    /// A fixed category for the receiver of the first TypeError, if applicable.
    pub receiver: bool,
    /// Optional standard interfaces missing near a failed prototype read.
    pub misses: bool,
    /// Optional use-site categories after an empty prototype candidate list.
    pub prototype_site: bool,
    /// Optional reason a computed global index produced no candidate.
    pub prototype_read: bool,
    /// Optional distinctions between present properties and unsafe lookup chains.
    pub prototype_filter: bool,
    /// Standalone script and expression input.
    pub console: bool,
    /// Source-only browser SDK client using its own parser and loader.
    pub client: bool,
}

impl ScriptProtocols {
    /// Check the process kind before scanning the 16-byte identifiers
    /// in a single pass. No name or unaligned byte match enables a protocol.
    pub fn inspect(program: &Program<'_>) -> Option<Self> {
        (program.platform() == Platform::Linux && program.imports().is_empty())
            .then(|| Self::scan(program.regions()))
    }

    /// Baseline interfaces required by existing boot media. Depth changes
    /// and exception counters are negotiated separately.
    pub fn complete(self) -> bool {
        self.modules && self.inspector && self.console && self.client
    }

    // Include every optional extension before stopping the read-only scan.
    // A new protocol must be considered here even if it is not mandatory
    // for boot. Link order may move its marker well past the baseline.
    fn found_all(self) -> bool {
        let Self {
            wide_classic,
            large_classic,
            modules,
            inspector,
            stepping,
            exception_kinds,
            late_kinds,
            late_throw,
            timing,
            globals,
            clues,
            receiver,
            misses,
            prototype_site,
            prototype_read,
            prototype_filter,
            console,
            client,
        } = self;
        wide_classic
            && large_classic
            && modules
            && inspector
            && stepping
            && exception_kinds
            && late_kinds
            && late_throw
            && timing
            && globals
            && clues
            && receiver
            && misses
            && prototype_site
            && prototype_read
            && prototype_filter
            && console
            && client
    }

    fn scan(regions: &[Region<'_>]) -> Self {
        let mut protocols = Self::default();
        for region in regions.iter().filter(|r| r.rights() == 1) {
            for block in region.data().chunks_exact(16) {
                if !block.starts_with(b"OBV1") {
                    continue;
                }
                match block {
                    b"OBV1:CLASSIC08MB" => protocols.wide_classic = true,
                    b"OBV1:CLASSIC12MB" => protocols.large_classic = true,
                    b"OBV1:ES-MODULES1" => protocols.modules = true,
                    b"OBV1:INSPECTOR01" => protocols.inspector = true,
                    b"OBV1:STEPSTACK01" => protocols.stepping = true,
                    b"OBV1:EXCEPTIONS1" => protocols.exception_kinds = true,
                    b"OBV1:LATEKINDS01" => protocols.late_kinds = true,
                    b"OBV1:LATETHROW01" | b"OBV1:LATETHROW02" => protocols.late_throw = true,
                    b"OBV1:TIMING__001" => protocols.timing = true,
                    b"OBV1:REFGLOBALS1" => protocols.globals = true,
                    b"OBV1:APICLUES001" => protocols.clues = true,
                    b"OBV1:RECEIVER001" => protocols.receiver = true,
                    b"OBV1:APIMISS0001" => protocols.misses = true,
                    b"OBV1:PROTOSITE01" => protocols.prototype_site = true,
                    b"OBV1:PROTOREAD01" => protocols.prototype_read = true,
                    b"OBV1:PROTOFILT01" => protocols.prototype_filter = true,
                    b"OBV1:CONSOLE-JS1" => protocols.console = true,
                    b"OBV1:WEB-CLIENT1" => protocols.client = true,
                    _ => continue,
                }
                if protocols.found_all() {
                    return protocols;
                }
            }
        }
        protocols.large_classic &= protocols.wide_classic;
        protocols.stepping &= protocols.inspector;
        protocols.globals &= protocols.exception_kinds;
        protocols.clues &= protocols.globals;
        protocols.late_kinds &= protocols.clues;
        protocols.late_throw &= protocols.late_kinds;
        protocols.receiver &= protocols.clues;
        protocols.misses &= protocols.receiver;
        protocols.prototype_site &= protocols.misses;
        protocols.prototype_read &= protocols.prototype_site;
        protocols.prototype_filter &= protocols.prototype_read;
        protocols
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::borrow::Cow;

    fn segment(bytes: &[u8], rights: u32) -> Region<'_> {
        Region {
            #[cfg(feature = "source-plan")]
            prefix: 0,
            address: 0x400000,
            length: 4096,
            data: Cow::Borrowed(bytes),
            rights,
        }
    }

    #[test]
    fn large_classics_are_optional_and_require_an_aligned_read_only_marker() {
        let base = b"OBV1:ES-MODULES1OBV1:CONSOLE-JS1OBV1:INSPECTOR01OBV1:WEB-CLIENT1";
        let marker = b"OBV1:CLASSIC08MB";
        let scan = ScriptProtocols::scan;
        let old = scan(&[segment(base, 1)]);
        assert!(old.complete() && !old.wide_classic);
        for bad in [
            segment(marker, 3),
            segment(marker, 5),
            segment(&marker[..15], 1),
            segment(b"xOBV1:CLASSIC08MB", 1),
        ] {
            assert_eq!(scan(&[segment(base, 1), bad]), old);
        }
        let new = ScriptProtocols {
            wide_classic: true,
            ..old
        };
        assert_eq!(scan(&[segment(base, 1), segment(marker, 1)]), new);
        assert_eq!(scan(&[segment(marker, 1), segment(base, 1)]), new);
    }

    #[test]
    fn a_large_source_requires_both_read_only_markers_in_the_same_worker() {
        let previous = b"OBV1:CLASSIC08MB";
        let extra = b"OBV1:CLASSIC12MB";
        let scan = ScriptProtocols::scan;
        assert!(!scan(&[segment(extra, 1)]).large_classic);
        for invalid in [segment(extra, 3), segment(extra, 5), segment(&extra[..15], 1),
                        segment(b"xOBV1:CLASSIC12MB", 1)] {
            let p = scan(&[segment(previous, 1), invalid]);
            assert!(p.wide_classic && !p.large_classic);
        }
        for (first, last) in [(previous, extra), (extra, previous)] {
            let p = scan(&[segment(first, 1), segment(last, 1)]);
            assert!(p.wide_classic && p.large_classic);
        }
    }

    #[test]
    fn only_aligned_read_only_identifiers_in_the_same_image_are_accepted() {
        let all = b"OBV1:ES-MODULES1OBV1:CONSOLE-JS1OBV1:INSPECTOR01OBV1:WEB-CLIENT1";
        let scan = ScriptProtocols::scan;
        assert!(scan(&[segment(all, 1)]).complete());
        assert!(scan(&[segment(&all[..16], 1), segment(&all[16..], 1)]).complete());
        assert_eq!(scan(&[segment(&all[1..], 1)]), ScriptProtocols::default());
        for rights in [0, 3, 5, 7] {
            assert_eq!(scan(&[segment(all, rights)]), ScriptProtocols::default());
        }
        let old = scan(&[segment(&all[..16], 1), segment(&all[32..], 1)]);
        assert!(old.modules && old.inspector && !old.console && !old.complete());
        assert!(!scan(&[segment(&all[..47], 1)]).inspector);
        assert!(!scan(&[segment(&all[..63], 1)]).client);
        assert!(!scan(&[segment(&all[..26], 1), segment(&all[26..], 1)]).console);
    }

    #[test]
    fn depth_requires_an_inspector_and_can_follow_the_last_baseline_marker() {
        let baseline = b"OBV1:ES-MODULES1OBV1:CONSOLE-JS1OBV1:INSPECTOR01OBV1:WEB-CLIENT1";
        let depth = b"OBV1:STEPSTACK01";
        let base = segment(baseline, 1);
        let extension = segment(depth, 1);
        let scan = ScriptProtocols::scan;
        let old = scan(core::slice::from_ref(&base));
        assert!(old.complete() && !old.stepping);
        assert_eq!(
            scan(core::slice::from_ref(&extension)),
            ScriptProtocols::default()
        );
        for flags in [0, 3, 5, 7] {
            assert_eq!(scan(&[segment(baseline, 1), segment(depth, flags)]), old);
        }
        assert_eq!(
            scan(&[segment(baseline, 1), segment(b"xOBV1:STEPSTACK01", 1)]),
            old
        );
        assert_eq!(scan(&[segment(baseline, 1), segment(&depth[..15], 1)]), old);
        let full = ScriptProtocols {
            stepping: true,
            ..old
        };
        assert_eq!(scan(&[segment(depth, 1), segment(baseline, 1)]), full);
        assert_eq!(scan(&[base, extension]), full);
    }

    #[test]
    fn exception_counters_are_optional_even_after_all_earlier_protocols() {
        let old =
            b"OBV1:ES-MODULES1OBV1:CONSOLE-JS1OBV1:INSPECTOR01OBV1:WEB-CLIENT1OBV1:STEPSTACK01";
        let marker = b"OBV1:EXCEPTIONS1";
        let scan = ScriptProtocols::scan;
        let baseline = scan(&[segment(old, 1)]);
        assert!(baseline.complete() && baseline.stepping && !baseline.exception_kinds);
        for flags in [0, 3, 5, 7] {
            assert_eq!(scan(&[segment(old, 1), segment(marker, flags)]), baseline);
        }
        assert_eq!(
            scan(&[segment(old, 1), segment(b"xOBV1:EXCEPTIONS1", 1)]),
            baseline
        );
        let current = ScriptProtocols {
            exception_kinds: true,
            ..baseline
        };
        assert_eq!(scan(&[segment(old, 1), segment(marker, 1)]), current);
        assert_eq!(scan(&[segment(marker, 1), segment(old, 1)]), current);
        let timing = b"OBV1:TIMING__001";
        assert!(scan(&[segment(timing, 1)]).timing);
        let all = ScriptProtocols { timing: true, ..current };
        let globals = b"OBV1:REFGLOBALS1";
        assert!(!scan(&[segment(globals, 1)]).globals);
        let clues = b"OBV1:APICLUES001";
        let receiver = b"OBV1:RECEIVER001";
        let previous = scan(&[segment(old, 1), segment(marker, 1), segment(timing, 1),
                              segment(globals, 1), segment(clues, 1)]);
        assert!(previous.complete() && previous.clues && !previous.receiver);
        assert!(!scan(&[segment(marker, 1), segment(globals, 1), segment(receiver, 1)]).receiver);
        assert!(!scan(&[segment(marker, 1), segment(globals, 1), segment(clues, 1),
                        segment(receiver, 3)]).receiver);
        let misses = b"OBV1:APIMISS0001";
        let site = b"OBV1:PROTOSITE01";
        let read = b"OBV1:PROTOREAD01";
        let filter = b"OBV1:PROTOFILT01";
        let late = b"OBV1:LATEKINDS01";
        let thrown = b"OBV1:LATETHROW01";
        let quota = b"OBV1:LATETHROW02";
        assert!(scan(&[segment(marker, 1), segment(globals, 1), segment(clues, 1),
                       segment(late, 1), segment(quota, 1)]).late_throw);
        assert!(!scan(&[segment(marker, 1), segment(globals, 1), segment(clues, 1),
                        segment(late, 1), segment(quota, 3)]).late_throw);
        assert!(!scan(&[segment(marker, 1), segment(globals, 1), segment(clues, 1),
                        segment(thrown, 1)]).late_throw);
        assert!(!scan(&[segment(marker, 1), segment(globals, 1), segment(clues, 1),
                        segment(late, 1), segment(thrown, 3)]).late_throw);
        assert!(!scan(&[segment(marker, 1), segment(globals, 1), segment(late, 1)]).late_kinds);
        assert!(!scan(&[segment(marker, 1), segment(globals, 1), segment(clues, 1),
                        segment(late, 3)]).late_kinds);
        assert!(!scan(&[segment(filter, 1)]).prototype_filter);
        assert!(!scan(&[segment(read, 1)]).prototype_read);
        assert!(!scan(&[segment(site, 1), segment(misses, 1)]).prototype_site);
        let before = [segment(old, 1), segment(marker, 1), segment(timing, 1),
                      segment(globals, 1), segment(clues, 1), segment(receiver, 1)];
        assert!(scan(&before).receiver && !scan(&before).misses);
        assert!(!scan(&[segment(marker, 1), segment(globals, 1), segment(clues, 1),
                        segment(misses, 1)]).misses);
        for flags in [0, 1, 3, 5, 7] {
            let current = scan(&[
                segment(old, 1),
                segment(marker, 1),
                segment(timing, 1),
                segment(globals, 1),
                segment(clues, 1),
                segment(receiver, 1),
                segment(misses, flags),
                segment(b"OBV1:CLASSIC08MB", 1),
                segment(b"OBV1:CLASSIC12MB", 1),
                segment(site, 1),
                segment(read, 1),
                segment(filter, 1),
                segment(late, 1),
                segment(thrown, 1),
            ]);
            assert!(current.late_kinds && current.late_throw);
            assert_eq!(current.found_all(), flags == 1);
            assert_eq!(current.prototype_filter, flags == 1);
            assert_eq!(current.prototype_read, flags == 1);
            assert_eq!(current.prototype_site, flags == 1);
            let other = scan(&[
                segment(marker, 1), segment(globals, 1), segment(clues, 1),
                segment(receiver, 1), segment(misses, 1), segment(site, flags),
                segment(read, 1),
            ]);
            assert_eq!(other.prototype_read, flags == 1);
            let old_site = scan(&[
                segment(marker, 1), segment(globals, 1), segment(clues, 1),
                segment(receiver, 1), segment(misses, 1), segment(site, 1), segment(read, flags),
            ]);
            assert!(!old_site.prototype_filter);
            let enhanced = scan(&[
                segment(marker, 1), segment(globals, 1), segment(clues, 1),
                segment(receiver, 1), segment(misses, 1), segment(site, 1), segment(read, 1),
                segment(filter, flags),
            ]);
            assert_eq!(enhanced.prototype_filter, flags == 1);
            assert!(old_site.prototype_site);
            assert_eq!(old_site.prototype_read, flags == 1);
            assert!(other.misses);
            assert_eq!(other.prototype_site, flags == 1);
        }
        assert!(!scan(&[segment(clues, 1), segment(marker, 1)]).clues);
        assert!(!scan(&[segment(clues, 1), segment(globals, 1)]).clues);
        assert!(!scan(&[segment(clues, 3), segment(marker, 1), segment(globals, 1)]).clues);
        for flags in [0, 3, 5, 7] {
            assert_eq!(scan(&[segment(old, 1), segment(marker, 1), segment(timing, 1),
                              segment(globals, flags)]), all);
        }
        assert_eq!(
            scan(&[segment(old, 1), segment(marker, 1), segment(timing, 1)]),
            all
        );
        assert_eq!(
            scan(&[segment(timing, 1), segment(marker, 1), segment(old, 1)]),
            all
        );
        assert!(!scan(&[segment(timing, 3)]).timing);
        assert!(!scan(&[segment(b"xOBV1:TIMING__001", 1)]).timing);
        assert_eq!(
            scan(&[segment(old, 1), segment(timing, 1)]),
            ScriptProtocols { timing: true, ..baseline }
        );
    }

    #[test]
    fn installed_linux_commands_and_pe_files_do_not_count_as_stock_workers() {
        let linux = include_bytes!("../../tests/examples/hello.elf");
        let windows = include_bytes!("../../tests/examples/hello.exe");
        let program = Program::parse(linux).unwrap();
        assert_eq!(
            ScriptProtocols::inspect(&program),
            Some(ScriptProtocols::default())
        );
        assert!(ScriptProtocols::inspect(&Program::parse(windows).unwrap()).is_none());
    }
}
