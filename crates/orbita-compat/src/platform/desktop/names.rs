//! Win32 name mutations on the active Orbita volume. A request operates on
//! one entry, without creating parents or recursively deleting children.
use super::*;

const CURRENT_DIRECTORY: u32 = 16;
const NOT_EMPTY: u32 = 145;
const ALREADY_EXISTS: u32 = 183;
const NOT_DIRECTORY: u32 = 267;
const PATH_NOT_FOUND: u32 = 3;

#[derive(Clone, Copy, PartialEq)]
enum Mutation {
    CreateDirectory,
    RemoveDirectory,
    DeleteFile,
}

impl Files {
    pub(super) fn change_entry(
        &self,
        mem: &Memory,
        home: &mut DesktopFiles<'_>,
        api: Api,
        ptr: u64,
        security: u64,
    ) -> Result<u64> {
        let (action, wide) = match api {
            Api::CreateDirectoryA => (Mutation::CreateDirectory, false),
            Api::CreateDirectoryW => (Mutation::CreateDirectory, true),
            Api::RemoveDirectoryA => (Mutation::RemoveDirectory, false),
            Api::RemoveDirectoryW => (Mutation::RemoveDirectory, true),
            Api::DeleteFileA => (Mutation::DeleteFile, false),
            Api::DeleteFileW => (Mutation::DeleteFile, true),
            _ => return Err(INVALID),
        };
        let create = action == Mutation::CreateDirectory;
        let file = action == Mutation::DeleteFile;
        // SECURITY_ATTRIBUTES is unsupported. The one-argument calls may
        // leave any value in the second register.
        if ptr == 0 || (create && security != 0) {
            return Err(INVALID);
        }
        let name = text(mem, ptr, wide)?;
        if name.split(['/', '\\']).any(moves::device) {
            return Err(123);
        }
        if file && name.ends_with(['/', '\\']) {
            return Err(PATH_NOT_FOUND);
        }
        let path = self.path(home, name)?;
        if path == ROOT {
            return Err(if create { ALREADY_EXISTS } else { DENIED });
        }
        if create {
            home.mkdir(&path, 0o755).map_err(|error| match error {
                FsError::NotFound => PATH_NOT_FOUND,
                FsError::AlreadyExists => ALREADY_EXISTS,
                _ => winerror(error),
            })?;
            return Ok(1);
        }

        let access = if file {
            AccessRequest::WRITE
        } else {
            AccessRequest::NONE
        };
        let info = home.lookup(&path, access).map_err(|error| {
            // A missing leaf is ERROR_FILE_NOT_FOUND only for DeleteFile.
            if error == FsError::NotFound
                && !(file
                    && path.rsplit_once('/').is_some_and(|(parent, _)| {
                        home.lookup(parent, AccessRequest::EXECUTE)
                            .is_ok_and(|p| p.is_directory())
                    }))
            {
                return PATH_NOT_FOUND;
            }
            winerror(error)
        })?;
        if info.uid != home.login_uid() || (file && !info.is_file()) {
            return Err(DENIED);
        }
        if !file {
            if !info.is_directory() {
                return Err(NOT_DIRECTORY);
            }
            if self.cwd.as_ref() == Some(&path) {
                return Err(CURRENT_DIRECTORY);
            }
        }
        // No delete-pending state is advertised. A description held by any
        // process keeps the name busy, including FILE_SHARE_DELETE handles.
        home.remove(&path, !file).map_err(|error| match error {
            FsError::NotEmpty => NOT_EMPTY,
            _ => winerror(error),
        })?;
        Ok(1)
    }
}
