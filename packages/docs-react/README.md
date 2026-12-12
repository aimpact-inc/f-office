# `@f-office/docs-react`

React 19 components and composable Google Docs-style UI for F-Office Docs, backed by `@f-office/docs` and `@f-office/core`.

## Install

```sh
npm install @f-office/docs-react @f-office/docs @f-office/core react react-dom
```

## Full UI (`<DocsApp />`)

`<DocsApp />` and `<DocsCanvas />` stream long documents from Page 1, show a top progress bar (`role="progressbar"`) while loading, and display transient page and zoom HUDs (`<PageHud />` / `<ZoomHud />`) when paging or zooming:

```tsx
import { DocsApp } from "@f-office/docs-react";
import "@f-office/docs-react/styles.css";

export function Page() {
  return (
    <div style={{ height: "100dvh" }}>
      <DocsApp syncDocumentTitle />
    </div>
  );
}
```

## Custom header & navigation (`<DocsProvider>`)

Compose your own header (brand links, Next.js / React Router `<Link>`, site navigation) using `<DocsProvider>` and the exported header primitives (`<DocsTitle />` includes the quiet header fidelity indicator automatically):

```tsx
import {
  DocsCanvas,
  DocsDialogs,
  DocsMark,
  DocsOpenButton,
  DocsOutlineButton,
  DocsProvider,
  DocsThemeButton,
  DocsTitle,
} from "@f-office/docs-react";
import "@f-office/docs-react/styles.css";

export function DocsRoute() {
  return (
    <div style={{ height: "100dvh" }}>
      <DocsProvider syncDocumentTitle>
        <header className="flex h-16 shrink-0 items-center gap-3 px-4">
          <a href="/" aria-label="Home">
            <DocsMark />
          </a>
          <DocsOutlineButton />
          <DocsTitle />
          <DocsThemeButton />
          <DocsOpenButton />
        </header>
        <DocsCanvas />
        <DocsDialogs />
      </DocsProvider>
    </div>
  );
}
```

## Rendering on a server

`<DocsApp />` and `<DocsProvider>` render on a server, or at build time, and hydrate in the browser: their first render reads nothing of the browser. They read the kept theme and the address's `?file=`, `?target=` and `?fonts=` after hydration. For a first frame in the user's theme and the viewer's colors before your script runs:

- Set `data-theme` on `<html>` from `localStorage["f-office-viewer:theme"]` (`"light"` or `"dark"`) in a small script in the page's head. The viewer follows it until it has read the kept theme itself.
- Give the page's `<body>` the class `f-office-docs-page`, which gives it the viewer's background, text color and font in both themes.

## Headless React 19 wrapper (`<FOfficeDocs />`)

For zero UI chrome (no header, menus, floating outline button, dialogs, or stylesheet required; pass `outlineButton` if you want the floating outline toggle), with optional `onProgress`, `onPagesChange`, and `onFidelityChange` callbacks:

```tsx
import { FOfficeDocs } from "@f-office/docs-react";

export function EmbeddedDoc({ file }: { file: File }) {
  return (
    <div style={{ height: "80vh" }}>
      <FOfficeDocs
        source={file}
        zoom="fit-width"
        onProgress={(p) => console.log(p.stage, p.fraction, p.pagesReady)}
        onPagesChange={({ pageCount, complete }) =>
          console.log(`${pageCount}${complete ? "" : "…"} pages`)
        }
        onFidelityChange={(report) => console.log(report?.level)}
      />
    </div>
  );
}
```

## In-app Word comparison (`reportFidelity`)

`<DocsApp />` and `<DocsProvider>` include an opt-in **Compare with Word…** dialog inside the Document Fidelity popover and the **Help** menu. Nothing leaves the browser until the user confirms submission, and third-party embeds default to `private` visibility (30-day auto-delete with instant erase):

```tsx
// Hide reporting controls in air-gapped or enterprise deployments
<DocsApp reportFidelity={false} />

// Or route reports to your own handler or custom endpoint
<DocsApp
  reportFidelity={{
    defaultAccessMode: "private",
    onReport: async (ctx) => myUpload(ctx.name, ctx.bytes, ctx.note),
  }}
/>
```

## Rename (`rename`)

The title shows the open document's name without `.docx`. A click on the name, or **File > Rename**, turns it into a text field: Enter or a click elsewhere keeps the new name, and Escape keeps the old one. The document does not open again; the title, the tab, the copy kept in the browser and the names of downloads take the new name. `calls.rename(name)` from `useDocs()` does the same from code.

```tsx
// A document that the user may only read
<DocsApp rename={false} />

// Keep the new name where you keep the document; a failed promise gives the old name back
<DocsApp
  rename={{
    onRename: async (name) => myServer.rename(documentId, name),
  }}
/>
```

`<DocsName />` is the name alone, for a custom header.

## New (`newDocument`)

**File > New** and the start screen's **Blank document** run one command, `new`. By default it makes a blank document in the viewer's worker, named `Document1.docx`, `Document2.docx` and on as Word names new documents, and opens it in place of the open one, which stays kept in the browser. `calls.run("new")` from `useDocs()` runs it from code. A page that makes its documents elsewhere, or opens a new one in a new tab, passes its own, which gets whether a document is open and `makeHere`, the default:

```tsx
<DocsApp
  newDocument={({ documentOpen, makeHere }) =>
    documentOpen ? window.open("/docs?new=1") : makeHere()
  }
/>
```

## Documents kept in the browser (`keeper`)

The browser keeps each document that the viewer opens under an ID of its own, with its last view, in private storage (OPFS, or IndexedDB where OPFS cannot write). A reload of a tab opens the document that the tab showed, another tab keeps its own, and a tab that has shown none opens the document that changed last. A file with the name of the open document is a new version of it, and any other file a document of its own. **File > Close** closes the document and keeps it. The browser keeps at most `KEPT_COUNT_LIMIT` documents and `KEPT_SIZE_LIMIT` bytes, and drops the documents that changed first; a file larger than `KEEP_LIMIT` is not kept. `new Keeper(browserSlots())` is the default; `keeper.recent()` lists the kept documents and `keeper.open(id)` loads one. The keepers of all tabs of the browser take turns under one of the browser's Web Locks (`browserLocks()`, the default of the option `locks`), so that no tab writes over a change that another tab made meanwhile. Each version's bytes go to a slot of their own before the record that names them, so a version that the browser refuses leaves the document as it was, and the first call of a page removes the bytes that no record names.

## License

Licensed under `MIT`.
