<!-- LOGO -->
<h1 align="center">
  <img src="assets/logo/mark.svg" alt="F-Office logo" width="72">
  <br>F-Office
</h1>
<p align="center">
  A drop-in replacement for Microsoft Word, for the agentic era.
  <br />
  <a href="https://docx.run">Live demo</a>
  ·
  <a href="docs/index.md">Docs</a>
  ·
  <a href="https://f-office.org/check">Fidelity Check</a>
  ·
  <a href="#quick-setup-tell-your-agent-about-f-office">Agent setup</a>
  ·
  <a href="#install-foffice-cli">CLI</a>
  ·
  <a href="#use-from-rust">Rust</a>
  ·
  <a href="#use-from-javascript--typescript-f-officecore-and-f-officedocs">JavaScript / Browser</a>
  ·
  <a href="#roadmap-and-status">Roadmap</a>
  ·
  <a href="BENCHMARKING.md">Benchmarking</a>
  ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

https://github.com/user-attachments/assets/37910f02-7dcd-437e-a6c6-e4a17e92b864

F-Office is a Rust layout, rendering, and editing engine for DOCX documents, built for AI agents and applications that need every page to break the way Microsoft Word breaks it.

In contracts, filings, and reports, pagination is part of the document. People notice where a page ends, how a table splits across pages, and which line a signature lands on, so an edit that shifts a page break can spoil a document even when every word is right. F-Office closes that loop. An agent or program can inspect paragraphs and tables by stable address, apply atomic edit lists that either land in full or leave the file untouched, see exactly which pages moved, and render full pages or cropped diffs to PNG or PDF before handing the file back.

Microsoft Word lays out documents using Windows and Office fonts that are absent on Linux servers, containers, and browsers. The `foffice` CLI bundles metric-compatible open fonts from [Compatifont](https://github.com/compatifont/compatifont) (OFL-1.1) so lines break at the same word on any machine, with no copy of Word and no Windows host. The same engine compiles to WebAssembly (`@f-office/core`) for browser and Node.js apps, using lazy ZIP reading, progressive Page-1-first loading, and tiled rendering to stay within mobile memory budgets, alongside the drop-in **F-Office Docs** (`F-Docs`) browser component (`@f-office/docs`) and React 19 UI (`@f-office/docs-react`).

Currently supports **F-Office Docs** (Word for Windows `word-win` DOCX files), with **F-Office Sheets** (`@f-office/sheets`, XLSX) and **F-Office Slides** (`@f-office/slides`, PPTX) planned next. The F stands for Free. Any other reading is on you.

## Quick setup: tell your agent about F-Office

Copy this block into your coding agent to set up or integrate F-Office in your repository.

```text
Set up F-Office for this project (CLI, MCP, web viewer, or Rust crate).

Attention agent: start with this file before changing files:
https://raw.githubusercontent.com/f-hq/f-office/main/AGENT_ENTRYPOINT.md

Follow it exactly. Ask before uploading any file to Fidelity Check.
```

## Install `foffice` (CLI)

Standalone binary installer (no Rust toolchain required, SHA-256 verified):

```sh
# macOS / Linux
curl -LsSf https://f-office.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://f-office.org/install.ps1 | iex
```

Or install with Cargo / `cargo-binstall` (or download from [GitHub Releases](https://github.com/f-hq/f-office/releases)):

```sh
cargo binstall f-office-cli
# or compile from crates.io:
cargo install f-office-cli
```

Install the agent skill or run the MCP server:

```sh
# Install SKILL.md for Claude Code, Codex, Cursor, OpenCode, or Pi
foffice skill --outdir .agents/skills

# Or register as an MCP server
claude mcp add foffice -- foffice mcp --allow .
```

### Quick CLI examples

```sh
# Convert a DOCX file to PDF or PNG page images
foffice convert report.docx --to pdf --out out/report.pdf
foffice convert report.docx --to png --pages 1-3 --dpi 150 --outdir pages

# Read paragraphs and tables with their addresses and page spans
foffice read report.docx
foffice read report.docx --at t1 --format json

# Apply an atomic JSON edit list and see which pages changed
foffice edit report.docx edits.json --out report-v2.docx

# Visually compare two DOCX files and render cropped changed regions
foffice diff report.docx report-v2.docx --outdir diff

# Generate a live SKILL.md for automation agents
foffice skill --outdir .agents/skills
```

By default, `foffice` bundles open metric-compatible fonts from [Compatifont](https://github.com/compatifont/compatifont) (OFL-1.1) covering Arial, Arial Narrow, Arial Black, Times New Roman, Calibri, Cambria, Cambria Math, Aptos, Aptos Display, Courier New, Georgia, Segoe UI, Comic Sans MS, Tahoma, Verdana, Leelawadee UI, and the Office symbol fonts when those fonts are not installed on your system.

## Use from Rust

The library itself does not ship fonts. Pass your own font files or open metric-compatible fonts from [Compatifont](https://github.com/compatifont/compatifont).

Add `f-office` to your `Cargo.toml`:

```toml
[dependencies]
f-office = "0.10"
```

```rust
use f_office::{Document, FontDatabase, Options};

fn convert_to_pdf(docx: &[u8], font_bytes: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut fonts = FontDatabase::new();
    fonts.add_font(font_bytes)?;

    let opened = Document::open(docx, &fonts, &Options::default())?;
    for (index, page) in opened.value.pages().iter().enumerate() {
        let width_pt = page.width().units() as f64 / f_office::Length::UNITS_PER_POINT as f64;
        let height_pt = page.height().units() as f64 / f_office::Length::UNITS_PER_POINT as f64;
        println!("page {}: {:.1} x {:.1} pt", index + 1, width_pt, height_pt);
    }

    let pdf = opened.value.write_pdf(&fonts)?;
    Ok(pdf.value)
}
```

## Use from JavaScript / TypeScript (`@f-office/core` and `@f-office/docs`)

Headless engine (browser and Node.js):

```sh
npm install @f-office/core
```

```ts
import { init, Renderer, loadFontsFor } from "@f-office/core";

await init();
const renderer = new Renderer();

// Load fonts required by the document (e.g., from @compatifont/fonts or your own CDN)
await loadFontsFor(renderer, docxBytes, async (family) => fetchFontFamily(family));

using doc = renderer.openDocx(docxBytes, { target: "word-win" });
using page = doc.renderPage(0, 96 * devicePixelRatio);
ctx.putImageData(page.toImageData(), 0, 0);

// Or export directly to PDF
const pdfBytes = doc.writePdf();
```

Drop-in F-Office Docs browser component (`<f-office-docs>` / `FOfficeDocs`, zero framework):

```sh
npm install @f-office/docs @f-office/core
```

React 19 Google Docs–style UI (`<DocsApp />`, `<DocsProvider>`, `<FOfficeDocs />`):

```sh
npm install @f-office/docs-react @f-office/docs @f-office/core react react-dom
```

See [`packages/core/README.md`](packages/core/README.md) for the headless WASM engine and Web Worker API, [`packages/docs/README.md`](packages/docs/README.md) for the framework-free `<f-office-docs>` Web Component, and [`packages/docs-react/README.md`](packages/docs-react/README.md) for the React 19 components and composable Docs UI.

## Reporting Word layout mismatches

If a DOCX page looks different from Microsoft Word, you can compare it directly against Microsoft Word and share a Fidelity Check report instead of attaching files to GitHub issues:

- **Web:** drop the `.docx` on [f-office.org/check](https://f-office.org/check).
- **In-app viewer:** open the Document Fidelity indicator (or **Help → Compare with Word…**) inside `@f-office/docs-react`.
- **CLI / agents:** run `foffice report document.docx --pages 2 --note "Table wraps early" --wait` (or call the isomorphic MCP `report` tool after user approval).

Uploaded files auto-delete after 30 days and can be erased immediately at any time.

## Roadmap and status

F-Office is early work (`0.x`), and its public API may evolve before `1.0`.

|  #  | Milestone                                                                        | Status |
| :-: | -------------------------------------------------------------------------------- | :----: |
|  1  | Text, lists, tables, sections, columns, headers, footers, footnotes, and fields  |   ✅   |
|  2  | Pixel output, PDF export, CLI (`foffice`), and JS/WASM engine (`@f-office/core`) |   ✅   |
|  3  | Floating pictures, text boxes, shapes, and text wrapping                         |   ✅   |
|  4  | Charts (column, bar, line, pie, doughnut, scatter, combo)                        |   ⚠️   |
|  5  | Comments and tracked changes                                                     |   ⚠️   |
|  6  | East Asian text layout                                                           |   ⚠️   |
|  7  | Drop-in `<f-office-docs>` Web Component (`@f-office/docs`)                       |   ✅   |
|  8  | Other suite products (F-Office Sheets / XLSX, F-Office Slides / PPTX)            | <abbr title="Because the author does not have AI psychosis and chooses quality over quantity">Not a priority</abbr> |

## License

Licensed under the [MIT License](LICENSE). See [NOTICE](NOTICE) for third-party attributions.

---

Microsoft, Office, Word, Excel and PowerPoint are trademarks of Microsoft. F-Office is not affiliated with Microsoft.
