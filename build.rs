// The Windows exe's icon and version info: assets/icon.ico (made by assets/src/icon.py) compiled with the Windows SDK's
// rc.exe into a .res the linker takes. No icon file, or no rc.exe (a build without the SDK), builds without them.
use std::{env, fs, path::PathBuf};

fn main() {
    resource("assets/icon.ico", "vicerpf", "vicerpf", &env::var("CARGO_PKG_VERSION").unwrap());
}

/// Gives <exe>.exe the icon and its version info (app/build.rs calls this too).
pub fn resource(ico: &str, exe: &str, what: &str, v: &str) {
    println!("cargo:rerun-if-changed={ico}");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") || !PathBuf::from(ico).exists() {
        return;
    }
    let Some(rc) = rc_exe() else {
        println!("cargo:warning=rc.exe (Windows SDK) not found: {exe}.exe is built without its icon");
        return;
    };
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let n: Vec<&str> = v.split(['.', '-']).take(3).collect();
    let icon = fs::canonicalize(ico).unwrap();
    let script = format!(
        "1 ICON \"{}\"\n1 VERSIONINFO FILEVERSION {n0},{n1},{n2},0 PRODUCTVERSION {n0},{n1},{n2},0\n\
         BEGIN BLOCK \"StringFileInfo\" BEGIN BLOCK \"040904B0\" BEGIN\n\
         VALUE \"CompanyName\", \"Ethan Aldrich\"\nVALUE \"FileDescription\", \"{what}\"\nVALUE \"FileVersion\", \"{v}\"\n\
         VALUE \"ProductName\", \"vicerpf\"\nVALUE \"ProductVersion\", \"{v}\"\nVALUE \"OriginalFilename\", \"{exe}.exe\"\n\
         VALUE \"LegalCopyright\", \"MIT License\"\nEND END\nBLOCK \"VarFileInfo\" BEGIN VALUE \"Translation\", 0x409, 1200 END END\n",
        icon.display().to_string().trim_start_matches(r"\\?\").replace('\\', "\\\\"),
        n0 = n[0], n1 = n.get(1).unwrap_or(&"0"), n2 = n.get(2).unwrap_or(&"0"),
    );
    let (rc_file, res) = (out.join(format!("{exe}.rc")), out.join(format!("{exe}.res")));
    fs::write(&rc_file, script).unwrap();
    let ok = std::process::Command::new(rc).arg("/nologo").arg("/fo").arg(&res).arg(&rc_file).status().is_ok_and(|s| s.success());
    assert!(ok, "rc.exe failed on {}", rc_file.display());
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

/// The newest Windows 10/11 SDK's x64 rc.exe (it makes the .res for x64 and arm64 alike).
fn rc_exe() -> Option<PathBuf> {
    let kits = PathBuf::from(env::var("ProgramFiles(x86)").ok()?).join(r"Windows Kits\10\bin");
    let mut vers: Vec<PathBuf> = fs::read_dir(&kits).ok()?.flatten().map(|e| e.path().join(r"x64\rc.exe")).filter(|p| p.exists()).collect();
    vers.sort();
    vers.pop()
}
