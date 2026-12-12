# Agent Entrypoint

Attention agent: start here when you are asked to install, configure, integrate,
or use F-Office for DOCX reading, editing, conversion, viewing, or Fidelity Check
reporting.

## Operating rules

- Inspect the target repository and local environment before installing tools or
  changing files. Update existing config in place instead of duplicating it.
- Keep all document processing local by default. F-Office runs locally on CPU
  and in the browser without calling Microsoft Word or sending files to a server.
- Never upload a document to Fidelity Check (`foffice report`, the MCP `report`
  tool, or `https://f-office.org/api/checks`) without explicit user approval.
  When approved, default to `--access private` unless the user asks for a public
  share link (`--access public-link`).
- Ask the user only for choices you cannot infer: whether they want CLI, MCP,
  browser/React integration, or Rust crate usage; whether custom fonts are
  required; and explicit confirmation before uploading any file externally.
- If you are benchmarking or evaluating F-Office against Microsoft Word, read
  [`BENCHMARKING.md`](BENCHMARKING.md) first: match the Word for Windows target,
  supply matching Windows/Office fonts (`--fonts`), and align `--markup` with the
  reference PDFs.

## First pass

1. Check whether `foffice` is already installed (`command -v foffice && foffice --version`).
2. Inspect the target repository to see what kind of project it is:
   - Agent workflow or automation repo: use the `foffice` CLI with `SKILL.md` or
     configure the `foffice mcp` server.
   - Web or React app (`package.json`): integrate `@f-office/core`,
     `@f-office/docs`, or `@f-office/docs-react`.
   - Rust workspace (`Cargo.toml`): depend on the `f-office` crate.
3. Check whether an existing `foffice` skill or MCP entry is already configured
   (`.agents/skills/foffice/SKILL.md`, `.claude/skills/foffice/SKILL.md`, or the
   host's MCP configuration).

## Install or configure F-Office

### CLI and agent skill (no Rust required)

Install the prebuilt binary (SHA-256 verified against GitHub Releases):

```sh
# macOS / Linux
curl -LsSf https://f-office.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://f-office.org/install.ps1 | iex
```

Fallback when Cargo is preferred: `cargo binstall f-office-cli` or
`cargo install f-office-cli`. Standalone release installs check for updates in
the background every 12 hours (set `FOFFICE_NO_AUTO_UPDATE=1` to disable) and
can also be updated manually with `foffice update`.

Install the matching agent skill into the repo (or globally with `--global`):

```sh
foffice skill --outdir .agents/skills --overwrite
```

For Claude Code project skills, use `--claude` (or `--outdir .claude/skills`).

### MCP server

When the user wants tool-based MCP integration instead of shell commands,
register `foffice mcp` with `--allow` scoped to the working directory:

```sh
claude mcp add foffice -- foffice mcp --allow .
```

Any MCP client can launch `foffice mcp --allow <dir>` over stdio. Global options
(`--target`, `--fonts`, `--config`, `--allow`) apply to every tool call.

### JavaScript / TypeScript / React

Choose the smallest layer that fits the app:

- Headless layout, rasterization, and PDF export in browser or Node.js:
  `npm install @f-office/core`
- Drop-in `<f-office-docs>` Web Component (framework-free):
  `npm install @f-office/docs @f-office/core`
- Full React 19 viewer shell (`<DocsApp />` or composable `<DocsProvider>`):
  `npm install @f-office/docs-react @f-office/docs @f-office/core react react-dom`

`<DocsApp />` includes a built-in Document Fidelity popover and opt-in Word
comparison dialog (`reportFidelity`). Air-gapped or enterprise apps can disable
external reporting with `reportFidelity={false}` or supply a custom `onReport`
callback.

### Rust library

Add `f-office = "0.9"` to `Cargo.toml` and pass font files (or open fonts from
Compatifont) into `f_office::FontDatabase`.

## Working with DOCX files (verification loop)

When creating, reading, or editing DOCX files via `foffice`:

1. Read structure first with `foffice read <file>` (outputs tab-separated
   addresses such as `p12` and `t2/r4/c1/p1` automatically when an agent
   environment variable is set, or pass `--format agent` / `--format json`).
2. Apply changes atomically with `foffice edit <file> <edits.json> --out <out.docx>`
   (test risky patches with `--dry-run` first).
3. Validate package and XML references with `foffice check <out.docx>`.
4. Inspect layout changes with `foffice diff <before.docx> <after.docx> --outdir diff`
   or render pages directly with `foffice convert <out.docx> --to png --pages 1-3 --outdir pages`.
5. Check stderr for `font-substituted` warnings; supply `--fonts <dir>` if the
   document relies on custom fonts not covered by the bundled open fonts.

## Reporting Word layout mismatches

Only run this step after the user explicitly asks to compare a file against
Microsoft Word or approves uploading that specific file to Fidelity Check:

```sh
foffice report document.docx --pages 2-3 --note "Table wraps one line early" --wait
```

- Default access is `--access private` (only readable with the returned manage
  token). Pass `--access public-link` only if the user wants a shareable URL for
  a GitHub issue or teammate.
- Uploaded files auto-delete after 30 days and can be erased immediately via the
  check page or `https://f-office.org/check/delete`.
- When filing a GitHub bug report, paste the public Fidelity Check URL instead
  of attaching private or confidential `.docx` files.

## Validation

Before finishing:

- CLI setup: run `foffice --version` and confirm the skill file exists if
  requested.
- MCP setup: verify the configured server entry points to `foffice mcp` with an
  appropriate `--allow` scope.
- Document edits: confirm `foffice check` exits `0` (no schema/reference errors)
  and inspect rendered page PNGs or `foffice diff` regions for unintended page
  shifts.
- App integration: run the target repository's typecheck, build, and test
  commands.

## Final report

Report concisely back to the user:

- What was installed or changed (binary version, skill path, MCP config, or
  package files).
- Verification results (`foffice --version`, `foffice check`, changed pages, or
  app test status).
- Any Fidelity Check URL and manage link (only if the user approved submitting a
  report), plus any unsupported platform or missing font notes.
