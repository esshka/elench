"""The papers of GDVBench as text, from the full-text XML of PubMed Central (PMC).

The RACE code reads each paper as a PDF that MinerU parsed, with page images for a
vision model. This module has no PDF and no image: it takes the JATS XML that PMC gives
for an open-access paper, and makes text blocks from the paragraphs, the figure and
table captions and the table cells. A result that is only in a figure is thus not
in the text.

    python -I benchmarks/gdv_docs.py coverage     # no paid call: which papers have a body in PMC
"""

import csv
import json
import pathlib
import re
import sys
import time
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ElementTree

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402

DATASET = "https://huggingface.co/datasets/capybaraczh/GDVBench/resolve/main/"
FILES = ("data/train.csv", "data/validation.csv", "data/test.csv", "sop/SOP9.md", "sop/SOP10.md", "sop/SOP11.md")
DATA = common.ROOT / "data" / "gdvbench"
IDCONV = "https://pmc.ncbi.nlm.nih.gov/tools/idconv/api/v1/articles/"
EFETCH = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi"
# NCBI asks for a tool name. It gives 3 requests in one second to a client with no key.
TOOL = "elench-benchmark"
PAUSE = 0.4
# The number of passages of one search, as in the RACE code.
TOP_K = 5


def get(url, **query):
    time.sleep(PAUSE)
    with urllib.request.urlopen(f"{url}?{urllib.parse.urlencode(query | {'tool': TOOL})}", timeout=120) as response:  # noqa: S310
        return response.read().decode("utf-8")


def download():
    for name in FILES:
        target = DATA / name
        if not target.exists():
            target.parent.mkdir(parents=True, exist_ok=True)
            urllib.request.urlretrieve(DATASET + name, target)  # noqa: S310 - a fixed https URL


def inputs(split):
    """The inputs of a split by id. An input is one gene, disease, mode of inheritance
    and paper, with the evidence entries that the ClinGen curators scored for it."""
    download()
    out = {}
    with open(DATA / "data" / f"{split}.csv", encoding="utf-8-sig", newline="") as file:
        for row in csv.DictReader(file):
            key = "|".join(row[name] for name in ("Reference_PMID", "GENE ID", "DISEASE ID", "MOI"))
            names = ("Gene", "Disease", "MOI", "SOP")
            item = out.setdefault(key, {"pmid": row["Reference_PMID"], **{name.lower(): row[name] for name in names}, "entries": []})
            item["entries"].append({name: row[name] for name in ("Label", "Experimental_Category", "Explanation", "Points", "Default_Points")})
    return out


def pmcids(pmids):
    """The PMC id of each PubMed id that has one. The answers stay in a file."""
    cache = DATA / "pmcids.json"
    known = json.loads(cache.read_text()) if cache.exists() else {}
    missing = sorted(set(pmids) - set(known))
    for start in range(0, len(missing), 100):
        records = json.loads(get(IDCONV, ids=",".join(missing[start : start + 100]), format="json"))["records"]
        known.update({str(record["requested-id"]): record.get("pmcid") for record in records})
    cache.write_text(json.dumps(known, indent=1, sort_keys=True))
    return {pmid: known[pmid] for pmid in pmids if known.get(pmid)}


def xml_of(pmid, pmcid):
    """The XML of one paper, downloaded one time. PMC gives the front matter only for a
    paper whose publisher does not permit the full text as XML."""
    target = DATA / "xml" / f"{pmid}.xml"
    if not target.exists():
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(get(EFETCH, db="pmc", id=pmcid))
    return target.read_text()


# An element of this kind ends a word. An inline element, such as italic text, does not.
BREAKS = {"label", "title", "caption", "p", "td", "th", "tr", "list-item", "table"}


def text_of(element, skip=()):
    """The text of an element, without the text of the elements in `skip`."""
    parts = []

    def walk(node):
        parts.append(node.text or "")
        for child in node:
            if child not in skip:
                walk(child)
            parts.append((" " if child.tag in BREAKS else "") + (child.tail or ""))

    walk(element)
    return " ".join("".join(parts).split())


def blocks(xml):
    """The text blocks of a paper, in the order of the paper: `kind` (`text`, `figure`
    or `table`), `section` and `text`. Without a body, only the abstract is there."""
    article = ElementTree.fromstring(xml).find(".//article")
    if article is None:
        return []
    out = []

    def add(kind, section, text):
        if text:
            out.append({"kind": kind, "section": section, "text": text})

    def walk(element, section):
        for child in element:
            if child.tag == "sec":
                title = child.find("title")
                walk(child, text_of(title) if title is not None else section)
            elif child.tag == "p":
                # A figure or a table in a paragraph is a block of its own.
                inner = [item for item in child.iter() if item.tag in ("fig", "table-wrap")]
                add("text", section, text_of(child, inner))
                for item in inner:
                    caption(item, section)
            elif child.tag in ("fig", "table-wrap"):
                caption(child, section)
            elif child.tag == "preformat":
                # An old paper is one block of scanned text. Its lines go into blocks
                # of the size of a paragraph.
                lines, size = [], 0
                for line in [*"".join(child.itertext()).splitlines(), None]:
                    if line is None or (lines and size + len(line) > SCAN_CHARS):
                        add("text", section, " ".join(" ".join(lines).split()))
                        lines, size = [], 0
                    if line is not None:
                        lines.append(line)
                        size += len(line)
            elif child.tag in ("fig-group", "table-wrap-group", "boxed-text", "list", "list-item", "supplementary-material", "floats-group", "app-group", "app"):
                walk(child, section)

    def caption(element, section):
        add("figure" if element.tag == "fig" else "table", section, text_of(element))

    for abstract in article.iter("abstract"):
        add("text", "Abstract", text_of(abstract))
    for part in ("body", "back", "floats-group"):
        for element in article.iter(part):
            walk(element, "")
    return out


SCAN_CHARS = 1500
# A paper with less block text than this has no full text for the agent: the body is
# not there, or it is a short note.
USABLE_CHARS = 10_000


def usable(xml):
    return sum(len(block["text"]) for block in blocks(xml)) >= USABLE_CHARS


def search(paper, keywords, k=TOP_K):
    """The blocks that have each keyword, with no difference between upper and lower
    case: the `k` blocks with the most keyword occurrences first, then in the order of
    the paper. This is the search rule of the RACE paper."""
    words = [word.lower() for word in keywords if word.strip()]
    found = []
    for number, block in enumerate(paper):
        text = block["text"].lower()
        counts = [text.count(word) for word in words]
        if words and all(counts):
            found.append((-sum(counts), number, block))
    return [block for _, _, block in sorted(found, key=lambda item: item[:2])[:k]]


def coverage():
    """For each split: the papers with a PMC id, and the papers with usable text. Also
    the share of the body text that is in the blocks, as a check of `blocks`."""
    lines = []
    for split in ("train", "validation", "test"):
        items = inputs(split)
        pmids = sorted({item["pmid"] for item in items.values()})
        ids = pmcids(pmids)
        sizes, kept = {}, []
        for pmid in ids:
            xml = xml_of(pmid, ids[pmid])
            sizes[pmid] = sum(len(block["text"]) for block in blocks(xml))
            body = ElementTree.fromstring(xml).find(".//body")
            if body is not None and sizes[pmid] >= USABLE_CHARS:
                kept.append(sizes[pmid] / max(1, len(text_of(body))))
        good = {pmid for pmid, size in sizes.items() if size >= USABLE_CHARS}
        lines.append(
            {
                "split": split,
                "papers": len(pmids),
                "with a PMC id": len(ids),
                "with usable text": len(good),
                "share": len(good) / len(pmids),
                "inputs with usable text": sum(item["pmid"] in good for item in items.values()),
                "median characters": sorted(sizes[pmid] for pmid in good)[len(good) // 2] if good else None,
                "lowest share of the body text in the blocks": min(kept) if kept else None,
            }
        )
    print(common.table(lines, list(lines[0])))


if __name__ == "__main__":
    if sys.argv[1:] != ["coverage"]:
        print(__doc__)
        sys.exit(2)
    coverage()
