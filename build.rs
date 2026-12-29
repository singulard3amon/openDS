fn main() {
    // Homebrew's SDL2 on macOS (the `play` build without `bundled`). Its lib folder is not on the
    // linker's default path, so without this a plain `cargo build` stops at "library 'SDL2' not
    // found" unless LIBRARY_PATH is set.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let brew = std::env::var("HOMEBREW_PREFIX").ok().map(|p| format!("{p}/lib"));
        let dirs = brew.into_iter().chain(["/opt/homebrew/lib".to_string(), "/usr/local/lib".to_string()]);
        if let Some(dir) = dirs.into_iter().find(|d| std::path::Path::new(d).join("libSDL2.dylib").exists()) {
            println!("cargo:rustc-link-search=native={dir}");
        }
    }
    // Static SDL2 on Windows needs these system libraries (not always emitted for the GNU target).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        for l in ["advapi32", "shell32", "user32", "gdi32", "winmm", "imm32", "ole32", "oleaut32", "version", "setupapi", "cfgmgr32"] {
            println!("cargo:rustc-link-lib={l}");
        }
    }
}
