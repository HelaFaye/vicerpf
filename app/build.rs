// The app has the version of the vicerpf it is built with (../Cargo.toml), so a release has one number to raise, and the same icon.
#[path = "../build.rs"]
#[allow(dead_code)]
mod vicerpf;

fn main() {
    println!("cargo:rerun-if-changed=../Cargo.toml");
    println!("cargo:rerun-if-changed=../build.rs");
    let manifest = std::fs::read_to_string("../Cargo.toml").unwrap();
    let version = manifest.lines().find_map(|l| l.strip_prefix("version = \"")?.split('"').next()).expect("no version in ../Cargo.toml");
    println!("cargo:rustc-env=VICERPF_VERSION={version}");
    vicerpf::resource("../assets/icon.ico", "vicerpf-app", "vicerpf's window", version);
}
