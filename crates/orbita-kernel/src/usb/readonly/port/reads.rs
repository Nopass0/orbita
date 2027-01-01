//! Select a port sampling policy, never a device, route or permission.
//! Store only the shape of the next IN transfer. No connection status,
//! epoch, DMA access or lease survives a stage.
#[derive(Default)]
pub(in super::super) enum Reads {
    #[default]
    Idle,
    First(usize),
    Tail(usize),
    Status,
}

impl Reads {
    // Endpoints already applied the read-only CBW allowlist. Keep inquiry,
    // capacity, controls and unrelated experiments on their original path.
    pub(in super::super) fn command(&mut self, cbw: &[u8]) -> bool {
        *self = Self::Idle;
        if cfg!(any(
            feature = "desktop-usb-csw",
            feature = "desktop-csw-profile",
            feature = "desktop-usb-quad",
        )) || cbw.len() != 31
            || cbw[12..16] != [128, 0, 10, 0x28]
        {
            return false;
        }
        let sectors = u16::from_be_bytes([cbw[22], cbw[23]]);
        let bytes = usize::from(sectors) * 512;
        let program = (cfg!(feature = "desktop-tcp-quad") && sectors == 512)
            || (cfg!(feature = "desktop-tcp-512k") && sectors == 1024);
        if (!program && !(1..=256).contains(&sectors)) || cbw[8..12] != (bytes as u32).to_le_bytes() {
            return false;
        }
        *self = Self::First(bytes);
        true
    }

    pub(in super::super) fn input(&mut self, size: usize, work: bool) -> bool {
        *self = match core::mem::take(self) {
            Self::First(left) if size == left.min(65536) => {
                if left == size {
                    Self::Status
                } else {
                    Self::Tail(left - size)
                }
            }
            // Work belongs only to the first data buffer. Disk checks the
            // count, signature, tag, residue and status before publication.
            Self::Tail(left) if size == left.min(65536) && !work => {
                if left == size {
                    Self::Status
                } else {
                    Self::Tail(left - size)
                }
            }
            Self::Status if size == 13 && !work => Self::Idle,
            _ => return false,
        };
        true
    }
}
