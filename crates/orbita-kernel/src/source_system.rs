//! Only an explicit source launch can create the private read-only
//! namespace. No firmware, removable or persistent disk is searched.
use orbita_linux_abi::runtime::console::linked::SourceSystem;
use spin::Once;

static SYSTEM: Once<SourceSystem> = Once::new();

pub(crate) fn files() -> Result<&'static SourceSystem, &'static str> {
    SYSTEM.try_call_once(|| {
        let files = SourceSystem::new(
            include_bytes!(concat!(env!("OUT_DIR"), "/source-ld-orbita")),
            include_bytes!(concat!(env!("OUT_DIR"), "/source-libc")),
            include_bytes!(concat!(env!("OUT_DIR"), "/source-ffi")),
            include_bytes!(concat!(env!("OUT_DIR"), "/source-wayland")),
        )?.with_runtime(
            include_bytes!(concat!(env!("OUT_DIR"), "/source-gcc")),
            include_bytes!(concat!(env!("OUT_DIR"), "/source-pthread")),
            include_bytes!(concat!(env!("OUT_DIR"), "/source-xkbcommon")),
        )?;
        #[cfg(feature = "desktop-usb-tools")]
        let files = files.with_tool_runtime(
            include_bytes!(concat!(env!("OUT_DIR"), "/source-dl")),
            include_bytes!(concat!(env!("OUT_DIR"), "/source-math")),
        )?;
        Ok(files)
    })
}
