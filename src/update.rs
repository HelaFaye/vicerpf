//! `vicerpf update`: whether a newer release is out, and with your yes, its archive for this computer, checked
//! against the release's SHA256SUMS. Nothing is checked unless you run it, and nothing is replaced: you unpack
//! the archive where the old one was.

use anyhow::{bail, ensure, Context, Result};
use sha2::Digest;
use std::io::Write;
use std::path::Path;

const LATEST: &str = "https://api.github.com/repos/0x000NULL/vicerpf/releases/latest";

/// The release archives' platform part for this build (as release.yml names them).
pub fn platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "aarch64") => "windows-arm64",
        ("windows", _) => "windows-x64",
        ("macos", "aarch64") => "macos-arm64",
        ("macos", _) => "macos-x64",
        (_, "aarch64") => "linux-arm64",
        _ => "linux-x64",
    }
}

/// `a` > `b` for versions like 0.4.0 (a leading v and anything after a '-' ignored).
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> { v.trim_start_matches('v').split('-').next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    parts(a) > parts(b)
}

/// The asset of `assets` (name, size, url) for `platform`: `vicerpf-<tag>-<platform>.zip` or `.tar.gz`.
pub fn asset<'a>(assets: &'a [(String, u64, String)], tag: &str, platform: &str) -> Option<&'a (String, u64, String)> {
    assets.iter().find(|a| a.0 == format!("vicerpf-{tag}-{platform}.zip") || a.0 == format!("vicerpf-{tag}-{platform}.tar.gz"))
}

pub fn run(yes: bool, out: &Path) -> Result<()> {
    let have = env!("CARGO_PKG_VERSION");
    let body = ureq::get(LATEST).header("User-Agent", "vicerpf").call().context("asking GitHub for the latest release")?.body_mut().read_to_string()?;
    let rel: serde_json::Value = serde_json::from_str(&body)?;
    let tag = rel["tag_name"].as_str().context("the latest release has no tag")?;
    if !newer(tag, have) {
        println!("vicerpf {have} is the latest ({tag}).");
        return Ok(());
    }
    let assets: Vec<(String, u64, String)> = rel["assets"].as_array().into_iter().flatten().filter_map(|a| Some((a["name"].as_str()?.to_string(), a["size"].as_u64()?, a["browser_download_url"].as_str()?.to_string()))).collect();
    let page = rel["html_url"].as_str().unwrap_or("https://github.com/0x000NULL/vicerpf/releases/latest");
    println!("vicerpf {tag} is out; this is {have}. What changed: {page}");
    let Some((name, size, url)) = asset(&assets, tag, platform()) else {
        println!("It has no archive for {} yet: see the page.", platform());
        return Ok(());
    };
    let dest = out.join(name);
    if !yes {
        print!("Download {name} ({:.1} MB) to {}? [y/N] ", *size as f64 / 1e6, out.display());
        std::io::stdout().flush()?;
        let mut a = String::new();
        std::io::stdin().read_line(&mut a)?;
        if !a.trim().eq_ignore_ascii_case("y") {
            println!("Not downloaded.");
            return Ok(());
        }
    }
    let sums_url = asset_url(&assets, "SHA256SUMS").context("the release has no SHA256SUMS to check the archive against")?;
    let sums = ureq::get(&sums_url).call()?.body_mut().read_to_string()?;
    let want = sums.lines().find_map(|l| l.split_once(char::is_whitespace).filter(|(_, n)| n.trim().trim_start_matches('*') == name).map(|(h, _)| h.to_ascii_lowercase())).with_context(|| format!("SHA256SUMS does not list {name}"))?;
    let bytes = ureq::get(url).call()?.body_mut().with_config().limit(512 << 20).read_to_vec()?;
    let got: String = sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    ensure!(got == want, "{name}'s SHA-256 is {got}, the release says {want}: not saved");
    if dest.exists() {
        bail!("{} is there already", dest.display());
    }
    crate::put_new(&dest, &bytes, false)?;
    println!("Saved {} (SHA-256 checked). Unpack it where this vicerpf is, in its place.", dest.display());
    Ok(())
}

fn asset_url(assets: &[(String, u64, String)], name: &str) -> Option<String> {
    assets.iter().find(|a| a.0 == name).map(|a| a.2.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_release_and_its_archive_are_found() {
        assert!(newer("v0.5.0", "0.4.0") && newer("v0.4.10", "0.4.9") && !newer("v0.4.0", "0.4.0") && !newer("v0.3.9", "0.4.0"));
        assert!(newer("v1.0.0", "0.9.9-dev"));
        let assets = vec![("vicerpf-v0.5.0-linux-x64.tar.gz".to_string(), 1, "u1".to_string()), ("vicerpf-v0.5.0-windows-x64.zip".to_string(), 2, "u2".to_string())];
        assert_eq!(asset(&assets, "v0.5.0", "windows-x64").map(|a| a.1), Some(2));
        assert_eq!(asset(&assets, "v0.5.0", "linux-x64").map(|a| a.1), Some(1));
        assert!(asset(&assets, "v0.5.0", "macos-arm64").is_none());
    }
}
