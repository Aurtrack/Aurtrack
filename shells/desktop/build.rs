fn main() {
    tauri_build::build();

    // `tauri-build` 仅将含 Common Controls v6 清单的 `resource.lib` 链接进二进制目标；
    // 为 MSVC 全目标补充侧载依赖清单，确保 Windows 下运行 `cargo test --lib` 也能加载 `comctl32.dll` v6。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!(
            "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
}
