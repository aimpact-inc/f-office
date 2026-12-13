import type { FontFetcher, PageRect } from "@f-office/core";
import { compatifontCdnSource } from "./viewer/compatifont-cdn.js";
import { FOfficeViewer } from "./viewer/element.js";
import {
  candidates,
  createBufferCache,
  type FontSource,
} from "./viewer/fonts.js";
import type { HighlightItem as ViewerHighlightItem } from "./viewer/protocol.js";
import type {
  DocsSource,
  HighlightItem,
  ScrollToOptions,
  ZoomSetting,
} from "./types.js";

/** Default custom element tag name registered by `defineFOfficeDocsElement()`. */
export const DOCS_TAG_NAME = "f-office-docs";

/**
 * Adapts a `@f-office/core` / `@compatifont/fonts` `FontFetcher` to `FOfficeViewer.fontSource`,
 * caching each resolved family so opening subsequent documents receives fresh transferable copies.
 */
export function fontFetcherToSource(fetcher: FontFetcher): FontSource {
  const cache = createBufferCache<string>();
  return async (needs) => {
    const buffers: ArrayBuffer[] = [];
    const included = new Set<string>();
    for (const need of needs) {
      for (const family of candidates(need)) {
        const key = family.toLowerCase();
        if (included.has(key)) break;
        const files = await cache.get(key, async () => {
          const result = await fetcher(family);
          if (!result) return [];
          const list = Array.isArray(result) ? result : [result];
          const copies: ArrayBuffer[] = [];
          for (const bytes of list) {
            if (bytes.byteLength === 0) continue;
            const copy = new Uint8Array(bytes.byteLength);
            copy.set(bytes);
            copies.push(copy.buffer);
          }
          return copies;
        });
        if (files.length > 0) {
          included.add(key);
          buffers.push(...files);
          break;
        }
      }
    }
    return buffers;
  };
}

/**
 * Custom element `<f-office-docs>` backed directly by the Rust `f-office-docs` session engine
 * and the unified `@f-office/core` WebAssembly module.
 *
 * Defaults to `chrome="none"`, `module="@f-office/core"`, lazy bundled word-break dictionaries,
 * and verified Compatifont CDN fonts (`https://cdn.compatifont.com/v0.3.0`) when no explicit font
 * source is provided.
 */
export class FOfficeDocsElement extends FOfficeViewer {
  static readonly observedAttributes = [
    "src",
    "zoom",
    "target",
    "chrome",
    "read-only",
  ] as const;

  #fontFetcher: FontFetcher | undefined;
  #readOnly = true;
  #loadAbort: AbortController | null = null;

  /** Optional font fetcher override (e.g. `fontFetcher()` from `@compatifont/fonts`). */
  get fontFetcher(): FontFetcher | undefined {
    return this.#fontFetcher;
  }

  set fontFetcher(fetcher: FontFetcher | undefined) {
    this.#fontFetcher = fetcher;
    this.fontSource = fetcher
      ? fontFetcherToSource(fetcher)
      : compatifontCdnSource();
  }

  /** Whether the element is in read-only mode (`true` by default). */
  get readOnly(): boolean {
    return this.#readOnly;
  }

  set readOnly(value: boolean) {
    this.#readOnly = value;
    this.setAttribute("read-only", value ? "true" : "false");
  }

  /**
   * Whether the built-in floating outline toggle button is shown.
   * Defaults to `false` when `chrome="none"` and `true` when `chrome="full"`.
   */
  get outlineButton(): boolean {
    const attr = this.getAttribute("outline-button");
    if (attr !== null) {
      return attr !== "false";
    }
    return this.getAttribute("chrome") !== "none";
  }

  set outlineButton(value: boolean) {
    this.setAttribute("outline-button", value ? "true" : "false");
  }

  override connectedCallback(): void {
    if (!this.hasAttribute("chrome")) {
      this.setAttribute("chrome", "none");
    }
    if (!this.hasAttribute("module")) {
      this.setAttribute("module", "@f-office/core");
    }
    if (this.fontSource === null && !this.hasAttribute("fonts")) {
      this.fontSource = this.#fontFetcher
        ? fontFetcherToSource(this.#fontFetcher)
        : compatifontCdnSource();
    }
    super.connectedCallback();
    const src = this.getAttribute("src");
    if (src) {
      void this.#loadFromUrl(src);
    }
  }

  override disconnectedCallback(): void {
    this.#loadAbort?.abort();
    this.#loadAbort = null;
    super.disconnectedCallback();
  }

  attributeChangedCallback(
    name: string,
    oldValue: string | null,
    newValue: string | null,
  ): void {
    if (oldValue === newValue) return;
    if (name === "zoom" && newValue !== null) {
      this.applyZoomSetting(parseZoomAttr(newValue));
    } else if (name === "read-only") {
      this.#readOnly = newValue !== "false";
    } else if (name === "src" && newValue && this.isConnected) {
      void this.#loadFromUrl(newValue);
    }
  }

  protected override onOpened(): void {
    const zoomAttr = this.getAttribute("zoom");
    if (zoomAttr) {
      this.applyZoomSetting(parseZoomAttr(zoomAttr));
    }
  }

  /** Opens a DOCX document from bytes, `ArrayBuffer`, `File`/`Blob` (zero-copy in worker), or a
   * download of it, whose bytes count in the open's progress as they come. */
  async openSource(source: DocsSource, name?: string): Promise<void> {
    const label =
      name ??
      (typeof File !== "undefined" && source instanceof File
        ? source.name
        : "document.docx");
    await this.open(source, label);
  }

  /** Sets a numeric scale factor or `"fit-width"` / `"fit-page"`. */
  applyZoomSetting(zoom: ZoomSetting): void {
    if (zoom === "fit-width" || zoom === "fit-page") {
      this.setZoom(zoom, 1);
    } else {
      this.setZoom("fixed", zoom);
    }
  }

  /** Sets lazy per-page highlights (search hits, notes, comments, selections). */
  setDocsHighlights(items: readonly HighlightItem[]): void {
    const mapped: ViewerHighlightItem[] = items.map((item) => ({
      page: item.page,
      rects: item.rects,
      ...(item.id !== undefined ? { id: item.id } : {}),
      ...(item.kind !== undefined ? { kind: item.kind } : {}),
      ...(item.color !== undefined ? { color: item.color } : {}),
    }));
    this.setHighlights(mapped);
  }

  /** Scrolls to `page`, optionally focusing a point-space `rect`. */
  scrollToRect(page: number, rect?: PageRect, options?: ScrollToOptions): void {
    this.scrollToPageRect(page, rect, options?.block ?? "center");
  }

  /** Exports the currently open document as a PDF `Blob`. */
  async exportPdf(): Promise<Blob> {
    const bytes = await this.pdf();
    return new Blob([bytes], { type: "application/pdf" });
  }

  /** Exports the currently open document as a UTF-8 plain-text `Blob`. */
  async exportText(): Promise<Blob> {
    const text = await this.text();
    return new Blob([text], { type: "text/plain;charset=utf-8" });
  }

  /** Exports the currently open document as a UTF-8 Markdown `Blob`. */
  async exportMarkdown(): Promise<Blob> {
    const md = await this.markdown();
    return new Blob([md], { type: "text/markdown;charset=utf-8" });
  }

  /** Opens the document at `url` as a download, whose bytes count in the open's progress; the
   * viewer tells of a failure with its `error` event. */
  async #loadFromUrl(url: string): Promise<void> {
    this.#loadAbort?.abort();
    const controller = new AbortController();
    this.#loadAbort = controller;
    const name = url.split("/").pop()?.split("?")[0] ?? "document.docx";
    await this.openSource(
      { response: fetch(url, { signal: controller.signal }) },
      name,
    ).catch(() => undefined);
  }
}

function parseZoomAttr(raw: string): ZoomSetting {
  if (raw === "fit-width" || raw === "fit-page") {
    return raw;
  }
  const num = Number.parseFloat(raw);
  return Number.isFinite(num) && num > 0 ? num : "fit-width";
}

/** Registers `<f-office-docs>` in `customElements` if not already defined. */
export function defineFOfficeDocsElement(tagName = DOCS_TAG_NAME): void {
  if (typeof customElements !== "undefined" && !customElements.get(tagName)) {
    customElements.define(tagName, FOfficeDocsElement);
  }
}
