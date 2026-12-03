// Unit tests (`cargo test`) link the host's libcurl and libxml2 directly. For the static
// library these lines only matter to a Rust final link; the app links both itself.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("horizon") {
        println!("cargo:rustc-link-lib=curl");
        println!("cargo:rustc-link-lib=xml2");
    }
}
