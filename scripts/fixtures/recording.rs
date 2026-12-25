//! Add ID3v2.4 labels and an existing Orbita wallpaper to the unchanged
//! MP3 test frames. Used only by host tests and disposable guest images.

extern crate alloc;

fn size(len: usize) -> [u8; 4] {
    assert!(len < (1 << 28));
    [21, 14, 7, 0].map(|shift| ((len >> shift) & 127) as u8)
}

pub fn chart() -> alloc::vec::Vec<u8> {
    use alloc::vec::Vec;
    const RAW: &[u8] = include_bytes!("../../crates/orbita-ui/src/apps/video/fixtures/chart.mp3");
    const IMAGE: &[u8] = include_bytes!("../../assets/wallpapers/glacier-arc.png");
    assert_eq!(&RAW[..10], b"ID3\x04\0\0\0\0\0\x0a");
    let mut body = Vec::new();
    for (id, value) in [
        (b"TIT2", "Проверка стерео"),
        (b"TPE1", "Orbita Lab"),
        (b"TALB", "Ледник"),
    ] {
        body.extend_from_slice(id);
        body.extend_from_slice(&size(1 + value.len()));
        body.extend_from_slice(&[0, 0, 3]);
        body.extend_from_slice(value.as_bytes());
    }
    let header = b"\x03image/png\0\x03\0";
    body.extend_from_slice(b"APIC");
    body.extend_from_slice(&size(header.len() + IMAGE.len()));
    body.extend_from_slice(&[0, 0]);
    body.extend_from_slice(header);
    body.extend_from_slice(IMAGE);
    let mut result = RAW[..6].to_vec();
    result.extend_from_slice(&size(body.len()));
    result.extend_from_slice(&body);
    result.extend_from_slice(&RAW[20..]);
    result
}
