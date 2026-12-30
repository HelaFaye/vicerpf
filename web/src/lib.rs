//! vicerpf in the browser (wasm32-unknown-unknown, plain C ABI: no generated glue).
//!
//! The page's worker gives the module its files: the module imports one function,
//! `env.js_read(file, offset, len, dst) -> u32` (bytes read), which the worker answers from the
//! user's own `File`s with `FileReaderSync` over `File.slice`, so only the ranges asked for are read
//! and nothing leaves the machine. File 0 is the game executable (`exe_names` says what it is called:
//! its keys and tables), the others are archives. Calls return 0 for success; results (JSON or bytes) are fetched with
//! `out_ptr` / `out_len`, errors with the same after a non-zero return.

use anyhow::{Context, Result};
use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;
use vicerpf_core::exe::Exe;
use vicerpf_core::names::Names;
use vicerpf_core::rpf::{Archive, Source};

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
extern "C" {
    fn js_read(file: u32, off: f64, len: u32, dst: *mut u8) -> u32;
}

/// For tests outside the browser: a reader standing in for `js_read`.
#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    pub static READER: RefCell<Option<Box<dyn Fn(u32, u64, &mut [u8]) -> usize>>> = RefCell::new(None);
}

fn read(file: u32, off: u64, len: usize) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    #[cfg(target_arch = "wasm32")]
    let n = unsafe { js_read(file, off as f64, len as u32, buf.as_mut_ptr()) } as usize;
    #[cfg(not(target_arch = "wasm32"))]
    let n = READER.with(|r| r.borrow().as_ref().map_or(0, |f| f(file, off, &mut buf)));
    anyhow::ensure!(n == len, "file {file}: {n} of {len} bytes at 0x{off:x}");
    Ok(buf)
}

struct JsFile(u32);

impl Source for JsFile {
    fn read_at(&self, off: u64, len: usize) -> Result<Vec<u8>> {
        read(self.0, off, len)
    }
}

// the worker calls one function at a time
unsafe impl Send for JsFile {}
unsafe impl Sync for JsFile {}

#[derive(Default)]
struct State {
    exe: Option<Exe>,
    names: Names,
    archives: Vec<Archive>,
    out: Vec<u8>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn finish(r: Result<Vec<u8>>) -> u32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        match r {
            Ok(v) => {
                s.out = v;
                0
            }
            Err(e) => {
                s.out = format!("{e:#}").into_bytes();
                1
            }
        }
    })
}

#[no_mangle]
pub extern "C" fn alloc(len: u32) -> *mut u8 {
    let mut v = vec![0u8; len as usize];
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `p` must come from `alloc(len)`.
#[no_mangle]
pub unsafe extern "C" fn dealloc(p: *mut u8, len: u32) {
    drop(Vec::from_raw_parts(p, len as usize, len as usize));
}

#[no_mangle]
pub extern "C" fn out_ptr() -> *const u8 {
    STATE.with(|s| s.borrow().out.as_ptr())
}

#[no_mangle]
pub extern "C" fn out_len() -> u32 {
    STATE.with(|s| s.borrow().out.len() as u32)
}

/// The names of the executables of the platforms the module knows, as a JSON list: what the page looks for
/// in the folder it is given, to hand to the module as file 0.
#[no_mangle]
pub extern "C" fn exe_names() -> u32 {
    finish(Ok(serde_json::to_vec(&vicerpf_core::platform::PLATFORMS.map(|p| p.exe)).unwrap_or_default()))
}

/// Reads the keys and tables of file 0, the game executable.
#[no_mangle]
pub extern "C" fn load_exe() -> u32 {
    finish((|| {
        let exe = Exe::load_with(&|off, len| read(0, off, len)).context("reading the game executable")?;
        STATE.with(|s| s.borrow_mut().exe = Some(exe));
        Ok(b"{}".to_vec())
    })())
}

/// A name list (names.txt from `vicerpf names build`), `len` bytes at `p` (UTF-8, one name a line).
///
/// # Safety
/// `p` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn load_names(p: *const u8, len: u32) -> u32 {
    let text = String::from_utf8_lossy(std::slice::from_raw_parts(p, len as usize)).into_owned();
    finish((|| {
        let mut names = Names::default();
        for l in text.lines() {
            names.add(l.trim());
        }
        let n = names.len();
        STATE.with(|s| s.borrow_mut().names = names);
        Ok(format!("{{\"names\":{n}}}").into_bytes())
    })())
}

fn with<T>(f: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn name(s: &State, a: &Archive, i: usize) -> String {
    let e = &a.entries[i];
    let ext = e.ty.and_then(|t| s.exe.as_ref().and_then(|x| x.ext(t)));
    let base = s.names.get(e.name).map_or_else(|| format!("{:016x}", e.name), str::to_string);
    match ext { Some(x) => format!("{base}.{x}"), None => base }
}

/// Opens file `file` (`size` bytes, called `label`) as an archive; the result is its handle.
///
/// # Safety
/// `label` must point to `label_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn open_archive(file: u32, size: f64, label: *const u8, label_len: u32) -> u32 {
    let label = String::from_utf8_lossy(std::slice::from_raw_parts(label, label_len as usize)).into_owned();
    finish(with(|s| {
        let exe = s.exe.as_ref().context("load the executable first")?;
        let a = Archive::open_source(exe, Arc::new(JsFile(file)), Path::new(""), 0, size as u64, label)?;
        s.archives.push(a);
        Ok(format!("{}", s.archives.len() - 1).into_bytes())
    }))
}

/// The entries of archive `h`: [{ i, name, size, stored, archive (nested), encrypted }].
#[no_mangle]
pub extern "C" fn list(h: u32) -> u32 {
    finish(with(|s| {
        let a = s.archives.get(h as usize).context("no such archive")?;
        let items: Vec<_> = (0..a.entries.len())
            .map(|i| {
                let e = &a.entries[i];
                serde_json::json!({ "i": i, "name": name(s, a, i), "size": e.size, "stored": e.stored, "archive": a.is_archive(e), "encrypted": e.cipher.is_some() })
            })
            .collect();
        Ok(serde_json::to_vec(&serde_json::json!({ "label": a.label, "entries": items }))?)
    }))
}

/// Opens entry `i` of archive `h`, a nested archive; the result is its handle.
#[no_mangle]
pub extern "C" fn open_nested(h: u32, i: u32) -> u32 {
    finish(with(|s| {
        let exe = s.exe.as_ref().context("load the executable first")?;
        let a = s.archives.get(h as usize).context("no such archive")?;
        let e = a.entries.get(i as usize).context("no such entry")?;
        let n = name(s, a, i as usize);
        let inner = a.nested(exe, e, &n)?;
        s.archives.push(inner);
        Ok(format!("{}", s.archives.len() - 1).into_bytes())
    }))
}

/// Entry `i` of archive `h`, decrypted and decompressed.
#[no_mangle]
pub extern "C" fn read_entry(h: u32, i: u32) -> u32 {
    finish(with(|s| {
        let exe = s.exe.as_ref().context("load the executable first")?;
        let a = s.archives.get(h as usize).context("no such archive")?;
        a.read(exe, a.entries.get(i as usize).context("no such entry")?)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_asks_the_module_for_the_executables_name() {
        assert_eq!(exe_names(), 0);
        let v: serde_json::Value = STATE.with(|s| serde_json::from_slice(&s.borrow().out).unwrap());
        assert_eq!(v, serde_json::json!([vicerpf_core::platform::XBOX_SERIES.exe, vicerpf_core::platform::PS5.exe]));
    }

    /// With VICERPF_GAME_DIR: the executable and common.rpf through the same calls the page makes.
    #[test]
    fn reads_an_archive_through_the_reader() {
        let Some(dir) = std::env::var_os("VICERPF_GAME_DIR") else { return };
        let dir = std::path::PathBuf::from(dir);
        let files = [std::fs::read(dir.join("game_scarlett_master.exe")).unwrap(), std::fs::read(dir.join("common.rpf")).unwrap()];
        let size = files[1].len() as f64;
        READER.with(|r| {
            *r.borrow_mut() = Some(Box::new(move |f, off, buf: &mut [u8]| {
                let d = &files[f as usize];
                let n = buf.len().min(d.len().saturating_sub(off as usize));
                buf[..n].copy_from_slice(&d[off as usize..off as usize + n]);
                n
            }))
        });
        assert_eq!(load_exe(), 0);
        let label = b"common.rpf";
        assert_eq!(unsafe { open_archive(1, size, label.as_ptr(), label.len() as u32) }, 0);
        assert_eq!(list(0), 0);
        let v: serde_json::Value = STATE.with(|s| serde_json::from_slice(&s.borrow().out).unwrap());
        let n = v["entries"].as_array().unwrap().len();
        assert!(n > 100);
        assert_eq!(read_entry(0, 0), 0);
    }
}
