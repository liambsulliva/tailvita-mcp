//! Whether VitaCompanion's two plugins are on the card and loaded by the
//! taiHEN config. Reads `ur0:tai` and `ux0:tai`, and writes to neither.

use std::io;
use std::path::Path;

const KERNEL: &str = "vitacompanion_kernel.skprx";
const USER: &str = "vitacompanion.suprx";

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
}
