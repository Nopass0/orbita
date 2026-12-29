//! A process can use its real home and its standard descriptors without
//! traversing any of the private /tmp or /proc entries.
use super::*;

// Storage already lives in one box. Keep the ready volume in that same
// allocation and preserve its original owner until the process is dropped.
#[cfg_attr(feature = "demand-private", allow(clippy::large_enum_variant))]
pub(super) enum Private {
    Ready(Tree),
    #[cfg(feature = "demand-private")]
    Pending {
        executable: String,
        image: Arc<Vec<u8>>,
    },
}

pub(super) struct Tree {
    volume: MemoryVolume,
    executable: InodeId,
}

impl Tree {
    fn build(executable: &str, image: Arc<Vec<u8>>, cwd: &str, home: Option<&str>) -> Result<Self> {
        let block_size = BlockSize(4096);
        let blocks = (image.len() as u64).div_ceil(4096) + 8192 + 16;
        let mut volume = MemoryVolume::new(
            VolumeId(1),
            block_size,
            blocks,
            FsCapabilities {
                block_size,
                features: &[],
            },
        );
        let work = (home.is_some() || !desktop::contains(cwd)).then_some(cwd);
        for dir in ["/tmp", "/proc/self", parent(executable)]
            .into_iter()
            .chain(work)
            .chain(home)
        {
            if !dir.starts_with('/') || dir.len() >= MAX_NAME {
                return Err(INVALID);
            }
            volume.create_dir_all(dir).map_err(errno)?;
        }
        volume.install_version(executable, image).map_err(errno)?;
        volume
            .set_permissions_path(executable, InodePermissions(0o555))
            .map_err(errno)?;
        let inode = volume.resolve_regular_file(executable).map_err(errno)?;
        volume
            .create_symlink_path("/proc/self/exe", executable)
            .map_err(errno)?;
        Ok(Self {
            volume,
            executable: inode,
        })
    }
}

#[cfg(feature = "demand-private")]
fn home_path(path: &str) -> bool {
    // A strict subset of valid MemoryVolume paths. Exclude normalization,
    // empty components, parent references, oversized names and aliases of
    // the two reserved roots. The /proc/self/exe symlink also fits MAX_NAME.
    let Some(rest) = path
        .strip_prefix(desktop::HOME)
        .and_then(|s| s.strip_prefix('/'))
    else {
        return false;
    };
    path.len() < MAX_NAME
        && rest.split('/').all(|name| {
            (1..=255).contains(&name.len())
                && !matches!(name, "." | "..")
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.+-".contains(&c))
        })
}

impl Private {
    pub(super) fn new(
        executable: &str,
        image: Arc<Vec<u8>>,
        cwd: &str,
        home: Option<&str>,
        #[cfg(feature = "demand-private")] uid: u32,
        #[cfg(feature = "demand-private")] gid: u32,
    ) -> Result<Self> {
        // Only the live desktop variant skips its cwd when creating this
        // tree. Its immutable image parent lies under /home/user, disjoint
        // from /tmp and /proc/self. These three directories and one file
        // always fit the exact image capacity plus the fixed private quota.
        #[cfg(feature = "demand-private")]
        if home.is_none()
            && !matches!(uid, 0 | u32::MAX)
            && uid == gid
            && (cwd == desktop::HOME || home_path(cwd))
            && home_path(executable)
        {
            return Ok(Self::Pending {
                executable: executable.into(),
                image,
            });
        }
        Tree::build(executable, image, cwd, home).map(Self::Ready)
    }

    fn tree(&mut self) -> Result<&mut Tree> {
        #[cfg(feature = "demand-private")]
        if let Self::Pending { executable, image } = self {
            // cwd was inside the live home at admission. It is never
            // installed privately, including after chdir. Never resolve the
            // executable again by path or retain a borrow of the desktop.
            let tree = Tree::build(executable, image.clone(), desktop::HOME, None)?;
            *self = Self::Ready(tree);
        }
        match self {
            Self::Ready(tree) => Ok(tree),
            #[cfg(feature = "demand-private")]
            Self::Pending { .. } => Err(IO),
        }
    }

    pub(super) fn volume(&mut self) -> Result<&mut MemoryVolume> {
        Ok(&mut self.tree()?.volume)
    }

    pub(super) fn executable(&mut self) -> Result<InodeId> {
        Ok(self.tree()?.executable)
    }

    #[cfg(feature = "console-profile")]
    pub(super) fn pending(&self) -> bool {
        match self {
            Self::Ready(_) => false,
            #[cfg(feature = "demand-private")]
            Self::Pending { .. } => true,
        }
    }
}

#[cfg(all(test, feature = "demand-private"))]
#[test]
fn failed_materialization_cannot_publish_part_of_a_tree_or_lose_the_pin() {
    let image = Arc::new(b"original".to_vec());
    // Inject a failure after the /tmp and /proc entries were created. This
    // path is ineligible for the deferred representation at admission.
    let mut private = Private::Pending {
        executable: "/home/user/../bad".into(),
        image: image.clone(),
    };
    for _ in 0..2 {
        assert!(private.volume().is_err());
        assert!(private.pending());
        assert_eq!(Arc::strong_count(&image), 2);
    }
    drop(private);
    assert_eq!(Arc::strong_count(&image), 1);
}
