//! Host-side packaging steps of the Tailnet Daemon (see ../build.sh).
//!
//! `vpk-tool sfo` writes the two SFO files of a background-app package:
//! param.sfo for the launcher bubble and param2.sfo for the service.
//!
//! The key sets, value types and field sizes below are the ones a working
//! background-app package uses. tailscale-vita's M21 spike found that SFOs
//! made with vita-mksfoex (more keys, an empty CONTENT_ID) install and
//! register but the service then fails to start, so the layout is fixed here
//! and only the identity values are passed in.
//!
//! CONTENT_ID is HB0000-<TITLE_ID>_00-<TAIL>, with one 16-character TAIL for
//! both halves. The service's INSTALL_DIR_ADDCONT and INSTALL_DIR_SAVEDATA
//! name the launcher's TITLE_ID.
//!
//! `vpk-tool check-budget` confirms that vita-make-fself wrote the memory
//! budget into the service SELF's control info 6.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;

const TEXT: u16 = 0x0204;
const NUMBER: u16 = 0x0404;

enum Value {
    Text(&'static str),
    Number(u32),
    /// Filled in from the command line.
    Given,
}
use Value::{Given, Number, Text};

type Layout = [(&'static str, u16, u32, Value)];

const LAUNCHER: &Layout = &[
    ("APP_VER", TEXT, 8, Given),
    ("ATTRIBUTE", NUMBER, 4, Number(0x0100_9000)),
    ("ATTRIBUTE2", NUMBER, 4, Number(0)),
    ("ATTRIBUTE_MINOR", NUMBER, 4, Number(17)),
    ("CATEGORY", TEXT, 4, Text("gdc")),
    ("CONTENT_ID", TEXT, 48, Given),
    ("GC_RO_SIZE", NUMBER, 4, Number(0)),
    ("GC_RW_SIZE", NUMBER, 4, Number(0)),
    ("PARENTAL_LEVEL", NUMBER, 4, Number(1)),
    ("PSP2_DISP_VER", TEXT, 8, Text("03.600")),
    ("PSP2_SYSTEM_VER", NUMBER, 4, Number(0x0360_0000)),
    ("REGION_DENY", NUMBER, 4, Number(0)),
    ("SAVEDATA_MAX_SIZE", NUMBER, 4, Number(1_048_576)),
    ("STITLE", TEXT, 52, Given),
    ("TITLE", TEXT, 128, Given),
    ("TITLE_ID", TEXT, 12, Given),
    ("VERSION", TEXT, 8, Text("01.00")),
];

const SERVICE: &Layout = &[
    ("APP_VER", TEXT, 8, Given),
    ("ATTRIBUTE", NUMBER, 4, Number(0x0008_1000)),
    ("ATTRIBUTE2", NUMBER, 4, Number(0)),
    ("CATEGORY", TEXT, 4, Text("gdd")),
    ("CONTENT_ID", TEXT, 48, Given),
    ("INSTALL_DIR_ADDCONT", TEXT, 12, Given),
    ("INSTALL_DIR_SAVEDATA", TEXT, 12, Given),
    ("PARENTAL_LEVEL", NUMBER, 4, Number(1)),
    ("REGION_DENY", NUMBER, 4, Number(0)),
    ("SAVEDATA_MAX_SIZE", NUMBER, 4, Number(1_048_576)),
    ("STITLE", TEXT, 52, Given),
    ("TITLE", TEXT, 128, Given),
    ("TITLE_ID", TEXT, 12, Given),
    ("VERSION", TEXT, 8, Text("01.00")),
];

fn build_sfo(layout: &Layout, given: &HashMap<&str, String>) -> Result<Vec<u8>, String> {
    let (mut keys, mut index, mut data) = (Vec::new(), Vec::new(), Vec::new());
    for (key, kind, size, value) in layout {
        let raw = match value {
            Number(n) => n.to_le_bytes().to_vec(),
            Text(t) => [t.as_bytes(), b"\0"].concat(),
            Given => {
                let text = given.get(key).ok_or_else(|| format!("{key}: no value given"))?;
                [text.as_bytes(), b"\0"].concat()
            }
        };
        if raw.len() > *size as usize {
            return Err(format!("{key}: value does not fit in {size} bytes"));
        }
        index.extend_from_slice(&(keys.len() as u16).to_le_bytes());
        index.extend_from_slice(&kind.to_le_bytes());
        index.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        index.extend_from_slice(&size.to_le_bytes());
        index.extend_from_slice(&(data.len() as u32).to_le_bytes());
        keys.extend_from_slice(key.as_bytes());
        keys.push(0);
        data.extend_from_slice(&raw);
        data.resize(data.len() + *size as usize - raw.len(), 0);
    }
    keys.resize(keys.len().next_multiple_of(4), 0);
    let key_start = 20 + index.len() as u32;
    let mut out = Vec::new();
    for word in [0x4653_5000, 0x101, key_start, key_start + keys.len() as u32, layout.len() as u32] {
        out.extend_from_slice(&u32::to_le_bytes(word));
    }
    out.extend(index);
    out.extend(keys);
    out.extend(data);
    Ok(out)
}

fn content_id(title_id: &str, tail: &str) -> String {
    format!("HB0000-{title_id}_00-{tail}")
}

/// `--name value` pairs, after the subcommand.
fn options(args: &[String]) -> Result<HashMap<String, String>, String> {
    let mut found = HashMap::new();
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let name = flag.strip_prefix("--").ok_or_else(|| format!("unexpected argument {flag}"))?;
        let value = rest.next().ok_or_else(|| format!("{flag} needs a value"))?;
        found.insert(name.to_string(), value.clone());
    }
    Ok(found)
}

fn required<'a>(found: &'a HashMap<String, String>, name: &str) -> Result<&'a str, String> {
    found.get(name).map(String::as_str).ok_or_else(|| format!("--{name} is required"))
}

fn sfo(args: &[String]) -> Result<(), String> {
    let found = options(args)?;
    let out = PathBuf::from(required(&found, "out")?);
    let launcher_id = required(&found, "launcher-id")?;
    let launcher_title = required(&found, "launcher-title")?;
    let service_id = required(&found, "service-id")?;
    let service_title = required(&found, "service-title")?;
    let tail = required(&found, "tail")?;
    let app_ver = found.get("app-ver").map_or("01.00", String::as_str);
    if launcher_id.len() != 9 || service_id.len() != 9 {
        return Err("a TITLE_ID is 9 characters".into());
    }
    if tail.len() != 16 {
        return Err("--tail is 16 characters".into());
    }

    let launcher = HashMap::from([
        ("APP_VER", app_ver.to_string()),
        ("CONTENT_ID", content_id(launcher_id, tail)),
        ("STITLE", launcher_title.to_string()),
        ("TITLE", launcher_title.to_string()),
        ("TITLE_ID", launcher_id.to_string()),
    ]);
    let service = HashMap::from([
        ("APP_VER", app_ver.to_string()),
        ("CONTENT_ID", content_id(service_id, tail)),
        ("INSTALL_DIR_ADDCONT", launcher_id.to_string()),
        ("INSTALL_DIR_SAVEDATA", launcher_id.to_string()),
        ("STITLE", service_title.to_string()),
        ("TITLE", service_title.to_string()),
        ("TITLE_ID", service_id.to_string()),
    ]);
    let write = |name: &str, bytes: Vec<u8>| {
        let path = out.join(name);
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
    };
    write("param.sfo", build_sfo(LAUNCHER, &launcher)?)?;
    write("param2.sfo", build_sfo(SERVICE, &service)?)?;
    println!(
        "wrote {}/param.sfo ({launcher_id} \"{launcher_title}\") and param2.sfo ({service_id} \"{service_title}\")",
        out.display()
    );
    Ok(())
}

fn check_budget(args: &[String]) -> Result<(), String> {
    let [path, attribute, memsize] = args else {
        return Err("usage: vpk-tool check-budget <eboot2.bin> <ATTRIBUTE> <MEMSIZE KiB>".into());
    };
    let number = |text: &str| text.parse::<u32>().map_err(|_| format!("not a number: {text}"));
    let (attribute, memsize) = (number(attribute)?, number(memsize)?);
    let data = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let needle: Vec<u8> = [1, attribute, 0, memsize].iter().flat_map(|w| w.to_le_bytes()).collect();
    let at = data
        .windows(needle.len())
        .position(|window| window == needle)
        .ok_or_else(|| format!("{path}: control info 6 lacks ATTRIBUTE={attribute} MEMSIZE={memsize} KiB"))?;
    println!("    ATTRIBUTE={attribute} MEMSIZE={memsize} KiB at {at:#x}");
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args.first().map(String::as_str) {
        Some("sfo") => sfo(&args[1..]),
        Some("check-budget") => check_budget(&args[1..]),
        _ => Err("usage: vpk-tool sfo --out DIR --launcher-id ID --launcher-title TITLE \
                  --service-id ID --service-title TITLE --tail TAIL [--app-ver VER]\n       \
                  vpk-tool check-budget <eboot2.bin> <ATTRIBUTE> <MEMSIZE KiB>"
            .into()),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("vpk-tool: {message}");
            ExitCode::FAILURE
        }
    }
}
