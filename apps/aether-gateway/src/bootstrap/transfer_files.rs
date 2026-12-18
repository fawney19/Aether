use aether_data_runtime::lifecycle::export::MAX_JSONL_INPUT_BYTES;
use std::io::Read;
#[cfg(unix)]
use std::io::Write;
use std::path::Path;
use std::{fs, io};

pub(super) fn write_atomic_private_export(
    path: &Path,
    bytes: &[u8],
    overwrite: bool,
) -> io::Result<()> {
    #[cfg(not(unix))]
    {
        let _ = (path, bytes, overwrite);
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "private atomic database exports currently require Unix filesystem checks",
        ));
    }

    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::PermissionsExt;

        let file_name = path.file_name().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "export path must name a file")
        })?;
        let input_parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let parent = open_private_export_directory(input_parent)?;
        let output_name = CString::new(file_name.as_bytes()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "export path must not contain an embedded NUL byte",
            )
        })?;

        // Check the target through the already-open parent directory. The
        // later renameat/linkat calls use that same descriptor, so replacing a
        // writable ancestor cannot redirect the export to another directory.
        if let Some(stat) = private_export_stat_at(&parent, &output_name)? {
            let effective_uid = unsafe { libc::geteuid() };
            if stat.st_mode & libc::S_IFMT != libc::S_IFREG
                || stat.st_uid != effective_uid
                || stat.st_nlink != 1
            {
                return Err(io::Error::other(
                    "export output must be a regular, single-link file owned by the current user",
                ));
            }
            if !overwrite {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "export output already exists; pass --overwrite to replace it",
                ));
            }
        }

        let temporary_name = CString::new(format!(
            ".aether-data-export-{}-{}.tmp",
            std::process::id(),
            uuid::Uuid::new_v4()
        ))
        .expect("generated temporary export name cannot contain NUL");
        // O_EXCL + O_NOFOLLOW makes creation of the temporary file independent
        // of any attacker-controlled directory entry with the same name.
        let descriptor = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                temporary_name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                0o600,
            )
        };
        if descriptor < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut file = unsafe { fs::File::from_raw_fd(descriptor) };
        let result = (|| -> io::Result<()> {
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);

            if overwrite {
                // renameat replaces the directory entry and never dereferences
                // a destination symlink. No attacker-selected file is opened
                // or truncated even if the target changed after the check.
                private_export_rename_at(&parent, &temporary_name, &output_name)?;
            } else {
                private_export_link_at(&parent, &temporary_name, &output_name).map_err(
                    |error| {
                        if error.kind() == io::ErrorKind::AlreadyExists {
                            io::Error::new(
                                io::ErrorKind::AlreadyExists,
                                "export output already exists; pass --overwrite to replace it",
                            )
                        } else {
                            error
                        }
                    },
                )?;
                private_export_unlink_at(&parent, &temporary_name)?;
            }
            parent.sync_all()
        })();
        if result.is_err() {
            let _ = private_export_unlink_at(&parent, &temporary_name);
        }
        result
    }
}

#[cfg(unix)]
fn open_private_export_directory(path: &Path) -> io::Result<fs::File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;

    // Walk one component at a time and retain the final descriptor. We allow
    // trusted system symlink components (for example macOS `/var`), but
    // validate the directory reached by every open before continuing. The
    // descriptor remains pinned even if the symlink is exchanged later.
    let mut directory = fs::File::open(if path.is_absolute() { "/" } else { "." })?;
    validate_private_export_directory_fd(&directory, path)?;
    for component in path.components() {
        let name = match component {
            Component::RootDir | Component::CurDir => continue,
            Component::Normal(name) => name,
            Component::ParentDir => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "export path must not contain '..' components",
                ))
            }
            Component::Prefix(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "export path uses an unsupported prefix",
                ))
            }
        };
        let name = CString::new(name.as_bytes()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "export directory path must not contain an embedded NUL byte",
            )
        })?;
        let descriptor = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_DIRECTORY,
            )
        };
        if descriptor < 0 {
            return Err(io::Error::last_os_error());
        }
        let next = unsafe { fs::File::from_raw_fd(descriptor) };
        validate_private_export_directory_fd(&next, path)?;
        directory = next;
    }
    Ok(directory)
}

#[cfg(unix)]
fn validate_private_export_directory_fd(
    directory: &fs::File,
    display_path: &Path,
) -> io::Result<()> {
    use std::mem::MaybeUninit;
    use std::os::fd::AsRawFd;

    let mut stat = MaybeUninit::<libc::stat>::uninit();
    let result = unsafe { libc::fstat(directory.as_raw_fd(), stat.as_mut_ptr()) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    let stat = unsafe { stat.assume_init() };
    let effective_uid = unsafe { libc::geteuid() };
    let mode = stat.st_mode;
    if mode & libc::S_IFMT != libc::S_IFDIR
        || (stat.st_uid != effective_uid && stat.st_uid != 0)
        || (mode & 0o022 != 0 && mode & 0o1000 == 0)
    {
        return Err(io::Error::other(format!(
            "export output directory '{}' has unsafe ownership or permissions",
            display_path.display()
        )));
    }
    Ok(())
}

#[cfg(unix)]
fn private_export_stat_at(
    parent: &fs::File,
    name: &std::ffi::CStr,
) -> io::Result<Option<libc::stat>> {
    use std::mem::MaybeUninit;
    use std::os::fd::AsRawFd;

    let mut stat = MaybeUninit::<libc::stat>::uninit();
    let result = unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if result == 0 {
        return Ok(Some(unsafe { stat.assume_init() }));
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::NotFound {
        Ok(None)
    } else {
        Err(error)
    }
}

#[cfg(unix)]
fn private_export_link_at(
    parent: &fs::File,
    source: &std::ffi::CStr,
    destination: &std::ffi::CStr,
) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    let result = unsafe {
        libc::linkat(
            parent.as_raw_fd(),
            source.as_ptr(),
            parent.as_raw_fd(),
            destination.as_ptr(),
            0,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(unix)]
fn private_export_rename_at(
    parent: &fs::File,
    source: &std::ffi::CStr,
    destination: &std::ffi::CStr,
) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    let result = unsafe {
        libc::renameat(
            parent.as_raw_fd(),
            source.as_ptr(),
            parent.as_raw_fd(),
            destination.as_ptr(),
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(unix)]
fn private_export_unlink_at(parent: &fs::File, name: &std::ffi::CStr) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    let result = unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), 0) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Read a CLI JSONL import through a descriptor that cannot be redirected by a
/// later path replacement. The parser itself also enforces these limits, but
/// bounding the file read first prevents an oversized input from being held in
/// memory before validation starts.
pub(super) fn read_data_import_input(path: &Path) -> io::Result<String> {
    read_data_import_input_with_limit(path, MAX_JSONL_INPUT_BYTES)
}

pub(super) fn read_data_import_input_with_limit(path: &Path, limit: usize) -> io::Result<String> {
    let mut file = open_data_import_file(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "data import input '{}' must be a regular file",
                path.display()
            ),
        ));
    }

    let limit_u64 = u64::try_from(limit).unwrap_or(u64::MAX);
    if metadata.len() > limit_u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "data import input '{}' exceeds the {} byte limit",
                path.display(),
                limit
            ),
        ));
    }

    // A file can grow after metadata() returns. Reading one extra byte catches
    // that race without allowing the input buffer to exceed the configured
    // parser budget.
    let read_limit = limit.saturating_add(1);
    // Do not reserve the whole metadata length: sparse or concurrently grown
    // files can advertise a huge size while containing little data, and a
    // single capacity reservation would otherwise become a local DoS vector.
    const MAX_INITIAL_IMPORT_READ_CAPACITY: usize = 8 * 1024 * 1024;
    let initial_capacity = usize::try_from(metadata.len())
        .unwrap_or(limit)
        .min(limit)
        .min(MAX_INITIAL_IMPORT_READ_CAPACITY);
    let mut bytes = Vec::with_capacity(initial_capacity.min(read_limit));
    // Read in fixed-size chunks instead of `read_to_end`: the latter may use a
    // file's attacker-controlled size hint to reserve a large buffer before
    // the limit check runs. Reserve only the exact next chunk so capacity
    // stays close to the configured `limit + 1` budget.
    let mut chunk = [0_u8; 32 * 1024];
    while bytes.len() < read_limit {
        let remaining = read_limit - bytes.len();
        let chunk_len = remaining.min(chunk.len());
        let read = file.read(&mut chunk[..chunk_len])?;
        if read == 0 {
            break;
        }
        bytes.try_reserve_exact(read).map_err(|error| {
            io::Error::other(format!(
                "data import input buffer allocation failed: {error}"
            ))
        })?;
        bytes.extend_from_slice(&chunk[..read]);
    }
    if bytes.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "data import input '{}' exceeds the {} byte limit",
                path.display(),
                limit
            ),
        ));
    }

    String::from_utf8(bytes).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "data import input '{}' is not valid UTF-8: {error}",
                path.display()
            ),
        )
    })
}

#[cfg(unix)]
pub(super) fn open_data_import_file(path: &Path) -> io::Result<fs::File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let file_name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "data import input path must name a file",
        )
    })?;
    let input_parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    // Keep the directory descriptor alive through openat. This prevents a
    // concurrent rename of an ancestor from changing which directory is used.
    let parent = open_private_export_directory(input_parent)?;
    let file_name = CString::new(file_name.as_bytes()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "data import input path must not contain an embedded NUL byte",
        )
    })?;

    // O_NONBLOCK is important even though imports require regular files:
    // opening a FIFO without it can block before fstat has a chance to reject
    // the special file. O_NOFOLLOW makes the final path component race-free.
    let descriptor = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            file_name.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        )
    };
    if descriptor < 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ELOOP) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "data import input '{}' must not be a symbolic link",
                    path.display()
                ),
            ));
        }
        return Err(error);
    }

    // SAFETY: openat returned a new descriptor owned by this function; no
    // other owner exists and File closes it on every return path.
    Ok(unsafe { fs::File::from_raw_fd(descriptor) })
}

#[cfg(not(unix))]
pub(super) fn open_data_import_file(path: &Path) -> io::Result<fs::File> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "data import input '{}' must not be a symbolic link",
                path.display()
            ),
        ));
    }
    fs::OpenOptions::new().read(true).open(path)
}
