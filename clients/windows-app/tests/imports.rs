//! N6, S4b: heffy.exe imports no C runtime DLL (the CRT is linked in), so
//! a clean Windows has every DLL it needs in System32, and it loads the
//! DLLs it imports from System32 only. Reads the built program's PE
//! headers; runs nothing.
#![cfg(windows)]

use std::path::Path;

#[path = "../../windows/tests/common/pe.rs"]
mod pe;

#[test]
fn heffy_needs_only_system32_dlls() {
    let exe = Path::new(env!("CARGO_BIN_EXE_heffy"));
    assert_eq!(pe::dependent_load_flags(exe), Some(0x800), "{}", exe.display());
    let dlls = pe::imports(exe);
    eprintln!("heffy.exe imports {dlls:?}");
    assert!(dlls.len() > 3);
    assert_eq!(
        pe::runtime_imports(&dlls),
        Vec::<String>::new(),
        "the CRT is linked in (N6)"
    );
}
