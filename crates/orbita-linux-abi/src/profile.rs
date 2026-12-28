//! Verified read-only desktop application profile. The catalog, original
//! sizes and individual SHA-256 digests are authenticated by the table pin.
//! One bounded block per call lets the desktop poll input while mounting.
use crate::store::Store;
use alloc::{format, string::String, sync::Arc, vec::Vec};
use sha2::{Digest, Sha256};

pub(crate) mod pages;
pub use pages::{TelegramDirectory, TelegramSectors};
#[cfg(feature = "demand-libraries")]
pub use pages::demand::{LibraryLaunch, LibraryTraffic};
#[cfg(feature = "pinned-rx")]
mod pinned;
#[cfg(feature = "pinned-rx")]
pub use pinned::PinnedRx;
mod reader;
mod verification;
pub use reader::{ReadVerification, TelegramReader};
pub use verification::Verification;

const PRIMARY: usize = 75_679_744;
const BLOCK: usize = 256 << 10;
const HEADER: usize = 48;
const LIMIT: usize = 384 << 20;
const PIN: &str = include_str!("../profiles/telegram-desktop.lock");
const FONTS: &[u8] = include_bytes!("../profiles/fonts.conf");
const LINKS: [(&str, &str); 2] = [("/lib64", "/usr/lib64"), ("/lib", "/usr/lib")];
const REQUIRED: [&str; 4] = [
    COMMAND,
    "/lib64/ld-linux-x86-64.so.2",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
];

/// Absolute path of the pinned desktop binary in the private tree.
pub const COMMAND: &str = "/Telegram/Telegram";
/// The bundle is optional. Only this file on the original boot medium is used.
pub const PACKAGE: &str = "/pkg/telegram.ready";

#[derive(Clone, Copy)]
enum Kind {
    Program,
    Library,
    Data,
}

/// Verification cursor over exactly one pinned, immutable file version.
#[derive(Clone)]
pub struct Telegram {
    volume: Arc<Vec<u8>>,
    first: usize,
    checked: usize,
}

impl Telegram {
    /// Public TCP endpoints used by Telegram Desktop. The application must
    /// already have an explicit grant. Exclude local services, gateways,
    /// IPv6 scopes, transition addresses and ports outside the profile.
    #[cfg(any(test, feature = "desktop-network"))]
    pub fn permits_tcp(
        net: &orbita_net::NetworkStack,
        remote: core::net::SocketAddr,
    ) -> bool {
        matches!(remote.port(), 80 | 443 | 5222)
            && !matches!(remote, core::net::SocketAddr::V6(v) if v.scope_id() != 0 || v.flowinfo() != 0)
            && remote.ip().to_canonical() == remote.ip()
            && net.remote_address(remote.ip())
    }

    /// Exact size of the pinned file, including its table but excluding
    /// sector padding. Check it against the directory before reading sectors.
    pub fn volume_len() -> Result<u64, &'static str> {
        let (size, first, _) = Self::layout(PIN)?;
        Ok((first + size) as u64)
    }

    /// Authenticate the entire block table before believing an offset.
    pub fn new(volume: Arc<Vec<u8>>) -> Result<Self, &'static str> {
        Self::begin(volume, PIN)
    }

    fn layout(pin: &str) -> Result<(usize, usize, &str), &'static str> {
        let (size, digest) = pin.trim().split_once(' ').ok_or("invalid profile pin")?;
        let size = size.parse::<usize>().map_err(|_| "invalid profile size")?;
        if !(512..=LIMIT).contains(&size) || !size.is_multiple_of(512) {
            return Err("unsupported profile size");
        }
        Ok((size, HEADER + 32 * size.div_ceil(BLOCK), digest))
    }

    fn header(table: &[u8], size: usize, digest: &str) -> bool {
        table.starts_with(b"ORBRDY01")
            && table.get(8..16) == Some((size as u64).to_le_bytes().as_slice())
            && format!("{:x}", Sha256::digest(table)) == digest
    }

    fn begin(volume: Arc<Vec<u8>>, pin: &str) -> Result<Self, &'static str> {
        let (size, first, digest) = Self::layout(pin)?;
        if volume.len() != first + size || !Self::header(&volume[..first], size, digest) {
            return Err("profile table verification failed");
        }
        Ok(Self {
            volume,
            first,
            checked: 0,
        })
    }

    /// Match the exact boot allocation, including after a directory change.
    pub fn matches(&self, data: &Arc<Vec<u8>>) -> bool {
        Arc::ptr_eq(&self.volume, data)
    }

    /// The caller can cache only this exact, fully checked allocation.
    pub fn complete(&self) -> bool {
        self.checked == self.volume.len() - self.first
    }

    /// Verify at most 256 KiB. A failed block remains the next block and
    /// leaves the tree inaccessible. Repeated calls after success are safe.
    pub fn check_block(&mut self) -> Result<bool, &'static str> {
        if self.complete() {
            return Ok(true);
        }
        self.checked += self.check_at(self.checked)?;
        Ok(self.complete())
    }

    fn check_at(&self, at: usize) -> Result<usize, &'static str> {
        Self::check_bytes(&self.volume, self.first, at)
    }

    // Before publication callers may verify only complete blocks in the
    // immutable prefix. The sealed volume also admits a short final block.
    fn check_bytes(volume: &[u8], first: usize, at: usize) -> Result<usize, &'static str> {
        let slot = HEADER + 32 * (at / BLOCK);
        let start = first + at;
        let end = (start + BLOCK).min(volume.len());
        if Sha256::digest(&volume[start..end])[..] != volume[slot..slot + 32] {
            return Err("profile data verification failed");
        }
        Ok(end - start)
    }

    /// Percentage for a progress indicator. No block contents are exposed.
    pub fn percent(&self) -> u8 {
        ((self.checked as u64 * 100) / (self.volume.len() - self.first) as u64) as u8
    }

    /// Prepare a new private, copy-on-write tree after the final check.
    pub fn mount(&self) -> Result<Store, String> {
        if !self.complete() {
            return Err("profile verification incomplete".into());
        }
        let mut fs = Store::new();
        fs.snapshot(self.volume.clone(), self.first)?;
        for (link, dest) in LINKS {
            fs.links.insert(link.into(), dest.into());
        }
        for path in REQUIRED {
            if fs.file(path).is_err() {
                return Err(format!("missing profile file {path}"));
            }
        }
        fs.insert("/etc/fonts/fonts.conf", FONTS.to_vec());
        fs.mkdir_all("/tmp/fontconfig");
        Ok(fs)
    }

    fn kind(file: &[u8]) -> Result<Kind, &'static str> {
        if file.starts_with(b"ORBIMG\x03\x01") {
            Ok(Kind::Program)
        } else if file.starts_with(b"ORBIMG\x04\x01") {
            Ok(Kind::Library)
        } else if file.starts_with(b"ORBIMG") || file.starts_with(b"\x7fELF") {
            Err("unsupported image in desktop profile")
        } else {
            Ok(Kind::Data)
        }
    }

    /// Count disk formats before the first instruction. This only inspects
    /// the authenticated file prefix. It does not duplicate the link editor.
    pub fn inventory(fs: &Store) -> Result<(usize, usize), &'static str> {
        let (mut programs, mut libraries) = (0, 0);
        for file in fs.files.values() {
            match Self::kind(file)? {
                Kind::Program => programs += 1,
                Kind::Library => libraries += 1,
                Kind::Data => {}
            }
        }
        Ok((programs, libraries))
    }

    /// The launcher's artwork is pinned independently of the executable.
    /// No metadata or other unverified payload bytes are decoded at boot.
    pub fn launcher_icon(&self) -> Option<&[u8]> {
        Self::checked_icon(self.volume.get(self.first + PRIMARY..)?)
    }

    fn checked_icon(exe: &[u8]) -> Option<&[u8]> {
        Self::checked_icon_at(exe, 0)
    }

    fn icon_range() -> core::ops::Range<usize> {
        208_220_205..208_220_205 + 21_447
    }

    fn checked_icon_at(exe: &[u8], origin: usize) -> Option<&[u8]> {
        const PNG: &str = "44af9a76a532559ef8cb450b48096713be819103ab79a19d7e4abb9b32ff4cb7";
        let range = Self::icon_range();
        let start = range.start.checked_sub(origin)?;
        let png = exe.get(start..start + range.len())?;
        (format!("{:x}", Sha256::digest(png)) == PNG).then_some(png)
    }

    /// Extract only the fixed Qt icon in the authenticated binary. Refuse
    /// to label an overridden file, even inside a previously checked tree.
    pub fn icon<'a>(&self, fs: &'a Store) -> Option<&'a [u8]> {
        let exe = fs.files.get(COMMAND)?;
        if !self.complete() || exe.len() != 279_234_536 || fs.resolve(COMMAND).ok()? != COMMAND {
            return None;
        }
        // Offset inside the pinned concatenated tar filesystem. The
        // standalone release archive has a different file ordering.
        let origin = self.volume.get(self.first + PRIMARY..)?;
        if exe.as_ptr() != origin.as_ptr() {
            return None;
        }
        Self::checked_icon(exe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_tcp_profile_excludes_local_services_and_scoped_addresses() {
        let net = orbita_net::NetworkStack::new();
        for addr in ["149.154.167.50:443", "149.154.167.50:80", "[2001:67c:4e8:f002::a]:5222"] {
            assert!(Telegram::permits_tcp(&net, addr.parse().unwrap()), "{addr}");
        }
        for addr in [
            "0.0.0.0:80", "10.0.2.2:443", "127.0.0.1:80", "192.168.10.1:443",
            "169.254.169.254:80", "149.154.167.50:25", "149.154.167.50:0",
            "[::1]:80", "[::ffff:149.154.167.50]:443", "[fc00::1]:5222",
            "[2001:db8::1]:80", "[2001:67c:4e8:f002::a%2]:443",
        ] {
            assert!(!Telegram::permits_tcp(&net, addr.parse().unwrap()), "{addr}");
        }
    }

    use alloc::vec;

    pub(super) fn sample() -> (Vec<u8>, String) {
        let data = vec![37; BLOCK + 512];
        let mut bytes = b"ORBRDY01".to_vec();
        bytes.extend_from_slice(&(data.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&[0x97; 32]);
        for block in data.chunks(BLOCK) {
            bytes.extend_from_slice(&Sha256::digest(block));
        }
        let pin = format!("{} {:x}", data.len(), Sha256::digest(&bytes));
        bytes.extend_from_slice(&data);
        (bytes, pin)
    }

    #[test]
    fn inventory_rejects_a_mixed_profile_regardless_of_extensions() {
        let mut fs = Store::new();
        fs.insert("/app", b"ORBIMG\x03\x01".to_vec());
        fs.insert("/lib/data", b"ORBIMG\x04\x01".to_vec());
        fs.insert("/file.so", b"a text document".to_vec());
        assert_eq!(Telegram::inventory(&fs), Ok((1, 1)));
        for input in [b"ORBIMG\x04".as_slice(), b"\x7fELFrest", b"ORBIMG\x01\x01"] {
            fs.insert("/extra", input.to_vec());
            assert!(Telegram::inventory(&fs).is_err());
        }
    }

    #[test]
    fn short_bad_or_changed_catalogs_are_rejected_before_body_reads() {
        let (original, pin) = sample();
        for index in [0, 8, 16, 47, HEADER, HEADER + 63] {
            let mut data = original.clone();
            data[index] ^= 0x11;
            assert!(Telegram::begin(Arc::new(data), &pin).is_err());
        }
        for n in [0, 8, HEADER, original.len() - 1] {
            assert!(Telegram::begin(Arc::new(original[..n].to_vec()), &pin).is_err());
        }
        assert!(Telegram::new(Arc::new(original)).is_err());
    }

    #[test]
    fn only_the_pinned_version_can_reuse_integrity_checks() {
        let (original, pin) = sample();
        let data = Arc::new(original.clone());
        let mut image = Telegram::begin(data.clone(), &pin).unwrap();
        assert_eq!(image.launcher_icon().map(<[u8]>::len), None);
        while !image.check_block().unwrap() {}
        assert!(image.matches(&data.clone()));
        assert!(!image.matches(&Arc::new(original)));
        assert!(image.clone().matches(&data));
    }

    #[test]
    fn final_partial_block_is_checked_before_a_tree_can_be_observed() {
        let (mut original, pin) = sample();
        let mut good = Telegram::begin(Arc::new(original.clone()), &pin).unwrap();
        assert_eq!(good.percent(), 0);
        assert_eq!(good.check_block(), Ok(false));
        assert!(good.mount().is_err());
        assert_eq!(good.check_block(), Ok(true));
        assert_eq!(good.check_block(), Ok(true));
        assert_eq!(good.percent(), 100);
        *original.last_mut().unwrap() ^= 1;
        let mut bad = Telegram::begin(Arc::new(original), &pin).unwrap();
        assert_eq!(bad.check_block(), Ok(false));
        assert!(bad.check_block().is_err());
        assert!(bad.check_block().is_err());
        assert!(!bad.complete());
        assert!(bad.percent() < 100);
        assert!(bad.mount().is_err());
    }

    #[test]
    #[ignore = "requires ORBITA_TELEGRAM_READY, the exact optional desktop image"]
    fn original_telegram_binary_and_libraries_are_views_of_the_verified_volume() {
        use std::io::Read;

        let path = std::env::var_os("ORBITA_TELEGRAM_READY").unwrap();
        let mut file = std::fs::File::open(path).unwrap();
        let len = file.metadata().unwrap().len();
        assert_eq!(Telegram::volume_len(), Ok(len));
        let mut reader = TelegramReader::new();
        let mut reads = 0;
        let mut image = loop {
            let left = (len - reader.bytes_read()) as usize;
            let next = reader.push(|out| {
                reads += 1;
                assert!(out.len().is_multiple_of(512) && (512..=65_536).contains(&out.len()));
                let count = left.min(out.len());
                file.read_exact(&mut out[..count]).unwrap();
                out[count..].fill(0xa5);
                Ok(())
            });
            if let Some(image) = next.unwrap() {
                break image;
            }
        };
        assert_eq!(reader.bytes_read(), len);
        std::println!("desktop volume_bytes={len} reads={reads}");
        let volume = image.volume.clone();
        assert!(Telegram::new(volume.clone()).unwrap().matches(&volume));
        assert!(!image.complete());
        assert_eq!(image.launcher_icon().map(<[u8]>::len), Some(21_447));
        let mut blocks = 1;
        while !image.check_block().unwrap() {
            blocks += 1;
        }
        let now = std::time::Instant::now();
        let mut fs = image.mount().unwrap();
        let indexed = now.elapsed();
        assert_eq!(image.launcher_icon(), image.icon(&fs));
        let (programs, libraries) = Telegram::inventory(&fs).unwrap();
        assert_eq!((programs, libraries), (4, 384));
        std::println!("desktop programs={programs} libraries={libraries} source_files=0");
        for file in fs
            .files
            .values()
            .filter(|file| file.starts_with(b"ORBIMG\x04\x01"))
        {
            crate::image::validate_library(file).unwrap();
        }
        let exe = fs.file(COMMAND).unwrap();
        for name in [
            COMMAND,
            "/Telegram/Updater",
            "/Telegram/TelegramHelpers/TelegramWidgetHelper",
            "/lib64/ld-linux-x86-64.so.2",
        ] {
            let code = fs.file(name).unwrap();
            assert!(code.starts_with(b"ORBIMG\x03\x01"));
            crate::image::Image::parse(&code).unwrap();
            std::println!("ORBIMG version=3 path={name} bytes={}", code.len());
        }
        let layout = crate::image::Image::parse(&exe).unwrap();
        let ld = fs.file(&layout.interpreter.unwrap()).unwrap();
        crate::image::Image::parse(&ld).unwrap();
        let range = volume.as_ptr_range();
        let mut shared = 0;
        for file in fs.files.values() {
            if range.contains(&file.as_ptr()) {
                shared += file.len();
            }
        }
        std::println!(
            "checked_blocks={blocks} entries={} index_ms={} shared_bytes={shared}",
            fs.files.len(),
            indexed.as_millis()
        );
        std::println!(
            "program={} loader={} icon={:?}",
            exe.len(),
            ld.len(),
            image.icon(&fs).map(<[u8]>::len)
        );
        assert!(range.contains(&exe.as_ptr()));
        assert!(range.contains(&ld.as_ptr()));
        assert!(shared > 300 << 20);
        assert_eq!(image.icon(&fs).unwrap().len(), 21_447);
        fs.insert(COMMAND, Vec::new());
        assert!(image.icon(&fs).is_none());
        assert_eq!(exe.len(), 279_234_536);
    }
}
