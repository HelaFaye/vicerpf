"""Checks the docs against the repo and the built program. Offline: it fetches nothing.

    python tools/doccheck.py [--exe PATH] [--need-exe]   fail when a doc is out of step with the code
    python tools/doccheck.py selftest                     check that the checks fail when they should

What it looks for, in every tracked .md file:
  - a relative link whose file is missing, or whose #anchor has no heading
  - a `path/in/the/repo` in backticks that is not there (a path in another project goes in tools/doccheck-allow.txt)
  - rows of a table cut off from their header by a blank line (they show as plain text)
  - a button of the window (src/gui.html) whose text is in no doc
  - a call of the Python package (py/src/lib.rs) that is in no doc
With the built program (--exe, else target/release/vicerpf or vicerpf.exe; --need-exe makes a missing one an error):
  - each `vicerpf <command> ...` in a doc names a command and options that `vicerpf --help` lists
  - each command and each option in `--help` is named in some doc (an option by its long or its short name)
A thing that is meant to stay out of the docs goes in tools/doccheck-allow.txt: `kind name  why`, kind path, command, option,
button (its text in small letters, with - for each space) or python.
"""
import pathlib
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
SEPARATOR = re.compile(r"^\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?\s*$")
OWN = {"--help", "--version", "-h", "-V"}


def md_files(root):
    out = subprocess.run(["git", "-C", str(root), "ls-files", "*.md"], capture_output=True, text=True).stdout.split()
    return [root / f for f in out] if out else sorted(p for p in root.glob("**/*.md") if "target" not in p.parts)


def text(p):
    return p.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n")


def allowed(root):
    out = set()
    for line in text(root / "tools/doccheck-allow.txt").split("\n") if (root / "tools/doccheck-allow.txt").exists() else []:
        w = line.split()
        if len(w) >= 2 and not line.startswith("#"):
            out.add((w[0], w[1]))
    return out


def slug(h):
    h = re.sub(r"[^\w\s-]", "", h.replace("`", "").strip().lower())
    return re.sub(r"\s", "-", h)


def anchors(p, cache={}):
    if p not in cache:
        seen, out, fence = {}, set(), False
        t = text(p)
        for line in t.split("\n"):
            fence ^= line.lstrip().startswith("```")
            m = None if fence else re.match(r"#{1,6}\s+(.*)", line)
            if m:
                s = slug(m.group(1))
                n = seen.get(s, 0)
                seen[s] = n + 1
                out.add(s if n == 0 else "%s-%d" % (s, n))
        out |= set(re.findall(r'<a\s+(?:name|id)="([^"]+)"', t))
        cache[p] = out
    return cache[p]


def files_check(root, files, allow):
    """Problems with links, paths and tables."""
    bad = []
    tops = {p.name for p in root.iterdir() if p.name not in (".git", "target")}
    for f in files:
        rel, fence = f.relative_to(root).as_posix(), False
        lines = text(f).split("\n")
        for n, line in enumerate(lines, 1):
            fence ^= line.lstrip().startswith("```")
            if fence:
                continue
            for u in re.findall(r"\[[^\]]*\]\(([^)\s]+)", line):
                if re.match(r"(https?:|mailto:)", u):
                    continue
                path, _, anc = u.partition("#")
                tgt = f if not path else (f.parent / path).resolve()
                if path and not tgt.exists():
                    bad.append("%s:%d: link to %s, which is not there" % (rel, n, u))
                elif anc and tgt.suffix == ".md" and anc.lower() not in anchors(tgt):
                    bad.append("%s:%d: no heading for #%s in %s" % (rel, n, anc, tgt.name))
            for s in re.findall(r"`([A-Za-z0-9_.\-/\\]+)`", line):
                s = s.replace("\\", "/")
                if "/" not in s or s.split("/")[0] not in tops or ("path", s) in allow:
                    continue
                if not (root / s.rstrip("/")).exists() and not (f.parent / s.rstrip("/")).exists():
                    bad.append("%s:%d: the path `%s` is not in the repo" % (rel, n, s))
        i, fence = 0, False
        while i < len(lines):
            fence ^= lines[i].lstrip().startswith("```")
            if not fence and lines[i].startswith("|"):
                j = i
                while j < len(lines) and lines[j].startswith("|"):
                    j += 1
                if j - i < 2 or not SEPARATOR.match(lines[i + 1]):
                    bad.append("%s:%d: table rows with no header row above them (a blank line inside the table?)" % (rel, i + 1))
                i = j
                continue
            i += 1
    return bad


def parse_help(t):
    """(subcommands, option names per option) from clap's --help text."""
    subs, opts, part = [], [], None
    for line in t.split("\n"):
        if re.match(r"^(Commands|Subcommands):", line):
            part = "c"
        elif re.match(r"^Options:", line):
            part = "o"
        elif re.match(r"^\S", line):
            part = None
        elif part == "c":
            m = re.match(r"^\s{2}([a-z][a-z0-9\-]*)(\s|$)", line)
            if m and m.group(1) != "help":
                subs.append(m.group(1))
        elif part == "o":
            m = re.match(r"^\s{2,6}(-[A-Za-z], )?(--[a-z][a-z0-9\-]*)?", line)
            names = [x for x in (m.group(1) and m.group(1)[:2], m.group(2)) if x] if m else []
            if names and not set(names) <= OWN:
                opts.append(names)
    return subs, opts


def cli_check(helpfn, docs, allow):
    """Problems between `vicerpf ...` in the docs ({file: text}) and the program's help (helpfn(path) -> text)."""
    tree, options = {}, {}

    def walk(path):
        subs, opts = parse_help(helpfn(path))
        tree[tuple(path)], options[tuple(path)] = subs, opts
        for s in subs:
            walk(path + [s])

    walk([])
    every = {n for o in options.values() for names in o for n in names}
    bad, alldocs = [], "\n".join(docs.values())
    for rel, t in docs.items():
        for n, line in enumerate(t.split("\n"), 1):
            for m in re.finditer(r"(?:`|^\s{0,6}|\$ )vicerpf((?: [a-z][a-z0-9\-]*)+)([^`\n]*)", line):
                path = []
                for w in m.group(1).split():
                    if w in tree.get(tuple(path), []):
                        path.append(w)
                    else:
                        break
                if not path:
                    continue
                have = {n2 for names in options[tuple(path)] for n2 in names} | {n2 for names in options[()] for n2 in names}
                used = set(re.findall(r"(?<![\w-])(--[a-z][a-z0-9\-]*)", m.group(2))) | set(re.findall(r"(?<![\w-])(-[A-Za-z])(?=[\s,`)]|$)", m.group(2)))
                for u in sorted(used - have - OWN):
                    bad.append("%s:%d: `vicerpf %s` has no %s" % (rel, n, " ".join(path), u))
    for path in sorted(tree):
        name = " ".join(path)
        if path and not re.search(r"(?:vicerpf |`)" + re.escape(name) + r"\b", alldocs) and ("command", name) not in allow:
            bad.append("the command `vicerpf %s` is in --help and named in no doc" % name)
    for n in sorted(every):
        if not re.search(r"(?<![\w-])" + re.escape(n) + r"(?![\w-])", alldocs) and ("option", n) not in allow:
            names = [x for names in [o for o in sum(options.values(), []) if n in o] for x in names]
            if not any(re.search(r"(?<![\w-])" + re.escape(x) + r"(?![\w-])", alldocs) for x in names):
                bad.append("the option %s is in --help and named in no doc" % " / ".join(sorted(set(names))))
    return bad


def window_buttons(html):
    """Texts of the window's buttons: <button>Text</button> and the ones its script makes. One made of a value has no fixed text."""
    found = re.findall(r"<button\b(?:[^>\"]|\"[^\"]*\")*>([^<]*)", html) + re.findall(r"\bbutton\('([^']+)'", html)
    found += re.findall(r"\.id = '[^']*'; \w+\.textContent = '([^']+)'", html) + re.findall(r"\['([A-Z][^']+)', (?:true|false)\]", html)
    out = []
    for t in found:
        t = re.sub(r"\s+", " ", t).strip()
        if re.search(r"[A-Za-z]{2}", t) and "${" not in t and t not in out:
            out.append(t)
    return out


def python_calls(src):
    """Names of the functions and methods the Python package gives out."""
    out = re.findall(r"#\[pyfunction\]\s*(?:#\[[^\n]*\]\s*)*(?:pub )?fn (\w+)", src)
    for block in re.findall(r"#\[pymethods\]\s*impl [^\n]*\{\n(.*?)\n\}", src, re.S):
        out += [n for n in re.findall(r"^    (?:pub )?fn (\w+)", block, re.M) if n != "new" and not n.startswith("__")]
    return out


def words_check(html, lib, alldocs, allow):
    """Buttons and Python calls that no doc names."""
    bad, plain = [], re.sub(r"\s+", " ", alldocs.replace("\u2026", "..."))
    for t in window_buttons(html):
        # as a name in a doc is written: **bold**, or `code`
        if ("button", re.sub(r"\s", "-", t.lower())) not in allow and not re.search(r"(?:\*\*|`)" + re.escape(t.replace("\u2026", "...")) + r"(?:\*\*|`)", plain):
            bad.append("the window's button **%s** is named in no doc" % t)
    for n in python_calls(lib):
        if ("python", n) not in allow and not re.search(r"\b%s\(" % n, alldocs):
            bad.append("the Python call %s() is named in no doc" % n)
    return bad


def find_exe(root, given):
    if given:
        return pathlib.Path(given)
    for n in ("vicerpf.exe", "vicerpf"):
        p = root / "target/release" / n
        if p.exists():
            return p
    return None


def check(root, exe=None, need_exe=False):
    root = pathlib.Path(root)
    files = md_files(root)
    allow = allowed(root)
    problems = files_check(root, files, allow)
    html, lib = text(root / "src/gui.html"), text(root / "py/src/lib.rs")
    if not window_buttons(html) or not python_calls(lib):
        problems.append("found no buttons in src/gui.html or no calls in py/src/lib.rs: this check no longer reads them")
    problems += words_check(html, lib, "\n".join(text(f) for f in files), allow)
    if exe is None:
        if need_exe:
            problems.append("no built vicerpf to check the command lines against (--exe, or build target/release first)")
        else:
            print("doccheck: command lines skipped (no built vicerpf; give --exe)")
    else:
        def helpfn(path):
            p = subprocess.run([str(exe)] + list(path) + ["--help"], capture_output=True, text=True, encoding="utf-8", errors="replace")
            return p.stdout + p.stderr

        problems += cli_check(helpfn, {f.relative_to(root).as_posix(): text(f) for f in files}, allow)
    return problems


def selftest():
    help_top = "Usage: vicerpf [OPTIONS] <COMMAND>\n\nCommands:\n  ls    List\n  mod   Mods\n  help  Print\n\nOptions:\n      --json  Output JSON\n  -h, --help  Print help\n"
    help_ls = "Usage: vicerpf ls\n\nOptions:\n  -r, --recursive  Inside nested archives\n      --long  Sizes\n  -h, --help  Print help\n"
    help_mod = "Usage: vicerpf mod\n\nCommands:\n  init  Write a manifest\n  help  Print\n\nOptions:\n  -h, --help  Print help\n"
    help_init = "Usage: vicerpf mod init\n\nOptions:\n      --name <NAME>  The name\n  -h, --help  Print help\n"
    fake = {(): help_top, ("ls",): help_ls, ("mod",): help_mod, ("mod", "init"): help_init}
    helpfn = lambda path: fake[tuple(path)]
    good = "`vicerpf ls` has -r and --long. `vicerpf mod init` takes --name. --json too.\n"
    assert cli_check(helpfn, {"a.md": good}, set()) == [], cli_check(helpfn, {"a.md": good}, set())
    got = "\n".join(cli_check(helpfn, {"a.md": good + "`vicerpf ls --wide` and `vicerpf mod init --nme x`\n"}, set()))
    assert "--wide" in got and "--nme" in got, got
    got = "\n".join(cli_check(helpfn, {"a.md": "`vicerpf ls` -r --json\n"}, set()))
    assert "mod init" in got and "--long" in got and "--name" in got, got
    assert cli_check(helpfn, {"a.md": "`vicerpf ls` -r --json\n"}, {("command", "mod"), ("command", "mod init"), ("option", "--long"), ("option", "--name")}) == []
    html = '<button title="a > b">Verify\n deeply</button><button>${x}</button><button>\u2191</button>' + "button('Cancel', '', f)<button>Replace\u2026</button> b.id = 'x'; b.textContent = 'Copy it'; ['Go on', true]"
    lib = "#[pymethods]\nimpl A {\n    #[new]\n    fn new() {\n    }\n    fn read() {\n    }\n    fn __len__() {\n    }\n}\n\n#[pyfunction]\nfn find() {\n}\nfn inner() {\n}\n"
    assert window_buttons(html) == ["Verify deeply", "Replace\u2026", "Cancel", "Copy it", "Go on"], window_buttons(html)
    assert python_calls(lib) == ["find", "read"], python_calls(lib)
    assert words_check(html, lib, "**Verify deeply** **Replace...** `Cancel` **Copy it** **Go on** find(x) a.read(y)", set()) == []
    got = "\n".join(words_check(html, lib, "Verify deeply, **Replace...** find()", {("button", "cancel")}))
    assert "Verify deeply" in got and "read()" in got and "Cancel" not in got and "Replace" not in got and "find()" not in got, got
    with tempfile.TemporaryDirectory() as d:
        root = pathlib.Path(d)
        (root / "docs").mkdir()
        (root / "docs/a.md").write_text("# A\n\n## Two words\n\n[ok](b.md#top) [bad](b.md#nope) [gone](c.md) [same](#two-words)\n`docs/b.md` `docs/zzz.md`\n\n| h | h |\n|---|---|\n| 1 | 2 |\n\n| 3 | 4 |\n", encoding="utf-8")
        (root / "docs/b.md").write_text("# Top\n", encoding="utf-8")
        got = "\n".join(files_check(root, [root / "docs/a.md", root / "docs/b.md"], set()))
        assert "#nope" in got and "c.md" in got and "zzz.md" in got and "a.md:12" in got, got
        assert "#top" not in got and "two-words" not in got and "docs/b.md`" not in got, got
        assert files_check(root, [root / "docs/b.md"], set()) == []
    print("doccheck selftest: ok")


if __name__ == "__main__":
    args = sys.argv[1:]
    if args[:1] == ["selftest"]:
        selftest()
        sys.exit(0)
    given = args[args.index("--exe") + 1] if "--exe" in args else None
    problems = check(ROOT, find_exe(ROOT, given), "--need-exe" in args)
    for p in problems:
        print("doccheck:", p)
    print("doccheck:", "FAIL, %d problem(s)" % len(problems) if problems else "PASS")
    sys.exit(1 if problems else 0)
