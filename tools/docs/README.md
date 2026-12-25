# Build and test the documentation

Use Python 3.11 or later. From the repository root, install the build tools
in a virtual environment and start a local preview.

```bash
python -m pip install -r tools/docs/requirements.txt
python tools/docs/build.py
python -m http.server 8000 --bind 127.0.0.1 --directory target/docs-site
```

Open [the preview](http://127.0.0.1:8000/). You can also open
`target/docs-site/index.html` directly. The search index and assets
are local. Add each new guide to `GROUPS` in `build.py`.

The tests use the published Python package and the installed MCP executable.
The Rust example uses the matching checkout and its own lock file. Use a clean virtual environment.

```bash
python -m pip install elench-py==0.4.3
cargo install --locked elench-mcp --version 0.4.3
python tools/docs/test_docs.py
```

## Build the public site

GitHub Pages serves the root of the `gh-pages` branch. The source of
the landing page is `docs/announce.html`. Build the complete site from
the repository root and check the preview before publication.

```bash
python tools/docs/build.py --site
python -m http.server 8000 --bind 127.0.0.1 --directory target/public-site
```

To update a clean checkout of `gh-pages`, use `--site --out PATH` with
the path to that checkout. Check the diff for obsolete pages. The build
keeps files that it does not generate. The documentation workflow tests
the site and provides a static artifact. Publishing is a separate step.
