"""The licenses of the libraries that are built into the programs, for the release archive.

    python tools/licenses.py <target> <out.md> <Cargo.toml>...

Reads them from the libraries cargo has unpacked for that target, so run it after the build. A library that can be used under Apache-2.0
is listed under that one text. Every other one comes with its own license files. One that names MIT and has no file gets MIT's text with
the authors it names. One with no text at all stops it.
"""
import collections
import json
import pathlib
import re
import subprocess
import sys

MIT = """Copyright (c) {who}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR
ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""
NAMES = re.compile(r"(un)?licen[cs]e|copying|notice|copyright", re.I)


def libraries(manifest, target):
    """The libraries in the program itself: no build tools, no test ones, none of our own."""
    out = subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked", "--manifest-path", manifest, "--filter-platform", target],
                         check=True, stdout=subprocess.PIPE).stdout
    meta = json.loads(out)
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    own, todo, seen = set(meta["workspace_members"]), [meta["resolve"]["root"]], set()
    while todo:
        i = todo.pop()
        if i not in seen:
            seen.add(i)
            todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return [p for p in meta["packages"] if p["id"] in seen - own]


def texts(package):
    """(file name, text) of each license file, the ones of fonts in a folder of their own too."""
    root = pathlib.Path(package["manifest_path"]).parent
    files = [f for f in root.iterdir() if f.is_file() and NAMES.match(f.name) and f.suffix not in (".rs", ".toml", ".json", ".html")]
    files += [f for f in (root / "fonts").glob("*.txt")] + ([root / package["license_file"]] if package.get("license_file") else [])
    return [(f.name, f.read_text("utf-8", "replace").replace("\r\n", "\n").strip()) for f in sorted(set(files)) if f.is_file()]


def main(target, out, *manifests):
    all_ = {(p["name"], p["version"]): p for m in manifests for p in libraries(m, target)}
    if not all_:
        sys.exit("no libraries found")
    found = {k: texts(p) for k, p in all_.items()}
    # the texts that are the same for everyone, for a library that names its license and has no file of it
    everyone = {}
    for name, start in (("Apache-2.0", "Apache License"), ("BSL-1.0", "Boost Software License")):
        same = collections.Counter(t for ts in found.values() for _, t in ts if t.startswith(start))
        if same:
            everyone[name] = same.most_common(1)[0][0]
    groups, missing = collections.defaultdict(list), []
    for k in sorted(all_):
        license_ = all_[k]["license"] or ""
        any_of = [] if re.search(r"\bAND\b", license_) else re.split(r"\s+OR\s+|\s*/\s*", license_.strip("()"))
        mine = found[k]
        if "Apache-2.0" in any_of and "Apache-2.0" in everyone:
            mine = [("Apache-2.0", everyone["Apache-2.0"])] + [(n, t) for n, t in mine if n.lower().startswith("notice")]
        elif not mine:
            mine = [(n, everyone[n]) for n in any_of if n in everyone][:1]
            if not mine and "MIT" in any_of:
                mine = [("MIT", MIT.format(who=", ".join(re.sub(r"\s*<.*?>", "", a) for a in all_[k]["authors"]) or f"the authors of {k[0]}"))]
        if not mine:
            missing.append(f"{k[0]} {k[1]} ({license_ or 'no license named'})")
        for _, t in mine:
            groups[t].append(f"{k[0]} {k[1]}")
    if missing:
        sys.exit("no license text for: " + ", ".join(missing))
    parts = ["# Licenses of the libraries in vicerpf\n\nBuilt into the programs of this download. What vicerpf took from other projects itself is in "
             f"THIRD_PARTY_NOTICES.md.\n\n{len(all_)} libraries:\n"]
    parts += ["\n".join(f"- {n} {v}, {all_[n, v]['license'] or 'see its text'}" + (f", {all_[n, v]['repository']}" if all_[n, v]["repository"] else "") for n, v in sorted(all_)) + "\n"]
    for t, who in sorted(groups.items(), key=lambda g: -len(g[1])):
        fence = "`" * max(3, 1 + max((len(m) for m in re.findall("`+", t)), default=0))
        parts.append(f"\n## {', '.join(who)}\n\n{fence}\n{t}\n{fence}\n")
    pathlib.Path(out).write_text("".join(parts), "utf-8", newline="\n")
    print(f"{out}: {len(all_)} libraries, {len(groups)} texts")


if __name__ == "__main__":
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    main(*sys.argv[1:])
