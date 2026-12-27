# Changelog

All notable changes to F-Office are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and F-Office follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html) (`0.x` pre-1.0 releases may include breaking API or CLI changes between minor versions).

## [Unreleased]

### Fixed

- **Text in SVG pictures**: drew characters that the named font does not have, such as the Chinese labels of a chart, with the document's fallback fonts; read the whole `font-family` list and `inherit`; placed, scaled and clipped the text of nested `<svg>` elements; and laid `<tspan>` elements without a position, and `dx`/`dy` shifts, after the text before them.

## [0.15.0] - 2026-12-26

### Added

- **Real-time collaborative editing and CRDT presence (`f-office-docs-collab`, `@f-office/core`, `@f-office/docs-editor`)**: added a shared Loro CRDT document bridge (`SharedDocument`), tracked-change and comment listing APIs, and CRDT shared-position remote carets (`anchorCursor`, `focusCursor`, `viewTopCursor`) so remote collaborators' cursors stay anchored to their characters during concurrent edits.
- **Opt-in PDF structure sidecar (`f-office-pdf`, `f-office-paint`)**: added `PdfStructure` and painted-item tagging support so callers can emit structured PDFs while keeping default untagged output byte-identical.
- **Chart region formatting and 3-D styling**: added `Configuration.region` (`en-US`, `en-SG`) for chart short dates and month names, translucent 3-D column fills (`Column.opacity`, `Column::with_opacity`), rounded chart frames (`c:roundedCorners`), and side-legend ordering for stacked column and area charts.
- **Explicit bidi controls and East Asian typography**: added `<w:dir>` and `<w:bdo>` bidirectional controls, stacked warichu (`combine`) two-in-one runs, and VML vertical text box flows (`layout-flow:vertical`, `bottom-to-top`, and `vertical-ideographic`).
- **Graphics and legacy `.doc` coverage**: added unstretched inline VML WordArt (`v:textpath`), round-capped compound dashed DrawingML outlines, `FontDb::unicode_ranges` OS/2 script matching, and legacy `.doc` preset shape adjust-value conversion.

### Fixed

- **macOS Devanagari and script font fallback**: excluded `.LastResort` and dot-prefixed private system faces during fallback and preferred installed fonts matching the character's OS/2 Unicode script range (closes #8, thanks @RazorII).
- **Separate list numbering across text boxes, headers, footers, and notes**: counted body text-box lists separately from body paragraphs and gave headers/footers, footnotes, and endnotes their own numbering sequences (closes #7, thanks @RazorII).
- **Upward wrap of page/margin-anchored drawings in table cells**: wrapped earlier lines in a table cell around drawings anchored in later paragraphs of the same cell (closes #9, thanks @RazorII).
- **Japanese and East Asian layout fidelity**: improved proportional-kana grid pitch and balanced spacing, justified line spacing and East Asian gap sharing, pre-mode-15 Japanese middle-dot and half-width line breaks, `fitText` trailing spacing, High-ANSI curly-quote kerning, bordered-run tab padding, and floating table first-part alignment (thanks @Ryujiyasu).
- **Equations, charts, and DrawingML shapes**: improved display `m:nary` limit rounding and math-axis ink room, `m:groupChr` and `m:lim` per-term rounding, nested `m:rad` radical box propagation, `m:borderBox` padding and inner rooms, equation shading/highlight descent on `atLeast` lines, `a:spAutoFit` preset shape insets at fitted height, 3-D chart proportions and axis units, and wrapped CJK/Arabic chart category labels.
- **Bidi punctuation and digits**: fixed wrapped RTL digit font slots, mixed RTL punctuation-space spans, sticky block-substitute font reuse, and OPC package saving with trailing bytes.

## [0.14.0] - 2026-12-24

### Added

- Sign in to your `f-office.org` account from the desktop app via browser login or a pasted code, with credentials stored in the OS keychain (or a user-only `0600` file fallback), and open cloud documents directly from the browser via `f-office://` links.
- Browse `f-office.org` Drive folders from the desktop **Files** popover, open cloud documents, save local documents to Drive, rename Drive files from the title bar, and auto-save edits back to Drive with conflict handling and lost-response recovery.
- Render multi-ring doughnut charts with all-zero spacer rings, unequal ring lengths, per-ring outlines, proper label paint order, and non-overlapping leader lines.
- Render formatted scatter and bubble X-axes, hidden-value axis titles, explicit series outer shadows on line and scatter charts, and 3-D pie `bestFit` data labels.
- Lay out and draw equation run borders, highlights, and shading, including outer equation borders and shading across top-level runs.

### Changed

- Replaced the external `curl` dependency in the desktop app with a native Rust TLS HTTP client using system certificates for sign-in, Drive sync, and update checks, and added `ca-certificates` to Linux `.deb` and `.rpm` packages.

### Fixed

- Prevented desktop-bundled `foffice` binaries from self-updating across release channels, hardened Linux About dialog layout and shadowed-install detection, and preserved unsaved-changes prompts when closing documents before a Drive save starts.
- Improved chart trendline forecast slots, dashed strokes, legend keys, auto label clamping, and multi-paragraph rich title kerning defaults.
- Improved Word-for-Windows layout for spanning-cell auto-fit widths, split-row remainders, last-row closing borders, multi-column floating tables, pinned upward wraps and non-last-column wrapped floats, pre-mode-15 overflowing footnotes, vertical fraction slash (`U+2044`) sizing, and typed-space equation break spacing.
- Improved East Asian layout and typography for CJK text without explicit language tags, pre-mode-15 punctuation hanging and split-mark sharing, run fills and underlines following glyph steps, object-alone lines on a document grid, inline picture step alignment, borders beside tall inline objects, `w:wpJustification` past-end tabs, and incremental edits in vertically aligned (`center`/`bottom`) sections.
- Expanded legacy binary `.doc` conversion to support picture bullets, picture luminance/grayscale/bi-level effects, footnote and endnote numbering properties, East Asian theme font language, `snapToGrid` and `mirrorIndents`, and independent `w:hAnsi` font mapping.

## [0.13.2] - 2026-12-22

### Fixed

- **Desktop updater crash on Check for updates / Download**: fixed a GPUI re-entrancy abort when clicking **Check for updates** or **Download** in **About & Updates** by notifying desktop windows without re-entering an active view update.
- **Linux desktop updates**: package-manager installs (`.deb`/`.rpm`) now verify the signed release manifest cleanly without requiring a standalone platform archive and display incoming release notes alongside the `apt`/`dnf` upgrade command; signed standalone Linux desktop tarballs (`x86_64` and `aarch64`) are also published in `releases.json`.
- **Word-for-Windows layout & legacy `.doc` fidelity**: honored `w:compat/w:noLeading` below compatibility mode 15, refined math normal text (`m:nor`) and grown delimiter sizing around radicals, improved East Asian lone-mark and unhung-mark line breaking, fixed percentage column widening and vertically merged cells in spaced tables, preserved footnote `afterAutospacing`, and gated legacy `.doc` `sprmTFCantSplit90` by Word FIB version.

## [0.13.1] - 2026-12-22

### Added

- **About, Updates, and What's New UI in the desktop app**: choose between **Automatic**, **Notify only**, and **Off** update modes, view release notes directly in the app, and silently stage verified updates in the background with a quiet **Restart to update** pill in the header.
- **Linux ARM64 desktop packages**: native `arm64` `.deb` and `aarch64` `.rpm` packages added alongside `amd64`/`x86_64` in the signed APT and DNF repositories.
- **Side-by-side Preview desktop channel**: build and run `F-Office Preview` alongside stable `F-Office` with isolated config, agent sockets, icon, and document handler rank.

### Fixed

- Simplified and widened the desktop **Connect your agent** popover into one selectable, agent-agnostic prompt with clearer spacing and hardened user-only local sockets.
- Improved Word-for-Windows layout fidelity for East Asian double/thick/heavy underlines across runs, pre-mode-15 CJK punctuation compression after inline objects, legacy `EQ` overstrike and vertical shifts, n-ary integral limits and spacing, widow control beside floating tables, and `dashSmallGap` thin table borders.
- Improved legacy `.doc` conversion for WMF picture bounds and floating VML pictures, `MACROBUTTON`/`GOTOBUTTON` display text, and `FORMDROPDOWN` form fields.

## [0.13.0] - 2026-12-22

### Added

- Native desktop installers for macOS (signed and notarized Apple Silicon `.dmg` and `.tar.gz` with Ed25519-signed auto-updates) and Linux (GPG-signed `.deb` and `.rpm` packages with APT and DNF repositories), with `foffice` as the single command on `PATH` and the GUI installed as `f-office-desktop`.
- Unified `foffice` launcher: run `foffice` or `foffice file.docx` to launch the desktop app when installed (falling back to CLI help on CLI-only installs), while `foffice convert`, `read`, `edit`, `redline`, `check`, `diff`, `mcp`, and `serve` stay headless.
- Local **Connect agent** in the desktop editor: connect Claude Code, Codex, Cursor, or Claude Desktop over a local user-only Unix socket (`foffice mcp`), see connected agents live in the header, and reload open windows as agents edit or redline `.docx` files on disk.
- Top-right **Files** popover in the desktop editor combining recent files with an in-app local folder explorer for browsing `.docx` and `.doc` files.
- East Asian emphasis marks (`w:em`: `dot`, `comma`, `circle`, and `underDot`) with Word-for-Windows mark fonts, offsets, and line room.

### Fixed

- Untouched blank documents in the desktop editor now replace in place when opening an existing file, reuse the lowest `DocumentN` number, and clear modified state when undoing back to the saved version.
- Broadened legacy binary `.doc` conversion and Word 97–2003 compatibility layout: footnotes across continuous section breaks (`footnoteLayoutLikeWW8`), shading patterns, inline OfficeArt crops/rotation/flips, Word 97 compatibility defaults, plain WordArt watermarks, localized field keywords, `MACROBUTTON`/`GOTOBUTTON` display text, tab-stop replacement, and `DopTypography` settings.
- Improved Japanese and Chinese layout on Word for Windows: `w:fitText` pre-fitted negative spacing and full-em East Asian symbols, proportional CJK punctuation kerning and compression, half-width katakana auto-spacing, unemboldened `U+3000` full-width cells, centered baselines on grids and exact lines, and justified punctuation/auto-space compression.
- Improved table layout and borders on Word for Windows: turned-cell (`tbRlV`/`eaVert`/`btLr`) alignment and vertical dot grids, diagonal cell borders, stepped vertical border junctions, dashed compound border joints, Arabic neutral characters in autofit measurement, nested and percent-width tables, and `w:allowSpaceOfSameStyleInTable` below compatibility mode 15.
- List-label suffix tabs (`w:suff="tab"`) now align following text as left stops while preserving stop position and leader characters.
- `foffice check` reports undefined built-in styles, page margins without `w:gutter`, and fractional twip values (such as `80.0`) as warnings with exit code 0.

## [0.12.3] - 2026-12-20

### Added

- Embed the interactive Word editor on any web page with the new `@f-office/docs-editor` npm package (`createDocsEditor`, automatic open fonts).
- `foffice redline` now compares headers, footers, footnotes, endnotes, and text boxes alongside the body, aligns edited clauses and table rows cleanly, tracks formatting and moves, and preserves margin comments.

### Fixed

- Auto-fit table columns with a decimal tab stop now widen to keep aligned numbers on one line. (#6, thanks @Ancienttwo)
- Comment balloons in `--markup-mode all-markup` no longer clip off the bottom of the page; tall stacks trim to fit with Word's `...` indicator.
- `foffice check` no longer warns on standard Google Docs exports (built-in comment/header styles, decimal twips like `80.0`, and omitted `w:gutter`).
- Improved Word-for-Windows layout for equations (fractions, radicals, matrices), inline tables beside floating wraps, and justified Thai text.
- Of-pie charts handle unsupported series fills consistently with pie charts, 3-D chart math is deterministic across machines, and `setLocale` no longer panics on non-ASCII characters after `\u`.

## [0.12.2] - 2026-12-19

### Added

- **Shared opt-in Compatifont CDN loader (`@f-office/core/compatifont`)**: Added a zero-dependency opt-in `@f-office/core/compatifont` subpath export (`createCompatifontFetcher()` plus catalog validation, family/alias lookup, face selection, and SHA-256 verification) so bare `@f-office/core` callers can load Compatifont open fonts in one line while keeping `@f-office/core` itself completely network-free. Refactored `@f-office/docs` and `@f-office/convert` to share this loader.
- **Integration Guide and automated snippet typecheck (`docs/integrate.md`)**: Added an end-to-end integration guide covering `@f-office/docs-react`, `@f-office/docs`, `@f-office/convert`, `@f-office/core`, React + Vite, Next.js App Router, vanilla Web Components, Node.js, CSP, self-hosted fonts, and localization, verified against workspace package types.

### Fixed

- **Justified Thai lines with negative room before mode 15 (`f-office-docx`)**: Pulled back glyphs exceeding the measured slot ahead limit and distributed remaining negative room across trailing gaps on Word for Windows compatibility modes before 15.
- **Arabic and Turkish agent UI terminology (`locales/`, `@f-office/locales`)**: Aligned Turkish (`Ajan bağla` / `Ajanlar`) and Arabic (`ربط وكيل`) agent strings across the editor and web catalogs.

## [0.12.1] - 2026-12-19

### Added

- **Full 18-locale localization coverage (`locales/`, `@f-office/locales`, `editor/`)**: Added native translation catalogs (578 keys each, ICU MessageFormat with CLDR plural rules including 4-category Slavic plurals) and lazy `@f-office/locales/<lang>` subpath exports for all 14 remaining site languages (`de`, `es`, `fr`, `id`, `it`, `ko`, `nl`, `pl`, `pt`, `ru`, `th`, `tr`, `vi`, `zh-Hant`), bringing total localization coverage to 18/18 locales.
- **Document-level OMML n-ary limit defaults and hidden limit text (`f-office-docx`)**: Applied document defaults `m:intLim` and `m:naryLim` from `m:mathPr` when `m:limLoc` is omitted, and moved non-empty text inside hidden n-ary limits (`m:subHide`/`m:supHide`) into the next shown part as Word for Windows does.

### Fixed

- **Arabic RTL editor chrome and leading digits (`editor/`)**: Mirrored the GPUI editor header, menu bar (`ملف` rightmost through `مساعدة` leftmost with right-anchored popups and RTL arrow stepping), toolbar flow, find bar, and bottom status pills for RTL locales, and guarded leading digits before strong RTL text with `U+200F` so labels such as `0 كلمة` and `5 كلمات` never drop leading numbers.
- **Cross-run Hebrew and Indic cluster shaping (`f-office-docx`)**: Shaped Hebrew, Devanagari, Bengali, and Tamil clusters across neighboring runs that differ only in drawing properties (color, highlight, underline, strikethrough, shading, position, or kerning), splitting per-run fill and line edges across cluster width to match Word for Windows.
- **Radical bar-structure extent and mode 14 Thai justification (`f-office-docx`)**: Measured bar structures (`m:bar`) inside radicals by their full box (`OverbarExtraAscender`/`UnderbarExtraDescender`), and spread justified Thai (`thaiDistribute`) lines before compatibility mode 15 proportionally across cluster gaps in whole device dots.

## [0.12.0] - 2026-12-19

### Added

- **Shared localization catalogs and `@f-office/locales` (`locales/`, `@f-office/locales`)**: Added a single root `locales/` catalog (`en`, `zh-Hans`, `ja`, `ar`; 578 keys in ICU MessageFormat) and published the zero-dependency `@f-office/locales` package with BCP-47 metadata, typed `MessageKey` / `Messages` exports, an ICU formatter, and lazy subpath catalogs (`@f-office/locales/en`, `@f-office/locales/zh-Hans`, `@f-office/locales/ja`, `@f-office/locales/ar`).
- **Viewer, React, and app i18n (`@f-office/docs`, `@f-office/docs-react`, `@f-office/app`)**: Added optional `locale` and `messages` props/attributes with English-only compiled defaults so English-only embedders pay zero bundle cost while localized hosts can pass any `@f-office/locales/<lang>` catalog cleanly.
- **Localized GPUI editor (`editor/`)**: Added compile-time `MessageKey` codegen from `locales/en.json`, a GPUI `Catalog` global with ICU interpolation and CLDR plurals, bilingual menu search (matching both localized and English labels), live `set_locale(locale, messages, uiFontFallbacks, uiFontBytes)` switching without reloading or mutating document `w:lang`, and UI-only fallback font registration (keeping script UI fonts out of the document `FontDb` and keeping release WASM under 21 MiB with zero non-English catalog bytes baked in).

### Fixed

- **Equation pre-script base boxing (`f-office-docx`)**: Measured a pre-script (`m:sPre`) base starting with normal text as a script box on Word for Windows (including when delimiters end the base), matching Word's superscript/subscript alignment.

## [0.11.0] - 2026-12-19

### Added

- **GPUI editor (`editor/`)**: Added the native and WebAssembly GPUI editor (`f-office-editor`), with a frameless `chrome.paperOnly` embedding mode, locale-aware blank document defaults (`f_office::BlankDocument::east_asian`, `f_office::EastAsianDefaults` for Japanese, Simplified/Traditional Chinese, and Korean; thanks @Ryujiyasu), and automatic East Asian font-slot assignment (`w:eastAsia`) when picking CJK fonts (`EditableLayoutEngine::east_asian_family`, `SourceHost::east_asian_family`, `EditorSession::give_waiting_fonts`; thanks @Ryujiyasu).
- **2-D and 3-D chart types and axes (`f-office-docx`, `f-office-effects`, `f-office-drawingml`)**: Added flat 2-D bubble charts (`c:bubbleChart`, area/width sizing, negative hollow bubbles, plot clipping, circular legend keys) and extended scatter charts (`valAx` × `valAx`, negative bounds, `crossBetween=between`, `dispBlanksAs=span`, line/smooth styles); logarithmic (`c:logBase`) and reversed (`maxMin`) value axes and automatic daily `c:dateAx` calendar stepping; `c:stockChart` with `c:upDownBars`, `c:ofPieChart` (pie/bar split modes), and `c:radarChart` (standard, marker, filled); and 3-D chart rendering (`bar3DChart` shapes and standard grouping, `line3DChart`, `area3DChart`, `surface3DChart`, and top-down 2-D `surfaceChart` contour bands).
- **East Asian vertical text, ruby, and punctuation (`f-office-docx`, `f-office-fonts`)**: Added vertical text sections (`w:textDirection` `tbRl`) with upright floating drawings on turned pages, OpenType GSUB `vert` vertical punctuation alternates (`Fonts::vertical_alternate`), upright horizontal runs in vertical lines (*tate-chū-yoko*, `w:eastAsianLayout/@w:vert`), and narrow-base phonetic guide alignment (`w:rubyAlign`).
- **Equation wrapping, phantoms, matrices, and radicals (`f-office-docx`)**: Added display equation wrapping before binary operators and relations with indented continuation lines, inline equation break-rank selection in lines of text, `m:phant` (`zeroAsc`, `zeroDesc`, `zeroWid`, `show`, `transp`, `ctrlPr`), exact row growth (`m:rSpRule=3`) for equation arrays and matrices, matrix column gaps (`m:cGpRule`/`m:cGp`), and nested radical `RadicalExtraAscender` sizing.
- **Section vertical justification (`f-office-docx`)**: Implemented `w:vAlign=both` vertical justification across columns, tables, body-anchored floats, `beneathText` vs. `pageBottom` footnotes across compatibility modes, and continuous section joins.

### Fixed

- **VML shapes, gradients, strokes, and rotation (`f-office-docx`, `f-office-drawingml`)**: Fixed linear and rectangular Chebyshev radial `v:fill` gradients (including negative angles, focus, and opacity), floating `v:line` CSS margins, `v:group` combined flip and rotation, `v:roundrect` `arcsize` corner radii, inline VML rotation and shadow axis swapping, and unified stroke gradient bounding boxes (`ShapeLook`).
- **Fixed-table layout, cell spacing, and pagination (`f-office-docx`)**: Fixed column width resolution from row needs and percent rounding in fixed tables, explicit-width cell spacing, first-row `w:tblPrEx` alignment from compatibility mode 15, vertically merged cell pagination, and inline table interaction with floating wraps.
- **Turned-line and typography fidelity (`f-office-docx`)**: Aligned turned lines and upright East Asian glyphs to whole device dots on Word for Windows, and fixed East Asian justification, punctuation wrapping, check-box stroke alignment, and page border positioning.

## [0.10.0] - 2026-12-16

### Added

- **Single-tree OOXML live-editing and incremental layout engine (`f-office`, `f-office-docx`, `f-office-docs`, `f-office-xml`)**: Added a unified single-tree editing and transaction model (`f_office::transaction`, `SourceDocument`, `Edit`, `EditableLayoutEngine`) alongside `f_office_docs::EditorSession` for live document editing with O(1) structural undo/redo, lossless XML round-tripping of untouched parts and unmodeled elements, tracked-changes authoring (`w:ins`/`w:del`), table insertion/deletion/resizing and border editing, PNG/JPEG/WebP image insertion, column breaks, horizontal lines, multi-column section layouts, hyperlink editing, clipboard copy/paste fragments, and `Ctrl+click` sentence selection in the viewer core.
- **Progressive document open and incremental table-cell fast path (`f-office-docx`)**: `EditableLayoutEngine` now opens long documents progressively starting from the first page (reflowing stale headers and footers as later pages arrive), lays out single edited table cells in place without reflowing the surrounding page, and resumes multi-pass and multi-page layouts from per-page checkpoints.
- **Pixel-exact region rasterization and raster worker (`f-office-raster`)**: Added pixel-exact dirty-region rendering (`render_region` matching whole-page pixels identically with cached glyph-box culling) and a digest-keyed `RasterWorker` for off-thread page and strip rasterization.
- **Chart overlay shapes, phonetic guides, VML picture fills, and EMF+ GetDC GDI playback (`f-office-docx`, `f-office-emf`)**: Added rendering of chart overlay shapes (`c:userShapes`) with clipped text, Japanese/East Asian phonetic ruby guides (`w:ruby`, thanks @Ryujiyasu), VML `v:fill type="frame"` picture fills, and GDI record playback inside `EMF+` `GetDC` sections on Word's canvas grid.
- **Shared text-run extraction (`f-office-paint`)**: Moved `TextRun`, `RunGlyph`, and `text_runs(&Page, &FontDb)` into `f-office-paint` as the single shared implementation for WebAssembly and native callers.

### Changed

- **Unified single-engine DOCX writer for CLI, MCP, editor, and redline (`f-office`, `f-office-docx`, `f-office-cli`)**: Converged `foffice edit`, MCP `edit`, field/TOC refresh, comment insertion, tracked-changes accept/reject, and `redline` onto the shared editable `XmlPart` and staged package writer so interactive edits, patch lists, and redlines share one lossless serializer, one ID allocator, and one Track Changes switch reader.
- **Unified WebAssembly options API (`f-office-wasm`, `@f-office/core`)**: Consolidated `options`, `options_at`, and `options_with_markup` into `options_from_json` across `f-office-wasm` and `@f-office/core`.
- **The build of `@f-office/core` fails rather than ship a module that it did not optimize (`@f-office/core`)**: `packages/core/scripts/build.mjs` now needs wasm-bindgen 0.2.130 and Binaryen's `wasm-opt` of version_133 and fails when either is missing, of another version or fails, and when the cargo build of the profile `wasm-release` fails; it no longer builds with another profile, takes an older file or leaves the module unoptimized, and the environment no longer changes its profile or flags. The package's `dist/wasm/build.json` records the commit, the tools and the bytes and SHA-256 of `f_office_wasm_bg.wasm` and `f_office_wasm.js`.
- **Repository and updater migration (`f-office-cli`, `@f-office/*`, docs)**: Migrated repository URLs, changelog links, package metadata, and `foffice update` release checks to `https://github.com/f-hq/f-office`.

### Fixed

- **Long-document scaling and checkpoint layout accuracy (`f-office-docx`)**: Eliminated quadratic `O(N^2)` scans in comment box resolution across page breaks, `Layout::measure_pending` prefix re-shaping, word-splitting rescans, and break-segment equation isolation; fixed `pageBreakBefore` checkpoint spacing, floating-picture checkpoints, and multi-page paragraph fast updates on 2,000-page documents.
- **Single lines that nearly fill their document grid steps, for Word for Windows (`f-office-docx`)**: Where a single line's text nearly fills the steps of the document grid that it takes, such as 12 pt SimSun on a pitch of 312 twips, Word for Windows puts the line no lower than its place from the bottom of its steps, so that the line often lies one dot higher than its place from their top. F-Office now does the same for Word for Windows.
- **Grid lines of multiple spacing below a paragraph's space before, for Word for Windows (`f-office-docx`)**: Where a line of multiple spacing, such as 1.25 lines, sits on a document grid below its paragraph's space before, Word for Windows places it as a single line whose height is its text, and enters the height that the spacing sets as the grid's pitch times that spacing, cut to a whole 1/4,096 pt. F-Office placed such a line by the space alone, so it often lay one dot from Word's place. F-Office now does the same as Word for Windows.
- **Leader lines for moved data labels in bar, column, line and 3-D column charts (`f-office-docx`)**: F-Office now reads the Office 2013 data-label leader-line extension (`c15:showLeaderLines` and `c15:leaderLines`), keeps manually moved upright data labels clamped inside the chart frame, and draws leader lines to moved labels in clustered 2-D bar/column charts, line charts, and clustered 3-D column charts matching Word for Windows' 4.5 pt side bend, vertical straight-line threshold, bar-overlap suppression, and 0.5 pt default black width.
- **3-D column charts that leave their tilt or turn out, on Word for Windows (`f-office-docx`)**: A 3-D column or bar chart whose view does not give its tilt or its turn now takes Word's default view, the tilt 15 and the turn 20, in a document that Word 2007 or an earlier Word saved, and 0 in other documents, as Word for Windows draws it. A chart whose view does not say whether its axes are at right angles now has right-angle axes in documents of later Words, so F-Office draws it.
- **The flat parts of round and pointed 3-D columns, on Word for Windows (`f-office-effects`)**: The top of a cylinder, the faces of a pyramid and the flat top of a cone or a pyramid cut at the chart's largest value now take the light of a box column's faces, in its steps, as Word for Windows draws them: a cylinder's and a cut cone's top in the column's own depth, and a pyramid's faces and cut top as a box column's. Each of these parts now has Word's color.
- **Inline and display equations on Word for Windows (`f-office-docx`)**: An inline equation that follows text on its line is now one piece of whole device dots in the device's glyph steps, as Word for Windows draws it; delimiter edges step by device width with separated MATH italic correction and forward-clamped object boundaries; trailing punctuation and comma/period spaces at OMML part ends match Word; and display math defaults (`m:dispDef`, `m:defJc`, `m:lMargin`, `m:rMargin`) are now honored.
- **Multilingual, BiDi, CJK, and typography Word for Windows fidelity (`f-office-docx`, `f-office-paint`)**: Fixed Japanese line-grid descent at page foot and in balanced columns (thanks @Ryujiyasu), continuous section `w:docGrid` and `w:bidi` adoption, `charSpace` and doubled full-width spacing with `w:balanceSingleByteDoubleByteWidth`, East Asian auto-space beside note marks and inline equations, unflagged Arabic/Hebrew font-side splitting, RTL tab stretches and table cell start margins, `w:noTabHangInd` below compatibility mode 15, OpenType/legacy cross-run kerning boundaries, `smallCaps` breaking-space scaling, symbol-font spaces, cropped/OLE inline VML pictures, chart data-label boxes/shadows, and header-distance twip remainders.
- **PackageCheck hardening and release workflow ordering (`f-office-docx`, `f-office-opc`, CI)**: Hardened `PackageCheck` against Word-hostile XML 1.0 control characters, out-of-range page dimensions, and malformed table/drawing constructs, and separated `f-office-cli` and `f-office-wasm` into distinct publish layers in the release workflow.

## [0.9.1] - 2026-12-13

### Added

- **Custom fonts (`@f-office/core`, `f-office-wasm`, `f-office-docx`)**: `openDocx`, `openDocxSource`, `fontsNeeded`, `fontsNeededSource`, `loadFontsFor`, and the Web Worker client now accept `installedFonts` in `OpenOptions` to treat additional font families as installed on the Word target for one document without altering defaults for later opens (thanks @eugene1g). Supply font files with `addFont` or `loadFontsFor` as before. Family matching in `Configuration.fonts.installed` is now ASCII case-insensitive across all callers.
- **Round and pointed 3-D columns of Word for Windows (`f-office-effects`, `f-office-docx`)**: For Word for Windows, a clustered 3-D column chart whose columns are cylinders, cones or pyramids (`c:shape`), also those cut at the chart's largest value (`coneToMax`, `pyramidToMax`), is now drawn in the picture of its plot area as Word draws it: each shape stands in the box column's footprint, its surface is a mesh of triangles lit at each corner by the direction of the surface there, and the corners' colors blend across each triangle. Before, F-Office left these charts out. `Column::shape` and `ColumnShape` give a column's shape in its box.
- **Compound lines along a bent line (`f-office-paint`)**: `stroke::compound_round_line` gives the outlines of a compound line through points: one band between each pair of signed edge distances, each edge following the line at its distance, round the outer side of a bend on an arc and to the crossing of its moved pieces on the inner side, with a half disc of the full width beyond each end. `stroke::compound_round_dashes` cuts such a line into dashes as `stroke::round_dashes` does, each dash a short compound line.
- **Pattern fills of shapes on Word for Windows (`f-office-docx`, `f-office-drawingml`, `f-office-effects`)**: A shape's pattern fill (`a:pattFill`), of its area or of its line, now draws as Word for Windows draws it: copies of one picture of the preset's 8 by 8 cells, on squares of 6 pt from the page's top left corner, upright whatever the shape's turn. All 54 presets draw, three of them with Word's third color beside their diagonals, and a translucent color takes Word's written colors and opacity. F-Office had left a shape's pattern fill out with a warning.
- **Group opacity (`f-office-paint`)**: A group now has an opacity (`Group::opacity`, `Group::at_opacity`). Its items paint one over another as one picture of their own, which then lies over what is under the group at that opacity, as a transparency group of a PDF with a constant alpha does. The raster draws such a group as a layer, and the PDF writer writes it as a form that is a transparency group, painted at the opacity. `Page::painted` gives the start and the end of the layer (`Painted::LayerStart`, `Painted::LayerEnd`, and `Painted::draws` to tell them from the items that draw), and a page sink now has the methods `PageSink::layer_start` and `PageSink::layer_end`.
- **The faces that a document asks for (`f-office`, `f-office-fonts`, `f-office-docx`, `f-office-wasm`, `@f-office/core`)**: Each font need now names the styles of the faces that the document asks for, regular, bold, italic or bold italic (`FontNeed::faces`, `FaceStyle`), from the format that the layout gives its runs and marks, so that a caller fetches only those faces. When the caller has a face of a font but none of a style that a run asks for, the layout warns `face-not-found` and draws the text with a synthetic bold or italic, as Word does, and the document's font needs list the face, so that a caller that can get it adds it and lays the document out again. The warnings `text-not-drawn` and `font-not-found` name the styles too.
- **Faces added to an open document (`f-office-wasm`, `@f-office/core`)**: The viewer's `Session` gives the font needs of the open document's layout (`fontNeeds`) and lays the document out again with the faces added since it opened (`relayout`).
- **The fonts that a document needs with the fonts that a caller has (`f-office`, `f-office-docx`, `f-office-wasm`, `@f-office/core`)**: `PreparedDocument::font_needs_with` and the viewer's `Session.stagedFontNeeds` scan a document with the caller's fonts and name, besides the fonts that it asks for and the caller lacks, the fonts in which the layout looks for a character that the caller's face lacks, up to the first that has it, and the East Asian fonts in which Word looks for such a character. The scan also reads the formatting of a table's style regions, the text paths and nested groups of drawings, the runs that Word splits by a suffixed font name, the space after a list label and the text of metafile pictures, and it names a face that the caller has only in another style. A caller that adds them before the open lays the document out once with every face that the layout looks for.
- **A doc that opens from a download (`@f-office/docs`, `@f-office/docs-react`)**: `open` of the viewer takes a download (`DocsDownload`: the answer of a `fetch`, or its promise, and the size when the host knows it) in place of the doc's bytes. The viewer shows the doc's name at once, counts its bytes in the open's one progress bar as they come (the stage `"download"`), beside the engine's start while that runs, and opens the doc when the download ends; a newer open, a close or a server's error stops it. The provider's `openDownload(name, download)` opens a doc of a host's store in this way, gives each open of the viewer its own copy of the download, and keeps the doc's bytes when the download ends without opening it again; a failed download closes the doc and says why.
- **Fonts ahead at idle (`@f-office/docs`)**: A font source may fetch ahead, at idle, the fonts that most documents take (`FontSource.warm`). The Compatifont source fetches the regular faces of the stand-ins for Times New Roman, Calibri and Arial and of Aptos, about 2.3 MB over the wire, a second after the engine is ready or an open ended, and not when the browser asks to save data.

### Changed

- **A 3-D column takes its fill (`f-office-effects`)**: `Column` holds the column's `fill` in place of the colors of its front, top and right side, and `Column::new` takes the fill. The picture lights each face of a box column and each filled wall (`WallSurface::fill`) by the direction of the face, so a layout passes the fill over white as it is.
- **The fonts of a chart's text in a document's font needs (`f-office`, `f-office-docx`, `f-office-wasm`, `@f-office/core`)**: `PreparedDocument::font_needs`, `PreparedDocument::font_needs_with` and the viewer's `Session.stagedFontNeeds` now read the text of charts: their titles and axis titles, their axes' labels and units, their legends, data tables and data labels, each in the faces in which the layout measures it. A caller that fetches the faces of the needs before the open no longer lays a document with a chart out a second time for a face of the chart's text.
- **A document's font needs come from the layout's own choice of faces (`f-office`, `f-office-docx`, `f-office-wasm`, `@f-office/core`)**: `PreparedDocument::font_needs`, `PreparedDocument::font_needs_with` and the viewer's `Session.stagedFontNeeds` now measure the text of each run as the layout does and name each face that the layout looks for and the caller lacks, in place of a second copy of the layout's rules. The needs now name the face of the digits of a right-to-left run, which take the run's ASCII font in its complex script bold and italic, and no longer name substitute fonts for the en and em spaces of form text or for the characters of an equation that the layout draws in the math font. Each need names the families that the layout tries for it, as the layout's warnings do.
- **`Session.addFont` (`f-office-wasm`, `@f-office/core`)**: Adding a font to a session with an open document no longer lays the document out again; `relayout` does it once for the faces of several files. A file that the session already has adds no face, and the call returns 0.
- **The faces that a stand-in face draws without their style in a document's font needs (`f-office`, `f-office-docx`, `f-office-wasm`, `@f-office/core`)**: where the caller's stand-in face for a family in which the layout looks for a character, such as a family of Word's East Asian fallback list, has no face in the run's bold or italic, the layout draws a synthetic bold or italic and notes the family's face in that style as missing. `PreparedDocument::font_needs_with` and the viewer's `Session.stagedFontNeeds` now name that face too, so that a caller that has the family's own face fetches it before the open and does not lay the document out a second time.
- **The face of the hyphens, full stops and spaces of complex script text whose font the caller lacks, and the rules of list labels, in a document's font needs (`f-office`, `f-office-docx`, `f-office-wasm`, `@f-office/core`)**: where the face of a run's complex script letters stands in for its missing font and the target draws the run's other characters in another face, `PreparedDocument::font_needs_with` and `Session.stagedFontNeeds` name that face, and they read the text of a list label with the substitute faces of labels, as the layout measures it.
- **The doc of an address shows from the first frame (`@f-office/docs`, `@f-office/docs-react`)**: `viewer/?file=URL` and the `src` attribute of `<f-office-docs>` open their file as a download, so that the page shows the viewer, the file's name and the bar from the first frame that it paints, where it showed the start page until the whole file had come. The provider starts each open, and listens to the viewer, before the browser paints, so that the bar shows in the same frame as the doc's name, and the engine's start counts as done when the engine is ready, also when its file came without a size. `askedAnswer(address)` replaces `fetchAskedFile` and gives the server's answer, whose body the viewer reads.
- **Only the faces that a document asks for (`@f-office/docs`)**: Each font need names the faces that the document asks for (regular, bold, italic, bold italic), and the Compatifont source fetches only those files of a family, not the whole family. Before the open, the viewer gives the worker the fetched files, and the worker's scan with them names the fonts in which the layout looks for a character that those faces lack, which the viewer fetches too, round by round while the worker names a face that it did not name before, so that the first layout has them also when each face of a fallback list lacks the character and the layout goes on to the next family. When a layout still lacks a face, the viewer fetches it and lays the document out once more with it.

### Fixed

- **The face of a missing font whose East Asian entry names a Latin alternate, for Word for Windows (`f-office-docx`)**: Where a missing font's font table entry names an East Asian character set and its alternate name is a font that is not made for East Asian text, such as Times New Roman or Calibri, Word for Windows does not draw the alternate. The missing font then takes a face of the set by the entry's font class, such as BIZ UDMincho Medium for a roman Shift JIS entry or Dotum for a swiss Hangul entry. F-Office now does the same for Word for Windows. An alternate made for East Asian text still draws the text. An alternate that the machine lacks counts as none. An entry whose set comes only from its font signature keeps its alternate. Before, F-Office drew the alternate, and the lines and table rows of such text had other heights and widths than Word's.
- **Line breaks of Word for Windows where a word ends within a fraction of a point of the line's end (`f-office-docx`)**: For Word for Windows, line breaking now tests whether the next word fits in whole 4,096ths of a point, as Word does: the line's width enters at its nearest part, each glyph's own advance is cut down to whole parts, a run's character spacing enters at its nearest part once for each cell that takes it, a tab's stop enters at its nearest part, and text that a right, center or decimal tab aligns ends at its stop. A word wider than its line, such as a run of ideographs, splits by the same test. Before, a word that ended within a fraction of a point of the line's end could stay on the line where Word pushed it to the next line, or the reverse. `Fit::rounding` holds what the fit counts beside a decision's lengths, and `Fit::fits` gives the test.
- **EMF pictures whose frame holds a fraction of a pixel on Word for Windows (`f-office-emf`, `f-office-docx`)**: An EMF picture that Word for Windows draws in a box one reference-device pixel larger than its frame (every VML picture, such as the icon of an embedded object, and a DrawingML picture with text, a palette or an `EMF+` part) now fills that box as Word does: on each axis, the frame's span covers its nearest whole number of device pixels, a half rounded down, and one more. F-Office had stretched the frame's span alone over the box, which drew the icons of embedded objects and their text up to about 0.2 pt larger or smaller than Word. The GDI records that stand in for the drawing `EMF+` records of a file, which Word does not draw, keep their earlier drawing.
- **Empty section ends at the foot of a full page on Word for Windows (`f-office-docx`)**: An empty paragraph that ends a section before a continuous section, and keeps its line there (the only paragraph of its section, or one right after a table in compatibility mode 15), now stays at the foot of its page when its line has no room, as Word for Windows does and as F-Office already did before a section that starts a new page. F-Office had moved it to the next page, which made a page with nothing on it when a section that starts a new page followed, and moved every later page.
- **The line of a chart's area on Word for Windows (`f-office-docx`)**: A chart now paints the line of its area after the rest of the chart, as Word for Windows does, so that a plot area or a series that reaches the chart's edge lies under the line. An inline chart now shows nothing above or below the box of its line, as an inline picture: a chart alone in its line loses the outer half of its area's line at the top and the bottom, and a chart in a line of an exact height lower than the chart shows only the part inside the line. F-Office had painted the line right after the area's fill and drawn an inline chart whole.
- **Face colors of 3-D box columns on Word for Windows (`f-office-docx`)**: The front, top and right side of a 3-D box column, and a floor, side wall or back wall with a solid fill, now have Word for Windows' colors. Each channel of a face keeps the face's share of the fill in 129 steps, as Word's picture does, so a fill of 4472C4 has the front 4472C5, the top 345695 and the side 2A487E. Before, the faces were 1 or 2 levels off on most channels, and the back wall kept its fill unchanged.
- **Fronts and back walls of 3-D column charts seen nearly straight on, on Word for Windows (`f-office-effects`, `f-office-docx`)**: When a 3-D column or bar chart is seen nearly from the front, Word for Windows lightens the front of each box column and bar and a filled back wall by a few levels of white: 10 levels on each channel in the straight view, fewer as the chart turns or tilts, and none in the default view. F-Office now draws this white part too, from one light that also gives the colors of every top, side, floor and side wall.
- **Compound chart series lines on Word for Windows (`f-office-docx`)**: A series line of a line chart whose line is double, thick-thin, thin-thick or triple (`cmpd` of its `a:ln`) is now drawn as the bands of its type, as Word for Windows draws it, and so is its legend key and each dash of a dashed one. F-Office had drawn it as one solid line of its width.
- **Overlapping outlines at the edge of a clip (`f-office-raster`)**: A filled shape whose outlines overlap, such as a frame drawn as two rectangles under the even-odd rule, now draws the pixels along the side of a rectangular clip that crosses it with the ink of the area that its fill rule fills there. The rasterizer applies the fill rule to the summed cover of the outlines in a pixel, and the cut of the shape by the clip laid the cut edges of all its outlines in the same pixels, so such a pixel could get ink where the shape fills nothing, or too much where it fills once: a light line one pixel high across a frame's inside at the top of the clip. The pixels along the clip's sides now get the pieces of the filled area, each counted once; every other shape keeps the pixels it had.
- **Curved shapes cut by a clip above the picture (`f-office-raster`)**: A filled shape inside a rectangular clip, such as a thick line with round corners round a chart, no longer fills a large wrong triangle when some of its curves lie wholly above the top of the picture: above the page, or above the top of a tile that the viewer draws. The raster's flattener leaves such a curve out, and the cut of the shape by the clip then closed each broken piece of the outline across the picture. It now draws each such curve as the straight line between its ends, which keeps the outline closed and changes no pixel of the picture.
- **Pattern fills of charts on Word for Windows (`f-office-docx`)**: A chart's bars, area series, legend keys, plot area and legend box with a pattern fill now take the same picture as a shape, for all 54 presets. F-Office had drawn 18 presets as rectangles and did not draw a chart whose series used any other preset, such as `pct75`.
- **Translucent colors on Word for Windows (`f-office-docx`)**: A solid color with an opacity below a whole (an `a:alpha` of a DrawingML color, the `opacity` of a VML fill) now lies over what is under it at that opacity, as Word for Windows paints it: in a shape's fill and line, a picture's fill and line, a chart's fills, lines and markers, the fill of text letters and the letters of a VML watermark. F-Office had mixed such a color with white and drawn it opaque, which hid a photograph, a shape or a line under a translucent box.
- **The first glyph of an equation after text on Word for Windows (`f-office-docx`)**: The first glyph of an inline equation that follows text on its line now goes to the device dot nearest to its exact place, and the glyphs after it count from it, as Word for Windows draws them. Before, it stepped from the text before it and often lay one dot off.
- **One column for the text of a menu's items (`@f-office/docs-react`)**: Every item and label of the menus of the menu bar, of their submenus and of the page's context menu keeps the column of the check mark on its left, whether it can be checked or not, so that the text of all the items of a menu starts in one column, as in Word's menus. Before, the items that can be checked started their text 24 CSS pixels to the right of the other items of the same menu, as in the View menu and its Fonts and Theme submenus. A separator now parts Outline from the submenus of View.
- **One engine for every doc of a tab (`@f-office/docs`, `@f-office/docs-react`)**: A close of the open doc keeps the viewer and its worker, with the engine in it, for the next doc; a new worker comes only when the engine's memory went over 128 MiB. Before, `<FOfficeDocs />` made a new viewer with a new worker at each close, so each later doc waited for the engine to start again (2.5 s on a slow computer with the engine in the browser's cache). A doc that a close replaced while it opened no longer shows when its open ends late.
- **Dashed lines placed once on Word for Windows (`f-office-docx`, `f-office-paint`)**: Each piece of a dotted or dashed line of a page border, a table or a paragraph border is now one group of its dashes (`GroupPlaces::Dashes`, `Group::of_dashes`), which the PDF writer places as the writer setting `DashedLines` says. For Word for Windows it places the piece once and keeps every dash at the pattern's period from the piece's placed start, as Word strokes the line; before, each dash moved on its own by up to a step of 1/3000 inch along a long line. `GroupClip::bounds` gives the box of a clip's points.
- **The place and the fill of watermarks on Word for Windows (`f-office-docx`, `f-office-vml`)**: A turned watermark of VML text (`v:textpath`) aligned on the page or the margins now lies where Word for Windows puts it. The box of its letters, which the alignment aligns, is the box of the points of the turned letters' outlines, with each quadratic curve raised to a cubic one, grown outward to whole pixels of 96 per inch from the corner of the shape's box before its turn. F-Office had aligned the letters' exact ink, so a watermark lay up to about 0.4 pt off Word's on real pages. The fill now mixes with white at an alpha of whole 255ths of the opacity, as Word for Windows writes it, so silver (`#c0c0c0`) at an opacity of 0.5 is 223 and no longer 224. `fixed_fraction` and `FIXED_WHOLE` of `f-office-vml` read a VML fraction, such as `.5` or `13107f`, in 65,536ths.
- **Viewer and React concurrency and lifecycle races (`@f-office/docs`, `@f-office/docs-react`)**: Fixed 13 concurrency and lifecycle bugs across document opening, download cancellation, close/recycle races, `Keeper` version saves, review sync, and toolbar/page-counter state (including sizing the viewer container to the viewport height so the page counter tracks the visible page during layout).
- **Session relayout and redline review integrity (`f-office`, `f-office-wasm`, `f-office-docs`, `f-office-docx`)**: Cleared stale search matches, selection, chosen heading, cached page stories, and sticky dictionary text on markup-mode changes and relayout; stopped leaving orphaned `<w:commentRangeStart>` markers when accepting or rejecting revisions carrying comment references; and reassigned colliding `w:bookmarkStart`/`w:bookmarkEnd` and drawing IDs when redlining replaces paragraphs.
- **Hostile-input safety budgets (`f-office-docx`, `f-office-emf`)**: Added a recursion depth cap on deeply nested DOCX tables to prevent stack overflows, replaced quadratic wide-table span lookups with binary search and shaper caching, and enforced a shared work budget across nested `EMF+` plays.
- **PDF text extraction and BiDi selection order (`f-office-docx`, `f-office-pdf`, `f-office-docs`)**: Stopped leaking internal private-use sentinels into text blocks, story text, and PDF `/ToUnicode`; suppressed duplicated text on the stroke pass of filled-plus-outlined runs; fixed CID reuse in multi-glyph clusters; and fixed direction marking on boundary clusters of embedded left-to-right runs inside right-to-left paragraphs.
- **Word for Windows RTL, math, and VML layout fidelity (`f-office-docx`)**: Wrote non-stretched right-to-left trailing spaces at the line's left; added thin spaces beside grown math delimiters after unary signs, before non-growing delimiters, and at run-border edges; and drew inline VML and OLE pictures uncut while painting each table cell's fill directly before its own content.
- **Word for Windows CJK, line-grid wrap, and typographic space sizing (`f-office-docx`)**: Stopped adding automatic spacing beside the katakana middle dot, aligned line-grid wrap checks in compatibility mode 15, and sized en, em, four-per-em, and ideographic spaces as line height only when alone on a line except for form-field blanks (thanks @Ryujiyasu).

### Removed

- **`fetchAskedFile` and `FetchedFile` (`@f-office/docs-react`)**: `askedAnswer` replaces them.

## [0.9.0] - 2026-12-12

### Added

- **Radial gradients (`f-office-paint`)**: A gradient item can now have the shape of two circles (`GradientShape::Radial`, `GradientItem::radial`), whose colors change from the first circle to the second as in a radial shading of a PDF. The raster draws it, and the PDF writer writes it as a radial shading that extends at both ends.
- **Tiling items (`f-office-paint`)**: A tiling item (`TilingItem`, `Item::Tiling`) fills a path with copies of one picture laid edge to edge, as a PDF tiling pattern whose cell is one picture over its whole step. The raster draws the picture once and repeats its pixels, so two copies meet without a seam, and the PDF writer writes a colored tiling pattern. A page sink now has the method `PageSink::tiling`.
- **New (`@f-office/docs`, `@f-office/docs-react`)**: **File > New** and the start screen's **Blank document** run one command, `new`, which makes a blank document named as Word names new documents (`Document1.docx`, `Document2.docx` and on) and opens it. The viewer makes the document in its worker with the engine's `new` tool (`newDocument(name)` of `<f-office-docs>`), and a page can give its own New with the provider's `newDocument` prop, which gets whether a document is open and the default as `makeHere` (`NewDocumentCall`), such as to open a new tab while a document is open.

### Changed

- **Documents kept in the browser (`@f-office/docs-react`)**: The keeper keeps each document that the viewer opens under an ID of its own, with its name, size, view and times, in place of one document that the next one replaced. A reload of a tab opens the document that the tab showed, and another tab keeps its own. **File > Close** keeps the document. The browser keeps at most 50 documents and 500 MB (`KEPT_COUNT_LIMIT`, `KEPT_SIZE_LIMIT`) and drops the documents that changed first. `Keeper.recent()` lists the kept documents and `Keeper.open(id)` loads one. The keeper moves the document that an earlier version kept into the new store once. The constructor takes options (`{ delay, tab, now }`) in place of the delay alone, `Slots` names its entries with strings and lists them with `names()`, `Keeper.forget()` is gone, and `Slot` is no longer exported.

### Fixed

- **Text beside a taller inline object on Word for Windows (`f-office-docx`)**: The text of a line beside an inline object taller than the text, where a space after follows the line or its automatic spacing is above single, now lies in the box that holds the line's spaces, with the object's height as its ascent, as Word for Windows places it. F-Office had placed such text from the exact baseline rounded once, one dot off Word's on some lines.
- **Lines below single spacing with space after on Word for Windows (`f-office-docx`)**: The last line of a paragraph of automatic spacing below single spacing now holds the paragraph's space after in its box when that space follows it, as a line at or above single spacing does, so its baseline lies where Word for Windows puts it. F-Office had placed such a line as one without its space after, one dot off Word's on some lines.
- **Spaces beside a non-breaking hyphen on Word for Windows (`f-office-docx`)**: From compatibility mode 14, a non-breaking hyphen (`w:noBreakHyphen`) now keeps the plain spaces right before and right after it on the line of the words beside it, as Word for Windows does and as a no-break space does, so no line breaks at those spaces. F-Office had broken lines there, which moved every later line and page of a long document.
- **Missing Chinese fonts by their names on Word for Windows (`f-office-docx`)**: A font that the machine lacks, with no entry in the font table, now takes its East Asian set from its name, as Word for Windows does: the old and extended names of the Chinese fonts that Word knows, such as `仿宋_GB2312`, `楷体_GB2312` and `SimSun-18030`, draw in SimSun, `新宋体-18030` in NSimSun and `標楷體` in Microsoft YaHei, and any other name with an East Asian character draws from Yu Gothic. F-Office had drawn such text from Cambria and MS Mincho.
- **A root or a top bar in a fraction's denominator (`f-office-docx`)**: A fraction's denominator that holds a square root or a bar over its base now keeps the fraction's gap from the white space that the root or the bar holds above its own bar, as Word for Windows places it. Such a denominator now stands lower under the fraction's bar, by 1 to 4 pt in displays from 15 to 64 pt, and the lines after it move down with it.
- **SmartArt text with a `kern` of 0 (`f-office-docx`)**: A run of SmartArt text whose `kern` is 0 is no longer kerned, as Word for Windows draws it and as F-Office already read it in chart titles. F-Office had kerned such a run at every size, as the standard reads 0.
- **The thickness of a root's bar and of an equation's bar on Word for Windows (`f-office-docx`)**: The bar of a radical (`m:rad`) and the bar of a bar structure (`m:bar`) now take the math font's rule thickness to the nearest 1/64 of a device dot and then to the nearest dot, as Word for Windows draws them. A thickness just under half a dot past a whole dot now takes the dot above, so with Cambria Math such a bar at 12 pt is 7 dots thick in place of 6, and one dot thicker at 54.5, 97 and 139.5 pt too.
- **The places of equation glyphs after an operator's spaces on Word for Windows (`f-office-docx`)**: The first glyph of an equation after the spaces around an operator, a relation or a comma now goes to the device dot nearest to its exact place, and the glyphs after it count from it, as Word for Windows draws them. Before, such a glyph stepped from the glyph before it and often lay one dot off.
- **The start of display equations on Word for Windows (`f-office-docx`)**: A centered or right-aligned display equation now starts at its exact place, not on the whole dots of a line of text, and its width holds the italic correction of its last glyph, so that its glyphs lie at Word for Windows' places.
- **Dotted and dashed page borders on Word for Windows (`f-office-docx`)**: A page border's side of `dotted`, `dashed`, `dotDash` or `dotDotDash` is now drawn as Word for Windows draws it: as its dots and dashes, with the top and the bottom side running over the corners and the sides between them. F-Office drew each such side as one solid line, which filled every gap of Word's pattern all around the page. A page border's line width is now also cut to whole twips before it is drawn, as Word for Windows does for paragraph and table borders, so a line of 3/8 pt is 0.24 pt wide instead of 0.36 pt.
- **A run's style that is no character style (`f-office-docx`)**: On Word for Windows, a run or a paragraph mark whose `w:rStyle` names a paragraph, table or numbering style, or an ID that the styles part does not define, now takes nothing from it, as Word for Windows draws it. It took the run properties of the named style, so its text could show in another font and size and move the lines below it.

## [0.8.0] - 2026-12-12

### Added

- **The fonts that a call needs (`f-office-cli`, `f-office-wasm`, `@f-office/core`)**: A host without a file system asks what a call needs before it runs it. `Renderer#toolNeeds(name, args, files)` of `@f-office/core` and of the WebAssembly renderer answers with `fonts` beside the other needs: the fonts that the call's layout looks for and that the renderer lacks, found in each Word file of the call and in the file that `edit` or `redline` makes, also in a dry run. `loadFontsForCall(renderer, name, args, files, fetchFont)` asks, fetches and asks again until nothing that the host can get is missing. Before, a host laid out a call with the fonts that it had before the call, so an edit that adds an equation drew it in the text font instead of the math font. `ToolNeeds` has the field `fonts`, which the standalone `toolNeeds(name, args)` leaves empty. In Rust, `FontNeed`, `font_needs` and `Document::fonts_lacking` (`f-office`) name the fonts that a file's text asks for, without a layout.

### Changed

- **`PreparedDocument::font_needs` (`f-office`)**: It returns `FontNeed` values in place of pairs of a family and the families that the target tries. To migrate, read `need.family` and `need.tried` where you read `need.0` and `need.1`. `FontNeed` moves from `f-office-wasm` to `f-office`, which `f-office-wasm` re-exports.
- **The arguments of `tool_needs` (`f-office-cli`)**: `tool_needs(name, arguments, files, layout)` takes the host's files and, when it has them, its fonts and hyphenation patterns.
- **The page similarity in `report` (`f-office-cli`)**: The reply of `foffice report` and of the MCP tool `report` gives `mean_page_similarity`, the mean similarity in color of the pages against Word's, in place of `ink_similarity`, a measure in gray that it no longer gives. Read the new field where you read the old one.
- **The gray images (`f-office-raster`, `f-office-wasm`)**: `GrayPixmap` and `Pixmap::to_gray` of `f-office-raster` and the `gray` getter of the WebAssembly `PageImage` are removed. Take the gray of a pixel from the color pixels with `luma(r, g, b)` of `f-office-raster`.

### Fixed

- **The files of an edit list in `tool_needs` (`f-office-cli`)**: The `reads` of an `edit` call named only its Word file. They now also name the files that its edit list names: the `file` of an entry that adds a part and the `file` of an `inline` picture. A host without a file system did not give them, so an edit that adds a picture failed there.
- **The size of a display's integral (`f-office-fonts`, `f-office-docx`)**: In a display equation, an n-ary operator takes the first size variant whose height in the math font's variant table is at least the font's `DelimitedSubFormulaMinHeight`, as Word for Windows does. F-Office had compared that height with `DisplayOperatorMinHeight`, so in Cambria Math it drew an integral one size smaller, about 0.6 times Word's height, and every line below it stood higher on the page. No other operator of Cambria Math changes.
- **Warnings of underline kinds and double strikes (`f-office-docx`)**: A run's underline kind warns that it is drawn in another form, and a double strike that it is drawn as a single line, only where the target does so. On Word for Windows a double underline and a double strike are drawn as such and warn no more; a wave underline still warns, since it is drawn as a single underline.
- **Frames placed down the page on Word for Windows (`f-office-docx`)**: A frame placed from the page or the top margin now lies one twip above its offset, as Word for Windows places it. The last line of a frame of an exact or at-least height moves down by the room below it only when a whole dot of room lies below it, and the lines of a frame count their rest of a twip from the frame's top.
- **The style name of a paragraph in `read` (`f-office-cli`)**: A paragraph whose `w:pStyle` names a character or table style takes, on Word for Windows, the formatting of the default paragraph style, and `read` now gives that style's name, the name of the style whose formatting it shows. It gave the name of the character or table style.

## [0.7.1] - 2026-12-12

### Added

- **A class for the page around the viewer (`@f-office/docs-react`)**: The class `f-office-docs-page` gives a page that holds the viewer, such as its `<body>`, the viewer's background, text color and font in both themes, so that a page that renders the viewer on a server is never white before its script runs. The README says how to set the page's `data-theme` from the kept theme before the first paint.

### Changed

- **The classes of the logo's two images (`@f-office/docs-react`)**: The images of the logo for the light and the dark theme take the classes `f-office-light-only` and `f-office-dark-only`, which were `f-office-logo-light` and `f-office-logo-dark`.

### Fixed

- **A line below single spacing at the foot of a page (`f-office-docx`)**: On Word for Windows, a line of automatic spacing below single spacing stays at the foot of a page when its box, its single line scaled by the spacing with the rooms of its borders, fits above the bottom margin; its text may reach into the margin. F-Office had moved such a line to the next page unless its whole single line fit.
- **Rendering the viewer on a server (`@f-office/docs-react`)**: The first render of `<DocsApp />` and `<DocsProvider>` reads nothing of the browser, so that they render in Node or at build time and hydrate in the browser without a mismatch. Before, it read the kept theme, `?target=`, `?fonts=` and `?file=`, and a render without `window` failed. They take the kept theme, `?target=` and `?fonts=` after the render that hydrates, where a choice made in the viewer wins over them, and `?file=` once. Until the kept theme is read, the viewer leaves the page's `data-theme` alone, and the system theme sets no `data-f-office-theme`, so that the colors follow the page's `data-theme` and then the system setting.
- **The page of a merged cell's later rows in `read` (`f-office-cli`)**: A paragraph or table in a cell that goes on with the merged cell above it (`w:vMerge` continue) has no line of its own, since Word shows a merged cell's content from its first cell. `read` gave it no pages; it now gives it the pages of its row, so that `pages` lists it and the address of such a block leads to its page.
- **The count of blocks in the error of a missing address (`f-office-cli`)**: The `address-not-found` error of `read` says "1 table (t1)" and "1 paragraph (p1)" where it said "1 tables", gives the range of the tables as it gives that of the paragraphs, and says "no tables" for a body without one.
- **The baseline of a bordered line below single spacing (`f-office-docx`)**: On Word for Windows, a line below single spacing whose paragraph has a bottom border keeps its baseline at most one dot below the smaller of the two rounded parts of its box, and on the last line of a frame whose last paragraph reaches down to the frame's bottom, the box ends at that bottom. F-Office had put such a baseline one dot lower where the two parts round two dots apart.
- **The box of a frame's last paragraph (`f-office-docx`)**: On Word for Windows, the box of the last paragraph of a frame whose height is given, exactly or at least, reaches down to the frame's bottom when the frame's paragraphs end above it: the bottom border lies on the frame's bottom, and the side borders and the fill reach it. F-Office had ended the box below the paragraph's last line.
- **Line heights of East Asian fonts (`f-office-docx`)**: The lines of fonts of 256 or 1,024 units per em, such as SimSun, SimHei, MS Mincho, MS Gothic, KaiTi, FangSong, Batang, Gulim and MingLiU, take the heights in whole 1/4,096 pt that Word for Windows gives them, as the lines of fonts of 2,048 units per em already did, so that a line far down a page no longer lies one dot from Word's place.

## [0.7.0] - 2026-12-12

### Added

- **Each block's formatting in `read` (`f-office`, `f-office-docx`, `f-office-cli`)**: `foffice read` and the MCP tool `read` give the formatting of each paragraph and table as Word's formatting panes report it, after the document defaults, the table style, the paragraph style, the list level, the character style and the block's own properties: a paragraph's alignment, indents, spacing, line spacing, breaks, fill and borders, the font of its text and of each run whose font differs, fields as runs of their own, and its list with the label that Word shows; a table's style, its borders and its cells that span columns, take part in a vertical merge or have a fill or borders of their own. The reply gives the formatting of a paragraph without properties of its own once, in full, as `defaults`, and each block only what differs from it. Each style gives its name next to its ID (`style_name`). `f_office::block_formats` (`f_office_docx::read_block_formats`) gives the same as `BlockFormats`.
- **Headers and footers in `read` (`f-office-cli`)**: The blocks of each header and of each footer follow those of the body, with addresses such as `h1/p1` for the first paragraph of the first header and `f1/p1` for that of the first footer, the part that holds them, such as `word/header1.xml`, and their paths in that part. `at` takes these addresses.
- **Rename the open document (`@f-office/docs-react`)**: The title shows the open document's name without `.docx`. A click on it, Enter or Space on it, or **File > Rename** turns it into a text field with the name selected; Enter or a click elsewhere keeps the new name, and Escape or an empty field keeps the old one. The document does not open again: the title, the tab, the copy kept in the browser and the names of downloads take the new name. `calls.rename(name)` of `useDocs()` does the same from code. The option `rename` is `true` by default, `false` for a document that the user may only read, or `{ onRename }`, whose failed promise gives the old name back and shows the reason. `<DocsName />` is the name alone, for a custom header.

- **A hint over an empty document (`f-office-wasm`, `@f-office/docs`, `@f-office/docs-react`)**: The engine says whether an open document is empty, that is, its layout is complete and no page draws anything, as in a new document with one empty paragraph. The `open` and `pageschange` events of `<f-office-docs>` carry it as `empty`. While the document is empty, the element shows its child with `slot="empty-document"` over the first page, with the CSS variable `--f-office-pt` for one point of the page at the zoom, and hides it as soon as the document has content. The hint never reaches the document, its text or its PDF. `<DocsCanvas emptyDocument={...} />` fills the slot, and `useDocs().state.empty` gives the fact.
- **A region of one page (`f-office-cli`)**: `foffice convert --to png --region LEFT,TOP,WIDTH,HEIGHT`, and `region` of the MCP tool `convert`, draw only a box of one page, in points from the page's top left corner, with the fields of the boxes that `read` gives, such as `72,90,300,120`, so that an agent can look closely at a paragraph, a table or a comment that it has read. It takes PNG output of one page. The image shows every pixel that the box touches, cut at the page's edges, at up to 600 pixels per inch and at most 1,700 by 2,200 pixels, and the reply gives the part of the page that the image shows. A batch of files refuses it.
- **Documents read without the layout (`f-office`, `f-office-docx`, `f-office-cli`)**: `UnlaidDocument::open` and `UnlaidDocument::open_source` (`f_office_docx::read_unlaid`) read a DOCX file without laying it out: its text blocks without pages, and its tracked revisions and comments without boxes. On a host without fonts, the MCP tools `read`, `edit`, `redline` and `report` run on it and leave out what only the layout gives, and `read` with pages, `edit` with `refresh_fields`, `convert` and `diff` fail with `no-fonts`. The schema of the replies allows this: `page_count` and `boxes` may be null, and the page fields of `edit` (`pages_before`, `pages_after`, `changed`, `added` and `removed`) may be missing. `foffice` always has fonts, so its replies do not change.
- **The screen of Word's machine (`f-office-docx`, `f-office`)**: The configuration key `screen`, with `pixels` and `millimeters`, each across and down, gives the screen of Word's machine; the target gives its screen when the key is not set. On Word for Windows, the WMF file of a VML or DrawingML picture is drawn in a form of whole pixels of that screen, and F-Office draws it in the same form.
- **The tools of `foffice mcp` on a host without a file system (`f-office-cli`, `f-office-wasm`, `@f-office/core`)**: `f_office_cli::call_tool` runs a base tool of `foffice mcp` by its name and JSON arguments on the files and folders that the caller gives (`ToolFiles`), and returns its answer as blocks of files, texts and PNG images (`ToolCall::Done` with a `ToolResult`), or, for `report`, each HTTP request that the host is to send (`ToolCall::Waiting` with a `ToolExchange`, whose `respond` takes the `HttpResponse`); `tool_needs` says beforehand how a call stands to the layout of the pages (`LayoutNeed`: `required` for a call that lays out pages, `optional` for one that runs without them and gives page numbers only with them, as `read` without `part` or `pages`, `edit` without `refresh_fields`, `redline` and `report` do, and `none`), whether it sends HTTP requests (`network`), which files and folders it reads and which folders it writes into. A call that lays out pages takes the fonts and hyphenation patterns of `ToolLayout`, and the others run without fonts. The host gives the time of the call, which `edit` writes as the date of the comments and tracked changes that name none: `call_tool` takes it as a `SystemTime`. `@f-office/core` gives them as `toolNeeds`, as `callTool`, which runs without fonts, so that a call whose layout need is `required` fails with `no-fonts`, and as `Renderer.callTool`, which lays out with the renderer's fonts and hyphenation patterns; both are async, send the requests with the `fetch` of their options, or the global one, and take the time of the call as the option `now`, or the host's clock. It carries the tool list as `@f-office/core/foffice-mcp.json`. `f-office-cli` builds for WebAssembly without its default features.

### Changed

- **`Configuration` has the field `screen` (breaking pre-1.0 API change; `f-office-docx`, `f-office`)**: Code that builds a `Configuration` with all its fields named must name `screen` too, as `Screen::default()` for the target's screen, or build the rest with `..Default::default()`.
- **The viewer tools of `foffice serve` (breaking pre-1.0 MCP change; `f-office-cli`)**: The MCP tools `workspace_state`, `open_document` and `focus_document` of `foffice serve` are now named `status`, `open` and `focus`; their arguments and replies stay as they were.
- **`text_block_paths` gives way to `block_formats` (breaking pre-1.0 API change; `f-office`)**: `f_office::text_block_paths` is gone; `f_office::block_formats` gives each block's address, part and path with its formatting.
- **Dates of new comments and tracked changes (`f-office-cli`)**: `foffice edit` and the MCP tool `edit` date each comment and tracked change that neither the call nor the edit list dates with the time of the call, as Word writes a date on each of them; such comments and changes had no date.
- **Warnings by file in `convert` of a folder (`f-office-cli`)**: `foffice convert` of a folder, and the MCP tool `convert` of one, name in each warning the Word file that it is about (`file`), and give each warning once for each file with its count in that file.

### Fixed

- **Text in a line's box with its spaces (`f-office-docx`)**: On Word for Windows, the text of a line of multiple spacing, or of a last line above a space after, lies at most one device dot below the top part of the line's box, the space before plus the text's ascent; F-Office had put it two dots below where the rounded parts of the box added up to that, one dot below Word's.
- **Text beside a taller inline object (`f-office-docx`)**: On Word for Windows, the text of a line of single spacing whose height a taller inline picture or shape sets lies where Word puts the text of a single line whose ascent is the object's height and whose descent is the text's; F-Office had put it on the line's exact baseline rounded once, so it could lie a device dot above or below Word's, as for the words beside the check boxes of a form.
- **Inline shapes on their line's baseline (`f-office-docx`)**: On Word for Windows, an inline drawing that is not a picture, such as a shape, a group, a text box or an inline VML shape, stands on its line's exact baseline, as an inline picture does; such drawings stood on the baseline that the page rounds for the text before, up to a few hundredths of a point below Word's.
- **Text below a text box's outline (`f-office-docx`)**: On Word for Windows, the text of a text box starts below half the width of the box's outline rounded to the nearest twip, as at the box's left edge; F-Office had cut that half down to whole twips, so the text of a box with an outline such as 0.48 pt could lie a device dot higher than Word's.
- **The East Asian set of a missing font from its font signature (`f-office-docx`)**: On Word for Windows, a font that the machine lacks, whose font table entry names no East Asian character set, takes the set that the code pages of its font signature name (Shift JIS, Wansung, Big5 and GB 2312, in that order), or Big5 from the signature's range of Bopomofo, and draws its Latin and East Asian text in that set's font; a missing font without a set draws its East Asian text with the fonts that Word tries for missing glyphs, where F-Office had drawn it in Microsoft YaHei.
- **The part of a split row below repeated header rows (`f-office-docx`)**: On Word for Windows, in a document of compatibility mode 15, the part of a table row that goes on to the next page below the repeated header rows keeps only the room of the line that a row at the top of a page takes, the cells' own top line or else the table's top line; F-Office had kept the room of the line between rows, so the part and the rows below it lay up to 0.6 pt off and a table's last row could move to the next page.
- **Paragraphs inside a run's text element (`f-office-docx`)**: On Word for Windows, a paragraph that a generator writes inside a run's text element ends a paragraph in its place, with the text before it, and its own properties apply over those of the paragraph that holds it; F-Office had drawn the text of such paragraphs as one paragraph in the outer run's formatting.
- **Elements inside a run's text element (`f-office-docx`)**: On Word for Windows, an element that some generators write inside a run's text element acts as the run content that it names, in its place: a break inside the text of a table cell breaks the line there, and a carriage return, a non-breaking hyphen, a symbol and a position tab act too, while a tab and a run property are left out. F-Office had read the element's text as one piece and joined the lines.
- **Missing fonts of the class roman with an East Asian character set (`f-office-docx`)**: On Word for Windows, a font that the machine lacks, whose font table entry names the Hangul, GB 2312 or Big5 character set and the font class `roman`, draws in that set's serif font, Batang, SimSun or PMingLiU, for its Latin and its East Asian text, as Word does; such text drew in the set's sans font, Malgun Gothic, Microsoft YaHei or Microsoft JhengHei, with other widths and line heights.
- **Page and column breaks in headers and footers (`f-office-docx`)**: On Word for Windows, a page or column break in a header or footer starts no page or column: it ends its line as a text-wrapping break does, and the text after it starts the next line, as Word does. Such a header or footer drew only the lines after its last break before, and the body could start too high.
- **Theme colors without a theme part (`f-office-docx`)**: A document without a theme part takes the colors of the theme of Word's default template, as well as its fonts: on Word for Windows, the colors of the Office theme since 2023. A run, a style or a hyperlink whose color names a theme color, with or without a saved value, draws in that color, with its tint or shade, as Word does; such colors drew in their saved value or in black before.
- **Myriad Pro on Word for Windows (`f-office-docx`)**: On Word for Windows, which lacks the font Myriad Pro, a run in it draws in Segoe UI, in the face of the run's style, unless the document's font table gives an alternate font that Word for Windows has, as Word does; such runs drew in Calibri or another face before, so their lines were shorter than Word's.
- **Highlight colors on Word for Windows (`f-office-docx`)**: On Word for Windows, in a document of compatibility mode 14 or later, a run highlighted `darkBlue`, `darkCyan`, `darkGreen`, `darkRed`, `darkGray` or `lightGray` is filled in the color that Word for Windows uses for that name, the web's color of the same name, where the table of the standard gives another; the other ten names, and all names in earlier modes, keep the table's color.
- **Single lines below a space before on a line grid (`f-office-docx`)**: On Word for Windows, a single line on a section's line grid below its paragraph's space before lies at the device dot of the space and the line's exact place in its grid steps together, rounded once, where the space alone was rounded to whole dots before, so such lines lie on Word's device dots on every pitch.
- **Line tops on half a dot on a line grid (`f-office-docx`)**: On Word for Windows, the top of a line's grid steps that lies exactly half a dot past a device dot goes up or down the page as the sum of the lengths above it, in Word's internal unit, lies below or past it, so the line's text lies on Word's device dots. In a table cell or a merged region aligned to the center or the bottom, the sum carries the move of the text for its alignment, in Word's internal unit, and a row whose height a merged region's text sets carries the sum at that text's end to the rows below. Such content also moves by the room that the rounding of the rows' and the lines' heights leaves below it where it fills its rows' minimum heights.
- **Lines below a space before on a line grid (`f-office-docx`)**: On Word for Windows, the grid steps of a line below its paragraph's space before start at the device dot of the top of the line's box, above the space, plus the space rounded to whole dots, so the text of such lines, as in a table's header row, lies on Word's device dots.
- **Spaced lines on a line grid (`f-office-docx`)**: On Word for Windows, a line of 1.15, 1.5 or double spacing on a section's line grid that no space after follows lies in its grid steps as a single line does, with its ascent and descent each rounded to the device's dots, so its text lies on Word's device dots.
- **Lines on a line grid (`f-office-docx`)**: On Word for Windows, each line of a section's line grid adds its height down the page rounded down to Word's internal unit, once for each step of the grid that it fills, so table row lines and text lines deep in a page with a line grid lie on Word's device dots.
- **Comment brackets in a print with markup (`f-office-docx`)**: On Word for Windows, each end of a comment's range has a bracket as Word draws it: a thin bar outside the range, from a little below the top to a little above the bottom of the line's text in whole pixels of the layout device, with a short serif at each end that slants into the range; the closing bracket follows the range's last character, also a space at the end of its line.
- **Comment balloon labels in a print with markup (`f-office-docx`)**: On Word for Windows, the label "Commented [K1]: " of a comment's balloon and "Deleted Cells" of a deleted cell's balloon are in the bold face of the document's "Balloon Text" style, or in Segoe UI Bold where the document has none, and size the balloon's first line as a list label does; a round balloon leaves as much room below its last line as above its first, so the balloons take Word's heights.
- **Comment fills in a print with markup (`f-office-docx`)**: On Word for Windows, a comment's range is filled on each line from its first glyph to its last, without the spaces at the line's end, and over the height of the line's text, from the ranges that the document marks; the comment's dotted line runs along the fill's bottom, as in Word's print with all markup.
- **Change marks in a print with markup (`f-office-docx`)**: On Word for Windows, the dotted line of a change of formatting or of a deleted table cell ends in a small filled triangle at its anchor, and that of a change of a paragraph's properties in a triangle at the text column's edge; a deleted cell's balloon and line are pink and reach the cell's text, as in Word's print with all markup.
- **Right-to-left text of a missing font (`f-office-docx`)**: On Word for Windows, a paragraph whose lines hold punctuation, digits or Latin letters of a missing complex-script font that keep the letters' face, or a direction mark, keeps the extra line height of the font's Latin face below its last line, so the content after it lies where Word puts it.
- **The font of balloon labels (`f-office-docx`, `f-office-wasm`)**: The fonts that a document needs hold the font of the text that the layout writes into the balloons of its comments, deleted table cells and changes of formatting, such as Segoe UI on Word for Windows, in every markup mode, so that a viewer that switches to all markup, or a host that lays out a call with all markup, fetches it before the layout; such labels could draw in another font.
- **No focus ring around the pages (`@f-office/docs`)**: The pages of `<f-office-docs>` draw no focus ring, as Word's document area draws none; after a key press, a click on the pages framed the whole document area.

## [0.6.0] - 2026-12-09

### Changed

- **Hyphenation patterns are a layout input (`f-office-hyphenate`, `f-office-docx`, `f-office`, `f-office-wasm`)**: A `HyphenationPatterns` value holds the embedded languages and the patterns that the caller loads into it (`HyphenationPatterns::embedded`, `load`, `has`), and the layout takes it in `Options::hyphenation_patterns`. It replaces the process-wide `f_office_hyphenate::load_patterns` and `is_loaded` and `f_office_docx::load_hyphenation_language`, which are removed, so one document's layout no longer depends on what an earlier call loaded. A document that asks for automatic hyphenation warns `hyphenation-patterns-missing` for each language that has no patterns. The WebAssembly renderer owns its patterns: `loadHyphenationLanguage` loads into that renderer.
- **`foffice convert` shows all markup by default (`f-office-cli`)**: A document with tracked changes or comments converts as Word's Save as PDF gives it, with its markup. `--markup no-markup` gives the earlier output; `simple-markup` and `original` are the other modes.
- **Field and table of contents refresh (`f-office`, `f-office-docx`)**: `edit::refresh_fields` refreshes `=` and `SEQ` fields and leaves a table of contents as it is, in place of writing page 1 into it. `refresh_fields_with_fonts` refreshes a table of contents from the layout's page numbers, as the pages show them, and reports a failed layout as `EditFault::Layout`. `patch::plan_toc_refresh` takes a `TocLayout` (the text blocks, the page number of each page and the page of each bookmark), `patch::has_unlocked_toc` tells whether a document has a table of contents to refresh, `LaidOut` carries `page_numbers` and `bookmark_pages`, and `Document::page_number` gives a page's number as it prints. Table of contents switches `\a`, `\t`, `\f`, `\l`, `\u`, `\h`, `\n` and `\p` read as Word reads them, in Transitional and Strict documents.
- **SVG pictures (`f-office-svg`, `f-office-docx`)**: `play` returns its drawings with warnings (`Warned`, `f_office_docx::warnings::SvgWarning`) in place of leaving text out silently. An SVGZ picture is decompressed within `MAX_SVG_BYTES`, each file is parsed once with a limit of 1,000,000 nodes, a doctype without an internal subset is read, and one with an internal subset is refused.
- **Placed lines (`f-office-docx`)**: `PlacedLine` keeps its rare parts (`aligned`, `cell_edge`, `kept`, `wrapped`) in boxes and gives `markup_scale` as a fraction, so a long document's lines take less memory.
- **Package errors (`f-office-opc`, `f-office`)**: A file that does not open as a package says what it is: not a ZIP file, a ZIP file whose central directory does not read (as when it is cut short), or an OLE compound file (`CompoundFile`: encrypted with a password, a Word 97-2003 document, another compound file, or a corrupt one). `foffice` names the fix in Word for an encrypted file and a Word 97-2003 file. `f_office` re-exports `PackageError` and `CompoundFile`.
- **Package names (`f-office-opc`)**: `testing::PACKAGE_RELATIONSHIPS` and `testing::CONTENT_TYPES_PART` are removed; use `RELATIONSHIPS_NAMESPACE` and `CONTENT_TYPES_PART` at the crate root.

### Added

- **Printing with markup as Word for Windows (`f-office-docx`, `f-office-paint`)**: Each author's changes and balloons take Word's colors in the order in which the document meets its authors; tracked changes of formatting show in balloons with Word's words ("Formatted: …"); balloons are round with dotted connectors; the page and its markup area fill the width of the page's paper form (`ClassRule::paper`); and each line's places across the page and its heights map onto the paper.
- **Redline as Word's Compare Documents (`f-office`, `f-office-xml`)**: `redline` reads both documents with their tracked changes accepted, writes a hyperlink that a change touches as a `HYPERLINK` field, keeps the comments of both documents, brings the relationships of inserted content into the original package, puts a break without a run into a run of its own, holds no content control that only the original holds, splits changes at content control edges, and reads each Strict namespace as its Transitional twin in fragments and in the package check (`Document::parse_fragment_with_aliases`).
- **Glyph stand-ins (`f-office-docx`, `f-office-fonts`)**: A character of a font that only Word's machine has is drawn with a stand-in face, laid out with the line metrics of the target's own font file (`FontDb::maps_character`).
- **Fallback faces (`f-office-docx`)**: Thai, Lao and Khmer letters that the run's face lacks draw in Leelawadee UI and Myanmar letters in Myanmar Text, bold for bold runs; the other characters of a missing complex-script font draw in the face of the run's Latin text, or in the letters' face when the font's entry names the code page of the run's bidi language; the Arabic script of a bidi language reads from its script subtag.
- **Character-unit indents (`f-office-docx`)**: `w:ind` in characters (`startChars`, `endChars`, `firstLineChars`, `hangingChars`), signed and with Word's precedence over twips, measured on the paragraph's first character with East Asian fallback faces, synthetic bold and character spacing.
- **Chart gradients (`f-office-effects`, `f-office-docx`)**: Linear gradients on 2-D and 3-D pie slices and on line markers (`SliceGradient`).
- **Vertical text (`f-office-fonts`)**: Upright glyphs in `tbRlV` text take the font's vertical origin (`FontDb::vertical_origin_y`).
- **Document viewer (`@f-office/docs-react`)**: The default app shows its page and zoom controls as transient controls over the canvas.
- **XML and package helpers (`f-office-xml`, `f-office-opc`)**: `f_office_xml::escaped` writes the characters that XML text and attribute values reserve as references, `f_office_xml::qualified` and `empty_element` write a prefixed name and an empty element with its attributes, `Document::start_tag_span` and `Document::attribute_span` (`AttributeSpan`) give where a start tag ends and where each attribute and its value stand in the parsed bytes, and `f_office_opc::RELATIONSHIPS_NAMESPACE`, `CONTENT_TYPES_NAMESPACE` and `CONTENT_TYPES_PART` name the parts of a package.
- **Benchmarking guide (`BENCHMARKING.md`)**: How to compare F-Office's PDF, PNG and redline output with Microsoft Word: the `--target` of the Word platform, matching fonts (`--fonts`), the markup view (`--markup`), redlines, hostile inputs and a provenance checklist; `AGENTS.md`, `AGENT_ENTRYPOINT.md`, `README.md` and the CLI guide point to it.

### Fixed

- **East Asian text (`f-office-docx`)**: Kinsoku across spaces and no-break spaces, punctuation kerning for mixed sizes, spacing and split pairs at a line's end, auto-space classes, balanced and no-break space widths scaled by `w:w`, compatibility mode 15 hanging punctuation and space stretch, the justified gap spread with East Asian default fonts and inline equations, superscript rise, auto-space around `PAGE` and `NUMPAGES` in headers and footers, and Malgun Gothic and Batang in the fallback chain.
- **Tables (`f-office-docx`)**: Each corner of a spaced cell's box takes its top or bottom line's color and the pieces of the box sit on the dots of its lines; a spaced table's own lines paint before the cells' lines; percent widths spread their rounding from the first column; before compatibility mode 15 a cell's text starts half its line down to a twip; an indented table's first grid line sits on a whole twip; the built-in Normal Table style's paragraph properties are ignored, as Word ignores them; and on Word for Windows a floating table placed from the page or the margin whose rows break across pages starts no lower than where its part on the page, laid out from its place in the flow, ends at the page's bottom edge.
- **Pages and lines (`f-office-docx`)**: A page side below 0.1 inch prints at 0.1 inch; the font size 0 lays out at half a point; exact line spacing places a line's top as Word does; before compatibility mode 15 the space before stays after leading page breaks, columns balance by the mean line, and a line runs past its end after a tab; from mode 15 aligned text breaks before a tab past the line's end; shares of a page area cut to whole tenths; and a top border line places from the content start in every story.
- **Right-to-left, kashida and outlines (`f-office-docx`)**: Right-to-left stretches end on Word's dots; the text of a kashida's tatweels is written as spaces, as Word's PDFs hold it; and a text outline in a theme color draws in that color.
- **Frames and text boxes (`f-office-docx`)**: Margin-anchored header and footer frames wrap, empty frames take a pilcrow's width, `vAnchor` defaults to the margin, and VML text boxes that do not break fit their text.
- **Deep documents and large paragraphs (`f-office-cli`, `f-office-docx`)**: Each document's work runs on a thread with a 16 MiB stack (`WORK_STACK`), so the deepest nesting that the reader takes converts on every platform, in the command, `foffice mcp` and `foffice serve`; and a paragraph keeps one list of its runs, so a paragraph of a million comment references converts within the limits.
- **Tracked changes in streamed documents (`f-office-xml`, `f-office-docx`)**: A main part whose only tracked changes are table property, table grid, numbering or cell changes (`tblPrExChange`, `tblGridChange`, `numberingChange`, `cellIns`, `cellDel`, `cellMerge`) is read with those changes; the streamed reader missed them.
- **Redline (`f-office`)**: A comments part whose root holds no comments takes the redline's comments, where the redline gave up before; a new value with an apostrophe that replaces a value in single quotes is written as `&apos;`; and a relationships, content types or reply links part that does not parse is an error in place of losing its new entries.
- **Document server (`f-office-cli`)**: The file watcher waits for a document's write lock before it reloads, so a redo after an undo no longer fails under load.
- **Performance (`f-office-docx`)**: Paragraphs share their properties, and placed lines are smaller. A document that prints with its markup parses its headers, footers, notes and comments once in place of twice.

## [0.5.2] - 2026-12-08

### Added

- **Compatifont 0.3.0 open fonts (`f-office-fonts`, `@f-office/core`, `@f-office/docs`, `@f-office/convert`)**: Upgrades Compatifont to `0.3.0` (`compatifont-fonts 0.2.0`, `https://cdn.compatifont.com/v0.3.0`), adding bundled and CDN-loadable open replacements **Plumeria CF** (Leelawadee UI — Thai, Lao, Khmer), **Tulkas CF** (Tahoma — Latin, Greek, Cyrillic, Arabic, Hebrew, looped Thai), and **Varda CF** (Verdana).

### Fixed

- **Thai justification (`f-office-docx`)**: Counts trailing combining-mark gap slots under `thaiDistribute` so wrapped Thai lines distribute slack evenly without shifting trailing marks.
- **East Asian spacing and layout (`f-office-docx`)**: Unifies East Asian full-width character spacing (`w:spacing`), East Asian/Latin auto-spacing pitch (`autoSpaceDE`/`autoSpaceDN`), and East Asian punctuation space balancing; shrinks spaces under `compressPunctuation` prior to compatibility mode 15; excludes footnote and endnote separators from section document grids.
- **Right-to-left and table layout (`f-office-docx`)**: Absorbs far-edge excess dots on justified right-to-left lines, splits table-cell left margins by half of the cell's own border width, aligns rectangular wrap polygons to twip corners, and preserves PDF text object boundaries after unbroken soft hyphens.
- **Native charts (`f-office-docx`, `f-office-effects`)**: Renders `-90°`/`+90°` rotated chart data labels, 3-D pie slice outlines (`<a:ln>`), dense horizontal bar category auto-skip and ellipsis truncation, explicit `<a:br/>` line breaks in chart and axis titles, coexisting primary and secondary display unit labels, and upright category label wrapping below manual plot areas.

## [0.5.1] - 2026-12-07

### Added

- **PDF clickable hyperlinks and document outlines (`f-office-pdf`, `f-office`)**: Emits clickable `/URI` and internal `/GoTo` link annotations plus hierarchical `/Outlines` bookmark trees from DOCX hyperlinks and heading styles.

### Fixed

- **Lean WebAssembly bundle (`f-office-docs`, `f-office-wasm`, `f-office-hyphenate`)**: Disables default `extended-hyphenation` propagation through `f-office-docs` into `f-office-wasm` and moves German (`hyph-de-1996.tex`) into `extended-languages` (keeping English, French, and Spanish embedded and all 14 extended languages lazy-loadable in WASM while enabled by default on native builds), reducing optimized `f_office_wasm_bg.wasm` by ~1.0 MiB and unblocking `@f-office/*` npm publishing.
- **Continuous section-end trailing page breaks (`f-office-docx`)**: Drops a trailing page break on the final line of a paragraph ending a section before a continuous section prior to compatibility mode 15.

## [0.5.0] - 2026-12-07

### Added

- **Tracked changes, redlining, threaded comments, and markup rendering**:
  - Tracked authoring (`EditOptions::track_changes` with `TrackChanges`), multi-round nested `w:ins`/`w:del` revision cursor, `Verb::{Accept, Reject}`, `<w:trackRevisions/>`, `Document::revisions()`, and strict `xsd:dateTime` validation on revision and comment timestamps.
  - Full threaded comments (`comments.xml` + `commentsExtended.xml` with `w14:paraId`, `w15:paraIdParent`, and `w15:done`), reply/resolve/reopen/cascading delete operations, and `Document::comments()`.
  - Deterministic DOCX-to-DOCX redline comparison (`f_office::redline`) copying inserted paragraphs, rows, and tables verbatim with their styles, tabs, breaks, fields, and `w:tblGrid`.
  - Markup view modes (`MarkupMode::{NoMarkup, SimpleMarkup, AllMarkup, Original}`) with inline author-colored underlines/strikethroughs, margin change bars, comment highlights, anchor brackets, connector lines, and margin balloons.
  - Full end-to-end bindings across `f-office-wasm`, `@f-office/core`, `@f-office/docs`, `foffice` CLI (`redline`, `revisions`, `comments`, `--track-changes`, `--markup`), MCP tools, and opt-in `@f-office/docs-react` `<MarkupModeSwitcher />` and `<ReviewSidebar />` components.
- **Live field, formula, `SEQ`, and two-pass `TOC`/`TOF` refresh on edit**:
  - Pure-Rust fixed-point Word table formula evaluator (`fields_eval` with `ABOVE`/`BELOW`/`LEFT`/`RIGHT`, A1 cell ranges, `\#` numeric picture switches, cycle detection, and iterative stack-safe evaluation), `SEQ` sequence renumbering, and two-pass `TOC`/`TOF` page-number rebuild via `Document::refresh_fields()`, `foffice edit --refresh-fields`, and MCP.
- **Expanded WordprocessingML & international typography**:
  - Inline character/run borders (`w:rPr/w:bdr`), run and cell fit-to-width text (`w:fitText` and `w:tcFitText`), complete CJK vertical line alignment (`w:textAlignment`), and CJK hanging punctuation (`w:overflowPunct`).
  - Automatic hyphenation expanded to 17 permissive `hyph-utf8` languages (`en`, `fr`, `es`, `de` core + 13 extended behind default features), `Configuration::proofing_languages`, and lazy runtime `load_hyphenation_language` / `Renderer::loadHyphenationLanguage` for lean WebAssembly builds.
  - Data-driven OpenType shaping (`f-office-fonts`, `f-office-docx`) expanded to pointed Hebrew (`niqqud`/cantillation), NFD Latin/Cyrillic/Greek combining diacritical marks, Bengali, Gurmukhi, Gujarati, Oriya, Tamil, Telugu, Kannada, Malayalam, Sinhala, and Tibetan.
- **Major native chart (`c:chart`) expansion**:
  - 3-D stacked and percent-stacked columns with solid walls and `hPercent`, native charts inside drawing groups (`<wpg:graphicFrame>`), multi-level category labels (`<c:multiLvlStrRef>`), automatic rotated category labels, preset pattern fills (`a:pattFill`), overlaid and mixed-format titles, secondary right-axis titles, `<c:dropLines>` and `<c:hiLowLines>`, unequal series value lengths, and negative/high-precision pie slices.

### Changed

- **Unified search & outline APIs**: Consolidated `Document::search` and `Document::outline` across Rust, CLI, and local server; stripped any forged internal `urn:f-office:note` XML attributes during parsing; removed superseded `Feature::TableShading`, `Feature::FitText`, and `Feature::HangingPunctuation` warning variants.
- **Broad layout fidelity improvements**: Major advances in East Asian justification/spacing (`CountedShares`, mark compression, NBSP handling), fixed-table grid reconciliation, `alignTablesRowByRow`, `keepNext` chains at leading page breaks, list label tab wrapping, inline drawing origins, and OMML math atom spacing (functions, scripts, n-ary limits, italic corrections, and unary signs).

## [0.4.2] - 2026-12-05

### Added

- **Cross-platform self-auto-update (`foffice`)**: Standalone release binaries check `https://f-office.org/releases/latest.json` (with automatic fallback to GitHub Releases `SHA256SUMS.txt`) once every 12 hours in a detached background process, verify SHA-256 and execute `<staged> --version` before touching the live binary, serialize under a sibling lockfile, roll back Windows swaps on failure, respect `FOFFICE_NO_AUTO_UPDATE=1` and `CI=true`, and refuse to overwrite Homebrew, Cargo, mise, Nix, Scoop, Winget, or read-only installs. Adds `--force` for downgrades or generation crossings and real-binary integration tests across Linux, macOS, and Windows.

## [0.4.1] - 2026-12-05

### Added

- **CLI Fidelity Check reporting (`foffice report`) and MCP `report` tool**: Uploads a DOCX file (and optional Word-exported PDF) to Fidelity Check (`https://f-office.org/check`), defaults to `--access private`, enforces `--allow`, supports `--pages`, `--note`, `--wait`, and `--endpoint`, and requires explicit user approval before uploading.
- **Self-updater (`foffice update`)**: Checks official GitHub Releases `SHA256SUMS.txt`, verifies SHA-256 before unpacking `.tar.gz` or `.zip` archives, atomically replaces the executable, and supports `--check`, `--tag`, and `--refresh-skill`.
- **In-app Word comparison in `@f-office/docs-react`**: Adds `reportFidelity?: boolean | ReportFidelityOptions` on `<DocsProvider>` and `<DocsApp />` (enabled by default with `private` visibility; pass `false` to hide controls or supply `onReport`), a **Compare with Word…** button in the Document Fidelity popover and **Help** menu, and an explicit confirmation dialog opening `/check/<id>#token=<manage_token>`.
- **Agent onboarding & standalone installers**: Adds root `AGENT_ENTRYPOINT.md` and `AGENTS.md`, puts a copyable agent setup prompt and zero-Cargo `install.sh` / `install.ps1` commands at the top of `README.md`, and routes Word layout bug reports in `CONTRIBUTING.md` and the bug report template to Fidelity Check.

### Changed

- **Upgraded `foffice skill`**: Adds a compact quick command index and common workflows at the top of generated `SKILL.md`, broadens its trigger description, and adds `--global`, `--claude`, and `--force` install flags.
- **Broader agent-harness detection (`f-office-cli`)**: Adds `CURSOR_AGENT`, `OPENCODE`, `PI_CODING_AGENT`, and `WINDSURF_AGENT` to `AGENT_VARIABLES` and sends `User-Agent: foffice/<version> agent/<harness>` on outbound HTTP requests.

## [0.4.0] - 2026-12-04

### Added

- **MCP server (`foffice mcp`)**: Serves F-Office commands (`new`, `read`, `edit`, `check`, `convert`, `diff`) as MCP tools over stdio with structured JSON replies, image blocks, and next-step guidance.
- **Blank document creation (`foffice new`)**: Creates blank DOCX files with page size, orientation, margins, styles, and lists from both CLI and MCP.
- **Three-layer DOCX package validation (`foffice check`, `f-office-schema`)**: Validates OPC structure (`f-office-opc`), ECMA-376 Transitional XML schemas (`f-office-schema`), and cross-part references (`f-office-docx`), mapping findings to open-outcome severities; `foffice edit` refuses edit lists that introduce package-check errors.
- **Tables & multi-column pagination**: Unified autofit table column-width solver across percentage, fixed, mixed, multi-span, nested, and wide-grid tables; multi-column body and endnote balancing; nested-table split top borders; conditional cell margin cascading; cell shading overrides; multi-line table border joints; and improved `vMerge` and split-row breaks.
- **Typography, East Asian layout, footnotes & drawings**: OpenType figure forms (`w14:numSpacing`, `w14:numForm`), contextual alternates, stylistic sets, non-standard ligatures, character border line-room expansion, paragraph border shadows, East Asian punctuation compression and kinsoku no-start rules, script-aware missing-font fallbacks, multi-footnote line splitting, DrawingML picture fills, VML stroke/text-anchor/wrap fixes, and OMML math vertical fit.

### Changed

- **XML patch editing and path queries (breaking pre-1.0 CLI/API change)**: Replaces the edit list with an XML patch model (`add`, `replace`, `remove`) backed by a JSON Schema, roots every path at its part's root element, includes element paths in `foffice read`, and returns all nodes matched by a path in `read`.

## [0.3.1] - 2026-12-02

### Changed

- Upgrades Compatifont to `0.2.2` (adding Arimo Black CF for Arial Black) and updates the default Compatifont CDN to `https://cdn.compatifont.com/v0.2.2`.
- Improves DOCX layout, chart, table, and font-resolution accuracy.

## [0.3.0] - 2026-12-01

### Added

- **Compatifont `0.2.0` & East Asian stand-in support (`f-office-docx`, `f-office-fonts`, `@f-office/docs`)**: Adds all 10 Wave 1 East Asian stand-in families and updates `DEFAULT_COMPATIFONT_CDN` to `https://cdn.compatifont.com/v0.2.0` (23 families, 60 faces).
- **Monotonic load progress (`@f-office/docs`)**: Normalizes `OpenProgress.fraction` via `OpenProgressTracker` into a single monotonic `0..1` sequence across engine, scan, fonts, layout, and render stages.
- **Document download (`@f-office/docs-react`)**: Adds `File → Download (.docx)` with the OOXML DOCX MIME type.
- **3-D clustered column charts (`f-office-docx`, `f-office-effects`)**: Adds 3-D clustered column chart rendering.

### Changed

- **Verified metric stand-ins as `Exact`**: Classifies verified Compatifont metric stand-ins as `FidelityLevel::Exact`, computes synthetic bold and italic on stand-in faces, and preserves target `units_per_em` rounding granularity for East Asian layout.
- **Borders, tables, bidi, fields, and metafiles**: Refines multi-line page border corner joining, split-row table border cuts, pixel-depth underlines for East Asian faces, device-width tab leader stepping, `FILENAME` field resolution in headers/footers, mixed-run RTL ordering and bracket mirroring, and `0.14 pt` cosmetic EMF/WMF pens.

## [0.2.4] - 2026-12-01

### Added

- **Typed rendering fidelity reporting (`f-office-docx`, `f-office`, `f-office-wasm`, `@f-office/docs`)**: Distinguishes exact metric stand-ins from fallback substitutions, emits privacy-safe missing-glyph warnings grouped by font and Unicode block, and streams `FidelityReport` via `Document::fidelity()`, `Session::fidelity()`, and `fidelitychange` events.
- **Document Fidelity UI (`@f-office/docs-react`)**: Adds the quiet fidelity indicator beside the document title, the `Document Fidelity` popover showing font matches, missing characters, and render notes, `View → Fonts → Document fonts…`, and `onFidelityChange` on `<FOfficeDocs />`.

### Fixed

- Preserves body-level `w:customXml` content in the streamed XML reader.
- Improves SmartArt line placement, last-line spacing, zero `atLeast` line-spacing with document line grids, and font scanning for numbering list labels and math fonts.

## [0.2.3] - 2026-11-30

### Added

- **Progressive Page-1-first loading (`f-office-docx`, `f-office`, `f-office-docs`, `f-office-wasm`)**: Single-parse staged opening and incremental layout yielding as soon as Page 1 is ready while laying out remaining pages in non-blocking slices and invalidating only pages affected by multi-pass fields (`NUMPAGES`, `PAGEREF`, TOC).
- **Worker scheduler & progress UI (`@f-office/docs`, `@f-office/docs-react`)**: Prioritizes interactive input and visible page draws over background layout, emits `progress` and `pageschange` events, and displays a top progress bar and growing page count (`Page X of Y…`) in `<DocsCanvas />` and `<DocsPageControls />`.

### Fixed

- Forwards `DocsProvider` theme to Radix portals, applies `zoom="fit-width"` / `"fit-page"` before `"open"` fires, and keeps the floating outline button opt-in under `chrome="none"`.
- Supports `w:beforeLines` / `w:afterLines` paragraph spacing, honors `layoutInCell` and VML `o:allowincell`, and refines table style `basedOn` margins and East Asian trailing auto-space compression.

## [0.2.2] - 2026-11-30

### Added

- **New crate `f-office-docs`**: Interactive DOCX viewport, hit-testing, selection, outline, find, and optional `datagen` binary (`f-office-docs-data`) for ICU4X word-break dictionaries.
- **New npm package `@f-office/docs-react`**: Composable React 19 UI primitives (`DocsProvider`, `useDocs`, `FOfficeDocs`, `DocsHeader`, `DocsCanvas`, `DocsDialogs`, `DocsApp`) with precompiled stylesheet (`@f-office/docs-react/styles.css`).
- **`@f-office/docs`**: Bundles lazy `dictionaries.postcard` (`@f-office/docs/dictionaries`), adds `@f-office/docs/chrome` helpers, verifies Compatifont CDN fonts (`v0.1.2`), and adds zero-clone `ImageBitmap` page transfers, 2-pass progressive draft rendering, and smooth pinch zoom.

### Fixed

- Fixes bundler resolution for `@f-office/core` inside the Web Worker and improves Microsoft Word layout fidelity across tables, floating drawings, line spacing, East Asian typography, and style toggle properties.

## [0.2.1] - 2026-11-30

### Added

- **Whole-document search, `scrollTo`, and lazy highlights (`f-office-wasm`, `@f-office/core`, `@f-office/docs`)**: Worker-backed `Document.search(query, options)` over `TextMap`, `FOfficeDocs.search()`, `scrollTo(page, rect, options)`, and per-page `setHighlights()` / `clearHighlights()`.
- **Optional pure-Rust WOFF2 decoding (`f-office-fonts`, `f-office-wasm`, `@f-office/core`)**: Enables transparent `.woff2` decoding in `Renderer.addFont()` via the `woff2` feature.

### Fixed

- Splits `"browser"` and `"node"` conditional exports in `@f-office/core`, corrects `"sideEffects"` declarations, and adds CSP documentation.
- Restores Type 2 Shading Pattern gradient fills in the streaming PDF writer, preserves image clips on CMYK JPEGs and large pre-`IDAT` PNG headers, and fixes RTL reading order, East Asian punctuation kerning, inline table wrap clearing, continuous section adoption, and split-row vertical alignment.

## [0.2.0] - 2026-11-30

### Added

- **Handle-based lazy images (`ImageRef`)**: Reads only image headers during layout and decodes images on demand behind a bounded LRU cache during rasterization and PDF export.
- **Flat-arena XML, streaming `<w:body>`, and `TextMap`**: Reduces memory usage across parsing and layout while preserving exact byte spans for `foffice edit`.
- **Streaming PDF export**: Streams PDF output directly via `Document::write_pdf_to`, `foffice convert --to pdf`, and WebAssembly `writePdfTo` / `writePdfBlob`.
- **Zero-copy random-access I/O**: Adds `RandomAccessRead`, `Package::open_source`, `Document::open_source`, and browser `Blob` / OPFS sources (`openDocxFile`, `openDocxOpfs`).
- **Browser viewer component (`@f-office/viewer`, later renamed `@f-office/docs`)**: Virtualized scrolling, HiDPI tiled `renderRegion` cache, zoom/fit modes, selectable text layer, and on-demand Compatifont loading.

### Fixed

- Adds DrawingML `a:grpFill` inheritance, improves EMF/WMF shape and gradient rendering, and fixes math operator spacing.

## [0.1.0] - 2026-11-29

### Added

- First public release of F-Office (`f-office`, `f-office-cli`, and WebAssembly engine) for laying out, rendering, editing, and visually comparing DOCX files with Microsoft Word pagination (`word-win`).
- CLI commands `foffice convert` (PDF and PNG), `foffice read` (paragraph/table addresses and page spans), `foffice edit` (atomic JSON edit lists), and `foffice diff` (cropped changed regions), bundling metric-compatible open fonts from Compatifont (`OFL-1.1`).
- Prebuilt binaries for macOS (`aarch64`, `x86_64`), Linux (`x86_64`, `aarch64`), and Windows (`x86_64`) with `SHA256SUMS.txt`.

[Unreleased]: https://github.com/f-hq/f-office/compare/v0.15.0...HEAD
[0.15.0]: https://github.com/f-hq/f-office/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/f-hq/f-office/compare/v0.13.2...v0.14.0
[0.13.2]: https://github.com/f-hq/f-office/compare/v0.13.1...v0.13.2
[0.13.1]: https://github.com/f-hq/f-office/compare/v0.13.0...v0.13.1
[0.13.0]: https://github.com/f-hq/f-office/compare/v0.12.3...v0.13.0
[0.12.3]: https://github.com/f-hq/f-office/compare/v0.12.2...v0.12.3
[0.12.2]: https://github.com/f-hq/f-office/compare/v0.12.1...v0.12.2
[0.12.1]: https://github.com/f-hq/f-office/compare/v0.12.0...v0.12.1
[0.12.0]: https://github.com/f-hq/f-office/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/f-hq/f-office/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/f-hq/f-office/compare/v0.9.1...v0.10.0
[0.9.1]: https://github.com/f-hq/f-office/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/f-hq/f-office/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/f-hq/f-office/compare/v0.7.1...v0.8.0
[0.7.1]: https://github.com/f-hq/f-office/compare/v0.7.0...v0.7.1
[0.7.0]: https://github.com/f-hq/f-office/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/f-hq/f-office/compare/v0.5.2...v0.6.0
[0.5.2]: https://github.com/f-hq/f-office/compare/v0.5.1...v0.5.2
[0.5.1]: https://github.com/f-hq/f-office/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/f-hq/f-office/compare/v0.4.2...v0.5.0
[0.4.2]: https://github.com/f-hq/f-office/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/f-hq/f-office/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/f-hq/f-office/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/f-hq/f-office/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/f-hq/f-office/compare/v0.2.4...v0.3.0
[0.2.4]: https://github.com/f-hq/f-office/compare/v0.2.3...v0.2.4
[0.2.3]: https://github.com/f-hq/f-office/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/f-hq/f-office/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/f-hq/f-office/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/f-hq/f-office/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/f-hq/f-office/releases/tag/v0.1.0
