fn main() {
    for path in ["build.rs", "Cargo.toml", "src"] {
        println!("cargo:rerun-if-changed={path}");
    }
    println!(
        "cargo:rustc-env=RANDOM_UTILS_BUILD_DATE={}",
        chrono::Utc::now().format("%Y-%m-%d")
    );
}
