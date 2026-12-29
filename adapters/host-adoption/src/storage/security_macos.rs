//! Owner, group and mode of a macOS file. A file with an extended ACL is refused: the ACL is not
//! copied, so replacing the file would silently change who can reach it.
use super::{AdoptionError, failed};
use std::fs::File;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct MacSecurity {
    uid: u32,
    gid: u32,
    mode: u32,
}

/// `ACL_TYPE_EXTENDED` from `<sys/acl.h>`, the only ACL type macOS supports.
const ACL_TYPE_EXTENDED: libc::c_int = 0x0000_0100;

// `<sys/acl.h>`, part of libSystem; the `libc` crate does not declare these.
unsafe extern "C" {
    fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
    fn acl_free(object: *mut libc::c_void) -> libc::c_int;
}

impl MacSecurity {
    pub(crate) fn from_file(file: &File) -> Result<Self, AdoptionError> {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let metadata = file.metadata().map_err(|_| failed())?;
        if !metadata.is_file() {
            return Err(failed());
        }
        Self::refuse_acl(file)?;
        Ok(Self {
            uid: metadata.uid(),
            gid: metadata.gid(),
            mode: metadata.permissions().mode() & 0o7777,
        })
    }

    fn refuse_acl(file: &File) -> Result<(), AdoptionError> {
        use std::os::unix::io::AsRawFd;

        // SAFETY: the descriptor is live for the call.
        let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED) };
        if acl.is_null() {
            let error = std::io::Error::last_os_error().raw_os_error();
            // ENOENT: the file has no ACL. ENOTSUP: the filesystem has none at all.
            return if error == Some(libc::ENOENT) || error == Some(libc::ENOTSUP) {
                Ok(())
            } else {
                Err(failed())
            };
        }
        // SAFETY: `acl` came from acl_get_fd_np and is released exactly once.
        unsafe { acl_free(acl) };
        Err(failed())
    }

    pub(crate) fn apply(&self, file: &File) -> Result<(), AdoptionError> {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::io::AsRawFd;

        // SAFETY: the descriptor belongs to the live, still unpublished temporary file, and the
        // ids came from fstat on the file it replaces.
        if unsafe { libc::fchown(file.as_raw_fd(), self.uid, self.gid) } != 0 {
            return Err(failed());
        }
        file.set_permissions(std::fs::Permissions::from_mode(self.mode))
            .map_err(|_| failed())?;
        // Reads the file back, which also refuses an ACL inherited from the parent directory.
        if Self::from_file(file)? != *self {
            return Err(failed());
        }
        Ok(())
    }
}
