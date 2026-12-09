//! Collision-safe atomic output staging and Recycle Bin cleanup.

use crate::converter::ConversionError;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Result of a successful file conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversionOutput {
    SingleFile(PathBuf),
    Directory { dir: PathBuf, files: Vec<PathBuf> },
}

/// Stages a single converted file next to the source file and commits atomically without overwriting.
pub struct AtomicOutputFile {
    parent_dir: PathBuf,
    stem: String,
    target_ext: String,
    temp_path: PathBuf,
    committed: bool,
}

impl AtomicOutputFile {
    /// Creates a staging temp file path `.qc-tmp-<pid>-<counter>.<target_ext>` in `src.parent()`.
    pub fn new_near(src: &Path, target_ext: &str) -> io::Result<Self> {
        let (parent_dir, stem) = parent_and_stem(src)?;
        let clean_ext = target_ext.trim().trim_start_matches('.').to_string();
        let pid = std::process::id();

        let temp_path = loop {
            let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let name = if clean_ext.is_empty() {
                format!(".qc-tmp-{pid}-{seq}")
            } else {
                format!(".qc-tmp-{pid}-{seq}.{clean_ext}")
            };
            let candidate = parent_dir.join(name);
            match std::fs::symlink_metadata(&candidate) {
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => break candidate,
                Err(e) => return Err(e),
            }
        };

        Ok(Self {
            parent_dir,
            stem,
            target_ext: clean_ext,
            temp_path,
            committed: false,
        })
    }

    /// Returns the staging file path where conversion output should be written.
    pub fn temp_path(&self) -> &Path {
        &self.temp_path
    }

    /// Commits the staged file to `<stem>.<ext>` (or `<stem> (N).<ext>` on collision).
    pub fn commit(mut self) -> io::Result<PathBuf> {
        std::fs::symlink_metadata(&self.temp_path)?;

        let mut suffix = 0usize;
        loop {
            let file_name = if suffix == 0 {
                if self.target_ext.is_empty() {
                    self.stem.clone()
                } else {
                    format!("{}.{}", self.stem, self.target_ext)
                }
            } else if self.target_ext.is_empty() {
                format!("{} ({suffix})", self.stem)
            } else {
                format!("{} ({suffix}).{}", self.stem, self.target_ext)
            };
            let candidate = self.parent_dir.join(file_name);

            match std::fs::symlink_metadata(&candidate) {
                Ok(_) => {
                    suffix += 1;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    match std::fs::hard_link(&self.temp_path, &candidate) {
                        Ok(()) => {
                            let _ = std::fs::remove_file(&self.temp_path);
                            self.committed = true;
                            return Ok(candidate);
                        }
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                            suffix += 1;
                        }
                        Err(_) => match std::fs::rename(&self.temp_path, &candidate) {
                            Ok(()) => {
                                self.committed = true;
                                return Ok(candidate);
                            }
                            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                                suffix += 1;
                            }
                            Err(e) => return Err(e),
                        },
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for AtomicOutputFile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.temp_path);
        }
    }
}

/// Stages a multi-output directory next to the source file and commits atomically without overwriting.
pub struct AtomicOutputDir {
    parent_dir: PathBuf,
    stem: String,
    dir_path: PathBuf,
    committed: bool,
}

impl AtomicOutputDir {
    /// Creates a staging temp directory `.qc-tmp-dir-<pid>-<counter>` in `src.parent()`.
    pub fn new_near(src: &Path) -> io::Result<Self> {
        let (parent_dir, stem) = parent_and_stem(src)?;
        let pid = std::process::id();

        let dir_path = loop {
            let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate = parent_dir.join(format!(".qc-tmp-dir-{pid}-{seq}"));
            match std::fs::create_dir(&candidate) {
                Ok(()) => break candidate,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };

        Ok(Self {
            parent_dir,
            stem,
            dir_path,
            committed: false,
        })
    }

    /// Returns the staging directory path where multi-page/frame files should be written.
    pub fn dir_path(&self) -> &Path {
        &self.dir_path
    }

    /// Commits the staged directory to `<stem>` (or `<stem> (N)` on collision).
    pub fn commit(mut self) -> io::Result<PathBuf> {
        let mut suffix = 0usize;
        loop {
            let dir_name = if suffix == 0 {
                self.stem.clone()
            } else {
                format!("{} ({suffix})", self.stem)
            };
            let candidate = self.parent_dir.join(dir_name);

            match std::fs::symlink_metadata(&candidate) {
                Ok(_) => {
                    suffix += 1;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    match std::fs::rename(&self.dir_path, &candidate) {
                        Ok(()) => {
                            self.committed = true;
                            return Ok(candidate);
                        }
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                            suffix += 1;
                        }
                        Err(e) => return Err(e),
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for AtomicOutputDir {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_dir_all(&self.dir_path);
        }
    }
}

/// Moves `path` to the Windows Recycle Bin instead of permanently deleting it.
pub fn move_to_recycle_bin(path: &Path) -> Result<(), ConversionError> {
    trash::delete(path).map_err(|e| ConversionError::Io(io::Error::other(e.to_string())))
}

fn parent_and_stem(src: &Path) -> io::Result<(PathBuf, String)> {
    let parent_dir = match src.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        Some(_) => PathBuf::from("."),
        None => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "source path has no parent directory",
            ));
        }
    };

    let stem = if let Some(name) = src.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".tar.gz") && name.len() > ".tar.gz".len() {
            name[..name.len() - ".tar.gz".len()].to_string()
        } else {
            src.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string()
        }
    } else {
        src.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string()
    };

    if stem.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "source path has no file stem",
        ));
    }

    Ok((parent_dir, stem))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_file_and_dir_handle_collisions_and_rollback_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("photo.jpg");
        std::fs::write(&src, b"orig").unwrap();
        std::fs::write(dir.path().join("photo.png"), b"existing").unwrap();

        let temp_copy;
        {
            let staged = AtomicOutputFile::new_near(&src, "png").unwrap();
            temp_copy = staged.temp_path().to_path_buf();
            std::fs::write(&temp_copy, b"partial").unwrap();
        }
        assert!(!temp_copy.exists());
        assert_eq!(
            std::fs::read(dir.path().join("photo.png")).unwrap(),
            b"existing"
        );

        let staged = AtomicOutputFile::new_near(&src, "png").unwrap();
        std::fs::write(staged.temp_path(), b"new").unwrap();
        let final_path = staged.commit().unwrap();
        assert_eq!(final_path.file_name().unwrap(), "photo (1).png");

        let staged2 = AtomicOutputFile::new_near(&src, "png").unwrap();
        std::fs::write(staged2.temp_path(), b"third").unwrap();
        let final_path2 = staged2.commit().unwrap();
        assert_eq!(final_path2.file_name().unwrap(), "photo (2).png");

        let tar_gz = dir.path().join("archive.tar.gz");
        std::fs::write(&tar_gz, b"gz").unwrap();
        let staged_zip = AtomicOutputFile::new_near(&tar_gz, "zip").unwrap();
        std::fs::write(staged_zip.temp_path(), b"zip").unwrap();
        let zip_path = staged_zip.commit().unwrap();
        assert_eq!(zip_path.file_name().unwrap(), "archive.zip");

        std::fs::create_dir(dir.path().join("photo")).unwrap();
        let dropped_dir_path;
        {
            let dropped = AtomicOutputDir::new_near(&src).unwrap();
            dropped_dir_path = dropped.dir_path().to_path_buf();
            std::fs::write(dropped_dir_path.join("page-001.png"), b"tmp").unwrap();
        }
        assert!(!dropped_dir_path.exists());

        let staged_dir = AtomicOutputDir::new_near(&src).unwrap();
        std::fs::write(staged_dir.dir_path().join("page-001.png"), b"p1").unwrap();
        let final_dir = staged_dir.commit().unwrap();
        assert_eq!(final_dir.file_name().unwrap(), "photo (1)");
        assert!(final_dir.join("page-001.png").exists());

        let missing = dir.path().join("does_not_exist.txt");
        assert!(matches!(
            move_to_recycle_bin(&missing),
            Err(ConversionError::Io(_))
        ));

        let unwritten = AtomicOutputFile::new_near(&src, "webp").unwrap();
        assert!(unwritten.commit().is_err());
    }

    #[test]
    fn atomic_file_new_near_propagates_invalid_target_ext_error() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("photo.jpg");
        std::fs::write(&src, b"orig").unwrap();

        let err = AtomicOutputFile::new_near(&src, "png?").err().unwrap();
        assert_ne!(err.kind(), io::ErrorKind::NotFound);
    }
}
