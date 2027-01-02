"""What the pages this repo makes for the site share: the look, the page frame and a small Markdown reader.
tools/wiki.py imports it. Python's standard library only.

The Markdown is the part the docs use: headings (with GitHub's anchors), paragraphs, fenced code, nested lists, tables, quotes,
pictures, links, code, bold and italics. HTML comments are left out. Anything else shows as it is written.
"""
import html
import re

SITE = "https://projects.ethanaldrich.net"
NEW = "https://vicehook.com"
# where a tool's folder is on the new site. The pages made for the site keep the old address: its builder changes it.
MOVED = {"vicehook": "", "vicerpf": "/vicerpf", "gta6-save-editor": "/save-editor", "gta6-modding": "/start"}
HOME = SITE + "/vicerpf/"
REPO = "https://github.com/0x000NULL/vicerpf"
DISCORD = "https://discord.gg/JMUHz5CDF3"

STYLE = """
:root{--floor:#0e1118;--panel:#151a24;--line:#262b3b;--text:#f2f2f7;--soft:#c9cde0;--muted:#9aa0b4;--pink:#ff3e9a;--pink-soft:#ff7ab8;--teal:#2ee6d6;--code:#0a0d14;--ink:#14091f;--gold:#ffd24a;--comment:#8e96ab;--sky2:#3b1846;
--sans:"Segoe UI Variable Text","Segoe UI",system-ui,-apple-system,Roboto,"Helvetica Neue",Arial,sans-serif;
--mono:ui-monospace,"Cascadia Mono",Consolas,Menlo,monospace}
*{box-sizing:border-box}
html{scroll-padding-top:76px;scrollbar-color:var(--sky2) var(--floor)}
body{margin:0;background:var(--floor);color:var(--text);font:1rem/1.65 var(--sans);-webkit-text-size-adjust:100%}
a{color:var(--pink-soft);text-underline-offset:.2em;text-decoration-thickness:1px}
a:hover{color:#fff}
a:focus-visible,summary:focus-visible,input:focus-visible,label:focus-visible{outline:2px solid var(--teal);outline-offset:2px;border-radius:4px}
.skip{position:absolute;left:-999px}.skip:focus{left:12px;top:12px;background:#fff;color:#000;padding:8px 12px;z-index:10}
.top{position:sticky;top:0;z-index:5;background:var(--floor);border-bottom:1px solid var(--line)}
.bar{display:flex;align-items:center;justify-content:space-between;gap:4px 24px;flex-wrap:wrap;min-height:60px;max-width:1360px;margin:0 auto;padding:0 24px}
.brand{display:flex;align-items:center;gap:10px;font:800 1.3rem/1 var(--sans);letter-spacing:-.02em;color:var(--text);text-decoration:none}
.brand img{border-radius:22%}.brand b{color:var(--pink)}
.bar nav a{display:inline-block;padding:9px 0;margin-left:20px;color:var(--soft);text-decoration:none;font-size:.9375rem}
.bar nav a:first-child{margin-left:0}
.bar nav a:hover,.bar nav a[aria-current]{color:#fff;text-decoration:underline;text-decoration-color:var(--pink);text-decoration-thickness:2px}
main{min-width:0;padding:34px 0 64px}
main.one{max-width:62rem;margin:0 auto;padding:30px 24px 64px}
h1,h2,h3,h4{line-height:1.2;text-wrap:balance;overflow-wrap:break-word}
h1{font-size:clamp(1.8rem,3.4vw,2.4rem);letter-spacing:-.02em;margin:0 0 14px}
h2{font-size:1.45rem;margin:42px 0 12px}
h3{font-size:1.13rem;margin:30px 0 8px}
h4{font-size:1rem;margin:22px 0 6px}
p,ul,ol,pre,table,blockquote{margin:0 0 16px}
p,li{text-wrap:pretty;overflow-wrap:break-word}
li{margin:4px 0}li>ul,li>ol,li>p,li>pre{margin:6px 0}
li::marker{color:var(--pink)}
main p,main li{max-width:46rem}
code{background:var(--panel);border:1px solid var(--line);padding:.06em .34em;border-radius:5px;font:.875em var(--mono);overflow-wrap:anywhere}
pre{background:var(--code);border:1px solid var(--line);border-radius:10px;padding:14px 16px;overflow-x:auto;font:.84rem/1.55 var(--mono);scrollbar-width:thin;scrollbar-color:var(--sky2) transparent}
pre code{background:none;border:0;padding:0;font:inherit;overflow-wrap:normal}
.c{color:var(--comment)}.k{color:var(--pink-soft)}.s{color:var(--teal)}.n{color:var(--gold)}
.t{overflow-x:auto;margin:0 0 18px;scrollbar-width:thin}
code b{font-weight:inherit;white-space:nowrap}
table{border-collapse:collapse;width:100%;margin:0;font-size:.9375rem}
th,td{text-align:left;padding:8px 14px 8px 0;border-bottom:1px solid var(--line);vertical-align:top}
th{color:var(--muted);font-weight:600}
td code{overflow-wrap:break-word}
kbd{background:var(--panel);border:1px solid var(--line);border-bottom-width:2px;padding:.06em .4em;border-radius:5px;font:.875em var(--mono)}
td:first-child{min-width:9rem}
tr:target td,:target{background:rgba(46,230,214,.1)}
blockquote{padding:2px 0 2px 16px;border-left:1px solid var(--pink);color:var(--soft)}
blockquote p:last-child{margin-bottom:0}
img{max-width:100%;height:auto;border-radius:10px}
.dim{color:var(--muted)}
ul.cols{columns:15rem;padding-left:1.2rem}
.foot{border-top:1px solid var(--line);margin-top:48px;padding-top:16px;color:var(--muted);font-size:.9rem}
@media(max-width:700px){.top{position:static}html{scroll-padding-top:12px}.bar{padding:8px 16px}.bar nav a{margin:0 16px 0 0}main.one{padding:22px 16px 48px}td{padding-right:10px}td:first-child{min-width:7rem}}
@media print{.top,.side,.toc,.foot{display:none}body{background:#fff;color:#000}}
""".strip()

FRAME = """<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark">
<meta name="theme-color" content="#0e1118">
<title>{title}</title>
<meta name="description" content="{desc}">
{canonical}<link rel="icon" href="{up}icon.svg" type="image/svg+xml">
<style>{style}</style>
</head>
<body>
<a class="skip" href="#main">Skip to the page</a>
<header class="top"><div class="bar">
<a class="brand" href="{up}"><img src="{up}icon.svg" width="30" height="30" alt=""><span>vice<b>rpf</b></span></a>
<nav aria-label="Site">{nav}</nav>
</div></header>
{body}
</body>
</html>
"""

NAV = (("Wiki", "wiki/"), ("Releases", "releases/"), ("GitHub", REPO), ("Discord", DISCORD))


def new_address(text):
    """The text with the links to the four tools' pages on vicehook.com. Links to other pages of the old site stay."""
    return re.sub(re.escape(SITE) + r"/(%s)(?![\w-])/?" % "|".join(MOVED), lambda m: NEW + MOVED[m[1]] + "/", text)


def frame(title, desc, url, up, body, here="", style="", noindex=False):
    """A whole page. URL is its address, UP the way from it to the vicerpf folder, HERE the name of its place in the top bar."""
    nav = "".join('<a href="%s"%s>%s</a>' % (href if ":" in href else up + href, ' aria-current="true"' if name == here else "", name)
                  for name, href in NAV)
    head = '<meta name="robots" content="noindex">\n' if noindex else (
        '<link rel="canonical" href="%s">\n<meta property="og:title" content="%s">\n<meta property="og:description" content="%s">\n'
        '<meta property="og:url" content="%s">\n<meta property="og:image" content="%ssocial-preview.png">\n'
        % (url, html.escape(title), html.escape(desc), url, HOME))
    return FRAME.format(title=html.escape(title), desc=html.escape(desc), canonical=head, style=STYLE + style, up=up or "./", nav=nav, body=body)


def moved(target, title):
    """A page left at an old address: it sends the reader on, with the #anchor when scripts are on."""
    t = html.escape(target)
    return ('<!doctype html>\n<html lang="en"><head><meta charset="utf-8"><title>%s</title><meta name="robots" content="noindex">'
            '<script>location.replace("%s"+location.hash)</script><meta http-equiv="refresh" content="0;url=%s"></head>'
            '<body><p>This page moved to <a href="%s">%s</a>.</p></body></html>\n' % (html.escape(title), t, t, t, html.escape(title)))


# ---- Markdown ------------------------------------------------------------------------------------------------------

def slug(text):
    """The anchor GitHub gives a heading."""
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", text)
    return re.sub(r"[^\w\- ]", "", text.strip().lower()).replace(" ", "-")


class Slugs:
    """slug() with GitHub's -1, -2 on a heading that comes again."""
    def __init__(self):
        self.seen = {}

    def __call__(self, text):
        first = s = slug(text)
        while s in self.seen:
            self.seen[first] += 1
            s = "%s-%d" % (first, self.seen[first])
        self.seen[s] = 0
        return s


def github_link(target, folder="docs"):
    """A link in a doc points into the repo on GitHub. Web links and #anchors stay."""
    if re.match(r"[a-z]+:", target) or target.startswith("#"):
        return target
    return REPO + "/blob/main/" + join(folder, target)


def join(folder, target):
    parts = [p for p in folder.split("/") if p]
    for p in target.split("/"):
        if p == "..":
            if parts:
                parts.pop()
        elif p not in (".", ""):
            parts.append(p)
    return "/".join(parts)


LINK = re.compile(r"(!?)\[((?:[^\[\]]|\[[^\[\]]*\])*)\]\(([^)\s]+)\)")


# Code, or a key: <kbd>`</kbd> is the one way to write that key, and it's the one HTML tag a page can use.
SPAN = re.compile(r"(`+)(.+?)(?<!`)\1(?!`)|<kbd>([^<>\n]{1,20})</kbd>", re.S)


def inline(text, resolve=github_link):
    """Inline Markdown to HTML. Code and links are taken out first, so nothing inside them is read as markup."""
    kept = []

    def keep(s):
        kept.append(s)
        return "\0%d\0" % (len(kept) - 1)

    def code(m):
        if m.group(3):
            return keep("<kbd>" + html.escape(m.group(3), quote=False) + "</kbd>")
        s = m.group(2)
        return keep("<code>" + html.escape(s[1:-1] if s.startswith(" ") and s.endswith(" ") and s.strip() else s, quote=False).replace("-&gt;", "<b>-&gt;</b>") + "</code>")

    text = SPAN.sub(code, text)
    text = re.sub(r"\\([\\`*_{}\[\]()#+.!|<>~-])", lambda m: keep(html.escape(m.group(1))), text)
    text = re.sub(r"<(https?://[^>\s]+)>", lambda m: keep('<a href="%s">%s</a>' % (html.escape(m.group(1)), html.escape(m.group(1)))), text)
    s = html.escape(text, quote=False)

    def anchor(m):
        href = html.escape(resolve(html.unescape(m.group(3))))
        if m.group(1):
            return keep('<img src="%s" alt="%s" loading="lazy">' % (href, html.escape(re.sub("\0\\d+\0", "", m.group(2)))))
        return keep('<a href="%s">' % href) + m.group(2) + keep("</a>")

    for _ in range(2):  # a picture inside a link
        s = LINK.sub(anchor, s)
    s = re.sub(r"(?<![\"\w/=])https?://[^\s<>\0]*[^\s<>\0.,;:)'\"]", lambda m: keep('<a href="%s">%s</a>' % (m.group(0), m.group(0))), s)
    s = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", s)
    s = re.sub(r"(?<![\w*])\*([^*\s](?:[^*]*[^*\s])?)\*(?![\w*])", r"<em>\1</em>", s)
    while "\0" in s:
        s = re.sub("\0(\\d+)\0", lambda m: kept[int(m.group(1))], s)
    return s


ITEM = re.compile(r"^(\s*)([-*+]|\d{1,3}[.)])(\s+)(.*)")
FENCE = re.compile(r"^(\s*)(`{3,}|~{3,})\s*(.*)$")


def markdown(text, shift=0, resolve=github_link, slugs=None):
    """Block Markdown to HTML. SHIFT moves the headings down that many levels."""
    return "\n".join(blocks(no_comments(text.replace("\r\n", "\n")).split("\n"), shift, resolve, slugs or Slugs()))


def no_comments(text):
    """TEXT without its <!-- comments -->. One inside a code block stays."""
    return "".join(part if code else re.sub(r"^<!--.*?-->[ \t]*\n?", "", part, flags=re.S | re.M) for code, part in chunks(text))


def blocks(lines, shift, resolve, slugs):
    out, para, i = [], [], 0

    def flush():
        if para:
            out.append("<p>" + inline(" ".join(para), resolve) + "</p>")
            para.clear()

    while i < len(lines):
        line = lines[i]
        m = FENCE.match(line)
        if m:
            flush()
            indent, mark, lang, body = len(m.group(1)), m.group(2), m.group(3).split(), []
            i += 1
            while i < len(lines) and lines[i].strip() != mark:
                body.append(lines[i][min(indent, len(lines[i]) - len(lines[i].lstrip())):])
                i += 1
            i += 1
            out.append("<pre><code%s>%s</code></pre>" % (
                ' class="language-%s"' % html.escape(lang[0]) if lang else "", highlight("\n".join(body), lang[0] if lang else "")))
            continue
        m = re.match(r"(#{1,6})\s+(.*?)\s*#*$", line)
        if m:
            flush()
            level = min(6, len(m.group(1)) + shift)
            out.append('<h%d id="%s">%s</h%d>' % (level, html.escape(slugs(m.group(2))), inline(m.group(2), resolve), level))
            i += 1
            continue
        if line.startswith("|"):
            flush()
            rows = []
            while i < len(lines) and lines[i].startswith("|"):
                rows.append(table_cells(lines[i]))
                i += 1
            out.append(table(rows, resolve))
            continue
        if line.startswith(">"):
            flush()
            quote = []
            while i < len(lines) and lines[i].startswith(">"):
                quote.append(re.sub(r"^> ?", "", lines[i]))
                i += 1
            out.append("<blockquote>%s</blockquote>" % "\n".join(blocks(quote, shift, resolve, slugs)))
            continue
        if re.fullmatch(r"\s*(-{3,}|\*{3,}|_{3,})\s*", line):
            flush()
            out.append("<hr>")
            i += 1
            continue
        m = ITEM.match(line)
        if m and (not para or not m.group(2)[0].isdigit() or m.group(2)[:-1] == "1"):
            flush()
            base, ordered, start, items = len(m.group(1)), m.group(2)[0].isdigit(), m.group(2)[:-1], []
            while i < len(lines):
                m = ITEM.match(lines[i])
                if not m or len(m.group(1)) != base or m.group(2)[0].isdigit() != ordered:
                    break
                width, item, loose = base + len(m.group(2)) + min(len(m.group(3)), 4), [m.group(4)], False
                i += 1
                while i < len(lines):
                    s = lines[i]
                    depth = len(s) - len(s.lstrip())
                    if not s.strip():
                        j = i
                        while j < len(lines) and not lines[j].strip():
                            j += 1
                        if j == len(lines) or len(lines[j]) - len(lines[j].lstrip()) < min(width, base + 2) or not lines[j].startswith(" "):
                            break
                        item += [""] * (j - i)
                        loose, i = True, j
                        continue
                    if depth <= base and (ITEM.match(s) or not item[-1].strip()) or depth <= base and re.match(r"\s*(```|#{1,6} |\||>)", s):
                        break
                    item.append(s[min(depth, width):])
                    i += 1
                body = "\n".join(blocks(item, shift, resolve, slugs))
                if not loose:  # a one-paragraph item reads as plain text
                    body = re.sub(r"^<p>(.*?)</p>", r"\1", body, count=1, flags=re.S)
                items.append("<li>%s</li>" % body)
                j = i
                while j < len(lines) and not lines[j].strip():
                    j += 1
                m = ITEM.match(lines[j]) if j < len(lines) else None
                if m and len(m.group(1)) == base and m.group(2)[0].isdigit() == ordered:
                    i = j
            tag = "ol" if ordered else "ul"
            out.append("<%s%s>%s</%s>" % (tag, ' start="%s"' % start if ordered and start != "1" else "", "".join(items), tag))
            continue
        if not line.strip():
            flush()
        else:
            para.append(line.strip())
        i += 1
    flush()
    return out


def table_cells(line):
    s = line.strip()
    s = s[1:] if s.startswith("|") else s
    s = s[:-1] if s.endswith("|") and not s.endswith("\\|") else s
    cells, cur, code, skip = [], "", False, False
    for n, ch in enumerate(s):  # a bar inside a code span is not a cell break, nor one after a backslash
        if skip:
            skip = False
            cur += ch
        elif ch == "\\" and s[n + 1:n + 2] == "|":
            skip = True
        elif ch == "|" and not code:
            cells.append(cur.strip())
            cur = ""
        else:
            code ^= ch == "`"
            cur += ch
    return cells + [cur.strip()]


def breaks(cell):
    """A cell's HTML with places to break in its code names, for a phone: after a dot, _ or slash, and before a capital."""
    def text(m):
        return re.sub(r"(?<=[._/\\])(?=\w)|(?<=[a-z])(?=[A-Z])", "<wbr>", m.group(0))
    return re.sub(r"<code>.*?</code>", lambda m: re.sub(r"(?<=>)[^<]+", text, m.group(0)), cell)


COMMAND = re.compile(r"`vicerpf((?: [a-z][a-z0-9-]*)+)`")


def command_anchor(cell):
    """The #anchor of a table row that describes a command: its first cell is the command and nothing else. "" for other rows."""
    m = COMMAND.fullmatch(cell.strip())
    return "cmd" + m.group(1).replace(" ", "-") if m else ""


def table(rows, resolve=github_link):
    rows = [r for r in rows if not all(re.fullmatch(r":?-+:?", c) for c in r)]
    if not rows:
        return ""
    head = "".join("<th>" + inline(c, resolve) + "</th>" for c in rows[0])
    body = []
    for r in rows[1:]:
        row = command_anchor(r[0])
        body.append("<tr%s>%s</tr>" % (' id="%s"' % row if row else "", "".join("<td>" + breaks(inline(c, resolve)) + "</td>" for c in r)))
    return '<div class="t"><table><thead><tr>%s</tr></thead><tbody>%s</tbody></table></div>' % (head, "".join(body))


# ---- Colors for code: comments, strings, numbers, keywords ------------------------------------------------------------

C_LIKE = r"//[^\n]*|/\*.*?\*/"
WORDS = {
    "lua": "and break do else elseif end false for function goto if in local nil not or repeat return then true until while",
    "cpp": "auto bool break case char class const constexpr continue default delete do double else enum extern false float for if include int "
           "namespace new nullptr private public return short signed sizeof static struct switch template this true typedef typename "
           "uint32_t uint64_t int64_t uint8_t union unsigned using virtual void volatile while define pragma endif ifdef ifndef",
    "cs": "async await bool break case catch class const continue default do double else enum false finally float for foreach if in int "
          "interface internal long namespace new null object out override params private protected public readonly ref return sealed "
          "static string struct switch this throw true try uint ulong using var virtual void while",
    "js": "async await break case catch class const continue default delete do else export extends false finally for from function if "
          "import in instanceof interface let new null of return static switch this throw true try type typeof undefined var void while yield",
    "rust": "as break const continue crate else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self "
            "static struct super trait true type unsafe use where while",
    "python": "and as assert break class continue def del elif else except False finally for from global if import in is lambda None not or "
              "pass raise return True try while with yield",
    "json": "true false null",
}
ALIAS = {"c": "cpp", "c++": "cpp", "h": "cpp", "csharp": "cs", "javascript": "js", "typescript": "js", "ts": "js", "rs": "rust", "py": "python", "luau": "lua"}
COMMENT = {"lua": r"--\[\[.*?\]\]|--[^\n]*", "cpp": C_LIKE, "cs": C_LIKE, "js": C_LIKE, "rust": C_LIKE, "python": r"#[^\n]*",
           "ini": r"^[ \t]*[;#][^\n]*", "sh": r"(?:^|(?<=\s))#[^\n]*", "bat": r"^(?:rem|::)[^\n]*", "powershell": r"(?:^|(?<=\s))#[^\n]*", "toml": r"#[^\n]*", "json": r"(?!)"}
STRING = r'"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])*\''


def highlight(code, lang):
    lang = ALIAS.get(lang, lang)
    if lang not in COMMENT:
        return html.escape(code, quote=False)
    string = r'"(?:\\.|[^"\\\n])*"' if lang == "rust" else r"`(?:\\.|[^`\\])*`|" + STRING if lang == "js" else r'"[^"\n]*"' if lang in ("bat", "ini") else STRING
    words = WORDS.get(lang)
    parts = [r"(?P<c>%s)" % COMMENT[lang], r"(?P<s>%s)" % string]
    if lang == "ini":
        parts.append(r"(?P<k>^\[[^\]\n]*\])")
    if words:
        parts += [r"(?P<n>(?<![\w.])(?:0[xX][0-9a-fA-F]+|\d+(?:\.\d+)?)(?:[uUlLfF]*)\b)", r"(?P<k>(?<![\w.])(?:%s)\b)" % words.replace(" ", "|")]
    out, at = [], 0
    for m in re.finditer("|".join(parts), code, re.S | re.M | (re.I if lang == "bat" else 0)):
        out.append(html.escape(code[at:m.start()], quote=False))
        out.append('<span class="%s">%s</span>' % (m.lastgroup, html.escape(m.group(0), quote=False)))
        at = m.end()
    return "".join(out) + html.escape(code[at:], quote=False)


def first_sentence(text, cap=155):
    s = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", text)
    s = re.sub(r"</?kbd>|[`*]", "", re.sub(r"\s+", " ", s)).strip()
    m = re.match(r"(.{20,}?[.!?])(\s|$)", s)
    s = m.group(1) if m else s
    return s if len(s) <= cap else s[:cap - 3].rsplit(" ", 1)[0] + "..."


# ---- The wiki's pages: docs/wiki/pages.txt ----------------------------------------------------------------------------

class Page:
    """One wiki page. PATH is its file from the repo's top folder, OUT its name on the site without .html, TEXT its Markdown."""
    def __init__(self, path, group, label, out, title, text, made=False):
        self.path, self.group, self.label, self.out = path, group, label or title, out
        self.title, self.text, self.made = title, text, made

    @property
    def href(self):
        return "./" if self.out == "home" else self.out + ".html"

    @property
    def desc(self):
        for part in re.split(r"\n\s*\n", re.sub(r"<!--.*?-->", "", self.text, flags=re.S)):
            if part.strip() and not re.match(r"\s*(#|\||```|>|!\[)", part):
                return first_sentence(part)
        return ""


def out_name(entry):
    """home.md -> home, ../cookbook.md -> cookbook, ../TOOLS.md -> tools"""
    return entry.replace("../", "")[:-3].replace("/", "-").lower()


def wiki_pages(root, problems=None):
    """The pages in pages.txt's order. A line is a file as docs/wiki/ sees it, then maybe | and a short name for the side menu.
    '## Name' starts a group. 'FILE = name' gives the page another name on the site. '?' in front means the file may not be there yet. 'made NAME' is a page wiki.py writes itself."""
    problems = problems if problems is not None else []
    folder, pages, group = root / "docs" / "wiki", [], ""
    for line in (folder / "pages.txt").read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line.startswith("## "):
            group = line[3:].strip()
            continue
        if not line or line.startswith("#"):
            continue
        entry, _, label = (p.strip() for p in line.partition("|"))
        if entry.startswith("made "):
            pages.append(Page("", group, label, entry[5:].strip(), label, "", made=True))
            continue
        maybe, entry = entry.startswith("?"), entry.lstrip("? ")
        entry, _, out = (p.strip() for p in entry.partition("="))
        path = join("docs/wiki", entry)
        if not (root / path).is_file():
            if not maybe:
                problems.append("pages.txt names %s, which isn't there" % entry)
            continue
        text = (root / path).read_text(encoding="utf-8").replace("\r\n", "\n")
        m = re.match(r"\s*# +(.+)", text)
        if not m:
            problems.append("%s doesn't start with a # title" % entry)
        pages.append(Page(path, group, label, out or out_name(entry), re.sub(r"[`*]", "", m.group(1)).strip() if m else entry, text))
    return pages


def chunks(text):
    """[(True for a code block, its lines)], in order. Joined, they are TEXT again."""
    out, fence = [], None
    for line in text.splitlines(True):
        m = FENCE.match(line.rstrip("\n"))
        if fence:
            out[-1][1].append(line)
            fence = None if line.strip() == fence else fence
            continue
        if m or not out or out[-1][0]:
            out.append((bool(m), []))
        fence = m.group(2) if m else None
        out[-1][1].append(line)
    return [(code, "".join(lines)) for code, lines in out]


def prose(text, change):
    """TEXT with CHANGE done to each paragraph and table row outside code. Code spans are put aside first and come back after."""
    def one(part):
        codes = []
        part = SPAN.sub(lambda c: codes.append(c.group(0)) or "\1%d\1" % (len(codes) - 1), part)
        return re.sub("\1(\\d+)\1", lambda c: codes[int(c.group(1))], change(part))
    return "".join(part if code else "".join(one(p) for p in re.split(r"(\n[ \t]*\n|\n(?=\|))", part)) for code, part in chunks(text))


def unread(text):
    """What the site's Markdown or the check of links can't read, as [why]."""
    out = []

    def look(part):
        if part.startswith("|") and any("|" in c.replace("\\|", "") for c in re.findall(r"`+[^`]*`+", part)):
            out.append("a | inside code in a table splits the cell on GitHub, write \\|: " + part[:60])
        if part.startswith("|") and re.search(r"\| *next *\|", part):
            out.append("a cell with only \"next\", which a release doesn't change to its number, write `Since next`: " + part[:60])
        return part

    for code, part in chunks(no_comments(text)):
        if not code:
            for line in part.split("\n"):
                look(line)

    def rest(part):
        left = LINK.sub("", LINK.sub("", part))
        for m in re.finditer(r"\]\([^)]*\)?|\]\[[^\]]*\]|^\[[^\]]+\]:.*|</?[A-Za-z][^>\s]*[^>]*>", left, re.M):
            if not re.match(r"<https?://[^>\s]+>", m.group(0)):
                out.append("only [text](address) links and no HTML can be checked: " + m.group(0)[:60])
        if "`" in SPAN.sub("", part):
            out.append("a backtick with no partner (code that has one needs two on each side): " + part.strip()[:60])
        return part

    prose(no_comments(text), rest)
    return out


def outside_code(text):
    """The lines of a page that aren't in a code block."""
    fence = None
    for line in text.split("\n"):
        m = FENCE.match(line)
        if fence:
            if line.strip() == fence:
                fence = None
        elif m:
            fence = m.group(2)
        else:
            yield line


def headings(text):
    """[(level, text, anchor)]"""
    slugs, out = Slugs(), []
    for line in outside_code(text):
        m = re.match(r"(#{1,6})\s+(.*?)\s*#*$", line)
        if m:
            out.append((len(m.group(1)), m.group(2), slugs(m.group(2))))
    return out


def row_headings(text):
    """{a described command's #anchor: the #anchor of the heading above its row}. GitHub has no place for a row."""
    out, slugs, cur = {}, Slugs(), ""
    for line in outside_code(text):
        m = re.match(r"(#{1,6})\s+(.*?)\s*#*$", line)
        if m:
            cur = slugs(m.group(2))
        row = line.startswith("|") and command_anchor(table_cells(line)[0])
        if row:
            out.setdefault(row, cur)
    return out


def anchors(text):
    """Every #anchor a page has: its headings and the rows that describe a command."""
    out = {a for _, _, a in headings(text)}
    for line in outside_code(text):
        row = line.startswith("|") and command_anchor(table_cells(line)[0])
        if row:
            out.add(row)
    return out
