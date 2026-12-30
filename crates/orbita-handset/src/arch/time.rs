use core::{
    arch::asm,
    ptr::{read_volatile, write_volatile},
};
use orbita_handset::{
    board::{GICC, GICD, RTC},
    calendar,
};
use orbita_ui::system::WallClock;

static ANDROID: spin::Once<calendar::Counter> = spin::Once::new();

pub(super) fn android_ns(source: orbita_apk::native::Clock) -> Option<u64> {
    use orbita_apk::native::Clock::*;
    let timer = ANDROID.get()?;
    match source {
        Unix => timer.unix_ns(ticks()),
        Elapsed | Awake => timer.elapsed_ns(ticks()),
    }
}

pub fn wall() -> Option<WallClock> {
    // SAFETY: caller installs this callback only on a board with a PL031.
    let d = calendar::utc(unsafe { read_volatile(RTC as *const u32) });
    Some(WallClock {
        year: d.year,
        month: d.month,
        day: d.day,
        weekday: d.weekday,
        hour: d.hour,
        minute: d.minute,
        second: d.second,
    })
}

pub fn ticks() -> u64 {
    let t;
    unsafe {
        asm!("isb", "mrs {}, cntvct_el0",out(reg)t,options(nostack,preserves_flags));
    }
    t
}

pub struct Clock {
    pub hz: u64,
    wake: bool,
}

impl Clock {
    pub(super) fn bind_android(&self, rtc: bool) {
        ANDROID.call_once(|| {
            // SAFETY: board discovery checked for PL031 at this address.
            let utc = rtc.then(|| unsafe { read_volatile(RTC as *const u32) });
            calendar::Counter::new(ticks(), self.hz, utc)
        });
    }

    pub fn init(wake: bool) -> Self {
        let hz: u64;
        unsafe {
            asm!("mrs {}, cntfrq_el0",out(reg)hz,options(nostack,preserves_flags));
            assert!(hz >= 1000);
            if wake {
                // SAFETY: virt GICv2. Enable just the EL1 virtual timer PPI.
                // DAIF.I stays set. WFI wakes on an IRQ, ACK happens in the
                // same stack frame, never from an asynchronous Rust handler.
                write_volatile(GICD as *mut u32, 1);
                write_volatile((GICD + 0x100) as *mut u32, 1u32 << 27);
                write_volatile((GICC + 4) as *mut u32, 0xff);
                write_volatile(GICC as *mut u32, 1);
                asm!("dsb sy", "isb", options(nostack));
            }
        }
        log!("arch timer {hz} Hz WFI={wake}");
        Self { hz, wake }
    }

    pub fn seconds(&self, t: u64) -> f64 {
        t as f64 / self.hz as f64
    }

    pub fn idle(&self, until: u64) {
        if ticks() >= until {
            return;
        }
        if !self.wake {
            while ticks() < until {
                core::hint::spin_loop();
            }
            return;
        }
        unsafe {
            // Program CVAL before unmasking, including when the deadline fell
            // in the past while entering idle. Acknowledge before deasserting.
            asm!("msr cntv_cval_el0, {deadline}","msr cntv_ctl_el0, {enable}","isb","dsb sy","wfi",
                deadline=in(reg) until,enable=in(reg) 1u64,options(nostack));
            let id = read_volatile((GICC + 0xc) as *const u32);
            asm!("msr cntv_ctl_el0, xzr", "isb", options(nostack));
            if id & 1023 < 1020 {
                write_volatile((GICC + 0x10) as *mut u32, id);
            }
        }
    }
}
