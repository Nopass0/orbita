//! Only recognize the fixed, single-function USB serial adapter offered by
//! the development VM. An arbitrary vendor interface cannot receive telemetry.
use crate::usb_config::configuration_header;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Endpoint {
    pub dci: u8,
    pub packet: u16,
}

pub(super) fn device(data: &[u8]) -> Option<u8> {
    if data.len() != 18
        || data[0..2] != [18, 1]
        || data[8..12] != [0x03, 0x04, 0x01, 0x60]
        || data[17] != 1
        || !matches!(data[7], 8 | 16 | 32 | 64)
    {
        return None;
    }
    Some(data[7])
}

pub(super) fn ftdi(data: &[u8]) -> Option<Endpoint> {
    let header = configuration_header(data).ok()?;
    if header.total_length() as usize != data.len() || data[4] != 1 {
        return None;
    }
    let mut rest = &data[9..];
    let mut interface = false;
    let mut input = false;
    let mut output = None;
    while !rest.is_empty() {
        let len = *rest.first()? as usize;
        if len < 2 {
            return None;
        }
        let (entry, tail) = rest.split_at_checked(len)?;
        rest = tail;
        match entry[1] {
            4 if !interface && len == 9 && entry[2..6] == [0, 0, 2, 255] => interface = true,
            5 if interface && len == 7 && entry[3] == 2 => {
                let packet = u16::from_le_bytes([entry[4], entry[5]]);
                if !matches!(packet, 8 | 16 | 32 | 64) {
                    return None;
                }
                match entry[2] {
                    0x81 if !input => input = true,
                    0x02 if output.is_none() => output = Some(Endpoint { dci: 4, packet }),
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    if input { output } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_new_identity_composites_truncated_lengths_and_reversed_endpoints() {
        let device_desc = [18, 1, 0x10, 1, 0, 0, 0, 8, 3, 4, 1, 0x60, 0, 6, 1, 2, 3, 1];
        assert_eq!(device(&device_desc), Some(8));
        for index in [0, 1, 7, 8, 9, 10, 11, 17] {
            let mut other = device_desc;
            other[index] ^= 1;
            assert_eq!(device(&other), None);
        }
        let good = [
            9, 2, 32, 0, 1, 1, 0, 0x80, 50, 9, 4, 0, 0, 2, 255, 255, 255, 0, 7, 5, 0x81, 2, 64, 0,
            0, 7, 5, 2, 2, 64, 0, 0,
        ];
        assert_eq!(ftdi(&good), Some(Endpoint { dci: 4, packet: 64 }));
        for n in 0..good.len() {
            assert!(ftdi(&good[..n]).is_none());
        }
        for index in [
            0, 1, 2, 3, 4, 5, 9, 10, 11, 12, 13, 14, 18, 19, 20, 21, 22, 23, 25, 26, 27, 28, 29, 30,
        ] {
            let mut bad = good;
            bad[index] ^= 1;
            assert_eq!(ftdi(&bad), None, "index {index}");
        }
        let mut bad = good;
        bad[25] = 0;
        assert!(ftdi(&bad).is_none());
    }
}
