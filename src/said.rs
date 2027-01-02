//! What `--json` adds to the `mod` commands for a program that calls vicerpf (docs/TOOLS.md): the last line of a command that
//! changes something, the short code of an error, and how far a big archive is.

use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Set once by `main` for a `mod` command with `--json`.
static JSON: AtomicBool = AtomicBool::new(false);

pub fn set_json(on: bool) {
    JSON.store(on, Ordering::Relaxed);
}

fn json() -> bool {
    JSON.load(Ordering::Relaxed) && !crate::quiet()
}

/// `text` as a line on stdout. A reader that closed it does not stop a change half way, as `println!` would.
pub fn line(text: impl std::fmt::Display) {
    // (the tests' own output is only shown when one fails)
    #[cfg(test)]
    println!("{text}");
    #[cfg(not(test))]
    let _ = std::io::Write::write_fmt(&mut std::io::stdout(), format_args!("{text}\n"));
}

/// The line for a finished change: `text`, or with `--json` the object `line` with `text` in it.
pub fn done(o: Value, text: &str) {
    if json() {
        line(with_text(o, text));
    } else {
        line(text);
    }
}

/// `done` of a command that says nothing at its end without `--json`.
pub fn done_json(o: Value, text: &str) {
    if json() {
        line(with_text(o, text));
    }
}

fn with_text(mut line: Value, text: &str) -> Value {
    line["text"] = json!(text);
    line
}

/// An error with a short code that stays the same when its words change.
#[derive(Debug)]
pub struct Coded {
    pub code: &'static str,
    pub text: String,
}

impl std::fmt::Display for Coded {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.text)
    }
}

impl std::error::Error for Coded {}

pub fn coded(code: &'static str, text: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(Coded { code, text: text.into() })
}

/// The error `why`, with `what` stays as it was in the same line. A window shows only that one.
pub fn stays(what: &str, why: &anyhow::Error) -> anyhow::Error {
    coded(code(why), format!("{what}: {why:#}"))
}

/// The code of the error `e` (docs/TOOLS.md lists them).
pub fn code(e: &anyhow::Error) -> &'static str {
    if crate::held(e) || e.is::<crate::mods::InUse>() {
        return "in_use";
    }
    // (a full disk stops a change at any step, so it comes before what the change was doing)
    if e.chain().filter_map(|c| c.downcast_ref::<std::io::Error>()).any(|io| io.kind() == std::io::ErrorKind::StorageFull) {
        return "disk_full";
    }
    if e.is::<crate::mods::WrongBuild>() {
        return "wrong_build";
    }
    match e.downcast_ref::<Coded>() {
        Some(c) => c.code,
        None if e.is::<crate::mods::NotBuilt>() => "not_built",
        None => "failed",
    }
}

/// The last line on stdout of a command that failed, with `--json`.
pub fn error_line(e: &anyhow::Error, text: &str) -> Value {
    json!({ "error": text, "code": code(e) })
}

/// How long an archive is written before its first progress line, and the least time between two.
const EVERY: Duration = Duration::from_millis(500);

/// A writer that says how far the archive `rel` is with `--json`, for one that takes longer than `EVERY`.
pub struct Progress<W> {
    pub to: W,
    rel: String,
    /// which archive of how many this is
    part: (usize, usize),
    /// the size of the one it is made from: the new one's isn't known before its end
    size: u64,
    written: u64,
    percent: u64,
    last: Instant,
    say: Option<fn(&Value)>,
}

impl<W> Progress<W> {
    pub fn new(to: W, rel: &str, part: (usize, usize), size: u64) -> Self {
        Self { to, rel: rel.to_string(), part, size, written: 0, percent: 0, last: Instant::now(), say: json().then_some(|v| line(v)) }
    }

    /// The next line, when there is something new to say after `since`.
    fn line(&mut self, since: Duration) -> Option<Value> {
        // 100 is for the archive's own line, after it was read back and put in place
        let now = (self.written.saturating_mul(100) / self.size.max(1)).min(99);
        if now <= self.percent || since < EVERY {
            return None;
        }
        self.percent = now;
        Some(json!({ "progress": self.rel, "percent": now, "part": self.part.0, "parts": self.part.1 }))
    }
}

impl<W: std::io::Write> std::io::Write for Progress<W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let n = self.to.write(b)?;
        self.written += n as u64;
        if let Some(say) = self.say {
            if let Some(l) = self.line(self.last.elapsed()) {
                say(&l);
                self.last = Instant::now();
            }
        }
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;
    use std::io::Write;

    #[test]
    fn progress_goes_up_and_never_says_100() {
        let mut p = Progress::new(Vec::new(), "audio.rpf", (2, 3), 1000);
        p.write_all(&[0; 100]).unwrap();
        assert_eq!(p.line(Duration::from_millis(499)), None);
        assert_eq!(p.line(EVERY), Some(json!({ "progress": "audio.rpf", "percent": 10, "part": 2, "parts": 3 })));
        // nothing new
        assert_eq!(p.line(EVERY * 9), None);
        // longer than the one it is made from
        p.write_all(&[0; 1900]).unwrap();
        assert_eq!(p.line(EVERY).unwrap()["percent"], 99);
        assert_eq!(p.line(EVERY), None);
        assert_eq!(p.to.len(), 2000);
        // an empty one divides by nothing
        let mut none = Progress::new(Vec::new(), "x", (1, 1), 0);
        assert_eq!(none.line(EVERY), None);
        none.write_all(b"a").unwrap();
        assert_eq!(none.line(EVERY).unwrap()["percent"], 99);
    }

    #[test]
    fn an_error_keeps_its_code_under_more_words() {
        let e = || coded("needs_mod", "a requires b");
        assert_eq!(code(&e()), "needs_mod");
        assert_eq!(code(&e().context("m is not installed").context(crate::mods::NotBuilt)), "needs_mod");
        assert_eq!(format!("{:#}", e().context("m is not installed")), "m is not installed: a requires b");
        let stays = stays("b stays on", &e());
        assert_eq!((code(&stays), stays.to_string()), ("needs_mod", "b stays on: a requires b".to_string()));
        assert_eq!(code(&anyhow::anyhow!("x").context(crate::mods::NotBuilt)), "not_built");
        assert_eq!(code(&anyhow::anyhow!("x")), "failed");
        let full = Err::<(), _>(std::io::Error::from(std::io::ErrorKind::StorageFull)).context("writing").context(crate::mods::NotBuilt).unwrap_err();
        assert_eq!(code(&full), "disk_full");
        assert_eq!(code(&e().context(crate::mods::InUse)), "in_use");
        let wrong = crate::mods::WrongBuild { name: "m".into(), want: "1".into(), have: "2".into() };
        assert_eq!(code(&anyhow::Error::new(wrong)), "wrong_build");
        assert_eq!(error_line(&e(), "a requires b"), json!({ "error": "a requires b", "code": "needs_mod" }));
    }

    /// What a command that changes files says goes through `line`: a `println!` stops it half way when nobody reads stdout.
    #[test]
    fn no_command_that_changes_a_mods_folder_uses_println() {
        for (file, text) in [
            ("mods.rs", include_str!("mods.rs")),
            ("mods/off.rs", include_str!("mods/off.rs")),
            ("modpack.rs", include_str!("modpack.rs")),
            ("live.rs", include_str!("live.rs")),
        ] {
            let code = text.lines().take_while(|l| !l.ends_with("mod tests {"));
            let bad: Vec<_> = code.filter(|l| l.trim_start().starts_with("println!") || l.trim_start().starts_with("print!")).collect();
            assert!(bad.is_empty(), "{file}: {bad:?}");
        }
    }
}
