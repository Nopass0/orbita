//! Create an isolated OrbitaFS test disk with a boot-only VM link role.
use std::{
    env,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
};

use orbita_fs::diskfs::{OrbitaDiskFs, SECTOR, SectorDevice};

/// A private regular file viewed as a sector device.
struct Image(File);

impl SectorDevice for Image {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.0.seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))
            .and_then(|_| self.0.read_exact(out)).is_ok()
    }

    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
        self.0.seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))
            .and_then(|_| self.0.write_all(data)).is_ok()
    }
}

/// Accept a new image path and one known role. Never opens existing paths.
fn main() {
    let mut args = env::args_os().skip(1);
    let path = args.next().expect("new image pathname");
    let arg = args.next().expect("server, server-package, client, client-package, invalid or default");
    assert!(args.next().is_none(), "unexpected argument");
    let config: &[u8] = match arg.to_str() {
        Some("server") => b"vm-net-role=server\n",
        Some("server-package") =>
            b"vm-net-role=server\npaging_cr3=on\nring3_test=on\napps_ring3=on\n",
        Some("client") => b"vm-net-role=client\n",
        Some("client-package") =>
            b"vm-net-role=client\npaging_cr3=on\nring3_test=on\napps_ring3=on\n",
        Some("invalid") => b"vm-net-role=server\nvm-net-role=client\n",
        Some("default") => b"hostname=orbita\n",
        _ => panic!("unknown role"),
    };
    const SECTORS: u32 = 32768;
    let mut image = Image(OpenOptions::new().read(true).write(true).create_new(true)
        .open(path).expect("could not create new role image"));
    image.0.set_len(u64::from(SECTORS) * SECTOR as u64).unwrap();
    OrbitaDiskFs::format(&mut image, SECTORS).unwrap();
    let mut fs = OrbitaDiskFs::mount(&mut image).unwrap();
    assert!(fs.write_file(&mut image, "/etc/orbita.conf", config));
    image.0.sync_all().unwrap();
}
