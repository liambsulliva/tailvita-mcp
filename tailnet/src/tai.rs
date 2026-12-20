//! Reads and updates VitaCompanion's plugins and taiHEN config under `ur0:tai`
//! and `ux0:tai`.

use std::io;
use std::path::{Path, PathBuf};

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
    Checks { files: Check::from(files), config: Check::from(config.map(|c| loads_both(&String::from_utf8_lossy(&c)))) }
}

fn loads_both(config: &str) -> bool {
    let mut section = "";
    let (mut kernel, mut user) = (false, false);
    for line in config.trim_start_matches('\u{feff}').lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(name) = line.strip_prefix('*') {
            section = name.trim();
        } else if section == "KERNEL" {
            kernel |= names(line, KERNEL);
        } else if section == "main" {
            user |= names(line, USER);
        }
    }
    kernel && user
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

/// Add whichever of VitaCompanion's two lines are missing, preserving line
/// endings, comments, and the order of all other entries.
pub fn add_lines(config: &str) -> String {
    let eol = if config.contains("\r\n") { "\r\n" } else { "\n" };
    let (bom, body) = match config.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", config),
    };
    let mut lines: Vec<String> = body.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect();
    // Drop the trailing empty element produced by a final newline.
    let had_trailing_nl = body.ends_with('\n');
    if had_trailing_nl && lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }

    let (mut has_kernel, mut has_user) = (false, false);
    let mut kernel_end: Option<usize> = None;
    let mut main_end: Option<usize> = None;
    let mut section = "";

    for (idx, raw) in lines.iter().enumerate() {
        let stripped = raw.split('#').next().unwrap_or("").trim();
        if let Some(name) = stripped.strip_prefix('*') {
            section = name.trim();
            if section == "KERNEL" {
                kernel_end = Some(idx + 1);
            } else if section == "main" {
                main_end = Some(idx + 1);
            }
        } else if !stripped.is_empty() {
            if section == "KERNEL" {
                has_kernel |= names(stripped, KERNEL);
                kernel_end = Some(idx + 1);
            } else if section == "main" {
                has_user |= names(stripped, USER);
                main_end = Some(idx + 1);
            }
        }
    }

    // Insert from the higher index first so earlier indices stay valid.
    let mut insertions: Vec<(usize, String)> = Vec::new();
    let mut append_kernel = false;
    let mut append_main = false;

    if !has_kernel {
        if let Some(pos) = kernel_end {
            insertions.push((pos, KERNEL_LINE.to_string()));
        } else {
            append_kernel = true;
        }
    }
    if !has_user {
        if let Some(pos) = main_end {
            insertions.push((pos, USER_LINE.to_string()));
        } else {
            append_main = true;
        }
    }

    insertions.sort_by(|a, b| b.0.cmp(&a.0));
    for (pos, line) in insertions {
        lines.insert(pos, line);
    }
    if append_kernel {
        lines.push("*KERNEL".to_string());
        lines.push(KERNEL_LINE.to_string());
    }
    if append_main {
        lines.push("*main".to_string());
        lines.push(USER_LINE.to_string());
    }

    let mut out = String::from(bom);
    out.push_str(&lines.join(eol));
    if !lines.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Save `config.txt.bak` next to the active taiHEN config and atomically add
/// any missing VitaCompanion lines. Fails if neither config exists.
pub fn install_config(ur0: &Path, ux0: &Path) -> io::Result<()> {
    let (cfg_path, original) = active_config(ur0, ux0).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            io::Error::new(io::ErrorKind::NotFound, "taiHEN config.txt not found")
        } else {
            e
        }
    })?;
    let parent = cfg_path.parent().unwrap_or(ur0);
    let bak_tmp = parent.join("config.txt.bak.tmp");
    let bak_path = parent.join("config.txt.bak");
    if let Err(e) = vita_fs::write(&bak_tmp, &original) {
        let _ = vita_fs::remove_file(&bak_tmp);
        return Err(io::Error::new(e.kind(), format!("couldn't write config backup: {e}")));
    }
    if let Err(e) = vita_fs::rename(&bak_tmp, &bak_path) {
        let _ = vita_fs::remove_file(&bak_tmp);
        return Err(io::Error::new(e.kind(), format!("couldn't save config backup: {e}")));
    }

    let text = String::from_utf8_lossy(&original);
    let updated = add_lines(&text);
    if !loads_both(&updated) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "updated config didn't parse cleanly"));
    }

    let tmp_path = parent.join("config.txt.tmp");
    if let Err(e) = vita_fs::write(&tmp_path, updated.as_bytes()) {
        let _ = vita_fs::remove_file(&tmp_path);
        return Err(io::Error::new(e.kind(), format!("couldn't write config.txt: {e}")));
    }
    if let Err(e) = vita_fs::rename(&tmp_path, &cfg_path) {
        let _ = vita_fs::remove_file(&tmp_path);
        return Err(io::Error::new(e.kind(), format!("couldn't replace config.txt: {e}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "# comment\n*KERNEL\nur0:tai/other.skprx\nur0:tai/vitacompanion_kernel.skprx\r\n*main\r\nur0:/tai/VitaCompanion.suprx # ours\n*ALL\n";

    #[test]
    fn both_lines_count_only_under_their_own_heading() {
        assert!(loads_both(GOOD));
        assert!(!loads_both(""));
        assert!(!loads_both("ur0:tai/vitacompanion_kernel.skprx\nur0:tai/vitacompanion.suprx\n"));
        assert!(!loads_both("*KERNEL\nur0:tai/vitacompanion_kernel.skprx\nur0:tai/vitacompanion.suprx\n"));
        assert!(!loads_both("*KERNEL\n#ur0:tai/vitacompanion_kernel.skprx\n*main\nur0:tai/vitacompanion.suprx\n"));
        assert!(!loads_both("*KERNEL\nux0:tai/vitacompanion_kernel.skprx\n*main\nur0:tai/vitacompanion.suprx\n"));
        assert!(!loads_both("*KERNEL\nur0:tai/vitacompanion_kernel.skprx\n*!main\nur0:tai/vitacompanion.suprx\n"));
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
        let out = add_lines(crlf);
        assert!(loads_both(&out));
        assert_eq!(
            out,
            "# header\r\n*KERNEL\r\nur0:tai/nonpdrm.skprx\r\nur0:tai/vitacompanion_kernel.skprx\r\n*main\r\nur0:tai/henkaku.suprx\r\nur0:tai/vitacompanion.suprx\r\n*ALL\r\nur0:tai/other.suprx\r\n"
        );
        // Running again is a no-op.
        assert_eq!(add_lines(&out), out);
    }

    #[test]
    fn add_lines_appends_missing_headings_and_only_missing_entries() {
        let only_kernel = "*KERNEL\nur0:tai/vitacompanion_kernel.skprx\n";
        let out = add_lines(only_kernel);
        assert!(loads_both(&out));
        assert_eq!(out, "*KERNEL\nur0:tai/vitacompanion_kernel.skprx\n*main\nur0:tai/vitacompanion.suprx\n");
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
        assert!(loads_both(&std::fs::read_to_string(ur0.join("config.txt")).unwrap()));

        // When ux0:tai/config.txt exists, it wins over ur0.
        let orig_ux0 = "*main\nur0:tai/henkaku.suprx\n";
        std::fs::write(ux0.join("config.txt"), orig_ux0).unwrap();
        install_config(&ur0, &ux0).unwrap();
        assert_eq!(std::fs::read_to_string(ux0.join("config.txt.bak")).unwrap(), orig_ux0);
        assert!(loads_both(&std::fs::read_to_string(ux0.join("config.txt")).unwrap()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
