"""Run published-package examples and check the built documentation."""

import importlib.metadata
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urlsplit

from build import DOCS, LABELS, REPO, ROOT, SOURCES, VERSION, build_site, page, slug

README = ROOT / "README.md"
EXAMPLES = ROOT / "examples"
RUST = EXAMPLES / "rust"


def snippets(path, lang):
    return re.findall(r"^```" + lang + r"\n(.*?)^```$", path.read_text(), re.M | re.S)


def run(command, cwd, stdin=None):
    proc = subprocess.run(
        command, input=stdin, cwd=cwd, capture_output=True, text=True, timeout=600, check=False
    )
    if proc.returncode:
        raise AssertionError(f"{command[0]} exited {proc.returncode}\n{proc.stdout}\n{proc.stderr}")
    return proc.stdout.strip()


class Page(HTMLParser):
    def __init__(self, source):
        super().__init__()
        self.ids = []
        self.links = []
        self.titles = 0
        self.feed(source.read_text())
        self.close()

    def handle_starttag(self, tag, attrs):
        if tag == "h1":
            self.titles += 1
        for name, value in attrs:
            if name in ("href", "src"):
                self.links.append(value)
            if name == "id":
                self.ids.append(value)


class Handbook(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.folder = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.folder.cleanup)
        cls.site = Path(cls.folder.name) / "docs"
        build_site(cls.site.parent)
        cls.pages = {p.name: Page(p) for p in cls.site.glob("*.html")}

    def test_landing_page(self):
        root = self.site.parent
        home = Page(root / "index.html")
        self.assertTrue((root / ".nojekyll").is_file())
        self.assertEqual(home.titles, 1)
        self.assertEqual(len(home.ids), len(set(home.ids)))
        self.assertIn("./docs/offline-replay.html", home.links)
        landing = (root / "index.html").read_text()
        self.assertIn("releases/tag/v" + VERSION, landing)
        self.assertIn("elench-py/" + VERSION + "/", landing)
        self.assertNotIn("DEVELOPMENT PREVIEW", landing)
        for link in home.links:
            url = urlsplit(link)
            if url.scheme:
                continue
            path = root / url.path
            if path.is_dir():
                path = path / "index.html"
            self.assertTrue(path.is_file(), link)
            if url.fragment:
                self.assertIn(url.fragment, Page(path).ids, link)

    def test_navigation_and_search(self):
        self.assertEqual(set(SOURCES), set(DOCS.rglob("*.md")))
        self.assertEqual(set(self.pages), {page(key) for key in LABELS})
        for name, html in self.pages.items():
            self.assertEqual(html.titles, 1, name)
            self.assertEqual(len(html.ids), len(set(html.ids)), name)
            self.assertTrue(set(self.pages).issubset(html.links), name)
            for link in html.links:
                url = urlsplit(link)
                if url.scheme:
                    self.assertEqual(url.scheme, "https")
                    continue
                path = url.path or name
                self.assertTrue((self.site / path).is_file(), (name, link))
                if url.fragment:
                    self.assertIn(url.fragment, self.pages[path].ids, (name, link))
        self.assertIn("data-local-flow", (self.site / "index.html").read_text())
        data = (self.site / "search.js").read_text().removeprefix("window.elenchIndex=").strip()
        hits = json.loads(data.removesuffix(";"))
        for href, *_ in hits:
            path, anchor = href.split("#")
            self.assertIn(anchor, self.pages[path].ids)
        self.assertTrue(any("elench_patch_many" in h[3] for h in hits))

    def test_repository_links(self):
        for source in [README, *SOURCES, EXAMPLES / "README.md", ROOT / "plugin/README.md"]:
            for href in re.findall(r"\]\(([^)\s]+)\)", source.read_text()):
                href = href.replace(REPO + "/blob/main/", "/").replace(REPO + "/tree/main/", "/")
                url = urlsplit(href)
                if url.scheme:
                    continue
                if url.path.startswith("/"):
                    target = ROOT / url.path[1:]
                else:
                    target = (source.parent / url.path).resolve() if url.path else source
                self.assertTrue(target.exists(), (source, href))
                if url.fragment and target.suffix == ".md":
                    headings = re.findall(r"^#+ (.+)$", target.read_text(), re.M)
                    self.assertIn(url.fragment, [slug(h.replace("`", "")) for h in headings], href)

    def test_version_and_configuration(self):
        self.assertEqual(importlib.metadata.version("elench-py"), VERSION)
        manifest = tomllib.loads((RUST / "Cargo.toml").read_text())
        self.assertEqual(manifest["dependencies"]["elench-runtime"]["version"], "=" + VERSION)
        preset = json.loads((ROOT / "plugin/mcp_config.local.json").read_text())
        for path in [README, DOCS / "getting-started.md"]:
            text = path.read_text()
            self.assertIn("cargo install --locked elench-mcp --version " + VERSION, text)
            self.assertIn("python -m pip install elench-py==" + VERSION, text)
            self.assertEqual(json.loads(snippets(path, "json")[0]), preset)
        for path in [README, *SOURCES]:
            for block in snippets(path, "json"):
                json.loads(block)
            for block in snippets(path, "python"):
                compile(block, str(path), "exec")

    def test_performance_table(self):
        data = json.loads((ROOT / "benchmarks/results/rc1-cost.json").read_text())["sizes"]
        for path in [README, DOCS / "performance.md"]:
            for arm, metric, unit, scale in [
                ("C", "cold_one", "ms", 1), ("C", "cold_peak", "MiB", 1),
                ("D", "cold_capture", "ms", 1), ("D", "replay", "ms", 1),
                ("D", "rebuild", "ms", 1), ("D", "full", "s", 1000),
            ]:
                row = " | ".join(
                    f"{data[n]['arms'][arm][metric][0] / scale:.2f} {unit}"
                    for n in ("10000", "100000", "1000000")
                )
                self.assertIn(row, path.read_text())


class PublishedExamples(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.cwd = Path(folder.name)

    def python(self, code):
        return run([sys.executable, "-I", "-c", code], self.cwd)

    def test_python_quick_starts(self):
        for path in [README, DOCS / "getting-started.md"]:
            self.assertEqual(self.python(snippets(path, "python")[0]), "200\n220")
        blocks = snippets(DOCS / "python.md", "python")
        self.assertEqual(len(blocks), 2)
        for code in blocks:
            self.python(code)

    def test_strict_calculation(self):
        output = self.python(snippets(DOCS / "reproducible.md", "python")[0])
        identity, value = output.splitlines()
        self.assertRegex(identity, r"^[a-f0-9]{64}$")
        self.assertEqual(value, "200")

    def test_shipping_session(self):
        reopen, ingest, patch, refresh = snippets(DOCS / "local.md", "python")
        self.python(ingest)
        self.assertEqual(self.python(reopen), "100\nFalse")
        self.python(patch)
        result = self.python(refresh)
        self.assertTrue(result.startswith("157\n"), result)

    def test_example_programs(self):
        for path in sorted(EXAMPLES.glob("*.py")):
            with self.subTest(example=path.stem):
                guide = DOCS / "examples" / (path.stem.replace("_", "-") + ".md")
                self.assertIn("python examples/" + path.name, guide.read_text())
                result = run([sys.executable, "-I", str(path)], self.cwd)
                self.assertEqual(result, snippets(guide, "text")[0].strip())

    def test_local_protocol(self):
        guide = (DOCS / "local-mcp.md").read_text()
        lines = guide.split("<<'JSON'\n", 1)[1].split("\nJSON\n", 1)[0]
        requests = [json.loads(line) for line in lines.splitlines()]
        for i, method in enumerate(("tools/list", "resources/list"), 7):
            requests.append({"jsonrpc": "2.0", "id": i, "method": method})
        payload = "".join(json.dumps(r) + "\n" for r in requests)
        result = run(["elench-mcp", "--local", "--store", "mcp.redb"], self.cwd, payload)
        replies = {r["id"]: r["result"] for r in map(json.loads, result.splitlines())}
        self.assertEqual(replies[1]["serverInfo"]["version"], VERSION)
        self.assertEqual(replies[4]["structuredContent"]["value"], 205)
        self.assertEqual(replies[6]["structuredContent"]["value"], 225)
        definition = json.loads((ROOT / "crates/mcp/src/local.json").read_text())
        self.assertEqual(replies[7]["tools"], definition["tools"])
        self.assertEqual(replies[8]["resources"], definition["resources"])
        names = re.findall(r"^\| `(elench_\w+)` \|", guide, re.M)
        self.assertCountEqual(names, [t["name"] for t in definition["tools"]])
        for resource in definition["resources"]:
            self.assertIn(resource["uri"], guide)
        self.assertIn(f"{len(names)} tools and three resources", README.read_text())

    def test_rust(self):
        target = Path(os.getenv("CARGO_TARGET_DIR", ROOT / "target/docs-examples")).resolve()

        def cargo(path, binary):
            return run(
                [
                    "cargo",
                    "run",
                    "--locked",
                    "--release",
                    "--manifest-path",
                    str(path / "Cargo.toml"),
                    "--bin",
                    binary,
                    "--target-dir",
                    str(target),
                ],
                self.cwd,
            )

        self.assertEqual(cargo(RUST, "elench-orders-example"), "Subtotal 200 -> 220")
        shutil.copy(RUST / "Cargo.lock", self.cwd)
        runtime = json.dumps(str(ROOT / "crates/runtime"))
        manifest = (RUST / "Cargo.toml").read_text().replace('"../../crates/runtime"', runtime)
        (self.cwd / "Cargo.toml").write_text(manifest)
        # Each snippet needs its own binary even when Cargo reuses the target directory.
        programs = self.cwd / "src/bin"
        programs.mkdir(parents=True)
        self.python(snippets(DOCS / "local.md", "python")[1])
        for guide in ["rust.md", "local.md"]:
            name = "guide-" + Path(guide).stem
            (programs / f"{name}.rs").write_text(snippets(DOCS / guide, "rust")[0])
            cargo(self.cwd, name)


if __name__ == "__main__":
    unittest.main(verbosity=2)
