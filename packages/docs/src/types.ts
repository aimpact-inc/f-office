import type { FontFetcher, PageRect, TargetId } from "@f-office/core";
import type { DocsDownload } from "./viewer/download.js";
import type {
  FidelityLevel,
  FidelityReport,
  FontMatchKind,
  FontStatus,
  MissingGlyphGroup,
  Omission,
  OmissionDetail,
  OpenProgress,
  OpenProgressStage,
  ScrollBlock,
} from "./viewer/protocol.js";

export type {
  DocsDownload,
  FidelityLevel,
  FidelityReport,
  FontMatchKind,
  FontStatus,
  MissingGlyphGroup,
  Omission,
  OmissionDetail,
  OpenProgress,
  OpenProgressStage,
  PageRect,
};

/** A highlight overlay item rendered lazily on its target page. */
export interface HighlightItem {
  /** Optional caller-defined identifier (for example match index or note ID). */
  id?: string;
  /** Zero-based page index where the highlight is rendered. */
  page: number;
  /** Highlight rectangles in typographic points (1/72 inch) from the page's top-left corner. */
  rects: readonly PageRect[];
  /** Semantic category (`"search"`, `"active"`, `"note"`, `"comment"`, `"selection"`, or custom). */
  kind?: string;
  /** Optional CSS background color override. */
  color?: string;
}

/** Placement options for `FOfficeDocs.scrollTo()`. */
export interface ScrollToOptions {
  /** Vertical placement within the viewport (`"center"` | `"nearest"` | `"start"`). Defaults to `"center"`. */
  block?: ScrollBlock;
}

/**
 * Input accepted by `FOfficeDocs.open()`: the document's bytes, or a download of it, whose bytes
 * the viewer counts in the open's progress as they come.
 */
export type DocsSource = Uint8Array | ArrayBuffer | Blob | DocsDownload;

/** Zoom setting: an explicit scale factor (`1.0` = 96 CSS px/in) or an automatic fit mode. */
export type ZoomSetting = number | "fit-width" | "fit-page";

/** Built-in chrome mode for `<f-office-docs>`. */
export type DocsChrome = "none" | "full";

/** Configuration options for `new FOfficeDocs()` / `createFOfficeDocs()`. */
export interface DocsOptions {
  /** Whether the document is opened in read-only mode (`true` by default). */
  readOnly?: boolean;
  /** Chrome mode (`"none"` by default for embeds, or `"full"` for built-in bar/outline/search). */
  chrome?: DocsChrome;
  /** Show the built-in floating outline toggle button (`false` by default when `chrome="none"`, `true` when `chrome="full"`). */
  outlineButton?: boolean;
  /** Optional URL to the `f_office_wasm.js` module glue (defaults to `"@f-office/core"`). */
  moduleUrl?: string;
  /** Optional WebAssembly `.wasm` URL override. */
  wasmUrl?: string;
  /** Optional URL to the ICU4X word dictionaries blob (`dictionaries.postcard`). */
  dictionariesUrl?: string;
  /**
   * Async font fetcher for on-demand font loading (for example `fontFetcher()` from
   * `@compatifont/fonts`). Defaults to the verified Compatifont CDN when omitted.
   */
  fontFetcher?: FontFetcher;
  /** Default Word rendering target (defaults to `"word-win"`). */
  target?: TargetId;
  /** Initial zoom factor or fit mode. Defaults to `"fit-width"`. */
  zoom?: ZoomSetting;
  /** Invoked when the primary visible page changes during scroll or navigation. */
  onPageChange?: (page: number, pageCount: number) => void;
  /** Invoked whenever the effective zoom changes. */
  onZoomChange?: (zoom: number, setting: ZoomSetting) => void;
  /** Invoked after a document finishes opening (Page 1 ready; check `complete` for full layout). */
  onLoad?: (info: LoadedDocumentInfo) => void;
  /** Invoked as document loading and incremental pagination advance through stages. */
  onProgress?: (progress: OpenProgress) => void;
  /** Invoked when the typed rendering fidelity report becomes available or changes. */
  onFidelityChange?: (fidelity: FidelityReport | null) => void;
  /** Invoked when loading or rendering reports an error. */
  onError?: (error: Error) => void;
}

/** Summary returned when a DOCX document finishes opening in `FOfficeDocs`. */
export interface LoadedDocumentInfo {
  pageCount: number;
  zoomSteps: number[];
  headings: number;
}
