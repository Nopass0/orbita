//! Parsing deliberately keeps the transport index. A connected output on
//! scanout 3 is still 3 even with no monitor attached at 0, 1 or 2.
use super::{
    CMD_GET_DISPLAY_INFO, GpuError, RESP_OK_DISPLAY_INFO, VIRTIO_GPU_F_EDID, VirtioGpu, hdr, put,
};
use alloc::vec::Vec;

const GET_EDID: u32 = 0x010a;
const OK_EDID: u32 = 0x1104;
const PORTS: u32 = 16;

/// A live, enabled connector in VIRTIO_GPU_CMD_GET_DISPLAY_INFO.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scanout {
    /// Device scanout number to pass to SET_SCANOUT and GET_EDID.
    pub slot: u32,
    /// Horizontal origin suggested by the device, when supplied.
    pub x: u32,
    /// Vertical origin suggested by the device, when supplied.
    pub y: u32,
    /// Requested width in physical pixels.
    pub width: u32,
    /// Requested height in physical pixels.
    pub height: u32,
}

fn u32le(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

fn ports(payload: &[u8], count: u32) -> Vec<Scanout> {
    payload
        .chunks_exact(24)
        .take(count.min(PORTS) as usize)
        .enumerate()
        .filter_map(|(slot, data)| {
            let (width, height) = (u32le(data, 8), u32le(data, 12));
            (u32le(data, 16) == 1 && width != 0 && height != 0).then(|| Scanout {
                slot: slot as u32,
                x: u32le(data, 0),
                y: u32le(data, 4),
                width,
                height,
            })
        })
        .collect()
}

fn identification(reply: &[u8]) -> Option<&[u8]> {
    if reply.len() < 32 {
        return None;
    }
    let size = u32le(reply, 24) as usize;
    if !(128..=1024).contains(&size) || !size.is_multiple_of(128) {
        return None;
    }
    let edid = reply.get(32..32 + size)?;
    // Devices may return the entire 1024-byte buffer with trailing zeroes.
    let advertised = 128 * (1 + usize::from(edid[126]));
    edid.get(..advertised)
}

impl VirtioGpu {
    /// Connected outputs including their (possibly sparse) transport numbers.
    pub fn scanout_info(&mut self) -> Result<Vec<Scanout>, GpuError> {
        let mut req = Vec::new();
        hdr(&mut req, CMD_GET_DISPLAY_INFO, 0, 0, 0);
        let resp = self.call(req, 24 + 16 * 24)?;
        if Self::resp_type(&resp) != RESP_OK_DISPLAY_INFO {
            return Err(GpuError::Device(Self::resp_type(&resp)));
        }
        Ok(ports(&resp[24..], self.scanouts))
    }

    /// Read a bounded EDID blob. The display layer checks individual block
    /// signatures and checksums. Missing EDID does not imply a disconnected port.
    pub fn monitor_edid(&mut self, slot: u32) -> Result<Option<Vec<u8>>, GpuError> {
        if self.accepted & VIRTIO_GPU_F_EDID == 0 || slot >= self.scanouts.min(PORTS) {
            return Ok(None);
        }
        let mut req = Vec::new();
        hdr(&mut req, GET_EDID, 0, 0, 0);
        put(&mut req, &[slot, 0]);
        let resp = self.call(req, 32 + 1024)?;
        if Self::resp_type(&resp) != OK_EDID {
            return Err(GpuError::Device(Self::resp_type(&resp)));
        }
        Ok(identification(&resp).map(Vec::from))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn sparse_heads_keep_ids_and_ignore_unadvertised_slots() {
        let mut data = Vec::new();
        for (i, enabled) in [0, 1, 3, 1, 1].into_iter().enumerate() {
            put(&mut data, &[640 * i as u32, 42, 1024, 768, enabled, 0]);
        }
        assert_eq!(
            ports(&data, 4).iter().map(|s| s.slot).collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(ports(&data, 1), []);
        data.truncate(4 * 24 - 1);
        assert_eq!(
            ports(&data, 8),
            [Scanout {
                slot: 1,
                x: 640,
                y: 42,
                width: 1024,
                height: 768
            }]
        );
    }
    #[test]
    fn edid_sizes_bound_the_declared_extension_count() {
        let mut data = vec![0; 32 + 1024];
        for size in [0u32, 127, 129, 1025, u32::MAX] {
            data[24..28].copy_from_slice(&size.to_le_bytes());
            assert_eq!(identification(&data), None);
        }
        data[24..28].copy_from_slice(&1024u32.to_le_bytes());
        data[158] = 1;
        assert_eq!(identification(&data).map(<[u8]>::len), Some(256));
        data[158] = 8;
        assert_eq!(identification(&data), None);
        assert_eq!(identification(&data[..31]), None);
    }
}
