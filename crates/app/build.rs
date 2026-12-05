fn main() {
    // The debug UI keeps large layout trees on the stack (the main render
    // function uses most of Windows' default 1 MB reserve). A larger reserve
    // keeps opening panels such as VODs from exhausting the main thread.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/STACK:8388608");
    } else {
        println!("cargo:rustc-link-arg=-Wl,--stack,8388608");
    }

    #[cfg(windows)]
    {
        let icon_path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/spectate.ico");
        println!("cargo:rerun-if-changed={}", icon_path.display());
        let icon = icon_path.to_string_lossy();
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon(&icon);
        if let Err(err) = resource.compile() {
            panic!("could not compile the Windows icon resource: {err}");
        }
    }
}
