//! FAT16 image *writer* — builds the `/pkg` delivery image on the host.
//!
//! `orbita-build` packs `.orbpkg` bundles into a plain FAT16 image
//! (`target/orbita-pkg.img`); QEMU exposes it as a raw disk, and the
//! kernel's read-only FAT driver (see [`crate::fat`]) mounts it as the
//! `/pkg` channel. Writer and reader live in the same crate and are
//! round-trip tested together — no vvfat quirks, deterministic layout,
//! and the same mechanism works on real hardware (a second partition).

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

const SECTOR: usize = 512;
const ROOT_ENTRIES: usize = 224;
const RESERVED_SECTORS: u64 = 1;
const FAT_COPIES: u64 = 2;

const ATTR_READ_ONLY: u8 = 0x01;
#[allow(dead_code)]
const ATTR_HIDDEN: u8 = 0x02;
const ATTR_DIRECTORY: u8 = 0x10;
const ATTR_LFN: u8 = 0x0F;

const DIR_END: u8 = 0x00;

/// One file placed into the image (under the `pkg` directory).
pub struct PkgFile<'a> {
    pub name: &'a str,
    pub data: &'a [u8],
}

/// A delivery image that borrows its payloads. Only FAT metadata and a
/// bounded set of slice descriptors need additional memory.
pub struct PackageImage<'a> {
    prefix: Vec<u8>,
    body: Vec<&'a [u8]>,
    size: usize,
}

impl PackageImage<'_> {
    /// Total byte length, including FAT and unused clusters.
    pub fn byte_len(&self) -> usize { self.size }

    /// Ordered, contiguous parts suitable for comparison or sequential output.
    pub fn parts(&self) -> impl Iterator<Item = &[u8]> + Clone {
        core::iter::once(self.prefix.as_slice()).chain(self.body.iter().copied())
    }
}

/// Build a FAT16 image containing `files` under `/pkg`.
///
/// Geometry: 512-byte sectors, 1 to 64 sectors per cluster, one reserved sector,
/// two FAT copies, 224 root entries — the classic floppy-style layout
/// scaled up, mountable by any FAT implementation.
pub fn build_pkg_image(files: &[PkgFile<'_>]) -> Vec<u8> {
    let plan = plan_pkg_image(files);
    let mut image = Vec::with_capacity(plan.byte_len());
    for part in plan.parts() { image.extend_from_slice(part); }
    image
}

/// Lay out a delivery image for streaming without allocating a second
/// buffer the size of all packages. The returned plan borrows the payloads.
pub fn plan_pkg_image<'a>(files: &[PkgFile<'a>]) -> PackageImage<'a> {
    // FAT16 needs 4085..65524 data clusters. Increase the power-of-two
    // cluster size for large optional runtimes. Leave room below the FAT16
    // reserved cluster numbers, including the two special entries.
    let directory_slots = files.iter().map(|f| directory_slots_for(f.name)).sum::<usize>() + 1;
    let mut sectors_per_cluster = 1usize;
    let (directory_clusters, data_clusters) = loop {
        let bytes = sectors_per_cluster * SECTOR;
        let directory = (directory_slots * 32).div_ceil(bytes);
        let total = files.iter().map(|f| f.data.len().div_ceil(bytes).max(1)).sum::<usize>() + directory;
        if total <= 65_000 {
            break (directory as u32, total.max(4096));
        }
        sectors_per_cluster *= 2;
        assert!(sectors_per_cluster <= 64, "delivery image exceeds FAT16 capacity");
    };
    let cluster_bytes = sectors_per_cluster * SECTOR;
    let root_sectors = (ROOT_ENTRIES * 32).div_ceil(SECTOR);
    let fat_sectors = ((data_clusters + 2) * 2).div_ceil(SECTOR) as u64;
    let total_sectors = RESERVED_SECTORS + FAT_COPIES * fat_sectors
        + root_sectors as u64 + (data_clusters * sectors_per_cluster) as u64;
    let fat_start = RESERVED_SECTORS;
    let root_start = fat_start + FAT_COPIES * fat_sectors;
    let data_start = root_start + root_sectors as u64;

    let mut image = vec![0u8; data_start as usize * SECTOR + directory_clusters as usize * cluster_bytes];

    // --- boot sector --------------------------------------------------------
    let boot = &mut image[..SECTOR];
    boot[0] = 0xEB;
    boot[1] = 0x3C;
    boot[2] = 0x90;
    boot[3..11].copy_from_slice(b"ORBITA  ");
    boot[11..13].copy_from_slice(&(SECTOR as u16).to_le_bytes());
    boot[13] = sectors_per_cluster as u8;
    boot[14..16].copy_from_slice(&(RESERVED_SECTORS as u16).to_le_bytes());
    boot[16] = FAT_COPIES as u8;
    boot[17..19].copy_from_slice(&(ROOT_ENTRIES as u16).to_le_bytes());
    boot[19..21].copy_from_slice(&0u16.to_le_bytes()); // total sectors 16 (use 32 below)
    boot[21] = 0xF8; // fixed disk
    boot[22..24].copy_from_slice(&(fat_sectors as u16).to_le_bytes());
    boot[24..26].copy_from_slice(&63u16.to_le_bytes()); // sectors per track
    boot[26..28].copy_from_slice(&255u16.to_le_bytes()); // heads
    boot[32..36].copy_from_slice(&(total_sectors as u32).to_le_bytes());
    boot[36..38].copy_from_slice(&0u16.to_le_bytes()); // FAT16: no FS-info sector
    boot[38..40].copy_from_slice(&6u16.to_le_bytes()); // FAT16 boot sector copies
    boot[510..512].copy_from_slice(&[0x55, 0xAA]);

    // --- FAT tables ---------------------------------------------------------
    // Cluster 0/1 are reserved; the contiguous /pkg directory begins at
    // cluster 2, and each file's chain starts after the whole directory.
    let mut next_cluster: u32 = 2 + directory_clusters;
    let chain_for = |clusters: u32, next: &mut u32| -> Vec<u32> {
        let chain: Vec<u32> = (*next..*next + clusters).collect();
        *next += clusters;
        chain
    };
    let pkg_dir_chain: Vec<u32> = (2..next_cluster).collect();
    let mut file_chains: Vec<(String, Vec<u32>, &[u8])> = Vec::new();
    for file in files {
        let chain = chain_for(file.data.len().div_ceil(cluster_bytes).max(1) as u32, &mut next_cluster);
        file_chains.push((String::from(file.name), chain, file.data));
    }

    let write_fat = |image: &mut [u8], lba: u64, entries: &[(u32, u16)]| {
        let base = lba as usize * SECTOR;
        for (cluster, value) in entries {
            let offset = base + *cluster as usize * 2;
            image[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
    };
    let mut entries: Vec<(u32, u16)> = vec![(0, 0xFFF8), (1, 0xFFFF)];
    for chain in core::iter::once(&pkg_dir_chain).chain(file_chains.iter().map(|(_, chain, _)| chain)) {
        for (index, cluster) in chain.iter().enumerate() {
            let next = chain.get(index + 1).copied().unwrap_or(0xFFFF) as u16;
            entries.push((*cluster, next));
        }
    }
    for copy in 0..FAT_COPIES {
        write_fat(&mut image, fat_start + copy * fat_sectors, &entries);
    }

    // --- root directory: the `pkg` directory --------------------------------
    let root = &mut image[root_start as usize * SECTOR..(root_start + root_sectors as u64) as usize * SECTOR];
    write_dir_entry(root, 0, "pkg", ATTR_DIRECTORY, 2, 0);

    // --- pkg directory entries ----------------------------------------------
    // Write the directory in its contiguous chain, including a zero end
    // marker even when the last file uses the final slot of a sector.
    let pkg_dir_lba = data_start as usize; // cluster 2 -> first data sector
    {
        let pkg_dir = &mut image[pkg_dir_lba * SECTOR..(pkg_dir_lba + directory_clusters as usize * sectors_per_cluster) * SECTOR];
        let mut dir_offset = 0usize;
        for (name, chain, data) in &file_chains {
            let size = data.len() as u32;
            let first = chain.first().copied().unwrap_or(0);
            let used = write_dir_entry(pkg_dir, dir_offset, name, ATTR_READ_ONLY, first, size);
            dir_offset += used;
        }
        pkg_dir[dir_offset * 32] = DIR_END;
    }
    // All chains were allocated in delivery order. Each needs at most one
    // cluster of padding, including the allocated cluster of an empty file.
    static ZERO: [u8; SECTOR * 64] = [0; SECTOR * 64];
    let mut body = Vec::with_capacity(files.len() * 2);
    let mut offset = image.len();
    for (_, chain, data) in file_chains {
        debug_assert_eq!(offset, data_start as usize * SECTOR + (chain[0] as usize - 2) * cluster_bytes);
        if !data.is_empty() { body.push(data); }
        let allocated = chain.len() * cluster_bytes;
        let pad = allocated - data.len();
        if pad != 0 { body.push(&ZERO[..pad]); }
        offset += allocated;
    }
    let size = total_sectors as usize * SECTOR;
    while offset < size {
        let count = (size - offset).min(ZERO.len());
        body.push(&ZERO[..count]);
        offset += count;
    }
    PackageImage { prefix: image, body, size }
}

/// LFN checksum over the 8.3 name (per FAT spec).
fn lfn_checksum(short: &[u8; 11]) -> u8 {
    let mut sum: u8 = 0;
    for byte in short {
        sum = sum.rotate_right(1).wrapping_add(*byte);
    }
    sum
}

/// Number of directory slots consumed by a name, including its short entry.
fn directory_slots_for(name: &str) -> usize {
    let short = short_name(name);
    1 + if short_is_mangled(name, &short) { name.encode_utf16().count().div_ceil(13) } else { 0 }
}

/// Write one directory entry (LFN slots + 8.3 entry) at `slot_offset`
/// entries into `dir`; returns how many 32-byte slots were used.
fn write_dir_entry(dir: &mut [u8], slot_offset: usize, name: &str, attr: u8, first_cluster: u32, size: u32) -> usize {
    let short = short_name(name);
    let needs_lfn = short_is_mangled(name, &short);
    let mut slots_used = 1usize;
    let checksum = lfn_checksum(&short);
    if needs_lfn {
        let units: Vec<u16> = name.encode_utf16().collect();
        let lfn_slots = units.len().div_ceil(13);
        slots_used += lfn_slots;
        for slot in 0..lfn_slots {
            let ordinal = (slot + 1) as u8 | if slot + 1 == lfn_slots { 0x40 } else { 0 };
            let base = (slot_offset + lfn_slots - 1 - slot) * 32;
            dir[base] = ordinal;
            dir[base + 11] = ATTR_LFN;
            dir[base + 12] = 0;
            dir[base + 13] = checksum;
            dir[base + 26] = 0;
            let mut unit_index = slot * 13;
            for range in [
                1..3, 3..5, 5..7, 7..9, 9..11, 14..16, 16..18, 18..20, 20..22, 22..24, 24..26,
                28..30, 30..32,
            ] {
                for position in range.step_by(2) {
                    let unit = if unit_index < units.len() {
                        units[unit_index]
                    } else if unit_index == units.len() {
                        0x0000
                    } else {
                        0xFFFF
                    };
                    dir[base + position..base + position + 2].copy_from_slice(&unit.to_le_bytes());
                    unit_index += 1;
                }
            }
        }
    }
    let base = (slot_offset + slots_used - 1) * 32;
    dir[base..base + 11].copy_from_slice(&short);
    dir[base + 11] = attr;
    dir[base + 20..base + 22].copy_from_slice(&((first_cluster >> 16) as u16).to_le_bytes());
    dir[base + 26..base + 28].copy_from_slice(&(first_cluster as u16).to_le_bytes());
    dir[base + 28..base + 32].copy_from_slice(&size.to_le_bytes());
    slots_used
}

/// 8.3 uppercased name with padding.
fn short_name(name: &str) -> [u8; 11] {
    let mut out = [b' '; 11];
    let (stem, ext) = match name.split_once('.') {
        Some((stem, ext)) => (stem, ext),
        None => (name, ""),
    };
    for (slot, byte) in out.iter_mut().zip(stem.to_ascii_uppercase().as_bytes()) {
        *slot = *byte;
    }
    for (slot, byte) in out[8..].iter_mut().zip(ext.to_ascii_uppercase().as_bytes()) {
        *slot = *byte;
    }
    out
}

fn short_is_mangled(name: &str, short: &[u8; 11]) -> bool {
    let rendered = String::from_utf8_lossy(short).trim_end().to_string();
    !name.eq_ignore_ascii_case(&rendered)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In-memory 512-byte sector device for round-trips.
    struct RamImage(Vec<u8>);

    impl crate::diskfs::SectorDevice for RamImage {
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
            let base = lba as usize * SECTOR;
            if base + SECTOR > self.0.len() {
                return false;
            }
            out.copy_from_slice(&self.0[base..base + SECTOR]);
            true
        }

        fn write_sector(&mut self, _lba: u32, _data: &[u8; SECTOR]) -> bool {
            false // read-only usage in tests
        }
    }

    #[test]
    fn streaming_layout_borrows_payloads_and_zero_pads_empty_and_partial_clusters() {
        let a = vec![7u8; 2049];
        let b = vec![9u8; SECTOR];
        let files = [
            PkgFile { name: "one.orbpkg", data: &a },
            PkgFile { name: "empty", data: &[] },
            PkgFile { name: "two.orbpkg", data: &b },
        ];
        let plan = plan_pkg_image(&files);
        let parts: Vec<_> = plan.parts().collect();
        assert_eq!(parts[1].as_ptr(), a.as_ptr());
        assert_eq!(parts[2], &[0; SECTOR - 1]);
        assert_eq!(parts[3], &[0; SECTOR]);
        assert_eq!(parts[4].as_ptr(), b.as_ptr());
        assert!(parts[5..].iter().all(|p| p.iter().all(|x| *x == 0)));
        assert_eq!(plan.byte_len(), parts.iter().map(|p| p.len()).sum::<usize>());
        assert_eq!(parts.concat(), build_pkg_image(&files));
        let empty = plan_pkg_image(&[]);
        assert_eq!(empty.byte_len(), empty.parts().map(<[u8]>::len).sum::<usize>());
    }

    #[test]
    fn pkg_image_round_trips_through_fat_reader() {
        let files = [
            PkgFile {
                name: "hello.orbpkg",
                data: b"orbexec-bundle-payload-hello",
            },
            PkgFile {
                name: "sysinfo.orbpkg",
                data: &[0x7Fu8, b'E', b'L', b'F', 1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            },
        ];
        let image = build_pkg_image(&files);
        let mut ram = RamImage(image);
        let mut fat = crate::fat::FatVolume::mount(&mut ram).expect("mount");
        assert_eq!(fat.kind(), crate::fat::FatKind::Fat16);

        let root_listing = fat.list_dir("/").expect("list root");
        assert!(!root_listing.is_empty(), "root listing empty");
        let _ = &root_listing;
        let listing = fat.list_dir("/pkg").expect("list /pkg");
        let names: Vec<String> = listing.iter().map(|e| e.name.clone()).collect();
        assert!(names.contains(&String::from("hello.orbpkg")), "got {names:?}");
        assert!(names.contains(&String::from("sysinfo.orbpkg")), "got {names:?}");

        let hello = fat.read_file("/pkg/hello.orbpkg").expect("read hello");
        assert_eq!(hello, b"orbexec-bundle-payload-hello");
        let sysinfo = fat.read_file("/pkg/sysinfo.orbpkg").expect("read sysinfo");
        assert_eq!(&sysinfo[..4], &[0x7F, b'E', b'L', b'F']);
    }

    #[test]
    fn package_directory_and_long_names_can_cross_cluster_boundaries() {
        let names: Vec<String> = (0..24).map(|i| alloc::format!("pkg-{i:02}-directory.orbpkg")).collect();
        let bytes: Vec<Vec<u8>> = (0..names.len()).map(|i| vec![i as u8; 3 + i * 83]).collect();
        let files: Vec<PkgFile<'_>> = names.iter().zip(&bytes)
            .map(|(name, data)| PkgFile { name, data }).collect();
        // At least one LFN group straddles the 16-slot cluster boundary.
        assert!(files.windows(2).all(|f| directory_slots_for(f[0].name) == directory_slots_for(f[1].name)));
        assert_ne!(16 % directory_slots_for(files[0].name), 0);
        let mut ram = RamImage(build_pkg_image(&files));
        let mut fat = crate::fat::FatVolume::mount(&mut ram).expect("mount");
        let listing = fat.list_dir("/pkg").unwrap();
        assert_eq!(listing.iter().map(|entry| &entry.name).collect::<Vec<_>>(), names.iter().collect::<Vec<_>>());
        for (name, expected) in names.iter().zip(&bytes) {
            assert_eq!(fat.read_file(&alloc::format!("/pkg/{name}")).unwrap(), *expected, "{name}");
        }
    }

    #[test]
    fn multi_cluster_files_round_trip() {
        let big: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        let files = [PkgFile {
            name: "big.orbpkg",
            data: &big,
        }];
        let image = build_pkg_image(&files);
        let mut ram = RamImage(image);
        let mut fat = crate::fat::FatVolume::mount(&mut ram).expect("mount");
        let read = fat.read_file("/pkg/big.orbpkg").expect("read big");
        assert_eq!(read.len(), big.len());
        assert_eq!(read, big);
    }

    #[test]
    fn reads_long_runs_in_bounded_batches_with_a_partial_tail() {
        struct Counted(RamImage, Vec<usize>);
        impl crate::diskfs::SectorDevice for Counted {
            fn read_sector(&mut self,lba:u32,out:&mut [u8;SECTOR])->bool {
                self.0.read_sector(lba,out)
            }
            fn write_sector(&mut self,_:u32,_:&[u8;SECTOR])->bool {panic!("read-only")}
            fn read_sectors(&mut self,lba:u32,out:&mut[u8])->bool{
                self.1.push(out.len());
                self.0.read_sectors(lba,out)
            }
        }
        let data:Vec<_>=(0..131_073).map(|n|(n%211) as u8).collect();
        let mut device=Counted(RamImage(build_pkg_image(&[PkgFile{name:"app.bin",data:&data}])),Vec::new());
        let mut fat=crate::fat::FatVolume::mount(&mut device).unwrap();
        assert_eq!(fat.read_file("/pkg/app.bin").unwrap(),data);
        assert_eq!(device.1,[65_536,65_536,512]);
    }

    #[test]
    fn fragmented_chain_and_incomplete_chain() {
        let data:Vec<_>=(0..1536).map(|n|(n%193) as u8).collect();
        let mut img=build_pkg_image(&[PkgFile{name:"frag.bin",data:&data}]);
        let root_sectors=(ROOT_ENTRIES*32).div_ceil(SECTOR);
        let fat_size=u16::from_le_bytes(img[22..24].try_into().unwrap()) as usize;
        let base=(1+2*fat_size+root_sectors)*SECTOR;
        // Directory = 2. Rearrange 3,4,5 as 3,5,4 and swap the data sectors.
        for (i,v) in [(3,5u16),(5,4),(4,0xffff)]{
            img[SECTOR+i*2..SECTOR+i*2+2].copy_from_slice(&v.to_le_bytes());
        }
        for i in 0..SECTOR {img.swap(base+2*SECTOR+i,base+3*SECTOR+i)}
        let mut dev=RamImage(img);
        let mut fat=crate::fat::FatVolume::mount(&mut dev).unwrap();
        assert_eq!(fat.read_file("/pkg/frag.bin").unwrap(),data);
        for v in [0xffffu16,0xfff7]{
            dev.0[SECTOR+6..SECTOR+8].copy_from_slice(&v.to_le_bytes());
            let mut fat=crate::fat::FatVolume::mount(&mut dev).unwrap();
            assert!(matches!(fat.read_file("/pkg/frag.bin"),Err(crate::fat::FatError::BadClusterChain)));
        }
    }

    #[test]
    fn fat16_large_archive_uses_multisector_clusters() {
        let mut data=vec![0x5a;33*1024*1024+1];
        data[33554432]=0x86;
        let files=[PkgFile{name:"large.tgz",data:&data},PkgFile{name:"after",data:b"trailer"}];
        let mut ram=RamImage(build_pkg_image(&files));
        assert_eq!(ram.0[13],2);
        let mut fat=crate::fat::FatVolume::mount(&mut ram).unwrap();
        assert_eq!(fat.kind(),crate::fat::FatKind::Fat16);
        assert_eq!(fat.read_file("/pkg/large.tgz").unwrap(),data);
        assert_eq!(fat.read_file("/pkg/after").unwrap(),b"trailer");
    }
}
