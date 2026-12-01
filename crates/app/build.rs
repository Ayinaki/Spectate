fn main() {
    // The debug UI keeps large layout trees on the stack (the main render
    // function uses most of Windows' default 1 MB reserve). A larger reserve
    // keeps opening panels such as VODs from exhausting the main thread.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/STACK:8388608");
    } else {
        println!("cargo:rustc-link-arg=-Wl,--stack,8388608");
    }
}
