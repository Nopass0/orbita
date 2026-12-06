//! Bounded test-only handoff from a boot fixture to the GOP presentation loop.
//!
//! This is deliberately not an application IPC protocol. No arbitrary guest
//! opens a window via stdout; the explicitly built fixture is the only caller.

mod focus_probe;

use core::num::NonZeroU64;
use orbita_abi::surface_draft::Tile;
use crate::sdk_surfaces::{SurfaceId, SurfaceOwner, SurfaceStore};

/// Fixed tile width in native pixels.
pub const WIDTH: u32 = 12;
/// Fixed tile height in native pixels.
pub const HEIGHT: u32 = 8;
/// Exact number of indexed bytes in the diagnostic tile.
pub const PIXELS: usize = (WIDTH * HEIGHT) as usize;
const PREFIX: &str = "surface-pilot-v1:";
const PALETTE: [[u8; 4]; 4] = [
    [0x21, 0x55, 0xdd, 0],
    [0x64, 0xd1, 0x19, 0],
    [0xe4, 0x43, 0x16, 0],
    [0x36, 0x8c, 0xf8, 0],
];

/// A single published test surface with an owner known only to the host.
pub struct BootFixture {
    store: SurfaceStore,
    owner: SurfaceOwner,
    id: SurfaceId,
}

impl BootFixture {
    /// Accept precisely one fixture frame on the expected exit, with one
    /// character per bounded pixel. Returns no surface on invalid data or
    /// allocation failure. The fixture cannot choose its handle or owner.
    pub fn from_run(code: i32, record: &str) -> Option<Self> {
        if code != 41 { return None; }
        Self::from_record(record)
    }

    /// Decode the same bounded test record supplied by a suspended trusted
    /// fixture. Owning/suspending the fixture is the caller's responsibility.
    pub fn from_record(record: &str) -> Option<Self> {
        Self::from_indices(NonZeroU64::MIN, record.strip_prefix(PREFIX)?.as_bytes())
    }

    /// Convert one fixed tile supplied through an already-authorized host lease.
    /// The caller selects the generation; no package supplies authority here.
    pub fn from_indices(owner: SurfaceOwner, indices: &[u8]) -> Option<Self> {
        if indices.len() != PIXELS { return None; }
        let mut staging = [0u8; PIXELS * 4];
        for (dst, &index) in staging.chunks_exact_mut(4).zip(indices) {
            let color = PALETTE.get(usize::from(index.checked_sub(b'0')?))?;
            dst.copy_from_slice(color);
        }
        let mut store = SurfaceStore::default();
        let id = store.create(owner, WIDTH, HEIGHT).ok()?;
        let tile = Tile { x: 0, y: 0, width: WIDTH, height: HEIGHT };
        store.upload(owner, id, tile, WIDTH * 4, &staging).ok()?;
        Some(Self { store, owner, id })
    }

    /// Borrow the exact packed BGRX surface, or None if already reclaimed.
    pub fn pixels(&self) -> Option<&[u8]> {
        self.store.pixels(self.owner, self.id)
    }

    /// Reclaim storage from the composition test; repeat calls reclaim zero.
    pub fn reclaim(&mut self) -> usize {
        self.store.end_session(self.owner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{format, string::String};

    #[test]
    fn hands_off_exact_bgrx_and_reclaims_the_only_surface() {
        let record = format!("{PREFIX}{}", "0123".repeat(PIXELS / 4));
        let mut frame = BootFixture::from_run(41, &record).unwrap();
        assert_eq!(frame.pixels().unwrap().len(), PIXELS * 4);
        for chunk in frame.pixels().unwrap().chunks_exact(16) {
            assert!(chunk.iter().copied().eq(PALETTE.into_iter().flatten()));
        }
        assert!(frame.verify_isolated_focus_read());
        assert!(frame.verify_isolated_focus_read());
        assert_eq!(frame.reclaim(), 1);
        assert!(!frame.verify_isolated_focus_read());
        assert_eq!(frame.reclaim(), 0);
        assert!(frame.pixels().is_none());
    }

    #[test]
    fn rejects_truncation_wrong_exit_and_out_of_palette_pixels() {
        let exact = format!("{PREFIX}{}", "0".repeat(PIXELS));
        assert!(BootFixture::from_run(0, &exact).is_none());
        assert!(BootFixture::from_run(41, &exact[..exact.len() - 1]).is_none());
        assert!(BootFixture::from_run(41, &format!("{exact}0")).is_none());
        let mut tampered = String::from(&exact[..exact.len() - 1]);
        tampered.push('4');
        assert!(BootFixture::from_run(41, &tampered).is_none());
    }
}
