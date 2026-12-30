"""Makes the wiki, for the site and for GitHub, from the Markdown in docs/wiki/ and the docs that docs/wiki/pages.txt names.

    python tools/wiki.py site OUT              write OUT/wiki/. OUT is the site's vicerpf folder, or any folder to look at it in
    python tools/wiki.py github OUT            write the GitHub wiki's files into OUT, a clone of vicerpf.wiki.git
    python tools/wiki.py check [--exe PATH]    fail on a missing page, a broken link or #anchor, and a command no page describes.
                                               With the built program it also fails when docs/wiki/commands.json isn't what --help says
    python tools/wiki.py commands --exe PATH   write docs/wiki/commands.json again from --help. New commands and options get "next"
    python tools/wiki.py release VERSION       turn "next" into VERSION in commands.json and "Since next" in docs/wiki/
    python tools/wiki.py pictures              list the places that still wait for a picture
    python tools/wiki.py selftest              the script's own checks

A page is described by its first lines: a # title, then a paragraph that says what the page is for. A table row whose first cell is
`vicerpf mod pack` and nothing else, or a heading that is, is where that command is described: one place for each. Its usage, options and
first release come from commands.json, so nobody types them.
"""
import html
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

import sitepage
from sitepage import HOME, REPO, inline, join

ROOT = pathlib.Path(__file__).resolve().parent.parent
WIKI = HOME + "wiki/"
RAW = "https://raw.githubusercontent.com/0x000NULL/vicerpf/main/"
PICTURE = re.compile(r"^<!-- picture: ([\w-]+) \| (.*?) -->", re.S | re.M)

STYLE = """
.wrap{max-width:1360px;margin:0 auto;padding:0 24px;display:grid;grid-template-columns:250px minmax(0,1fr);gap:0 44px}
.side{font-size:.9375rem;padding:22px 0;min-width:0}
.side form{margin:0 0 14px;position:relative}
.side label.q{display:block;margin:0 0 6px;color:var(--soft)}
.side input{width:100%;padding:9px 12px;border:1px solid var(--muted);border-radius:8px;background:var(--code);color:var(--text);font:1rem var(--sans)}
.hits{list-style:none;margin:8px 0 0;padding:0}
.hits a{display:block;padding:8px 10px;border-radius:8px;text-decoration:none;color:var(--text)}
.hits a:hover,.hits a:focus{background:var(--panel)}
.hits small{display:block;color:var(--muted);font-size:.8125rem}
.side summary{cursor:pointer;padding:6px 0;color:var(--text);font-weight:600}
.side ul{list-style:none;margin:0 0 8px;padding:0}
.side li{margin:0}
.side li a{display:block;padding:5px 10px;border-radius:6px;color:var(--soft);text-decoration:none}
.side li a:hover{color:#fff;background:var(--panel)}
.side li a[aria-current]{color:var(--ink);background:var(--pink-soft);font-weight:600}
.toc{font-size:.9rem}
.toc summary{cursor:pointer;color:var(--soft);font-weight:600;padding:6px 0}
.toc ul{list-style:none;margin:0;padding:0}
.toc li{margin:0}
.toc a{display:block;padding:4px 0;color:var(--soft);text-decoration:none}
.toc a:hover{color:#fff;text-decoration:underline}
.toc .in a{padding-left:14px;color:var(--muted)}
.turn{display:flex;justify-content:space-between;gap:16px;flex-wrap:wrap;margin-top:48px}
.turn a{display:block;padding:10px 0;font-weight:600;text-decoration:none}
.turn a:hover{text-decoration:underline}
.turn small{display:block;color:var(--muted);font-weight:400}
.turn .next{text-align:right;margin-left:auto}
@media(min-width:900px){
.wrap{grid-template-rows:auto 1fr}
.side{grid-row:1/span 2;position:sticky;top:61px;height:calc(100vh - 61px);overflow-y:auto;scrollbar-width:thin;border-right:1px solid var(--line);padding-right:18px}
@supports selector(details::details-content){.all>summary{display:none}.all::details-content{content-visibility:visible}}
}
@media(min-width:1240px){
.wrap{grid-template-columns:250px minmax(0,1fr) 200px}
.toc{position:sticky;top:61px;align-self:start;max-height:calc(100vh - 61px);overflow-y:auto;scrollbar-width:thin;padding:34px 0;grid-column:3;grid-row:1}
.wrap>main{grid-column:2;grid-row:1}
@supports selector(details::details-content){.toc>summary{cursor:default;list-style:none;pointer-events:none}.toc::details-content{content-visibility:visible}}
}
@media(max-width:1239px){.toc{grid-column:2;padding-top:26px}.wrap>main{grid-column:2}.toc[data-few]{display:none}}
@media(max-width:899px){.wrap{display:block;padding:0 16px}.side{padding:14px 0 6px;border-bottom:1px solid var(--line)}.toc{padding-top:14px}main{padding-top:18px}}
"""

# The search reads contents.html, a page people can also read, the first time somebody types.
SCRIPT = r"""
(function(){var q=document.getElementById('q'),out=document.getElementById('hits'),all=null,wait=null;if(!q)return;
function low(s){return (s||'').toLowerCase().replace(/-/g,'')}  // noclip finds No-clip
function load(){if(all||wait)return wait;wait=fetch('contents.html').then(function(r){if(!r.ok)throw 0;return r.text()}).then(function(t){
var d=new DOMParser().parseFromString(t,'text/html');all=[];
d.querySelectorAll('main section').forEach(function(s){var a=s.querySelector('h3 a'),p=a.textContent;
all.push({h:a.getAttribute('href'),t:p,p:'',l:low(p),w:low(s.querySelector('p').textContent+' '+(s.getAttribute('data-w')||'')),a:' '+low(s.getAttribute('data-a')),b:6});
s.querySelectorAll('li').forEach(function(i){var b=i.querySelector('a');
all.push({h:b.getAttribute('href'),t:b.textContent,p:p,l:low(b.textContent),w:low(p+' '+(i.getAttribute('data-w')||'')),a:' '+low(i.getAttribute('data-a')),b:0})})})
}).catch(function(){wait=null});return wait}
function show(){var words=low(q.value).split(/\s+/).filter(Boolean);out.textContent='';if(!words.length||!all)return;
var hits=[];all.forEach(function(e,n){var score=e.b;for(var i=0;i<words.length;i++){var w=words[i],at=e.l.indexOf(w);
if(at===0)score+=20;else if(at>0)score+=/\w/.test(e.l[at-1])?8:14;else if(e.a.indexOf(' '+w)>=0)score+=12;else if(e.w.indexOf(w)>=0)score+=(' '+e.w).indexOf(' '+w)>=0?6:2;else return}
if(e.l===words.join(' '))score+=30;hits.push([score,n,e])});
hits.sort(function(a,b){return b[0]-a[0]||a[1]-b[1]});
hits.slice(0,12).forEach(function(x){var li=document.createElement('li'),a=document.createElement('a');a.href=x[2].h;a.textContent=x[2].t;
if(x[2].p){var s=document.createElement('small');s.textContent=x[2].p;a.appendChild(s)}li.appendChild(a);out.appendChild(li)});
if(!hits.length){var li=document.createElement('li');li.textContent='Nothing found. Try one word.';out.appendChild(li)}}
q.addEventListener('focus',load);q.addEventListener('input',function(){var l=load();if(l)l.then(show);show()});
q.form.addEventListener('submit',function(e){var a=out.querySelector('a');if(a){e.preventDefault();location.href=a.href}});
document.addEventListener('keydown',function(e){if(e.key==='/'&&!/INPUT|TEXTAREA/.test(document.activeElement.tagName)){e.preventDefault();q.focus()}
if(e.key==='Escape'&&document.activeElement===q){q.value='';out.textContent=''}});
})();
"""


# What the site has beside the wiki. An address in vicerpf's part of the site has to be one of these.
SITE = {"", "README.html", "README.zh-CN.txt.html", "CHANGELOG.txt.html", "FORMAT.txt.html", "compared.txt.html", "vs-openiv.txt.html", "releases/", "screenshots/",
        "videos/"}


# ---- Reading ----------------------------------------------------------------------------------------------------------

def read_help(text):
    """What clap's --help says: {about, usage, commands, arguments, options}. The last three are {name: text}, in its order."""
    out, part, last = {"about": "", "usage": "", "commands": {}, "arguments": {}, "options": {}}, "about", None
    for line in text.replace("\r\n", "\n").split("\n"):
        line = line.rstrip()
        head = re.match(r"(Usage|Commands|Arguments|Options):\s*(.*)", line)
        if head:
            part, last = head.group(1).lower(), None
            if part == "usage":
                out["usage"] = re.sub(r"^\S*vicerpf(\.exe)?", "vicerpf", head.group(2))
        elif part == "about":
            out["about"] = (out["about"] + " " + line.strip()).strip()
        elif part != "usage" and line:
            m = re.match(r" {2,6}(\S(?:.*?\S)?)(?: {2,}(\S.*))?$", line)
            if m:
                last = m.group(1)
                out[part][last] = m.group(2) or ""
            elif last:  # clap puts a long text on the lines below the name
                out[part][last] = (out[part][last] + " " + line.strip()).strip()
    out["commands"].pop("help", None)
    for name in ("-h, --help", "-V, --version"):
        out["options"].pop(name, None)
    return out


def long_name(option):
    """'-o, --out <OUT>' -> '--out'"""
    return next((w for w in re.split(r"[ ,]+", option) if w.startswith("--")), option)


def read_commands(helpfn, old):
    """What commands.json should hold. HELPFN(path) gives the --help text, OLD is the file as it is, which knows the first releases."""
    top, out = read_help(helpfn([])), {}
    if not top["commands"]:
        raise SystemExit("wiki: that program's --help lists no commands")

    def walk(path, about):
        h, name = read_help(helpfn(path)), " ".join(path)
        was = old.get("commands", {}).get(name, {})
        since = {long_name(o["name"]): o["since"] for o in was.get("options", [])}
        item = {"since": was.get("since", "next"), "about": h["about"] or about}
        if not h["commands"]:
            item["usage"] = h["usage"]
            item["arguments"] = [{"name": n, "text": t} for n, t in h["arguments"].items()]
            item["options"] = [{"name": n, "text": t, "since": since.get(long_name(n), "next")} for n, t in h["options"].items() if top["options"].get(n) != t]
        out[name] = item
        for sub, text in h["commands"].items():
            walk(path + [sub], text)

    for sub, text in top["commands"].items():
        walk([sub], text)
    return {"everywhere": [{"name": n, "text": t} for n, t in top["options"].items()], "commands": out}


def program(exe):
    exe = pathlib.Path(exe).resolve()  # Windows starts no relative path with forward slashes
    def helpfn(path):
        p = subprocess.run([str(exe), *path, "--help"], capture_output=True, text=True, encoding="utf-8", errors="replace")
        if p.returncode:
            raise SystemExit("wiki: %s %s --help failed: %s" % (exe, " ".join(path), p.stderr.strip()))
        return p.stdout
    return helpfn


def stored(root):
    path = root / "docs/wiki/commands.json"
    return json.loads(path.read_text(encoding="utf-8")) if path.is_file() else {"everywhere": [], "commands": {}}


def as_text(commands):
    return json.dumps(commands, indent=1, ensure_ascii=False) + "\n"


def help_text(text):
    """A text from --help as Markdown: words with <, >, * or _ become code, so neither GitHub nor the site reads them as markup."""
    parts = re.split(r"(`[^`]*`)", text.replace("|", "\\|"))
    for i in range(0, len(parts), 2):
        parts[i] = re.sub(r"[^\s`(),;]*[<>*_][^\s`(),;]*[^\s`(),;.:]|[<>*_]", lambda m: "`" + m.group(0) + "`", parts[i])
    text = "".join(parts)
    return text if not text or text[-1] in ".!?" else text + "."


class Command:
    def __init__(self, name, item):
        self.name, self.item, self.page, self.anchor, self.says = name, item, None, "", False


def described(text):
    """[(command, #anchor, whether words follow)] for each command a page describes."""
    out, slugs, lines = [], sitepage.Slugs(), list(sitepage.outside_code(text))
    for n, line in enumerate(lines):
        head = re.match(r"(#{1,6})\s+(.*?)\s*#*$", line)
        if head:
            anchor, m = slugs(head.group(2)), sitepage.COMMAND.fullmatch(head.group(2))
            if m:
                after = next((x for x in lines[n + 1:] if x.strip()), "#")
                out.append((m.group(1).strip(), anchor, not after.startswith("#")))
        elif line.startswith("|"):
            cells = sitepage.table_cells(line)
            if sitepage.command_anchor(cells[0]):
                out.append((sitepage.COMMAND.fullmatch(cells[0].strip()).group(1).strip(), sitepage.command_anchor(cells[0]), any(c.strip() for c in cells[1:])))
    return out


class Wiki:
    def __init__(self, root):
        self.root, self.problems, self.folders = root, [], {}
        self.pages = sitepage.wiki_pages(root, self.problems)
        self.everywhere = stored(root)["everywhere"]
        self.commands = {n: Command(n, c) for n, c in stored(root)["commands"].items()}
        for p in self.pages:
            for name, anchor, says in described(p.text):
                c = self.commands.get(name)
                if not c:
                    self.problems.append("%s describes `vicerpf %s`, which isn't a command" % (p.path, name))
                elif c.page:
                    self.problems.append("`vicerpf %s` is described twice: %s and %s" % (name, c.page.path, p.path))
                else:
                    c.page, c.anchor, c.says = p, anchor, says
        self.by_path = {p.path: p for p in self.pages if p.path}
        self.by_out = {}
        for p in self.pages:
            if p.out in self.by_out:
                self.problems.append("two pages would both be %s.html" % p.out)
            self.by_out[p.out] = p
            if p.made:
                p.text = self.made(p)
        self.anchor_cache = {}

    def is_there(self, path):
        """Whether the repo has PATH in these exact letters. Windows would open readme.md as README.md, GitHub doesn't."""
        folder = self.root
        for part in [p for p in path.split("/") if p]:
            if folder not in self.folders:
                self.folders[folder] = set(os.listdir(folder)) if folder.is_dir() else set()
            if part not in self.folders[folder]:
                return False
            folder = folder / part
        return True

    def made(self, page):
        """The page with every command."""
        if page.out != "all-commands":
            self.problems.append("pages.txt says made %s, and wiki.py doesn't know that page" % page.out)
            return ""
        page.title = "Every command"
        text = ["# " + page.title, "", "Each command of vicerpf with all its options, as `--help` gives them, and the page that shows how to use it.", "",
                "## Options every command takes", "", "| Option | What it does |", "|---|---|"]
        text += ["| `%s` | %s |" % (o["name"].replace("|", "\\|"), help_text(o["text"])) for o in self.everywhere]
        for c in self.commands.values():
            i = c.item
            text += ["", "%s `vicerpf %s`" % ("###" if " " in c.name else "##", c.name), "", help_text(i["about"]), "",
                     "Since %s." % i["since"] + (" How to use it: [%s](%s%s.html#%s)." % (c.page.title, WIKI, c.page.out, c.anchor) if c.page else "")]
            if i.get("usage"):
                text += ["", "```", i["usage"], "```"]
            rows = [(a["name"], a["text"], "") for a in i.get("arguments", []) if a["text"]] + [
                (o["name"], o["text"], o["since"] if o["since"] != i["since"] else "") for o in i.get("options", [])]
            if rows:
                text += ["", "| Argument or option | What it does |", "|---|---|"]
                text += ["| `%s` | %s |" % (n.replace("|", "\\|"), (help_text(t) + (" Since %s." % since if since else "")).strip()) for n, t, since in rows]
        return "\n".join(text) + "\n"

    def reference(self, page):
        """The part under a page with the usage of every command it describes, as Markdown."""
        mine = [c for c in self.commands.values() if c.page is page and c.item.get("usage")]
        if not mine or "all-commands" not in self.by_out:
            return ""
        return "\n".join(["## The commands on this page", "", "Each name opens the full list of its options.", "", "| Command | Since | Usage |", "|---|---|---|"] + [
            "| [`%s`](%sall-commands.html#vicerpf-%s) | %s | `%s` |" % (c.name, WIKI, c.name.replace(" ", "-"), c.item["since"], c.item["usage"].replace("|", "\\|"))
            for c in mine]) + "\n"

    def anchors(self, path):
        if path not in self.anchor_cache:
            page = self.by_path.get(path) or next((p for p in self.pages if p.out == path), None)
            text = page.text if page else (self.root / path).read_text(encoding="utf-8")
            self.anchor_cache[path] = sitepage.anchors(text + ("\n" + self.reference(page) if page else ""))
        return self.anchor_cache[path]

    def link(self, source, target):
        """Where TARGET leads from the file SOURCE: (kind, thing, #anchor). Kinds: web, here, page, site, file. Adds a problem when it leads nowhere."""
        target, _, anchor = target.partition("#")
        if target.startswith(HOME):
            rest = target[len(HOME):]
            if rest in ("wiki", "wiki/") or rest.startswith("wiki/"):
                out = rest[5:].removesuffix(".html") or "home"
                if out == "contents":
                    return "site", "wiki/contents.html", anchor
                page = self.by_out.get(out)
                if not page:
                    self.bad(source, target, "no such wiki page")
                    return "web", target, anchor
                self.anchor_ok(source, target, page.path or page.out, anchor)
                return "page", page, anchor
            if rest not in SITE and not rest.startswith(("screenshots/", "videos/")):  # pictures are on the site only
                self.bad(source, target, "no such page on the site")
            return "site", rest, anchor
        ours = re.match(re.escape(sitepage.REPO) + r"/(?:blob|tree)/main/(.+)", target)
        if ours and not self.is_there(ours.group(1).rstrip("/")):
            self.bad(source, target, "no such file in this repo")
        if re.match(r"[a-z]+:", target):
            return "web", target, anchor
        if not target:
            self.anchor_ok(source, "", source, anchor)
            return "here", "", anchor
        path = join(source.rpartition("/")[0], target)
        page = self.by_path.get(path)
        if not self.is_there(path):
            self.bad(source, target, "no such file")
        elif path.endswith(".md"):
            self.anchor_ok(source, target, path, anchor)
        return ("page", page, anchor) if page else ("file", path, anchor)

    def bad(self, source, target, why):
        text = "%s links %s: %s" % (source, target, why)
        if text not in self.problems:
            self.problems.append(text)

    def anchor_ok(self, source, target, path, anchor):
        if anchor and anchor not in self.anchors(path):
            self.bad(source, target + "#" + anchor, "no such heading")


# ---- The site ---------------------------------------------------------------------------------------------------------

def site_link(wiki, page, images):
    def resolve(target):
        kind, thing, anchor = wiki.link(page.path or page.out, target)
        tail = "#" + anchor if anchor else ""
        if kind == "page":
            return thing.href + tail if thing is not page or not tail else tail
        if kind == "site":
            return "../" + thing + tail
        if kind == "file":
            if re.search(r"\.(png|jpe?g|gif|webp|svg)$", thing):
                images.add(thing)
                return "../screenshots/" + thing.rpartition("/")[2]
            return REPO + ("/tree/main/" if (wiki.root / thing).is_dir() else "/blob/main/") + thing + tail
        return thing + tail
    return resolve


def side(wiki, page):
    out = ['<aside class="side"><form role="search" action="contents.html"><label class="q" for="q">Search the wiki</label>'
           '<input id="q" type="search" autocomplete="off" placeholder="texture, mod pack, larp"><ul class="hits" id="hits" aria-live="polite"></ul></form>'
           '<details class="all"><summary>All pages</summary><nav aria-label="Wiki pages">']
    group = None
    for p in wiki.pages:
        if p.group != group:
            if group is not None:
                out.append("</ul></details>")
            group = p.group
            out.append("<details%s><summary>%s</summary><ul>" % (" open" if page is None or page.group == group else "", html.escape(group)))
        out.append('<li><a href="%s"%s>%s</a></li>' % (p.href, ' aria-current="page"' if p is page else "", html.escape(p.label)))
    return "".join(out) + "</ul></details></nav></details></aside>"


def toc(heads):
    heads = [(level, inline(text, lambda t: "#"), a) for level, text, a in heads if level in (2, 3)]
    if len(heads) > 40:
        heads = [h for h in heads if h[0] == 2]
    heads = [(level, re.sub(r"</?a[^>]*>", "", text), a) for level, text, a in heads]
    if len(heads) < 2:
        return ""
    return '<details class="toc"%s><summary>On this page</summary><ul>%s</ul></details>' % (
        " data-few" if len(heads) < 4 else "", "".join('<li%s><a href="#%s">%s</a></li>' % (' class="in"' if level == 3 else "", a, text) for level, text, a in heads))


def site_page(wiki, n, images):
    page = wiki.pages[n]
    text = page.text + ("\n\n" + wiki.reference(page) if not page.made else "")
    body = sitepage.markdown(text, resolve=site_link(wiki, page, images))
    turn = []
    if n:
        p = wiki.pages[n - 1]
        turn.append('<a href="%s" rel="prev"><small>Before</small>%s</a>' % (p.href, html.escape(p.title)))
    if n + 1 < len(wiki.pages):
        p = wiki.pages[n + 1]
        turn.append('<a class="next" href="%s" rel="next"><small>Next</small>%s</a>' % (p.href, html.escape(p.title)))
    foot = 'Made from the source by tools/wiki.py.' if page.made else '<a href="%s/edit/main/%s">Edit this page on GitHub</a>. ' % (REPO, page.path) + \
        'If something here is wrong, <a href="%s/issues">open an issue</a>.' % REPO
    inner = '<div class="wrap">%s%s<main id="main">%s<nav class="turn" aria-label="Page before and after">%s</nav><p class="foot">%s</p></main></div><script>%s</script>' % (
        side(wiki, page), toc(sitepage.headings(text)), body, "".join(turn), foot, SCRIPT.strip())
    title = "vicerpf wiki: add GTA VI mods and make your own" if page.out == "home" else page.title + " - vicerpf wiki"
    return sitepage.frame(title, page.desc, WIKI + (page.out + ".html" if page.out != "home" else ""), "../", inner, here="Wiki", style=STYLE)


def words_under(text):
    """{anchor: the first cells of the tables under that heading, and its bold words}, for the search."""
    out, slugs, cur, header = {}, sitepage.Slugs(), "", True
    for line in sitepage.outside_code(text):
        m = re.match(r"(#{1,6})\s+(.*?)\s*#*$", line)
        if m:
            cur = slugs(m.group(2))
        elif line.startswith("|"):
            first = sitepage.table_cells(line)[0]
            if not header and not re.fullmatch(r":?-+:?", first):
                out.setdefault(cur, []).append(re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", first).replace("`", "").replace("*", ""))
            header = False
            continue
        header = True
        for word in re.findall(r"\*\*(.+?)\*\*", "" if m else line):
            word = word.strip().replace("`", "")
            if len(word) <= 40 and word not in out.setdefault(cur, []):
                out[cur].append(word)
    return {a: " ".join(w) for a, w in out.items()}


def other_words(wiki):
    """docs/wiki/search.txt: words people type that a page says in another way. {(page, anchor): words}"""
    out, path = {}, wiki.root / "docs/wiki/search.txt"
    for n, line in enumerate(path.read_text(encoding="utf-8").splitlines() if path.is_file() else [], 1):
        if not line.strip() or line.startswith("#"):
            continue
        where, _, words = line.partition("|")
        name, _, anchor = where.strip().partition("#")
        page = wiki.by_path.get("docs/wiki/" + name)
        if not page or not words.strip() or (anchor and anchor not in wiki.anchors(page.path)):
            wiki.problems.append("docs/wiki/search.txt:%d: %s: no such page or heading, or no words after the |" % (n, where.strip()))
        else:
            out[page.out, anchor] = words.strip()
    return out


def contents(wiki):
    other = other_words(wiki)
    body, group = ["<h1>Everything in the wiki</h1><p>Every page with its headings. The search box reads this page too.</p>"], None
    for p in wiki.pages:
        if p.group != group:
            group = p.group
            body.append("<h2>%s</h2>" % html.escape(group))
        heads, words = sitepage.headings(p.text), words_under(p.text)

        def data(anchor, words):
            pairs = ("w", words), ("a", other.get((p.out, anchor)))
            return "".join(' data-%s="%s"' % (k, html.escape(v)) for k, v in pairs if v)

        body.append('<section%s><h3><a href="%s">%s</a></h3><p>%s</p>' % (
            data("", words.get(heads[0][2]) if heads else ""), p.href, html.escape(p.title), html.escape(p.desc)))
        items = "" if p.made else "".join('<li%s><a href="%s#%s">%s</a></li>' % (
            data(a, words.get(a)), p.href if p.out != "home" else "./", a, re.sub(r"</?a[^>]*>", "", inline(t, lambda x: "#")))
            for level, t, a in heads if level in (2, 3))
        body.append(("<ul>%s</ul>" % items if items else "") + "</section>")
    inner = '<div class="wrap">%s<main id="main">%s</main></div><script>%s</script>' % (side(wiki, None), "".join(body), SCRIPT.strip())
    return sitepage.frame("Everything in the vicerpf wiki", "Every page of the vicerpf wiki with its headings.", WIKI + "contents.html", "../", inner, here="Wiki", style=STYLE)


def write_site(wiki, site):
    """OUT/wiki/, replaced whole, and the pictures it shows in OUT/screenshots/."""
    out, images = site / "wiki", set()
    if out.exists():
        if (out / "pages.txt").exists() or any(out.glob("*.md")):
            raise SystemExit("wiki: %s holds Markdown, not a made wiki, so it was left alone" % out)
        shutil.rmtree(out)
    out.mkdir(parents=True)
    for n, page in enumerate(wiki.pages):
        text = site_page(wiki, n, images)
        if page.out == "home":
            if re.search(r"\{\{\w+\}\}", text):
                wiki.problems.append("home.md has {{word}}, which the site's builder would fill in")
            (out / "LANDING").write_text(text, encoding="utf-8", newline="\n")  # the site's builder makes index.html from it
        (out / ("index.html" if page.out == "home" else page.out + ".html")).write_text(text, encoding="utf-8", newline="\n")
    (out / "contents.html").write_text(contents(wiki), encoding="utf-8", newline="\n")
    for path in images:
        to = site / "screenshots" / path.rpartition("/")[2]
        if (wiki.root / path).is_file():
            to.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(wiki.root / path, to)
    return len(wiki.pages) + 1


# ---- The GitHub wiki --------------------------------------------------------------------------------------------------

def github_name(page):
    return "Home" if page.out == "home" else re.sub(r"[^A-Za-z0-9_-]+", "-", page.title).strip("-")


def github_text(wiki, page):
    """A page's Markdown with its links turned into the GitHub wiki's, without the title GitHub shows itself."""
    def one(m):
        kind, thing, anchor = wiki.link(page.path or page.out, m.group(3))
        if kind in ("page", "here"):  # a command's row has no place of its own there
            anchor = sitepage.row_headings((thing or page).text).get(anchor, anchor)
        tail = "#" + anchor if anchor else ""
        if kind == "page":
            to = github_name(thing) + tail
        elif kind == "site":
            to = HOME + thing + tail
        elif kind == "file":
            to = RAW + thing if m.group(1) else REPO + ("/tree/main/" if (wiki.root / thing).is_dir() else "/blob/main/") + thing + tail
        else:
            to = thing + tail
        return "%s[%s](%s)" % (m.group(1), m.group(2), to)

    text = page.text + ("\n\n" + wiki.reference(page) if not page.made else "")
    text = re.sub(r"\A\s*# .+\n+", "", sitepage.no_comments(text))
    text = sitepage.prose(text, lambda part: sitepage.LINK.sub(one, part))
    # GitHub reads one word after ```, so "sh part" becomes "sh"
    text = "".join(re.sub(r"\A(\s*[`~]{3,}[ \t]*\S+)[^\n]*", r"\1", part) if code else part for code, part in sitepage.chunks(text))
    return sitepage.new_address(text.strip()) + "\n"


def write_github(wiki, out):
    there = list(out.glob("*.md")) if out.exists() else []
    if there and not (out / "Home.md").exists() or wiki.root.resolve() in [out.resolve(), *out.resolve().parents]:
        raise SystemExit("wiki: %s isn't a GitHub wiki's folder, so it was left alone" % out)
    out.mkdir(parents=True, exist_ok=True)
    for old in out.glob("*.md"):
        old.unlink()
    names, bar, group = {}, ["**[vicerpf](%s)**" % sitepage.new_address(HOME), ""], None
    for page in wiki.pages:
        name = github_name(page)
        if name.lower() in names:
            wiki.problems.append("%s and %s get the same name on the GitHub wiki: %s" % (names[name.lower()], page.out, name))
        names[name.lower()] = page.out
        (out / (name + ".md")).write_text(github_text(wiki, page), encoding="utf-8", newline="\n")
        if page.group != group:
            group = page.group
            bar += ["", "**%s**" % group, ""]
        bar.append("- [%s](%s)" % (page.label, name))
    (out / "_Sidebar.md").write_text("\n".join(bar) + "\n", encoding="utf-8", newline="\n")
    (out / "_Footer.md").write_text("The same pages with a search box: [the wiki on vicerpf's site](%s). They are made from [docs/wiki](%s/tree/main/docs/wiki), "
                                    "so change them there.\n" % (sitepage.new_address(WIKI), REPO), encoding="utf-8", newline="\n")
    return len(wiki.pages)


# ---- Checks -----------------------------------------------------------------------------------------------------------

def check(root, exe=None):
    """(problems, a line of numbers). Builds both wikis in a temp folder, which reads every link of every page."""
    wiki = Wiki(root)
    with tempfile.TemporaryDirectory() as tmp:
        write_site(wiki, pathlib.Path(tmp) / "site")
        for p in wiki.pages:
            if not p.made:
                wiki.problems += ["%s: %s" % (p.path, why) for why in sitepage.unread(p.text)]
        write_github(wiki, pathlib.Path(tmp) / "github")
    titles = {}
    for p in wiki.pages:
        if not p.desc:
            wiki.problems.append("%s has no first paragraph to describe it" % (p.path or p.out))
        if p.title.lower() in titles:
            wiki.problems.append("%s and %s have the same title" % (titles[p.title.lower()], p.path or p.out))
        titles[p.title.lower()] = p.path or p.out
        seen = set()
        for level, _, _ in sitepage.headings(p.text):
            if level == 1 and 1 in seen:
                wiki.problems.append("%s has two # titles" % p.path)
            seen.add(level)
    listed = {p.path for p in wiki.pages}
    for f in sorted((root / "docs" / "wiki").glob("*.md")):
        if "docs/wiki/" + f.name not in listed:
            wiki.problems.append("docs/wiki/%s isn't in pages.txt" % f.name)
    for c in wiki.commands.values():
        if c.page and not c.says:
            wiki.problems.append("%s says nothing about `vicerpf %s`" % (c.page.path, c.name))
        if not c.page and c.item.get("usage"):
            wiki.problems.append("no page describes `vicerpf %s`: give it a table row or a heading that is just that" % c.name)
    if exe and as_text(read_commands(program(exe), stored(root))) != as_text(stored(root)):
        wiki.problems.append("docs/wiki/commands.json isn't what --help says, run: python tools/wiki.py commands --exe " + str(exe))
    # The docs that aren't pages link into the wiki too, so their links are read as well.
    others = [root / "README.md"] + sorted((root / "docs").glob("*.md"))
    for f in others:
        path = f.relative_to(root).as_posix()
        if f.is_file() and path not in wiki.by_path:
            sitepage.prose(f.read_text(encoding="utf-8"), lambda part: [wiki.link(path, m.group(3)) for m in sitepage.LINK.finditer(part)] and part or part)
    return wiki.problems, "%d pages and %d commands" % (len(wiki.pages), len([c for c in wiki.commands.values() if c.item.get("usage")]))


def release(root, version):
    """'next' becomes VERSION, once a release has what was new."""
    for f in [root / "docs/wiki/commands.json", *sorted((root / "docs/wiki").glob("*.md"))]:
        old = f.read_text(encoding="utf-8")
        new = old.replace('"since": "next"', '"since": "%s"' % version) if f.suffix == ".json" else re.sub(r"\b([Ss]ince) next\b", r"\1 " + version, old)
        if new != old:
            f.write_text(new, encoding="utf-8", newline="\n")
            print("wiki: " + f.relative_to(root).as_posix())


def selftest():
    fails = []

    def expect(what, got, want=True):
        if got != want:
            fails.append("%s: got %r, want %r" % (what, got, want))

    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp) / "repo"

        def put(path, text):
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_text(text, encoding="utf-8", newline="\n")

        helps = {
            (): "Does things\n\nUsage: vicerpf.exe [OPTIONS] <COMMAND>\n\nCommands:\n  ls    List\n  mod   Mods\n  help  Print\n\nOptions:\n      --json  JSON\n  -h, --help  Print help\n",
            ("ls",): "List <all> of a_b, or `c_d`\n\nUsage: vicerpf.exe ls [OPTIONS] <DIR>\n\nArguments:\n  <DIR>  The folder\n\nOptions:\n  -l, --long <N>\n          Sizes,\n          in a|b\n"
                     "      --json  JSON\n  -h, --help  Print help\n",
            ("mod",): "Mods\n\nUsage: vicerpf.exe mod <COMMAND>\n\nCommands:\n  pack  Pack\n  help  Print\n\nOptions:\n      --json  JSON\n",
            ("mod", "pack"): "Pack\n\nUsage: vicerpf.exe mod pack\n\nOptions:\n      --json  JSON\n"}
        commands = read_commands(lambda path: helps[tuple(path)], {"commands": {"ls": {"since": "0.1.0", "options": []}}})
        good = {
            "README.md": "# R\n\n[wiki](docs/wiki/a-page.md#the-part)\n",
            "docs/TOOLS.md": "# Cook\n\nRecipes here.\n",
            "docs/wiki/commands.json": as_text(commands),
            "docs/wiki/pages.txt": "## One\nhome.md\na-page.md | Short\n../TOOLS.md\n? ../NOTYET.md\n## Two\nmade all-commands | All\n",
            "docs/wiki/search.txt": "# words\na-page.md#the-part | other words\n",
            "docs/wiki/home.md": "# Home\n\nStart here. More text.\n\n[A](a-page.md#the-part) and [r](../../README.md) and [f](%swiki/a-page.html#cmd-ls).\n\n![m](../../assets/m.png)\n" % HOME,
            "docs/wiki/a-page.md": "# A page: it\n\nAll about it.\n\n## The part\n\n<!-- picture: shot | the page\n open -->\n\n| Command | What |\n|---|---|\n| `vicerpf ls` | Lists. |\n\n"
                                   "## `vicerpf mod pack`\n\nPacks.\n\n```sh part\nx = \"[no](link.md)\"\n<!-- kept -->\n```\n\n[up](#the-part) [home](home.md) [f](#cmd-ls) and [a link over\ntwo lines](home.md)\n",
            "assets/m.png": "png"}
        for path, text in good.items():
            put(path, text)
        problems, _ = check(root)
        expect("a good wiki", problems, [])
        w = Wiki(root)
        write_site(w, root / "out")
        page = (root / "out/wiki/a-page.html").read_text(encoding="utf-8")
        home = (root / "out/wiki/LANDING").read_text(encoding="utf-8")
        expect("a link to a page", '<a href="a-page.html#the-part">A</a>' in home)
        expect("a link to the repo", '<a href="%s/blob/main/README.md">r</a>' % REPO in home)
        expect("a site address stays on the site", '<a href="a-page.html#cmd-ls">f</a>' in home)
        expect("a picture", 'src="../screenshots/m.png"' in home and (root / "out/screenshots/m.png").is_file())
        expect("the row has its anchor", '<tr id="cmd-ls">' in page)
        expect("the usage is added", "<code>vicerpf ls [OPTIONS] &lt;DIR&gt;</code>" in page)
        made = w.by_out["all-commands"].text
        expect("a help text", "List `<all>` of `a_b`, or `c_d`." in made and "| `-l, --long <N>` | Sizes, in a\\|b. Since next. |" in made)
        expect("an option of every command is there once", made.count("`--json`"), 1)
        expect("a known release stays, a new one is next", (commands["commands"]["ls"]["since"], commands["commands"]["mod pack"]["since"]), ("0.1.0", "next"))
        expect("a group has no usage", "usage" in commands["commands"]["mod"], False)
        expect("a command links to its page", "[A page: it](%sa-page.html#vicerpf-mod-pack)" % WIKI in made)
        expect("a key can be a backtick", sitepage.inline("Press <kbd>`</kbd>, type `a<b` and `<kbd>`.") ==
               "Press <kbd>`</kbd>, type <code>a&lt;b</code> and <code>&lt;kbd&gt;</code>.")
        expect("a name in a table breaks at its joints", sitepage.breaks("a.b <code>vh.on_frame</code> <code>memRead</code>") ==
               "a.b <code>vh.<wbr>on_<wbr>frame</code> <code>mem<wbr>Read</code>")
        expect("a picture's place isn't shown", "the page" in page.split("<main", 1)[1], False)
        expect("back to home", 'href="./">home</a>' in page)
        expect("the search page names the row", 'data-w="vicerpf ls" data-a="other words"' in (root / "out/wiki/contents.html").read_text(encoding="utf-8"))
        write_github(w, root.parent / "gh")
        text = (root.parent / "gh/A-page-it.md").read_text(encoding="utf-8")
        expect("GitHub: no title", text.startswith("All about it."))
        expect("GitHub: a page link", "[home](Home)" in text)
        expect("GitHub: code is left alone", '```sh\nx = "[no](link.md)"\n<!-- kept -->\n```' in text)
        expect("GitHub: a link to a row goes to its heading", "[f](#the-part)" in text)
        expect("GitHub: a link over two lines", "[a link over\ntwo lines](Home)" in text)
        expect("GitHub: links go to the new site", sitepage.new_address("[a](%swiki/x.html#y) %s/gta6-save-editor/ %s/other/ %s/vicehook-x/" % ((HOME,) + (sitepage.SITE,) * 3)),
               "[a](https://vicehook.com/vicerpf/wiki/x.html#y) https://vicehook.com/save-editor/ https://projects.ethanaldrich.net/other/ https://projects.ethanaldrich.net/vicehook-x/")
        expect("GitHub: no dots in a name", github_name(sitepage.Page("", "", "", "x", "What a mod.toml holds", "")), "What-a-mod-toml-holds")
        for what, call in (("site", lambda: write_site(w, root / "docs")), ("github", lambda: write_github(w, root)), ("github", lambda: write_github(w, root / "docs/wiki"))):
            try:
                call()
                fails.append("%s wrote over the source" % what)
            except SystemExit:
                pass
        expect("the source is still there", (root / "README.md").exists() and (root / "docs/wiki/home.md").exists())
        slugs = sitepage.Slugs()
        expect("GitHub's anchors", [slugs(s) for s in ("Dup", "Dup", "Dup-1", "Dup")], ["dup", "dup-1", "dup-1-1", "dup-2"])
        expect("GitHub: a picture", RAW + "assets/m.png" in (root.parent / "gh/Home.md").read_text(encoding="utf-8"))
        for what, path, text, want in (
                ("a broken link", "docs/wiki/home.md", "# Home\n\nText.\n\n[x](gone.md)\n", "no such file"),
                ("a link in the wrong letters", "docs/wiki/home.md", "# Home\n\nText.\n\n[x](A-page.md)\n", "no such file"),
                ("a link with a title", "docs/wiki/home.md", "# Home\n\nText.\n\n[x](a-page.md \"t\")\n", "only [text](address)"),
                ("a reference link", "docs/wiki/home.md", "# Home\n\nText.\n\n[x][y]\n\n[y]: a-page.md\n", "only [text](address)"),
                ("HTML", "docs/wiki/home.md", "# Home\n\nText.\n\nPress <key> now.\n", "no HTML"),
                ("a cell with only next", "docs/wiki/home.md", "# Home\n\nText.\n\n| A | B |\n|---|---|\n| a | next |\n", "write `Since next`"),
                ("a key with no end", "docs/wiki/home.md", "# Home\n\nText.\n\nPress <kbd>F4 now.\n", "no HTML"),
                ("a bar in code in a table", "docs/wiki/home.md", "# Home\n\nText.\n\n| A | B |\n|---|---|\n| `a|b` | c |\n", "splits the cell"),
                ("a page the site doesn't have", "docs/wiki/home.md", "# Home\n\nText.\n\n[x](%snopage.html)\n" % HOME, "no such page on the site"),
                ("a broken link over two lines", "README.md", "[x\ny](gone.md)\n", "no such file"),
                ("a GitHub link to a file that is gone", "docs/wiki/home.md", "# Home\n\nText.\n\n[x](" + sitepage.REPO + "/blob/main/gone.cpp)\n", "no such file in this repo"),
                ("a lone backtick", "docs/wiki/home.md", "# Home\n\nText.\n\na `b`1` c\n", "a backtick with no partner"),
                ("search words for no heading", "docs/wiki/search.txt", "a-page.md#gone | words\n", "no such page or heading"),
                ("a command with an empty description", "docs/wiki/a-page.md", good["docs/wiki/a-page.md"].replace("Lists.", ""), "says nothing about `vicerpf ls`"),
                ("a command heading with nothing under it", "docs/wiki/a-page.md", good["docs/wiki/a-page.md"].replace("Packs.", "## Next"), "says nothing about `vicerpf mod pack`"),
                ("a broken anchor", "docs/wiki/home.md", "# Home\n\nText.\n\n[x](a-page.md#gone)\n", "no such heading"),
                ("a broken anchor in the README", "README.md", "[x](docs/wiki/a-page.md#gone)\n", "no such heading"),
                ("a command nobody describes", "docs/wiki/a-page.md", good["docs/wiki/a-page.md"].replace("`vicerpf ls`", "ls"), "no page describes `vicerpf ls`"),
                ("a command that isn't there", "docs/wiki/a-page.md", good["docs/wiki/a-page.md"] + "\n| F | W |\n|---|---|\n| `vicerpf never` | No. |\n", "which isn't a command"),
                ("a command on two pages", "docs/wiki/home.md", "# Home\n\nText.\n\n| F | W |\n|---|---|\n| `vicerpf ls` | Again. |\n", "described twice"),
                ("a page that isn't listed", "docs/wiki/lost.md", "# Lost\n\nText.\n", "isn't in pages.txt"),
                ("a page that isn't there", "docs/wiki/pages.txt", good["docs/wiki/pages.txt"] + "gone.md\n", "gone.md"),
                ("a page without a paragraph", "docs/wiki/home.md", "# Home\n", "no first paragraph")):
            put(path, text)
            problems, _ = check(root)
            expect(what, any(want in p for p in problems))
            if path in good:
                put(path, good[path])
            else:
                (root / path).unlink()
        put("docs/wiki/b.md", "# B\n\nIt has `x`. Since next. Next.\n")
        release(root, "1.2.0")
        expect("a release", stored(root)["commands"]["mod pack"]["since"], "1.2.0")
        expect("a release in a page", (root / "docs/wiki/b.md").read_text(encoding="utf-8"), "# B\n\nIt has `x`. Since 1.2.0. Next.\n")
    for f in fails:
        print("wiki selftest FAIL: " + f)
    print("wiki selftest: " + ("FAIL" if fails else "PASS"))
    return 1 if fails else 0


def main(argv):
    exe = argv[argv.index("--exe") + 1] if "--exe" in argv[:-1] else None
    what = argv[0] if argv else ""
    if what == "selftest":
        return selftest()
    if what == "check":
        problems, line = check(ROOT, exe)
        for p in problems:
            print("wiki: " + p)
        print("wiki: %s, %d problems" % (line, len(problems)))
        print("wiki check: " + ("FAIL" if problems else "PASS"))
        return 1 if problems else 0
    if what == "commands" and exe:
        new = as_text(read_commands(program(exe), stored(ROOT)))
        (ROOT / "docs/wiki/commands.json").write_text(new, encoding="utf-8", newline="\n")
        print("wiki: wrote docs/wiki/commands.json, %d of its first releases are next" % new.count('"since": "next"'))
        return 0
    if what == "release" and len(argv) == 2 and re.fullmatch(r"\d+\.\d+\.\d+", argv[1]):
        release(ROOT, argv[1])
        return 0
    if what == "pictures":
        for p in sitepage.wiki_pages(ROOT):
            for m in PICTURE.finditer(p.text):
                print("%s\t%s\t%s" % (m.group(1), p.path, re.sub(r"\s+", " ", m.group(2))))
        return 0
    if what in ("site", "github") and len(argv) == 2:
        wiki = Wiki(ROOT)
        n = (write_site if what == "site" else write_github)(wiki, pathlib.Path(argv[1]))
        for p in wiki.problems:
            print("wiki: " + p)
        print("wiki: wrote %d pages to %s" % (n, argv[1]))
        return 1 if wiki.problems else 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
