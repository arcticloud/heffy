//! The exe's icon and version information, for Explorer, the taskbar, Task
//! Manager and the installer (the tray icon is drawn at run time).
//!
//! Embeds the companion assets (`companions/*.json`, see
//! `companions/README.md`) and the mark for `src/companion`, and writes
//! `heffy.ico` (the Heffy mark, the paper plane of `companions/mark.json`,
//! drawn by `src/companion/raster.rs` at the sizes Windows asks for) and `heffy-app.rc` into OUT_DIR, compiles them with
//! the Windows SDK's `rc.exe` and links the `.res` into the binary. No crate:
//! the linker takes a `.res` file as an input.
//!
//! Without `rc.exe` (no Windows SDK, or a check from another OS) the build
//! goes on without the resources and says so, unless `HEFFY_REQUIRE_ICON=1`
//! (the MSI build sets it): then it fails. `RC` names the compiler to use.

use std::path::{Path, PathBuf};
use std::process::Command;

mod geom {
    #![allow(dead_code)]
    include!("src/companion/geom.rs");
}
mod raster {
    #![allow(dead_code)]
    use super::geom::*;
    include!("src/companion/raster.rs");
}

/// What an .ico holds: small sizes for lists and the tray, 256 for large icons.
const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/companion/geom.rs");
    println!("cargo:rerun-if-changed=src/companion/raster.rs");
    println!("cargo:rerun-if-changed=companions");
    println!("cargo:rerun-if-env-changed=RC");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let mark = embed_companions(&out);

    println!("cargo:rerun-if-env-changed=HEFFY_REQUIRE_ICON");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "msvc" {
        return;
    }
    // The DLLs the exe imports load from System32 only, never from the
    // folder it runs in (a portable copy in Downloads next to a planted
    // version.dll or dwmapi.dll): LOAD_LIBRARY_SEARCH_SYSTEM32. main() sets
    // the same for what loads later (SetDefaultDllDirectories).
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    let required = std::env::var("HEFFY_REQUIRE_ICON").as_deref() == Ok("1");

    std::fs::write(out.join("heffy.ico"), ico(&mark)).expect("write heffy.ico");
    std::fs::write(out.join("heffy-app.rc"), rc_script()).expect("write heffy-app.rc");

    let Some(rc) = find_rc() else {
        if required {
            panic!("HEFFY_REQUIRE_ICON=1 but rc.exe was not found: install the Windows SDK or set RC");
        }
        println!("cargo:warning=rc.exe not found: heffy.exe is built without its icon");
        return;
    };
    let res = out.join("heffy-app.res");
    let status = Command::new(&rc)
        .current_dir(&out)
        .args(["/nologo", "/fo", "heffy-app.res", "heffy-app.rc"])
        .status();
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", res.display()),
        other => {
            let why = format!("{} failed: {other:?}", rc.display());
            if required {
                panic!("{why}");
            }
            println!("cargo:warning={why}; heffy.exe is built without its icon");
        }
    }
}

/// Every `companions/<id>.json` (not the mark) as `BUILTIN`, the mark as
/// `MARK`, for `src/companion/mod.rs`: adding a companion is adding a file.
/// Returns the mark's text.
fn embed_companions(out: &Path) -> String {
    let dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR")).join("companions");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("companions folder")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json") && p.file_name().is_some_and(|n| n != "mark.json"))
        .collect();
    files.sort();
    let mut code =
        String::from("/// Built-in companion assets: (file name, JSON).\npub const BUILTIN: &[(&str, &str)] = &[\n");
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        code.push_str(&format!(
            "    ({name:?}, include_str!({:?})),\n",
            f.display().to_string()
        ));
    }
    code.push_str("];\n");
    let mark = dir.join("mark.json");
    println!("cargo:rerun-if-changed={}", mark.display());
    code.push_str(&format!(
        "/// The Heffy mark (app and tray icon).\npub const MARK: &str = include_str!({:?});\n",
        mark.display().to_string()
    ));
    std::fs::write(out.join("companions.rs"), code).expect("write companions.rs");
    std::fs::read_to_string(&mark).expect("companions/mark.json")
}

/// The mark's shapes for `px` pixels (simpler drawings for small sizes).
fn mark_paint(mark: &serde_json::Value, px: u32) -> Vec<raster::Paint> {
    let key = if px <= 24 {
        "small"
    } else if px <= 48 {
        "medium"
    } else {
        "large"
    };
    let colour = |v: &serde_json::Value| v.as_str().and_then(|c| geom::parse_colour(c).ok());
    mark[key]
        .as_array()
        .expect("mark sizes")
        .iter()
        .map(|s| raster::Paint {
            segs: geom::parse_d(s["d"].as_str().expect("d")).expect("mark path"),
            fill: colour(&s["fill"]),
            stroke: colour(&s["stroke"]).map(|c| (c, s["width"].as_f64().unwrap_or(1.0))),
        })
        .collect()
}

/// `RC`, then rc.exe on PATH, then the newest Windows 10/11 SDK's x64 one.
fn find_rc() -> Option<PathBuf> {
    if let Some(rc) = std::env::var_os("RC").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(rc);
    }
    if let Some(path) = std::env::var_os("PATH")
        && let Some(rc) = std::env::split_paths(&path)
            .map(|d| d.join("rc.exe"))
            .find(|p| p.is_file())
    {
        return Some(rc);
    }
    let base = std::env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"))
        .join(r"Windows Kits\10\bin");
    newest_sdk_rc(&base)
}

fn newest_sdk_rc(base: &Path) -> Option<PathBuf> {
    let mut found: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(base)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let version: Vec<u32> = name.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
            let rc = e.path().join("x64").join("rc.exe");
            rc.is_file().then_some((version, rc))
        })
        .collect();
    found.sort();
    found.pop().map(|(_, rc)| rc)
}

/// Icon 1 (the one Explorer shows) and the version block Task Manager and
/// the file's Properties read. Plain numbers, so no SDK header is needed.
fn rc_script() -> String {
    let v = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
    let (major, minor, patch) = (
        v("CARGO_PKG_VERSION_MAJOR"),
        v("CARGO_PKG_VERSION_MINOR"),
        v("CARGO_PKG_VERSION_PATCH"),
    );
    let version = format!("{major}.{minor}.{patch}.0");
    format!(
        "1 ICON \"heffy.ico\"\r\n\
         1 VERSIONINFO\r\n\
         FILEVERSION {major},{minor},{patch},0\r\n\
         PRODUCTVERSION {major},{minor},{patch},0\r\n\
         FILEOS 0x40004\r\n\
         FILETYPE 0x1\r\n\
         BEGIN\r\n\
         \x20 BLOCK \"StringFileInfo\"\r\n\
         \x20 BEGIN\r\n\
         \x20   BLOCK \"040904B0\"\r\n\
         \x20   BEGIN\r\n\
         \x20     VALUE \"CompanyName\", \"Heffy\"\r\n\
         \x20     VALUE \"FileDescription\", \"Heffy\"\r\n\
         \x20     VALUE \"FileVersion\", \"{version}\"\r\n\
         \x20     VALUE \"InternalName\", \"heffy\"\r\n\
         \x20     VALUE \"OriginalFilename\", \"heffy.exe\"\r\n\
         \x20     VALUE \"ProductName\", \"Heffy\"\r\n\
         \x20     VALUE \"ProductVersion\", \"{version}\"\r\n\
         \x20   END\r\n\
         \x20 END\r\n\
         \x20 BLOCK \"VarFileInfo\"\r\n\
         \x20 BEGIN\r\n\
         \x20   VALUE \"Translation\", 0x409, 1200\r\n\
         \x20 END\r\n\
         END\r\n"
    )
}

/// An .ico of 32-bit images (BGRA with alpha, bottom-up rows, an all-zero
/// AND mask), one per size in [`SIZES`].
fn ico(mark: &str) -> Vec<u8> {
    let mark: serde_json::Value = serde_json::from_str(mark).expect("companions/mark.json");
    let images: Vec<Vec<u8>> = SIZES.iter().map(|&s| dib(&mark, s)).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(SIZES.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * SIZES.len() as u32;
    for (&size, image) in SIZES.iter().zip(&images) {
        let dim = if size >= 256 { 0 } else { size as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(image.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += image.len() as u32;
    }
    for image in images {
        out.extend_from_slice(&image);
    }
    out
}

fn dib(mark: &serde_json::Value, size: u32) -> Vec<u8> {
    let px = raster::rasterize(
        &mark_paint(mark, size),
        256.0,
        256.0,
        size,
        if size > 64 { 3 } else { 6 },
    );
    let mask_row = size.div_ceil(32) * 4;
    let mut out = Vec::new();
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&(2 * size as i32).to_le_bytes()); // colour + mask
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(size * size * 4 + mask_row * size).to_le_bytes());
    out.extend_from_slice(&[0; 16]); // resolution, palette
    let row = (size * 4) as usize;
    for y in (0..size as usize).rev() {
        out.extend_from_slice(&px[y * row..(y + 1) * row]);
    }
    out.resize(out.len() + (mask_row * size) as usize, 0);
    out
}
