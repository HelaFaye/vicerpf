//! Temporary folders: a new one each time, with a name nobody can know beforehand, gone when dropped.

use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

/// A folder of our own under the system's temp folder.
pub struct Temp(PathBuf);

impl std::ops::Deref for Temp {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Temp {
    /// Its path, for a caller that removes it itself or leaves it there.
    pub fn keep(self) -> PathBuf {
        std::mem::take(&mut std::mem::ManuallyDrop::new(self).0)
    }
}

/// A new empty folder `vicerpf-<tag>-<process>-<random>`.
pub fn folder(tag: &str) -> std::io::Result<Temp> {
    first_new((0..100).map(|_| {
        let r = std::collections::hash_map::RandomState::new().build_hasher().finish();
        std::env::temp_dir().join(format!("vicerpf-{tag}-{}-{r:016x}", std::process::id()))
    }))
}

/// The first of `names` that is not there yet, made. One that is there is never used or changed.
fn first_new(names: impl Iterator<Item = PathBuf>) -> std::io::Result<Temp> {
    #[allow(unused_mut)]
    let mut make = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    for p in names {
        match make.create(&p) {
            Ok(()) => return Ok(Temp(p)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(std::io::Error::new(e.kind(), format!("making {}: {e}", p.display()))),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free name for a temporary folder"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_temp_folder_is_always_new() {
        let (a, b) = (folder("t").unwrap(), folder("t").unwrap());
        assert_ne!(*a, *b);
        std::fs::write(a.join("mine.txt"), b"mine").unwrap();
        let c = first_new([a.to_path_buf(), b.join("new")].into_iter()).unwrap();
        assert_eq!(*c, b.join("new"));
        assert_eq!(std::fs::read(a.join("mine.txt")).unwrap(), b"mine");
        assert!(first_new([a.to_path_buf()].into_iter()).is_err());
        assert!(first_new([a.join("no/such")].into_iter()).is_err());
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&a.metadata().unwrap().permissions()) & 0o777, 0o700);
        let at = a.to_path_buf();
        drop(a);
        assert!(!at.exists());
        let kept = b.keep();
        assert!(kept.is_dir());
        std::fs::remove_dir_all(kept).unwrap();
    }
}
