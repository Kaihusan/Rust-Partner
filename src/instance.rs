//! Cross-platform single-instance guard backed by an exclusive file lock.
//!
//! The guard file is not deleted on exit: the operating system releases the
//! lock when the process dies, and leaving the empty file behind avoids a race
//! between a second instance opening it and the first instance removing it.

use std::fs::{self, File, OpenOptions};
use std::path::Path;

use anyhow::{Context, Result};
use fs2::FileExt;

pub struct InstanceGuard {
    _file: File,
}

impl InstanceGuard {
    /// Acquire the lock, or return `None` when another instance already owns it.
    pub fn acquire(path: &Path) -> Result<Option<Self>> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("create instance dir {}", parent.display()))?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .with_context(|| format!("open instance lock {}", path.display()))?;
        match file.try_lock_exclusive() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(err) => {
                tracing::debug!(%err, path = %path.display(), "instance lock is held");
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_a_second_instance() {
        let dir = std::env::temp_dir().join(format!("rustpartner-instance-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("instance.lock");

        let first = InstanceGuard::acquire(&path).expect("first acquire");
        assert!(first.is_some());
        let second = InstanceGuard::acquire(&path).expect("second acquire");
        assert!(second.is_none());

        drop(first);
        let again = InstanceGuard::acquire(&path).expect("reacquire");
        assert!(again.is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
