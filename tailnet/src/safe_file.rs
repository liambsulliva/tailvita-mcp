//! Backups and replacements for the few files a Vita needs to start.
//!
//! `vita_fs::rename` removes its target first, so a file is missing for a
//! moment while it is replaced. The complete new copy waits beside it as
//! `<name>.new`, and [`recover`] puts that in place after a power loss.

use std::io;
use std::path::{Path, PathBuf};

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

fn fail(what: &str, path: &Path, e: io::Error) -> io::Error {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    io::Error::new(e.kind(), format!("couldn't {what} {name}: {e}"))
}

/// The number of the newest backup of `path`: 1 is `<name>.bak`, 2 is
/// `<name>.bak2`, and 0 means there is none.
fn newest_backup(path: &Path) -> io::Result<u32> {
    let prefix = format!("{}.bak", path.file_name().unwrap_or_default().to_string_lossy()).to_ascii_lowercase();
    let number = |name: String| match name.to_ascii_lowercase().strip_prefix(&prefix)? {
        "" => Some(1),
        n if n.bytes().all(|b| b.is_ascii_digit()) => n.parse().ok(),
        _ => None,
    };
    let list = vita_fs::read_dir(path.parent().unwrap_or(Path::new("")))?;
    Ok(list.into_iter().filter_map(|e| number(e.name)).max().unwrap_or(0))
}

fn backup_path(path: &Path, number: u32) -> PathBuf {
    beside(path, &if number == 1 { ".bak".to_string() } else { format!(".bak{number}") })
}

/// Saves `content` as the next backup of `path`. It never replaces a backup,
/// and saves nothing when the newest one holds the same bytes.
pub fn back_up(path: &Path, content: &[u8]) -> io::Result<()> {
    let newest = newest_backup(path).map_err(|e| fail("back up", path, e))?;
    if newest > 0 && vita_fs::read(&backup_path(path, newest)).is_ok_and(|b| b == content) {
        return Ok(());
    }
    let tmp = beside(path, ".bak.tmp");
    write_checked(&tmp, content)
        .and_then(|()| vita_fs::rename(&tmp, &backup_path(path, newest + 1)))
        .map_err(|e| {
            let _ = vita_fs::remove_file(&tmp);
            fail("back up", path, e)
        })
}

fn write_checked(path: &Path, content: &[u8]) -> io::Result<()> {
    vita_fs::write(path, content)?;
    if vita_fs::read(path)? != content {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the card gave back different bytes"));
    }
    Ok(())
}

/// Replaces `path` with `content`. The old file stays until a complete copy
/// of the new one is on the card.
pub fn replace(path: &Path, content: &[u8]) -> io::Result<()> {
    let (tmp, new) = (beside(path, ".tmp"), beside(path, ".new"));
    if let Err(e) = write_checked(&tmp, content).and_then(|()| vita_fs::rename(&tmp, &new)) {
        let _ = vita_fs::remove_file(&tmp);
        return Err(fail("write", path, e));
    }
    if let Err(e) = vita_fs::rename(&new, path) {
        // the old file may be gone already, so don't leave the name empty
        let is_gone = vita_fs::read(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
        if !is_gone {
            let _ = vita_fs::remove_file(&new);
            return Err(fail("replace", path, e));
        }
        write_checked(path, content).map_err(|e| fail("replace", path, e))?;
        let _ = vita_fs::remove_file(&new);
    }
    Ok(())
}

/// Finishes a [`replace`] that a power loss cut short, and clears a `.new`
/// that is no longer needed.
pub fn recover(path: &Path) -> io::Result<()> {
    let new = beside(path, ".new");
    match vita_fs::read(path) {
        Ok(_) => {
            let _ = vita_fs::remove_file(&new);
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => match vita_fs::read(&new) {
            Ok(_) => vita_fs::rename(&new, path).map_err(|e| fail("recover", path, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(fail("recover", path, e)),
        },
        Err(e) => Err(fail("read", path, e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tailnet-safe-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_backup_is_never_replaced() {
        let dir = folder("bak");
        let file = dir.join("a.txt");
        for content in ["one", "one", "two", "one"] {
            back_up(&file, content.as_bytes()).unwrap();
        }
        assert_eq!(names(&dir), ["a.txt.bak", "a.txt.bak2", "a.txt.bak3"]);
        let read = |n: &str| fs::read_to_string(dir.join(n)).unwrap();
        assert_eq!([read("a.txt.bak"), read("a.txt.bak2"), read("a.txt.bak3")], ["one", "two", "one"]);
        // the newest keeps the highest number when an older one was deleted
        fs::remove_file(dir.join("a.txt.bak")).unwrap();
        back_up(&file, b"three").unwrap();
        assert_eq!(names(&dir), ["a.txt.bak2", "a.txt.bak3", "a.txt.bak4"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_write_leaves_the_old_file() {
        for blocked in [".tmp", ".new"] {
            let dir = folder(&format!("fail{blocked}"));
            let file = dir.join("a.txt");
            fs::write(&file, "old").unwrap();
            fs::create_dir(beside(&file, blocked)).unwrap();
            assert!(replace(&file, b"new").is_err(), "{blocked}");
            assert_eq!(fs::read(&file).unwrap(), b"old", "{blocked}");
            fs::remove_dir(beside(&file, blocked)).unwrap();
            replace(&file, b"new").unwrap();
            assert_eq!(fs::read(&file).unwrap(), b"new");
            assert_eq!(names(&dir), ["a.txt"]);
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_power_loss_at_any_point_leaves_a_whole_file() {
        let dir = folder("power");
        let file = dir.join("a.txt");
        // while the new copy is written: the old file is still there
        fs::write(&file, "old").unwrap();
        fs::write(beside(&file, ".tmp"), "ne").unwrap();
        recover(&file).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"old");
        // before the old file is removed
        fs::write(beside(&file, ".new"), "new").unwrap();
        recover(&file).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert!(!beside(&file, ".new").exists());
        // after it is removed
        fs::write(beside(&file, ".new"), "new").unwrap();
        fs::remove_file(&file).unwrap();
        recover(&file).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"new");
        // a partial copy alone is never taken for the file
        fs::remove_file(&file).unwrap();
        recover(&file).unwrap();
        assert!(!file.exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
