import type { PageRect } from "@f-office/core";
import {
  defineFOfficeDocsElement,
  DOCS_TAG_NAME,
  FOfficeDocsElement,
} from "./element.js";
import type { ViewerEvents } from "./viewer/element.js";
import type {
  DocsOptions,
  DocsSource,
  FidelityReport,
  HighlightItem,
  LoadedDocumentInfo,
  ScrollToOptions,
  ZoomSetting,
} from "./types.js";

/**
 * Programmatic controller wrapping `<f-office-docs>` backed by the Rust `f-office-docs` session
 * engine and `@f-office/core` WebAssembly module.
 */
export class FOfficeDocs {
  readonly #container: HTMLElement;
  readonly #element: FOfficeDocsElement;
  readonly #options: DocsOptions;
  #pageCount = 0;
  #zoomSetting: ZoomSetting;
  #lastInfo: LoadedDocumentInfo | null = null;
  #destroyed = false;

  constructor(container: HTMLElement, options: DocsOptions = {}) {
    defineFOfficeDocsElement();
    this.#container = container;
    this.#options = options;
    this.#zoomSetting = options.zoom ?? "fit-width";

    const doc = container.ownerDocument;
    const element = doc.createElement(DOCS_TAG_NAME) as FOfficeDocsElement;
    element.style.display = "block";
    element.style.width = "100%";
    element.style.height = "100%";
    element.setAttribute("chrome", options.chrome ?? "none");
    element.setAttribute("zoom", String(this.#zoomSetting));
    if (options.outlineButton !== undefined) {
      element.outlineButton = options.outlineButton;
    }
    if (options.target) element.setAttribute("target", options.target);
    if (options.moduleUrl) element.setAttribute("module", options.moduleUrl);
    if (options.wasmUrl) element.setAttribute("wasm", options.wasmUrl);
    if (options.dictionariesUrl) {
      element.setAttribute("dictionaries", options.dictionariesUrl);
    }
    if (options.readOnly !== undefined) {
      element.readOnly = options.readOnly;
    }
    if (options.fontFetcher) {
      element.fontFetcher = options.fontFetcher;
    }

    element.addEventListener("open", (event) => {
      const detail = (event as CustomEvent<ViewerEvents["open"]>).detail;
      this.#pageCount = detail.pageCount;
      this.#lastInfo = {
        pageCount: detail.pageCount,
        zoomSteps: detail.zoomSteps,
        headings: detail.headings,
      };
      options.onLoad?.(this.#lastInfo);
    });
    element.addEventListener("pageschange", (event) => {
      const detail = (event as CustomEvent<ViewerEvents["pageschange"]>).detail;
      this.#pageCount = detail.pageCount;
      if (this.#lastInfo) {
        this.#lastInfo = {
          ...this.#lastInfo,
          pageCount: detail.pageCount,
          headings: detail.headings,
        };
      }
    });
    element.addEventListener("progress", (event) => {
      const detail = (
        event as unknown as CustomEvent<ViewerEvents["progress"]>
      ).detail;
      options.onProgress?.(detail);
    });
    element.addEventListener("fidelitychange", (event) => {
      const detail = (
        event as unknown as CustomEvent<ViewerEvents["fidelitychange"]>
      ).detail;
      options.onFidelityChange?.(detail);
    });
    element.addEventListener("pagechange", (event) => {
      const detail = (event as CustomEvent<ViewerEvents["pagechange"]>).detail;
      options.onPageChange?.(detail.page, this.#pageCount);
    });
    element.addEventListener("viewchange", (event) => {
      const detail = (event as CustomEvent<ViewerEvents["viewchange"]>).detail;
      const setting: ZoomSetting =
        detail.zoom === "fixed" ? detail.factor : detail.zoom;
      this.#zoomSetting = setting;
      options.onZoomChange?.(detail.factor, setting);
    });
    element.addEventListener("error", (event) => {
      const detail = (event as unknown as CustomEvent<ViewerEvents["error"]>).detail;
      options.onError?.(new Error(detail.message));
    });

    this.#element = element;
    this.#container.appendChild(element);
  }

  /** The underlying `<f-office-docs>` custom element. */
  get element(): FOfficeDocsElement {
    return this.#element;
  }

  /** Typed rendering fidelity report for the open document, or `null` before layout finishes. */
  get fidelity(): FidelityReport | null {
    return this.#element.fidelity;
  }

  /** Whether the viewer is in read-only mode. */
  isReadOnly(): boolean {
    return this.#element.readOnly;
  }

  /** Toggles read-only mode. */
  setReadOnly(value: boolean): void {
    this.#element.readOnly = value;
  }

  /** Current effective zoom factor. */
  getZoom(): number {
    return this.#element.view?.factor ?? 1;
  }

  /** Current zoom setting (numeric scale or fit mode). */
  getZoomSetting(): ZoomSetting {
    return this.#zoomSetting;
  }

  /** Opens a DOCX document from bytes, `ArrayBuffer`, `File`/`Blob`, or a download of it. */
  async open(source: DocsSource, name?: string): Promise<LoadedDocumentInfo> {
    if (this.#destroyed) {
      throw new Error("FOfficeDocs instance has been destroyed");
    }
    this.#lastInfo = null;
    this.#element.setAttribute("zoom", String(this.#zoomSetting));
    await this.#element.openSource(source, name);
    return (
      this.#lastInfo ?? {
        pageCount: this.#pageCount,
        zoomSteps: [],
        headings: 0,
      }
    );
  }

  /** Sets the zoom factor or fit mode. */
  setZoom(zoom: ZoomSetting): void {
    this.#zoomSetting = zoom;
    const raw = String(zoom);
    if (this.#element.getAttribute("zoom") === raw) {
      this.#element.applyZoomSetting(zoom);
    } else {
      this.#element.setAttribute("zoom", raw);
    }
  }

  /** Navigates to the zero-based `page` index. */
  goToPage(page: number): void {
    this.#element.goToPage(page);
  }

  /** Scrolls to `page`, optionally focusing a point-space `rect`. */
  scrollTo(page: number, rect?: PageRect, options?: ScrollToOptions): void {
    this.#element.scrollToRect(page, rect, options);
  }

  /** Opens the built-in search bar inside the viewer element. */
  find(): void {
    this.#element.find();
  }

  /** Sets lazy per-page highlights (search hits, notes, comments, selections). */
  setHighlights(items: readonly HighlightItem[]): void {
    this.#element.setDocsHighlights(items);
  }

  /** Clears all highlights, or only those matching `kind`. */
  clearHighlights(kind?: string): void {
    this.#element.clearHighlights(kind);
  }

  /** Exports the open document as a vector PDF `Blob`. */
  exportPdf(): Promise<Blob> {
    return this.#element.exportPdf();
  }

  /** Exports the open document as a UTF-8 plain-text `Blob`. */
  exportText(): Promise<Blob> {
    return this.#element.exportText();
  }

  /** Exports the open document as a UTF-8 Markdown `Blob`. */
  exportMarkdown(): Promise<Blob> {
    return this.#element.exportMarkdown();
  }

  /** Detaches the `<f-office-docs>` element and terminates its worker. */
  destroy(): Promise<void> {
    if (this.#destroyed) return Promise.resolve();
    this.#destroyed = true;
    this.#element.remove();
    return Promise.resolve();
  }
}

/** Creates and mounts a new `FOfficeDocs` instance inside `container`. */
export function createFOfficeDocs(
  container: HTMLElement,
  options?: DocsOptions,
): FOfficeDocs {
  return new FOfficeDocs(container, options);
}
