# Agent Instructions

## Using or integrating F-Office in your project

Read [`AGENT_ENTRYPOINT.md`](AGENT_ENTRYPOINT.md) first before installing tools
or changing files. It covers CLI installation (`install.sh` / `install.ps1`),
skill generation (`foffice skill`), MCP configuration (`foffice mcp`), the
`@f-office/*` JavaScript/React packages, the `f-office` Rust crate, the document
verification loop, and Fidelity Check reporting guardrails.

## Benchmarking or evaluating F-Office

Read [`BENCHMARKING.md`](BENCHMARKING.md) before writing a benchmark adapter or
comparing F-Office output against Microsoft Word. Word for Windows, Word for Mac,
and Word for the web lay out documents differently; F-Office targets Word for
Windows (`word-win`) and requires matching fonts and markup settings (`--fonts`,
`--markup`) for valid fidelity comparisons.

## Contributing to this repository

Before opening a pull request in `f-hq/f-office`:

- Run Rust checks:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
- For JS/TS changes under `packages/core/`, `packages/docs/`, or
  `packages/docs-react/`, run the package build and test scripts documented in
  [`CONTRIBUTING.md`](CONTRIBUTING.md).
- Never commit private, confidential, or copyrighted DOCX files. Use minimal
  synthetic DOCX fixtures for tests and [`https://f-office.org/check`](https://f-office.org/check)
  for Word layout comparison reports.
- Add user-facing changes under `## [Unreleased]` in [`CHANGELOG.md`](CHANGELOG.md), and keep `CHANGELOG.md`, `Cargo.toml`, and `packages/*/package.json` versions aligned on releases.
- Sign off commits with `git commit -s` and use Conventional Commits.
