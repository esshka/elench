"""Build the Elench handbook from the Markdown guides and executable examples."""

import argparse
import json
import re
import shutil
import tomllib
from html import escape
from pathlib import Path
from urllib.parse import urlsplit

from jinja2 import Environment, FileSystemLoader, StrictUndefined
from markdown_it import MarkdownIt
from markupsafe import Markup
from pygments import highlight
from pygments.formatters import HtmlFormatter
from pygments.lexers import get_lexer_by_name

ROOT = Path(__file__).resolve().parents[2]
DOCS = ROOT / "docs"
REPO = "https://github.com/esshka/elench"
# The handbook runs examples from the published release during RC tests.
VERSION = tomllib.loads((ROOT / "examples/rust/Cargo.toml").read_text())["dependencies"]["elench-runtime"].removeprefix("=")
GROUPS = {
    "Start here": {
        "README": "Overview",
        "getting-started": "Quick start",
        "migration": "Upgrade from 0.1.x",
    },
    "Use Elench": {
        "python": "Python",
        "local-mcp": "MCP server",
        "rust": "Rust",
        "local": "Local data",
        "model-mode": "Model mode",
    },
    "Examples": {
        "examples/orders": "Order totals",
        "examples/configuration": "Configuration",
        "examples/document-updates": "Document updates",
        "examples/agent-memory": "Agent memory",
    },
    "Reference": {
        "architecture": "Architecture",
        "storage": "Storage and recovery",
        "performance": "Performance",
        "limitations": "Troubleshooting",
        "development": "Development",
    },
    "Development preview": {
        "reproducible": "Reproducible calculations",
        "context-lock": "Portable context.lock",
        "offline-replay": "Offline replay",
        "release-candidate": "0.3.0 release candidate",
    },
    "Roadmap": {"plans/v0.3.0": "v0.3.0 plan"},
}
LABELS = {k: v for items in GROUPS.values() for k, v in items.items()}
SOURCES = {(DOCS / (key + ".md")).resolve(): key for key in LABELS}


def page(key):
    return ("index" if key == "README" else key.replace("/", "-")) + ".html"


def slug(text):
    return re.sub(r"[^\w -]", "", text.lower()).replace(" ", "-")


def link(source, href):
    url = urlsplit(href)
    if url.scheme or not url.path:
        return href
    path = (source.parent / url.path).resolve()
    fragment = "#" + url.fragment if url.fragment else ""
    if path in SOURCES:
        return page(SOURCES[path]) + fragment
    if not path.exists() or not path.is_relative_to(ROOT):
        raise ValueError(f"Broken link in {source}: {href}")
    kind = "tree" if path.is_dir() else "blob"
    return f"{REPO}/{kind}/main/{path.relative_to(ROOT).as_posix()}{fragment}"


def code_block(code, lang):
    if lang in {"python", "rust", "json", "bash"}:
        body = highlight(code, get_lexer_by_name(lang), HtmlFormatter(nowrap=True))
    else:
        body = escape(code)
    return (
        f'<div class="sample"><div class="caption">{escape(lang)}'
        '<button type="button" class="copy" aria-label="Copy code">Copy</button></div>'
        f'<pre tabindex="0"><code>{body}</code></pre></div>'
    )


def render(source, key, index):
    md = MarkdownIt("commonmark", {"html": False}).enable("table")
    md.renderer.rules["fence"] = lambda ts, i, *_: code_block(ts[i].content, ts[i].info)
    md.renderer.rules["table_open"] = lambda *_: '<div class="table" tabindex="0"><table>'
    md.renderer.rules["table_close"] = lambda *_: "</table></div>"
    tokens = md.parse(source.read_text(encoding="utf-8"))
    if tokens[0].tag != "h1":
        raise ValueError(f"Missing title in {source}")
    title = tokens[1].content
    toc = []
    ids = set()
    sections = []
    for i, token in enumerate(tokens):
        if token.type == "heading_open":
            heading = tokens[i + 1].content.replace("`", "")
            anchor = slug(heading)
            if not anchor or anchor in ids:
                raise ValueError(f"Invalid heading in {source}: {heading}")
            ids.add(anchor)
            token.attrSet("id", anchor)
            if token.tag != "h1":
                toc.append((anchor, heading, token.tag))
            sections.append([page(key) + "#" + anchor, title, heading, ""])
        elif token.type == "inline":
            sections[-1][3] += " " + token.content.replace("`", "")
            for part in token.children:
                if part.type == "link_open":
                    part.attrSet("href", link(source, part.attrGet("href")))
    index.extend(sections)
    html = md.renderer.render(tokens, md.options, {})
    if key.startswith("examples/"):
        example = ROOT / "examples" / (key.split("/")[1].replace("-", "_") + ".py")
        html += code_block(example.read_text(), "python")
    if key == "README":
        # Use the same calculator and styles as the interactive landing page.
        demo = (DOCS / "index.html").read_text()
        figure = (
            demo.split("data-local-flow>", 1)[1].split("<figure>", 1)[1].split("</figure>", 1)[0]
        )
        html = html.replace(
            '<h2 id="guides">',
            f'<div class="flow" data-local-flow><figure>{figure}</figure></div><h2 id="guides">',
        )
    return title, toc, Markup(html), sections[0][3].strip()


def build(out):
    out.mkdir(parents=True, exist_ok=True)
    template = Environment(
        loader=FileSystemLoader(DOCS / "site"),
        autoescape=True,
        undefined=StrictUndefined,
        trim_blocks=True,
        lstrip_blocks=True,
        keep_trailing_newline=True,
    ).get_template("page.html")
    pages = list(LABELS)
    index = []
    for source, key in SOURCES.items():
        title, toc, article, description = render(source, key, index)
        i = pages.index(key)
        group = next(g for g in GROUPS if key in GROUPS[g])
        html = template.render(
            key=key,
            title=title,
            group=group,
            groups=GROUPS,
            page=page,
            version=VERSION,
            repo=REPO,
            toc=toc,
            article=article,
            labels=LABELS,
            description=description[:195],
            prev=pages[i - 1] if i else None,
            next=pages[i + 1] if i + 1 < len(pages) else None,
        )
        (out / page(key)).write_text(html, encoding="utf-8")
    (out / "search.js").write_text("window.elenchIndex=" + json.dumps(index) + ";\n")
    for filename in ("docs.css", "docs.js"):
        shutil.copyfile(DOCS / "site" / filename, out / filename)
    for filename in ("flow.css", "flow.js"):
        shutil.copyfile(DOCS / filename, out / filename)
    print(f"{len(pages)} pages, {len(index)} searchable sections in {out}")


def build_site(out):
    """Build the landing page and handbook in a GitHub Pages root."""
    build(out / "docs")
    shutil.copyfile(DOCS / "announce.html", out / "index.html")
    for filename in ("styles.css", "flow.css", "flow.js"):
        shutil.copyfile(DOCS / filename, out / filename)
    (out / ".nojekyll").touch()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--site", action="store_true", help="Include the landing page")
    args = parser.parse_args()
    if args.site:
        build_site(args.out or ROOT / "target/public-site")
    else:
        build(args.out or ROOT / "target/docs-site")
