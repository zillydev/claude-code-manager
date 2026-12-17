use std::{ffi::CString, fs, io, os::unix::ffi::OsStrExt, path::Path};

fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    let (a, b) = (CString::new(a.as_os_str().as_bytes())?, CString::new(b.as_os_str().as_bytes())?);
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Success consumes staged, installs it at dest and leaves any displaced bundle at old. All three paths are siblings.
pub(super) fn install(staged: &Path, dest: &Path, old: &Path) -> io::Result<()> {
    install_with(staged, dest, old, exchange)
}

fn install_with(staged: &Path, dest: &Path, old: &Path, swap: impl FnOnce(&Path, &Path) -> io::Result<()>) -> io::Result<()> {
    if staged.parent() != dest.parent()
        || old.parent() != dest.parent()
        || staged == dest
        || old == dest
        || old.try_exists()?
        || !staged.is_dir()
    {
        return Err(io::Error::other("Expected distinct sibling bundles and an unused backup path"));
    }
    if !dest.try_exists()? {
        return fs::rename(staged, dest);
    }
    // Park the incoming copy at old first. A successful exchange needs no fallible cleanup.
    fs::rename(staged, old)?;
    match swap(old, dest) {
        Ok(()) => Ok(()),
        Err(err) => {
            fs::rename(old, staged)?;
            if !matches!(err.raw_os_error(), Some(libc::ENOTSUP | libc::EINVAL)) {
                return Err(err);
            }
            fallback(staged, dest, old)
        }
    }
}

fn fallback(staged: &Path, dest: &Path, old: &Path) -> io::Result<()> {
    fs::rename(dest, old)?;
    if let Err(err) = fs::rename(staged, dest) {
        fs::rename(old, dest)?;
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_install_then_real_exchange_preserves_both_bundles() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let [stage, dest, old] = ["stage", "test.app", "old"].map(|s| tmp.path().join(s));
        fs::create_dir_all(stage.join("first"))?;
        install(&stage, &dest, &old)?;
        assert!(dest.join("first").is_dir() && !old.exists() && !stage.exists());
        fs::create_dir_all(stage.join("second"))?;
        install_with(&stage, &dest, &old, |a, b| {
            exchange(a, b).unwrap_or_else(|e| panic!("RENAME_SWAP must work in the APFS sandbox: {e}"));
            Ok(())
        })?;
        assert!(dest.join("second").is_dir() && old.join("first").is_dir() && !stage.exists());
        fs::create_dir(&stage)?;
        assert!(install(&stage, &dest, &old).is_err(), "never overwrite a backup");
        Ok(())
    }

    #[test]
    fn fallback_only_for_unsupported_exchange_and_restores_on_move_failure() -> io::Result<()> {
        for code in [libc::ENOTSUP, libc::EINVAL, libc::EACCES] {
            let tmp = tempfile::tempdir()?;
            let [stage, dest, old] = ["stage", "test.app", "old"].map(|s| tmp.path().join(s));
            fs::create_dir_all(dest.join("first"))?;
            assert!(fallback(&stage, &dest, &old).is_err());
            assert!(dest.join("first").is_dir() && !old.exists());
            fs::create_dir_all(stage.join("second"))?;
            let result = install_with(&stage, &dest, &old, |_, _| Err(io::Error::from_raw_os_error(code)));
            if code == libc::EACCES {
                assert!(result.is_err() && dest.join("first").is_dir() && stage.join("second").is_dir() && !old.exists());
            } else {
                result?;
                assert!(old.join("first").is_dir() && dest.join("second").is_dir() && !stage.exists());
            }
        }
        Ok(())
    }
}
