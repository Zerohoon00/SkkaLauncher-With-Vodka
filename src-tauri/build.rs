fn main() {
    // Limit static DLL imports to System32 so stray game mod proxies beside the launcher
    // (winmm.dll, dxgi.dll, d3d12.dll, version.dll, etc.) cannot crash startup (VODKA v0.8.1 parity).
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() == "windows"
        && std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default() == "msvc"
    {
        println!("cargo:rustc-link-arg-bin=slvk-launcher=/DEPENDENTLOADFLAG:0x800");
    }
    tauri_build::build()
}
