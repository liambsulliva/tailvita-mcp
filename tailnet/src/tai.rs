//! Reads and updates VitaCompanion's plugins and taiHEN config under `ur0:tai`
//! and `ux0:tai`.

use std::io;
use std::path::{Path, PathBuf};

use crate::safe_file;

pub const KERNEL: &str = "vitacompanion_kernel.skprx";
pub const USER: &str = "vitacompanion.suprx";
const KERNEL_LINE: &str = "ur0:tai/vitacompanion_kernel.skprx";
const USER_LINE: &str = "ur0:tai/vitacompanion.suprx";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Ok,
    Missing,
    /// The folder or the config couldn't be read.
    Unknown,
}

impl Check {
    pub fn name(self) -> &'static str {
        match self {
            Check::Ok => "ok",
            Check::Missing => "missing",
            Check::Unknown => "unknown",
        }
    }

    fn from(result: io::Result<bool>) -> Check {
        match result {
            Ok(true) => Check::Ok,
            Ok(false) => Check::Missing,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Check::Missing,
            Err(_) => Check::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checks {
    pub files: Check,
    pub config: Check,
}

/// `ur0` and `ux0` are the two `tai` folders.
pub fn check(ur0: &Path, ux0: &Path) -> Checks {
    let files = vita_fs::read_dir(ur0)
        .map(|list| [KERNEL, USER].iter().all(|f| list.iter().any(|e| !e.is_dir && e.name.eq_ignore_ascii_case(f))));
    // taiHEN takes the first config it finds, in this order.
    let config = match vita_fs::read(&ux0.join("config.txt")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => vita_fs::read(&ur0.join("config.txt")),
        other => other,
    };
    Checks { files: Check::from(files), config: Check::from(config.map(|c| loads_both(&c))) }
}

/// A config line's plugin path or heading, without its comment. The lossy text
/// is only for reading and never goes back to the card.
fn text(line: &[u8]) -> String {
    let line = String::from_utf8_lossy(line);
    line.trim_start_matches('\u{feff}').split('#').next().unwrap_or("").trim().to_string()
}

/// Where VitaCompanion's kernel or user plugin stands in a config.
#[derive(Default)]
struct Found {
    /// Listed at the path the installer uses.
    is_ours: bool,
    /// Lines that load it from anywhere else.
    elsewhere: Vec<usize>,
    /// The last line of its section.
    end: Option<usize>,
}

/// The kernel plugin under `*KERNEL` and the user plugin under `*main`.
fn find(lines: &[&[u8]]) -> [Found; 2] {
    let mut found = [Found::default(), Found::default()];
    let mut section = None;
    for (i, line) in lines.iter().enumerate() {
        let line = text(line);
        if let Some(name) = line.strip_prefix('*') {
            section = ["KERNEL", "main"].iter().position(|s| *s == name.trim());
        } else if line.is_empty() {
            continue;
        }
        let Some(s) = section else { continue };
        found[s].end = Some(i);
        if names(&line, [KERNEL, USER][s]) {
            found[s].is_ours = true;
        } else if line.rsplit(['/', ':']).next().is_some_and(|f| f.eq_ignore_ascii_case([KERNEL, USER][s])) {
            found[s].elsewhere.push(i);
        }
    }
    found
}

fn split(config: &[u8]) -> Vec<&[u8]> {
    config.split_inclusive(|b| *b == b'\n').collect()
}

fn loads_both(config: &[u8]) -> bool {
    find(&split(config)).iter().all(|f| f.is_ours)
}

fn names(line: &str, file: &str) -> bool {
    let line = line.to_ascii_lowercase();
    line.strip_prefix("ur0:").is_some_and(|p| p.trim_start_matches('/') == format!("tai/{file}"))
}

/// Returns the active taiHEN config (`ux0:tai/config.txt` if present, else `ur0:tai/config.txt`).
pub fn active_config(ur0: &Path, ux0: &Path) -> io::Result<(PathBuf, Vec<u8>)> {
    let ux0_cfg = ux0.join("config.txt");
    match vita_fs::read(&ux0_cfg) {
        Ok(bytes) => Ok((ux0_cfg, bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let ur0_cfg = ur0.join("config.txt");
            vita_fs::read(&ur0_cfg).map(|bytes| (ur0_cfg, bytes))
        }
        Err(e) => Err(e),
    }
}

/// Adds whichever of VitaCompanion's two lines are missing. A line that loads
/// it from another path becomes a comment, so it never loads twice. Every other
/// byte stays as it was, and a config that needs nothing comes back unchanged.
pub fn add_lines(config: &[u8]) -> Vec<u8> {
    let eol: &[u8] = if config.windows(2).any(|w| w == b"\r\n") { b"\r\n" } else { b"\n" };
    let lines = split(config);
    let found = find(&lines);
    let mut out = Vec::with_capacity(config.len() + 128);
    let add = |out: &mut Vec<u8>, line: &str| {
        if !out.is_empty() && !out.ends_with(b"\n") {
            out.extend_from_slice(eol);
        }
        out.extend_from_slice(line.as_bytes());
        out.extend_from_slice(eol);
    };
    let place = |f: &Found| f.elsewhere.first().copied().or(f.end);
    for (i, line) in lines.iter().enumerate() {
        if found.iter().any(|f| f.elsewhere.contains(&i)) {
            out.push(b'#');
        }
        out.extend_from_slice(line);
        for (f, ours) in found.iter().zip([KERNEL_LINE, USER_LINE]) {
            if !f.is_ours && place(f) == Some(i) {
                add(&mut out, ours);
            }
        }
    }
    for (f, (heading, ours)) in found.iter().zip([("*KERNEL", KERNEL_LINE), ("*main", USER_LINE)]) {
        if !f.is_ours && place(f).is_none() {
            add(&mut out, heading);
            add(&mut out, ours);
        }
    }
    out
}

/// Adds VitaCompanion's lines to the active taiHEN config, after a backup of
/// it. A config that needs no change isn't touched. Fails if neither exists.
pub fn install_config(ur0: &Path, ux0: &Path) -> io::Result<()> {
    // before the config is looked up, or a lost ux0 config would leave ur0's in its place
    safe_file::recover(&ux0.join("config.txt"))?;
    safe_file::recover(&ur0.join("config.txt"))?;
    let (path, original) = active_config(ur0, ux0).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            io::Error::new(io::ErrorKind::NotFound, "taiHEN config.txt not found")
        } else {
            e
        }
    })?;
    let updated = add_lines(&original);
    if updated == original {
        return Ok(());
    }
    if !loads_both(&updated) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "updated config didn't parse cleanly"));
    }
    safe_file::back_up(&path, &original)?;
    safe_file::replace(&path, &updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "# comment\n*KERNEL\nur0:tai/other.skprx\nur0:tai/vitacompanion_kernel.skprx\r\n*main\r\nur0:/tai/VitaCompanion.suprx # ours\n*ALL\n";

    #[test]
    fn both_lines_count_only_under_their_own_heading() {
        assert!(loads_both(GOOD.as_bytes()));
        assert!(!loads_both("".as_bytes()));
        assert!(!loads_both("ur0:tai/vitacompanion_kernel.skprx\nur0:tai/vitacompanion.suprx\n".as_bytes()));
        assert!(!loads_both("*KERNEL\nur0:tai/vitacompanion_kernel.skprx\nur0:tai/vitacompanion.suprx\n".as_bytes()));
        assert!(!loads_both("*KERNEL\n#ur0:tai/vitacompanion_kernel.skprx\n*main\nur0:tai/vitacompanion.suprx\n".as_bytes()));
        assert!(!loads_both("*KERNEL\nux0:tai/vitacompanion_kernel.skprx\n*main\nur0:tai/vitacompanion.suprx\n".as_bytes()));
        assert!(!loads_both("*KERNEL\nur0:tai/vitacompanion_kernel.skprx\n*!main\nur0:tai/vitacompanion.suprx\n".as_bytes()));
    }

    #[test]
    fn the_config_on_ux0_wins() {
        let root = std::env::temp_dir().join(format!("tailnet-tai-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (ur0, ux0) = (root.join("ur0"), root.join("ux0"));
        assert_eq!(check(&ur0, &ux0), Checks { files: Check::Missing, config: Check::Missing });
        std::fs::create_dir_all(&ur0).unwrap();
        std::fs::create_dir_all(&ux0).unwrap();
        std::fs::write(ur0.join("config.txt"), GOOD).unwrap();
        std::fs::write(ur0.join(KERNEL), b"k").unwrap();
        assert_eq!(check(&ur0, &ux0), Checks { files: Check::Missing, config: Check::Ok });
        std::fs::write(ur0.join(USER), b"u").unwrap();
        std::fs::write(ux0.join("config.txt"), "*KERNEL\n").unwrap();
        assert_eq!(check(&ur0, &ux0), Checks { files: Check::Ok, config: Check::Missing });
        // A config that can't be read isn't reported as missing.
        std::fs::remove_file(ux0.join("config.txt")).unwrap();
        std::fs::create_dir(ux0.join("config.txt")).unwrap();
        assert_eq!(check(&ur0, &ux0).config, Check::Unknown);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn add_lines_preserves_order_comments_and_eol() {
        let crlf = "# header\r\n*KERNEL\r\nur0:tai/nonpdrm.skprx\r\n*main\r\nur0:tai/henkaku.suprx\r\n*ALL\r\nur0:tai/other.suprx\r\n";
        let out = add_lines(crlf.as_bytes());
        assert!(loads_both(&out));
        assert_eq!(
            out,
            "# header\r\n*KERNEL\r\nur0:tai/nonpdrm.skprx\r\nur0:tai/vitacompanion_kernel.skprx\r\n*main\r\nur0:tai/henkaku.suprx\r\nur0:tai/vitacompanion.suprx\r\n*ALL\r\nur0:tai/other.suprx\r\n".as_bytes()
        );
        // Running again is a no-op.
        assert_eq!(add_lines(&out), out);
    }

    #[test]
    fn add_lines_appends_missing_headings_and_only_missing_entries() {
        let only_kernel = "*KERNEL\nur0:tai/vitacompanion_kernel.skprx\n";
        let out = add_lines(only_kernel.as_bytes());
        assert!(loads_both(&out));
        assert_eq!(out, "*KERNEL\nur0:tai/vitacompanion_kernel.skprx\n*main\nur0:tai/vitacompanion.suprx\n".as_bytes());
    }

    #[test]
    fn install_config_backs_up_and_edits_active_config() {
        let root = std::env::temp_dir().join(format!("tailnet-tai-inst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (ur0, ux0) = (root.join("ur0"), root.join("ux0"));
        std::fs::create_dir_all(&ur0).unwrap();
        std::fs::create_dir_all(&ux0).unwrap();
        // Fails when neither config exists.
        assert!(install_config(&ur0, &ux0).is_err());

        let orig_ur0 = "*KERNEL\nur0:tai/a.skprx\n";
        std::fs::write(ur0.join("config.txt"), orig_ur0).unwrap();
        install_config(&ur0, &ux0).unwrap();
        assert_eq!(std::fs::read_to_string(ur0.join("config.txt.bak")).unwrap(), orig_ur0);
        assert!(loads_both(&std::fs::read(ur0.join("config.txt")).unwrap()));

        // When ux0:tai/config.txt exists, it wins over ur0.
        let orig_ux0 = "*main\nur0:tai/henkaku.suprx\n";
        std::fs::write(ux0.join("config.txt"), orig_ux0).unwrap();
        install_config(&ur0, &ux0).unwrap();
        assert_eq!(std::fs::read_to_string(ux0.join("config.txt.bak")).unwrap(), orig_ux0);
        assert!(loads_both(&std::fs::read(ux0.join("config.txt")).unwrap()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_listed_elsewhere_is_commented_out() {
        let before = "*KERNEL\nux0:tai/vitacompanion_kernel.skprx\nur0:tai/a.skprx\n*main\nur0:tai/vitacompanion.suprx\nux0:/tai/VitaCompanion.suprx # old\n";
        let after = "*KERNEL\n#ux0:tai/vitacompanion_kernel.skprx\nur0:tai/vitacompanion_kernel.skprx\nur0:tai/a.skprx\n*main\nur0:tai/vitacompanion.suprx\n#ux0:/tai/VitaCompanion.suprx # old\n";
        assert_eq!(String::from_utf8(add_lines(before.as_bytes())).unwrap(), after);
        assert_eq!(add_lines(after.as_bytes()), after.as_bytes());
        // another plugin with a longer name isn't VitaCompanion
        let other = "*KERNEL\nur0:tai/vitacompanion_kernel.skprx\n*main\nur0:tai/vitacompanion.suprx\nur0:tai/my_vitacompanion.suprx\n";
        assert_eq!(add_lines(other.as_bytes()), other.as_bytes());
    }

    #[test]
    fn other_bytes_and_line_endings_stay() {
        let config = b"# caf\xe9 \xff\r\n*KERNEL\nur0:tai/\xe9.skprx\r\n\n*main\r\nur0:tai/a.suprx";
        assert_eq!(
            add_lines(config),
            b"# caf\xe9 \xff\r\n*KERNEL\nur0:tai/\xe9.skprx\r\nur0:tai/vitacompanion_kernel.skprx\r\n\n*main\r\nur0:tai/a.suprx\r\nur0:tai/vitacompanion.suprx\r\n"
        );
        assert_eq!(add_lines(b""), b"*KERNEL\nur0:tai/vitacompanion_kernel.skprx\n*main\nur0:tai/vitacompanion.suprx\n");
        let bom = "\u{feff}*KERNEL\n".as_bytes();
        assert_eq!(add_lines(bom), "\u{feff}*KERNEL\nur0:tai/vitacompanion_kernel.skprx\n*main\nur0:tai/vitacompanion.suprx\n".as_bytes());
    }

    #[test]
    fn a_lost_ux0_config_is_recovered_before_ur0_is_considered() {
        let root = std::env::temp_dir().join(format!("tailnet-tai-lost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (ur0, ux0) = (root.join("ur0"), root.join("ux0"));
        std::fs::create_dir_all(&ur0).unwrap();
        std::fs::create_dir_all(&ux0).unwrap();
        std::fs::write(ur0.join("config.txt"), "*main\n").unwrap();
        std::fs::write(ux0.join("config.txt.new"), GOOD).unwrap();
        install_config(&ur0, &ux0).unwrap();
        assert_eq!(std::fs::read_to_string(ux0.join("config.txt")).unwrap(), GOOD);
        assert_eq!(std::fs::read_to_string(ur0.join("config.txt")).unwrap(), "*main\n");
        let _ = std::fs::remove_dir_all(&root);
    }
}
