//! Reuse the actual scoped observer and timestamps. Model the stopped
//! owner, mutex and completed-call count without a guest or privileged ISA.
//! Do not exercise the trampoline itself here.

mod gui {
    pub(crate) fn tsc_ns(ticks: u64) -> u64 {
        ticks * 2
    }
}
#[path = "../../crates/orbita-kernel/src/abi"]
mod abi {
    #[path = "foreign"]
    pub(crate) mod foreign {
        #[path = "desktop"]
        pub(crate) mod desktop {
            use core::sync::atomic::{AtomicU64, Ordering};
            pub(super) mod kernel {
                pub(crate) type LocalReplies = u16;
            }
            struct LocalCalls(u16);
            impl LocalCalls {
                fn snapshot(&self) -> u16 {
                    self.0
                }
                fn count(n: u16) -> u16 {
                    n
                }
            }
            static ROOT: AtomicU64 = AtomicU64::new(1);
            fn library_root() -> Option<u64> {
                let id = ROOT.load(Ordering::Relaxed);
                (id != 0).then_some(id)
            }
            pub(in crate::abi) mod local_profile;

            struct Host(std::sync::Mutex<local_profile::Slot>);
            impl Host {
                fn lock(&self) -> std::sync::MutexGuard<'_, local_profile::Slot> {
                    self.0.lock().unwrap()
                }
            }
            static LOCAL: Host = Host(std::sync::Mutex::new(local_profile::Slot::new()));
            #[test]
            fn no_nested_capture_and_no_observer_after_early_return() {
                use local_profile::Turn;
                ROOT.store(0, Ordering::Relaxed);
                assert!(Turn::begin().is_none());
                ROOT.store(7, Ordering::Relaxed);
                LOCAL.lock().batch = Some((LocalCalls(0), 0));
                assert!(Turn::begin().is_none());
                LOCAL.lock().batch = None;
                let turn = Turn::begin().unwrap();
                assert!(Turn::begin().is_none());
                drop(turn);
                let rejected = Turn::begin().unwrap();
                ROOT.store(1, Ordering::Relaxed);
                assert!(rejected.finish().is_none());
                let refused = Turn::begin().unwrap();
                LOCAL.lock().batch = Some((LocalCalls(0), 0));
                assert!(refused.finish().is_none());
                assert_eq!(LOCAL.lock().stopped(1, 1, 2, 3), (0, 0));
                let lost = Turn::begin().unwrap();
                LOCAL.lock().batch = Some((LocalCalls(3), 5));
                LOCAL.lock().reply(1, 228, true, 1, 6);
                assert_eq!(LOCAL.lock().stopped(1, 1, 6, 9), (3, 5));
                assert!(lost.finish().is_none());
                let t = Turn::begin().unwrap();
                let enabled = cfg!(feature = "desktop-local-frame");
                LOCAL.lock().batch = Some((LocalCalls(2), 5));
                LOCAL.lock().reply(1, 228, enabled, 2, 5);
                LOCAL.lock().reply(1, 39, enabled, 6, 8);
                assert_eq!(LOCAL.lock().stopped(1, 1, 10, 14), (2, 5));
                let out = t
                    .finish()
                    .unwrap()
                    .plus(local_profile::Totals::default())
                    .unwrap();
                let mode = u8::from(enabled);
                let direct = 2 * mode;
                assert_eq!(
                    format!("{out}"),
                    format!(
                        "mode={mode} turns=1 entries=1 clocks=1 identities=1 direct={direct} clock_ns=6 identity_ns=4 entry_ns=26 trap_ns=8"
                    )
                );
            }
        }
    }
}
