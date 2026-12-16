# Benchmarking F-Office

Read this guide before building a benchmark harness, writing an adapter, or comparing
F-Office's PDF, PNG, or redline output against Microsoft Word.

## 1. Match the Microsoft Word platform (`--target`)

Microsoft Word does not lay out every document the same way across platforms. **Word for
Windows**, **Word for Mac**, and **Word for the web** differ on font metrics, line breaks,
tracked-change author colors, formatting balloons, and how a page with markup scales onto
paper.

F-Office targets **Word for Windows** (`--target word-win`, the default).

- Score F-Office against reference PDFs exported by **Word for Windows** (Microsoft 365
  Desktop on Windows).
- Do not score a `word-win` PDF against **Word for Mac** or **LibreOffice** reference PDFs
  and report the gap as a converter error. On documents with tracked formatting changes,
  Word for Windows draws formatting balloons and shrinks the page to fit the markup area,
  while Word for Mac omits those balloons — that single platform difference alone can drop
  pixel similarity by more than 10 points on tracked-change corpora.
- For an example Word for Windows reference set with SHA-256 provenance, see
  [`osolmaz/neurotic_docx_bench-word-win`](https://huggingface.co/datasets/osolmaz/neurotic_docx_bench-word-win)
  and the [`word-win` branch of `osolmaz/neurotic_docx_bench`](https://github.com/osolmaz/neurotic_docx_bench/tree/word-win).

## 2. Supply matching fonts (`--fonts`)

Layout fidelity depends on font metrics. Two benchmark modes are valid, and they measure
different things — report which one you ran and never mix them on one row:

1. **Exact Word fidelity (matching fonts):** Run F-Office with the **same Windows and
   Office fonts** installed on the Word for Windows machine that produced your reference
   PDFs. On Windows, F-Office reads system fonts automatically; on Linux or macOS, pass
   the font directories explicitly and skip unrelated host fonts:

   ```sh
   foffice convert doc.docx --to pdf --out out.pdf \
     --fonts /path/to/windows-fonts \
     --fonts /path/to/office-fonts \
     --no-system-fonts
   ```

2. **Open-fonts / container mode (no proprietary fonts):** `foffice` bundles open
   metric-compatible fonts from [Compatifont](https://github.com/compatifont/compatifont)
   (OFL-1.1) for the core Office families (Arial, Times New Roman, Calibri, Cambria,
   Cambria Math, Aptos, Courier New, Georgia, Segoe UI, Tahoma, Verdana, Leelawadee UI,
   and Office symbols). Pass `--no-system-fonts` for a deterministic open-fonts run:

   ```sh
   foffice convert doc.docx --to pdf --out out.pdf --no-system-fonts
   ```

   Documents that use third-party fonts or unbundled CJK/regional families will fall back
   to other faces in open-fonts mode, which can change line breaks and page counts
   compared to a Windows host with Microsoft fonts. Check `stderr` for `font-substituted`
   warnings (they are suppressed when `--format quiet` is set).

If you benchmark the Rust library (`f-office`) or WASM package (`@f-office/core`), load the
same font set into `FontDatabase` / `loadFontsFor` — the library itself does not bundle
fonts.

## 3. Match the markup view (`--markup-mode` / `--markup`)

`foffice convert` defaults to `--markup-mode all-markup`, matching Microsoft Word's
default **Save as PDF** (Document showing markup):

- Reference PDFs exported with Word's default **Save as PDF** (`ExportAsFixedFormat` with
  markup shown): use F-Office's default (`--markup all-markup`).
- Reference PDFs exported **without markup** (`wdExportDocumentContent`): pass
  `--markup no-markup`.
- Other modes supported: `--markup simple-markup` and `--markup original`.

Comparing an `all-markup` output against a `no-markup` reference (or vice versa) scores
completely different pages on every document with comments or tracked changes.

## 4. Benchmarking redlines (`foffice redline`)

`foffice redline` follows **Word for Windows Compare Documents** behavior:

- Pre-existing tracked changes in either input document are read as accepted before
  comparing.
- Hyperlinks touched by a change are emitted as `HYPERLINK` fields with revision marks in
  the field result; untouched hyperlinks stay `w:hyperlink`.
- Comments from both documents are preserved.
- Strict and Transitional OOXML namespaces are handled consistently.

For visual redline benchmarks, render **both** the candidate DOCX and Word's own Compare
Documents output with **Word for Windows** so both sides use the same renderer. For
semantic benchmarks, accept all changes and compare against the revised text, then reject
all changes and compare against the original text.

## 5. Hostile and edge-case inputs

F-Office enforces package, XML nesting, and resource safety limits cleanly (returning
documented non-zero exit codes rather than panicking or hanging) and runs each document's
work on a 16 MiB stack across CLI, MCP, and `serve`.

Where Microsoft Word for Windows itself opens and prints an unusual but valid document
(for example, zero-sized page dimensions clamped to Word's 0.1 in minimum page size),
F-Office matches Word's output rather than returning an artificial error.

## 6. Provenance checklist

Include these fields alongside any published benchmark score so results can be reproduced:

- Exact F-Office version (`foffice --version` or crate/npm package version)
- Exact CLI command and flags (`--target`, `--markup`, `--fonts`, `--no-system-fonts`,
  `--dpi`)
- Font mode: matching Windows + Office fonts vs open bundled fonts only
- Exact Microsoft Word build, OS version, active printer, and export mode used for the
  reference PDFs
- Number of documents scored, failures/timeouts, and how page-count mismatches are
  penalized
