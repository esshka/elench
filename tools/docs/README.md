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
The Rust example has a separate lock file. Use a clean virtual environment.

```bash
python -m pip install elench-py==0.2.0
cargo install --locked elench-mcp --version 0.2.0
python tools/docs/test_docs.py
```

GitHub Pages serves the root of the `gh-pages` branch. Copy the generated
files into its `docs/` directory only. Keep the root landing page,
assets and `.nojekyll` file. The documentation workflow builds and tests
the site and provides a static artifact. Publishing is a separate step.
