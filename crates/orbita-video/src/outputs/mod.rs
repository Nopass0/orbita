//! A bounded, connected virtual desktop. Hardware discovery and a user's
//! preferences are different inputs: only a validated plan can allocate
//! scanout surfaces or move the shell. All rectangles use canvas pixels.
//! Connector IDs are device indices, never indices in a filtered vector.

use crate::{ModeInfo, Rect, edid};
use alloc::{format, string::String, vec::Vec};

mod arrange;
mod aspect;
pub use aspect::Aspect;
mod blit;
mod profile;
pub use blit::{Blit, Damage};
pub use profile::{PROFILE_LIMIT, Profile};

/// Simultaneously configurable sinks. A device may have higher, sparse IDs.
pub const MAX_HEADS: usize = 4;
/// Maximum total of physical pixels and maximum virtual surface, separately.
/// At most 36 MiB per full 32-bit copy, including holes between monitors.
pub const PIXEL_LIMIT: u64 = 9 * 1024 * 1024;
/// Reset the CPU compositor's private canvas after a committed layout
/// change. Pass zero when the band workers own their own pixel storage.
///
/// A regular Vec resize keeps the entire old allocation on a downsize
/// and may double it on growth. That would retain the previous ultrawide
/// surface against the next mode's budget. Drop it before replacing it.
/// The scanout buffers and rollback resources are managed separately.
pub fn reset_canvas(back: &mut Vec<u32>, pixels: usize) {
    if back.capacity() != pixels {
        *back = Vec::new();
        back.reserve_exact(pixels);
    }
    back.clear();
    back.resize(pixels, 0);
}

/// Per-monitor scale steps supported by the software compositor.
pub const SCALES: [u16; 5] = [100, 125, 150, 175, 200];

/// How the kernel can drive the connector.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Driver {
    /// Fixed framebuffer after ExitBootServices.
    Firmware,
    /// A single 3D target owned by the GPU renderer.
    Accelerated,
    /// Scanout resources owned by the 2D presenter.
    Virtio,
    /// An independent GOP surface inside a group owned by the CPU presenter.
    /// Its physical timing is fixed, but position and sampling can change.
    Gop,
}

impl Driver {
    /// Whether the active presenter accepts changes to layout and scale.
    pub const fn configurable(self) -> bool {
        matches!(self, Self::Virtio | Self::Gop)
    }
}

/// Physical or virtual sink. Only the driver supplies this data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sink {
    /// Stable, zero-based device port number.
    pub id: u8,
    /// Monitor manufacturer, product and serial when EDID is present.
    pub serial: u64,
    /// Display label suitable for the settings panel.
    pub name: String,
    /// Active driver, which limits the allowed settings.
    pub driver: Driver,
    /// Requested / preferred output size and nominal refresh.
    pub native: ModeInfo,
    /// Initial aspect compensation on GOP when the panel's native timing
    /// is unavailable. Never changes the advertised physical modes.
    pub aspect: Aspect,
    /// Supported resource sizes and refresh rates, including native.
    pub modes: Vec<ModeInfo>,
    /// Monitor's CTA extension advertises PQ with static metadata.
    pub hdr10: bool,
    /// The driver and compositor can transmit PQ with HDR10 metadata.
    pub hdr_path: bool,
}

impl Sink {
    /// A fixed firmware or 3D framebuffer. No synthetic switchable modes.
    pub fn fixed(name: &str, driver: Driver, width: u32, height: u32) -> Self {
        let native = ModeInfo::new(width, height, 60);
        Self {
            id: 0,
            serial: 0,
            name: name.into(),
            driver,
            native,
            aspect: Aspect::Native,
            modes: alloc::vec![native],
            hdr10: false,
            hdr_path: false,
        }
    }

    /// One physical GOP. Never turn EDID timings into switchable modes
    /// after ExitBootServices. Software caps are pacing limits, not measured Hz.
    pub fn gop(id: u8, width: u32, height: u32, bytes: Option<&[u8]>) -> Option<Self> {
        let mut sink = Self::fixed("", Driver::Gop, width, height);
        if id as usize >= MAX_HEADS || !safe_mode(sink.native) {
            return None;
        }
        sink.id = id;
        let info = bytes.and_then(edid::capabilities).unwrap_or_default();
        sink.hdr10 = info.hdr10;
        sink.name = if !info.name.is_empty() {
            info.name
        } else {
            format!("UEFI GOP {}", id + 1)
        };
        if let Some(meta) = bytes.and_then(edid::parse) {
            sink.serial = identity(&meta);
            if let Some(timing) = meta.preferred {
                sink.aspect =
                    Aspect::recommended(sink.native, timing.width.into(), timing.height.into());
            }
        }
        Some(sink)
    }

    /// Host-backed output. The refresh is a host property. Virtio allows
    /// arbitrary scanout resource sizes, so offer a bounded selection along
    /// with safe, non-interlaced, advertised modes of the same refresh.
    pub fn virtio(id: u8, width: u32, height: u32, identification: Option<&[u8]>) -> Option<Self> {
        if id >= 16 {
            return None;
        }
        let metadata = identification.and_then(edid::parse);
        let info = identification
            .and_then(edid::capabilities)
            .unwrap_or_default();
        let hz = metadata
            .as_ref()
            .and_then(|m| m.preferred)
            .filter(|t| {
                u32::from(t.width) == width && u32::from(t.height) == height && t.refresh_hz >= 24
            })
            .map_or(60, |t| t.refresh_hz);
        let native = ModeInfo::new(width, height, hz);
        // A 2D resource is a linear framebuffer. Keep the per-axis bounds in
        // safe_mode and the area budget, including for wide host scanouts.
        if !safe_mode(native) || u64::from(width) * u64::from(height) > PIXEL_LIMIT {
            return None;
        }
        let serial = metadata.as_ref().map_or(0, identity);
        let name = if !info.name.is_empty() {
            info.name
        } else if let Some(m) = metadata {
            format!(
                "{} {:04X}",
                edid::manufacturer_text(&m.manufacturer_id),
                m.product_code
            )
        } else {
            format!("VirtIO {}", id + 1)
        };
        let mut modes = alloc::vec![native];
        for mode in info.modes.into_iter().chain(
            [
                (3840, 2160),
                (2560, 1440),
                (1920, 1200),
                (1920, 1080),
                (1680, 1050),
                (1600, 900),
                (1440, 900),
                (1366, 768),
                (1280, 1024),
                (1280, 800),
                (1280, 720),
                (1152, 864),
                (1024, 768),
                (960, 600),
                (800, 600),
            ]
            .into_iter()
            .map(|(w, h)| ModeInfo::new(w, h, hz)),
        ) {
            if safe_mode(mode) && mode.refresh_hz == hz && !modes.contains(&mode) {
                modes.push(mode);
            }
        }
        modes[1..].sort_unstable_by_key(|m| core::cmp::Reverse((m.width, m.height)));
        Some(Self {
            id,
            serial,
            name,
            driver: Driver::Virtio,
            aspect: Aspect::Native,
            native,
            modes,
            hdr10: info.hdr10,
            hdr_path: false,
        })
    }

    /// HDR is offered only on a compatible end-to-end path.
    pub fn supports_hdr(&self) -> bool {
        self.hdr10 && self.hdr_path
    }
}

/// How a screen participates in the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Role {
    /// Independent, reachable area of the desktop.
    Extend,
    /// Fit the primary monitor, with bars for aspect ratio differences.
    Mirror,
    /// Connected but powered off by SET_SCANOUT(resource=0).
    Off,
}

/// Per-sink settings. Coordinates are relative to the top left of the
/// desktop bounding box, including when the primary is on the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    /// Hardware connector number.
    pub id: u8,
    /// Participation in the desktop.
    pub role: Role,
    /// Physical mode of the resource.
    pub mode: ModeInfo,
    /// Canvas X origin.
    pub x: u32,
    /// Canvas Y origin.
    pub y: u32,
    /// Scale of this display in percent, before the shell-wide text/UI scale.
    pub scale: u16,
    /// Physical shape of a stretched display. Only meaningful on GOP.
    pub aspect: Aspect,
    /// Clockwise rotation in degrees.
    pub rotation: u16,
    /// Frames per second. Zero follows nominal refresh.
    pub fps: u8,
    /// Request HDR10 output.
    pub hdr: bool,
}

fn fits_workspace(rect: Rect) -> bool {
    rect.width >= 480 && rect.height >= 480
}

impl Screen {
    /// Size after rotation and scaling in virtual desktop pixels.
    pub fn rect(self) -> Rect {
        let (w, h) = oriented(self.aspect.logical(self.mode), self.rotation);
        let scaled = |v: u32| (u64::from(v) * 100 / u64::from(self.scale.max(1))) as usize;
        Rect::new(self.x as usize, self.y as usize, scaled(w), scaled(h))
    }

    /// Effective presentation limit. The requested cap cannot raise the
    /// host's nominal refresh rate.
    pub fn limit(self) -> u8 {
        if self.fps == 0 {
            self.mode.refresh_hz
        } else {
            self.fps.min(self.mode.refresh_hz)
        }
    }
}

/// One atomic request for a set of connected screens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// Connector holding the menu bar, dock and newly opened windows.
    pub primary: u8,
    /// Every discovered sink, including disabled ones, in discovery order.
    pub screens: Vec<Screen>,
}

/// Reason a request cannot be presented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    /// Missing, repeated, or unknown connector.
    Connector,
    /// Unsupported resolution, rotation, scale or frame rate.
    Mode,
    /// An incomplete HDR path.
    Hdr,
    /// The topology is disconnected, overlapping, unnormalized or
    /// the selected primary does not participate in the desktop.
    Placement,
    /// Screen or virtual desktop exceeds the bounded framebuffer budget.
    Budget,
}

fn oriented(mode: ModeInfo, rotation: u16) -> (u32, u32) {
    if matches!(rotation, 90 | 270) {
        (mode.height, mode.width)
    } else {
        (mode.width, mode.height)
    }
}
fn identity(m: &edid::EdidInfo) -> u64 {
    let vendor = m.manufacturer_id.iter().fold(0u64, |a, &c| {
        a << 5 | u64::from(c.saturating_sub(b'@') & 31)
    });
    vendor << 48 | u64::from(m.product_code) << 32 | u64::from(m.serial)
}

fn safe_mode(mode: ModeInfo) -> bool {
    // Portrait panels have the same minimum short edge as landscape ones.
    (480..=7680).contains(&mode.width)
        && (480..=7680).contains(&mode.height)
        && mode.width.max(mode.height) >= 640
        && mode.refresh_hz >= 24
        && u64::from(mode.width) * u64::from(mode.height) <= crate::boot_mode::MAX_PIXELS as u64
}

impl Layout {
    /// Look up by hardware connector, independent of enumeration order.
    pub fn screen(&self, id: u8) -> Option<Screen> {
        self.screens.iter().copied().find(|s| s.id == id)
    }

    /// Bind an unnamed absolute tablet when the physical output is
    /// unambiguous. The generic tablet still spans the full desktop in
    /// multi-output configurations. An explicit binding is never remapped.
    pub fn tablet_output(&self, panel: Option<u8>) -> Option<u8> {
        panel.or_else(|| match self.screens.as_slice() {
            [only] if only.role != Role::Off => Some(only.id),
            _ => None,
        })
    }

    /// Screens with independent coordinates.
    pub fn extended(&self) -> impl Iterator<Item = Screen> + '_ {
        self.screens
            .iter()
            .copied()
            .filter(|s| s.role == Role::Extend)
    }

    /// Pixel bounds from the normalized origin. Call after validation.
    pub fn size(&self) -> (u32, u32) {
        self.extended().map(|s| s.rect()).fold((0, 0), |(w, h), r| {
            (w.max(r.right() as u32), h.max(r.bottom() as u32))
        })
    }

    /// Region from which this connector receives its pixels.
    pub fn source(&self, id: u8) -> Option<Rect> {
        let s = self.screen(id)?;
        match s.role {
            Role::Off => None,
            Role::Extend => Some(s.rect()),
            Role::Mirror => self.screen(self.primary).map(Screen::rect),
        }
    }

    /// Check a proposed layout against live output capabilities and the heap
    /// budget before allocating any buffers or writing to the device.
    pub fn validate(&self, sinks: &[Sink]) -> Result<(), Invalid> {
        if sinks.is_empty() || sinks.len() > MAX_HEADS || self.screens.len() != sinks.len() {
            return Err(Invalid::Connector);
        }
        let mut pixels = 0u64;
        let mut mask = 0u16;
        for sink in sinks {
            let id = sink.id;
            if id >= 16 || mask & (1 << id) != 0 {
                return Err(Invalid::Connector);
            }
            mask |= 1 << id;
            let screen = self.screen(id).ok_or(Invalid::Connector)?;
            let mode = screen.mode;
            if !safe_mode(mode)
                || !sink.modes.contains(&mode)
                || !matches!(screen.rotation, 0 | 90 | 180 | 270)
                || !SCALES.contains(&screen.scale)
                || (screen.aspect != Aspect::Native && sink.driver != Driver::Gop)
                || (screen.fps != 0 && !(10..=mode.refresh_hz).contains(&screen.fps))
                || (!sink.driver.configurable()
                    && (screen.role != Role::Extend || screen.rotation != 0 || screen.scale != 100))
            {
                return Err(Invalid::Mode);
            }
            let rect = screen.rect();
            if screen.role == Role::Extend && !fits_workspace(rect) {
                return Err(Invalid::Mode);
            }
            if screen.hdr && !sink.supports_hdr() {
                return Err(Invalid::Hdr);
            }
            if screen.role != Role::Off {
                pixels += u64::from(mode.width) * u64::from(mode.height);
            }
            if rect.right() > MAX_HEADS * 4096 || rect.bottom() > MAX_HEADS * 4096 {
                return Err(Invalid::Budget);
            }
            if screen.role != Role::Extend && (screen.x, screen.y) != (0, 0) {
                return Err(Invalid::Placement);
            }
        }
        if !self
            .screen(self.primary)
            .is_some_and(|s| s.role == Role::Extend)
            || !self.extended().any(|s| s.x == 0)
            || !self.extended().any(|s| s.y == 0)
            || !self.connected()
        {
            return Err(Invalid::Placement);
        }
        let (w, h) = self.size();
        // Multiple physical screens cannot shrink their framebuffers.
        // Keep ordinary VM allocation limits and additionally require the
        // kernel presenter to reserve actual free memory before a switch.
        let limit = if sinks.iter().all(|s| s.driver == Driver::Gop) {
            24 * 1024 * 1024
        } else {
            PIXEL_LIMIT
        };
        if pixels > limit || u64::from(w) * u64::from(h) > limit {
            return Err(Invalid::Budget);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
