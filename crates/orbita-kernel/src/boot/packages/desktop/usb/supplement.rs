//! Additional, optional system files on a frozen USB boot partition.
//! Registration performs only directory checks. Admission authenticates
//! the index on the first request for an extra library.
use super::{Arc, CATALOG, FatDirEntry, FileSource, FsError, MemoryVolume, Mount, System, install_pair};
use orbita_compat::native::image::source::{EXTRA_BYTES, EXTRA_INDEX_BYTES};

const TAR: (&str, usize) = ("/system/extra.tar", EXTRA_BYTES);
const INDEX: (&str, usize) = ("/system/extra.idx", EXTRA_INDEX_BYTES);

fn locate(items: &[FatDirEntry]) -> Result<Option<(&FatDirEntry, &FatDirEntry)>, FsError> {
    let mut files = items.iter().filter(|item| {
        item.name.eq_ignore_ascii_case("extra.tar") || item.name.eq_ignore_ascii_case("extra.idx")
    });
    let Some(first) = files.next() else { return Ok(None) };
    let second = files.next().ok_or(FsError::Corrupted)?;
    let (tar, index) = if first.name.eq_ignore_ascii_case("extra.tar") {
        (first, second)
    } else {
        (second, first)
    };
    let clusters = [tar.first_cluster, index.first_cluster];
    if files.next().is_some()
        || tar.is_dir || index.is_dir
        || !tar.name.eq_ignore_ascii_case("extra.tar")
        || !index.name.eq_ignore_ascii_case("extra.idx")
        || tar.size as usize != TAR.1 || index.size as usize != INDEX.1
        || clusters[0] < 2 || clusters[1] < 2 || clusters[0] == clusters[1]
        || items.iter().filter(|f| clusters.contains(&f.first_cluster)).count() != 2
    {
        return Err(FsError::Corrupted);
    }
    Ok(Some((tar, index)))
}

pub(super) fn register(fs: &mut MemoryVolume, mount: &Mount) -> Result<Option<System>, FsError> {
    let files = mount.with_volume(|fat| fat.list_dir("/system").map_err(|_| FsError::NotFound))?;
    let Some((tar, index)) = locate(&files)? else { return Ok(None) };
    install_pair::<EXTRA_INDEX_BYTES>(fs, mount, tar, index, TAR, INDEX.0).map(Some)
}

pub(super) fn remove(fs: &mut MemoryVolume) {
    let _ = fs.remove_path(INDEX.0);
    let _ = fs.remove_path(TAR.0);
}

pub(crate) fn supplement_files(
    fs: &MemoryVolume,
) -> Result<(Arc<dyn FileSource>, Arc<dyn FileSource>), FsError> {
    CATALOG.get().and_then(|catalog| catalog.extra.as_ref())
        .ok_or(FsError::Unsupported)?.open_pair(fs, TAR, INDEX)
}

#[test]
fn only_an_absent_or_complete_distinct_pair_is_valid() {
    let file = |name: &str, size: usize, cluster| FatDirEntry {
        name: name.into(), is_dir: false, size: size as u32, first_cluster: cluster,
    };
    let base = file("desktop.tar", 4096, 2);
    let tar = file("EXTRA.TAR", EXTRA_BYTES, 3);
    let idx = file("extra.idx", EXTRA_INDEX_BYTES, 4);
    assert!(locate(core::slice::from_ref(&base)).unwrap().is_none());
    for order in [[tar.clone(), idx.clone()], [idx.clone(), tar.clone()]] {
        let (a, b) = locate(&order).unwrap().unwrap();
        assert_eq!((a.first_cluster, b.first_cluster), (3, 4));
    }
    assert!(locate(&[tar.clone(), idx.clone(), tar.clone()]).is_err());
    assert!(locate(&[idx.clone(), idx.clone()]).is_err());
    for i in 0..2 {
        for mode in 0..6 {
            let mut items = [tar.clone(), idx.clone(), base.clone()];
            match mode {
                0 => items[i].is_dir = true,
                1 => items[i].size -= 1,
                2 => items[i].first_cluster = 0,
                3 => items[i].first_cluster = base.first_cluster,
                4 => items[i].first_cluster = items[1 - i].first_cluster,
                _ => items[i].name = "other".into(),
            }
            assert!(locate(&items).is_err());
        }
    }
}
