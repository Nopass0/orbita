//! A Files menu may stay open while other tasks modify the user's home.
//! Keep only the row identity until the user confirms read/write access.
use super::{AccessRequest, DesktopFiles, Failure, InodeId, MemoryVolume, String};
use orbita_fs::DesktopGrant;

/// A literal directory selected for a single confirmation. It carries no
/// open volume, file contents, authority to use the folder or command line.
pub struct Folder {
    uid: u32,
    epoch: (usize, u64),
    home: InodeId,
    inode: InodeId,
    path: String,
}

fn directory(fs: &mut MemoryVolume, uid: u32, path: &str) -> Option<(InodeId, InodeId)> {
    if !path.starts_with("/home/user/") || path.chars().any(char::is_control) {
        return None;
    }
    let files = DesktopFiles::bind(fs, uid).ok()?;
    let home = files.lookup("/home/user", AccessRequest::EXECUTE).ok()?;
    let access = AccessRequest {
        execute: true,
        ..AccessRequest::READ_WRITE
    };
    let folder = files.lookup(path, access).ok()?;
    (folder.is_directory() && folder.uid == uid && home.inode != folder.inode)
        .then_some((home.inode, folder.inode))
}

impl Folder {
    /// Capture one existing, owner-accessible directory below the current home.
    /// No links, path expansion, creation or access to the whole login.
    pub fn capture(fs: &mut MemoryVolume, uid: u32, path: &str) -> Option<Self> {
        let (home, inode) = directory(fs, uid, path)?;
        Some(Self {
            uid,
            epoch: fs.desktop_epoch(),
            home,
            inode,
            path: path.into(),
        })
    }

    /// Confirm the original directory on the same volume and login. The
    /// returned grant rechecks traversal and identity on every scheduler turn.
    pub fn grant(self, fs: &mut MemoryVolume, uid: u32) -> Result<DesktopGrant, Failure> {
        if self.epoch != fs.desktop_epoch() || self.uid != uid {
            return Err(Failure::Changed);
        }
        let current = directory(fs, uid, &self.path).ok_or(Failure::Access)?;
        if current != (self.home, self.inode) {
            return Err(Failure::Changed);
        }
        DesktopGrant::select(fs, uid, &self.path).map_err(|_| Failure::Access)
    }
}
