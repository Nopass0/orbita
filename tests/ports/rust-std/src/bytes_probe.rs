//! Locked bytes fixture for ordinary Rust std in Orbita ring 3.

use bytes::{Buf, BufMut, Bytes, BytesMut};
use std::io::{self, Read};

/// Exercise a bounded binary frame, shared ownership and the std reader adapter.
/// A truncated numeric read must fail without changing the remainder.
pub fn verify() -> io::Result<()> {
    let mut frame = BytesMut::with_capacity(8);
    frame.put_u16(0x4f52);
    frame.put_u16_le(4);
    frame.put_slice(&[0, 255, 13, 42]);

    let owner = frame.freeze();
    assert_eq!(&owner[..], &[0x4f, 0x52, 4, 0, 0, 255, 13, 42]);
    let mut header = owner.slice(..4);
    let mut payload = owner.slice(4..);
    let duplicate = payload.clone();
    assert_eq!(duplicate.as_ptr(), payload.as_ptr());
    drop(owner);
    drop(duplicate);
    assert_eq!(header.try_get_u16().unwrap(), 0x4f52);
    assert_eq!(header.try_get_u16_le().unwrap(), 4);
    assert_eq!(header.remaining(), 0);
    assert_eq!(payload.try_get_u8().unwrap(), 0);
    assert_eq!(payload.try_get_u16().unwrap(), 0xff0d);
    assert!(payload.try_get_u16().is_err());
    assert_eq!(payload.remaining(), 1);

    let mut reader = Bytes::from_static(&[7, 8]).chain(payload).reader();
    let mut combined = [0; 3];
    reader.read_exact(&mut combined)?;
    assert_eq!(combined, [7, 8, 42]);
    assert_eq!(reader.read(&mut combined)?, 0);

    println!("upstream std: Bytes mixed-endian framing, shared slice and Read passed");
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn binary_frame_has_the_same_bytes_on_the_host() {
        super::verify().unwrap();
    }
}
