fn main() {
    // llama-cpp-2 does not expose the raw context or a runtime thread setter.
    if std::env::var_os("CARGO_FEATURE_LLAMA").is_some()
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
    {
        println!("cargo:rustc-link-arg=-Wl,--wrap=llama_decode");
    }
}
