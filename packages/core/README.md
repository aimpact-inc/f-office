# `@f-office/core`

Headless F-Office document engine for browsers and Node.js: lay out, render to pixels, and export DOCX documents to PDF with Microsoft Word's pagination.

## Install

```sh
npm install @f-office/core
```

For a drop-in browser F-Office Docs component (`<f-office-docs>`), install `@f-office/docs` alongside `@f-office/core`.

## Quickstart (Browser or Node.js)

```ts
import { init, Renderer, loadFontsFor } from "@f-office/core";

await init();

const renderer = new Renderer();
await loadFontsFor(renderer, docxBytes, async (family) => {
  // Fetch TTF/OTF bytes for `family` from @compatifont/fonts, your CDN, or local storage.
  return fetchFontFamily(family);
});

using doc = renderer.openDocx(docxBytes, { target: "word-win" });
console.log("pages:", doc.pageCount());

// Render page 0 at screen DPI
using page = doc.renderPage(0, 96 * (globalThis.devicePixelRatio ?? 1));
canvasCtx.putImageData(page.toImageData(), 0, 0);

// Export the entire document as a PDF
const pdfBytes = doc.writePdf();
```

If your environment does not support `using` (`Symbol.dispose`), call `page.free()`, `doc.free()`, and `renderer.free()` in `finally` blocks.

## Custom fonts

`addFont` loads the font bytes, while the Word target separately decides which font families are installed on the machine. If a document uses a family outside the target's default font list, pass `installedFonts` in `OpenOptions`:

```ts
renderer.addFont(carlitoBytes);
using doc = renderer.openDocx(docxBytes, { installedFonts: ["Carlito"] });
```

Pass family names (not filenames); matching is ASCII case-insensitive. `installedFonts` applies to that single call without altering defaults for later documents, and works consistently across `openDocx`, `openDocxSource`, `Renderer.fontsNeeded`, `Renderer.fontsNeededSource`, `loadFontsFor`, and the Web Worker client. When loading fonts on demand, pass the same `OpenOptions` to `loadFontsFor` and `openDocx`.

## Web Worker usage

Keep layout and rasterization off the main browser thread using `@f-office/core/worker`:

```ts
import { createWorkerRenderer } from "@f-office/core/worker";

const worker = new Worker(new URL("@f-office/core/worker", import.meta.url), {
  type: "module",
});
const client = createWorkerRenderer(worker);

await client.init();
await client.addFont(fontBytes);
const doc = await client.openDocx(docxBytes, { target: "word-win" });
const page = await client.renderPage(doc.id, 0, 96 * devicePixelRatio);
ctx.putImageData(new ImageData(page.pixels, page.width, page.height), 0, 0);
const matches = await client.search(doc.id, "F-Office", { caseSensitive: false });
const pdf = await client.writePdf(doc.id);
await client.closeDocx(doc.id);
```

## Mobile & low-RAM guidance

WebAssembly linear memory can grow but never shrink. For phones and memory-constrained browser tabs:

- Open files with `{ limits: "mobile" }` to enforce bounded part, total, and XML node limits cleanly.
- Render only visible viewport tiles with `doc.renderRegion(pageIndex, { x, y, width, height }, dpi)` instead of full high-DPI pages.
- Use `createRecyclableWorkerRenderer(() => new Worker(...), { recycleAboveBytes: 128 * 1024 * 1024 })` from `@f-office/core/worker` so WASM linear memory is transparently returned to the OS when documents are closed.

## Content Security Policy (CSP)

When serving apps that run `@f-office/core` under a strict Content Security Policy:

```text
script-src 'self' 'wasm-unsafe-eval';
worker-src 'self' blob:;
connect-src 'self' https://cdn.compatifont.com;
```

- `'wasm-unsafe-eval'` allows WebAssembly compilation without enabling JavaScript `'unsafe-eval'`.
- `worker-src` is needed when loading `@f-office/core/worker` as a module worker.
- `connect-src` should include your font/WASM host (or `'self'` when self-hosted).

## Bundler notes

- **Vite**: add `@f-office/core` to `optimizeDeps.exclude` in `vite.config.ts` so Vite preserves the `.wasm` asset URL:
  ```ts
  export default {
    optimizeDeps: { exclude: ["@f-office/core"] },
  };
  ```
- **Targets**: `"word-win"` (Microsoft Word for Windows) is the default and only stable target.
- **Browser requirements**: WebAssembly SIMD128 (Chrome 91+, Firefox 89+, Safari 16.4+, Node.js 20+).
- **Fonts & WOFF2**: Browsers have no system font folder. Pair `@f-office/core` with the independent [Compatifont](https://github.com/compatifont/compatifont) open fonts (`@compatifont/fonts`) or your own font files. `renderer.addFont()` accepts `.ttf`, `.otf`, `.ttc`, `.otc`, and pure-Rust decoded `.woff2`. Full-table WOFF2 preserves exact Word layout metrics; web-subsetted WOFF2 files may omit glyphs or OpenType tables required for identical line breaks.

## License

Licensed under `MIT`.
