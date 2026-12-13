import type { CommentInfo, MarkupMode, Revision } from "@f-office/core";
import { isAnswer, WorkerChannel, type WorkerLike } from "./channel.js";
import { isDownload, readDownload, type DocsDownload } from "./download.js";
import { takeKey, type ElementCommands } from "./element-keys.js";
import { moduleUrls } from "./files.js";
import { fontFolder, type FontSource } from "./fonts.js";
import {
  BROWSER_CLOCK,
  createZoomGesture,
  listenToZoomGestures,
  type Clock,
  type ZoomGesture,
} from "./gesture.js";
import { OutlinePanel } from "./outline.js";
import { listenToScroll, PageLayer, syncScroll } from "./pages.js";
import { printCopyLimit } from "./print-copies.js";
import { OpenProgressTracker } from "./progress.js";
import {
  reason,
  type Anchor,
  type FidelityReport,
  type FontNeed,
  type Frame,
  type FromWorker,
  type HighlightItem,
  type Link,
  type MenuRequest,
  type Opened,
  type OpenProgress,
  type OutlineEntry,
  type Rect,
  type ScrollBlock,
  type ToWorker,
  type View,
  type ZoomKind,
} from "./protocol.js";
import { mountShadow } from "./styles.js";
import { isText, TextShell } from "./text.js";
import { RECYCLE_MEMORY_BYTES } from "./transfer.js";
import {
  fillZoom,
  listenToBar,
  showZoom,
  toolbar,
  type Controls,
} from "./toolbar.js";

/** The worker's messages about the doc that it has open, which come only after the doc's
 * `opened` answer: the viewer draws none of them while it shows no doc, such as after a close
 * that came while the doc opened. */
const DOCUMENT_MESSAGES: ReadonlySet<FromWorker["kind"]> = new Set([
  "frame",
  "drawing",
  "print-copy",
  "pages-updated",
  "fidelity",
  "layout-needs",
]);

/** How long the viewer waits after its engine is ready, or after an open, before the font
 * source fetches ahead the fonts that most documents take. */
const WARM_AFTER_MS = 1000;

/** Whether the reader's browser asks pages to save data (the Save-Data setting). */
function savesData(): boolean {
  const connection = (
    navigator as Navigator & { connection?: { saveData?: boolean } }
  ).connection;
  return connection?.saveData === true;
}

/** The events of the element, each a `CustomEvent` with its detail. `menu` can be cancelled:
 * a listener that shows its own context menu calls `preventDefault`, and the browser's menu
 * then stays closed. */
export type ViewerEvents = {
  open: {
    pageCount: number;
    zoomSteps: number[];
    headings: number;
    complete?: boolean;
    /** Whether the document is empty: none of its pages draws anything. */
    empty: boolean;
  };
  pageschange: {
    pageCount: number;
    headings: number;
    complete: boolean;
    /** Whether the document is empty: none of its pages draws anything. */
    empty: boolean;
  };
  fidelitychange: FidelityReport | null;
  progress: OpenProgress;
  outlinechange: { open: boolean };
  pagechange: { page: number };
  viewchange: View;
  selectionchange: { selected: boolean };
  menu: MenuRequest;
  error: { message: string };
};

/**
 * `<f-office-viewer>`: a read-only viewer of DOCX files. Its engine and its state run in a
 * Web Worker, in one WebAssembly module, and the element only draws what the worker's frames
 * say. Its attributes are `target`, the ID of the Word whose pages it draws, `module`, the URL
 * of the module's JavaScript glue, `wasm`, the URL of its WebAssembly file when it is not the
 * glue's own, `dictionaries`, the URL of the word dictionaries' blob, by default next to the
 * glue, `fonts`, the URL of a font folder, and `chrome`, `full` for the element's own bar of the
 * file name, the page and the zoom, or `none` for a page that gives its own controls through
 * the element's calls and events; its property `fontSource` can replace the font folder, and
 * `outlineOpen` opens and closes the outline panel. `open(bytes, name)` opens a file, and `view` and `showView(view)` read and show
 * again what the reader sees of it. The element keeps no document of its own. The worker
 * fetches the dictionaries only for a document whose text needs them. A hyperlink shows its
 * tooltip, and Ctrl+click (Cmd+click on a Mac) follows it; a right-click on a page, Shift+F10
 * and the menu key send the event `menu`, for a context menu that calls `followLink`,
 * `copyText` and `selectAll`, and `selectionchange` says when text becomes selected or no
 * longer is. The keys of its commands come from the command table.
 */
const BaseElement: typeof HTMLElement =
  typeof HTMLElement === "undefined"
    ? (class {} as unknown as typeof HTMLElement)
    : HTMLElement;

export class FOfficeViewer extends BaseElement {
  /** Makes the worker; tests give one of their own. */
  static createWorker: () => WorkerLike = () =>
    new Worker(new URL("./worker.js", import.meta.url), { type: "module" });

  /** The clock of the zoom gestures; tests give one of their own. */
  static clock: Clock | undefined = undefined;

  /** The font source, by default the font folder of the `fonts` attribute. */
  fontSource: FontSource | null = null;

  readonly #controls: Controls = toolbar();
  readonly #outline = new OutlinePanel((open) => {
    this.#resize();
    this.#emit("outlinechange", { open });
  });
  readonly #scroller = document.createElement("div");
  readonly #pages: PageLayer;
  readonly #text: TextShell;
  readonly #channel = new WorkerChannel();
  readonly #progress = new OpenProgressTracker(true);
  #ready: Promise<unknown> | null = null;
  #engineReady = false;
  #opening = false;
  #pendingEngineProgress: OpenProgress | null = null;
  #opened: Opened | null = null;
  #fidelity: FidelityReport | null = null;
  #frame: Frame | null = null;
  #zoomKind: ZoomKind = "fixed";
  #shownView = "";
  #gesture: ZoomGesture | null = null;
  #observer: ResizeObserver | null = null;
  #programmaticScroll = false;
  #lastMemoryBytes = 0;
  #printCopiesStarted = false;
  #openSeq = 0;
  /** The open sequence number that the last close left, so that an open that ends after the
   * close knows whether any open came after it. */
  #closedSeq = 0;
  /** The open sequence number whose `needs` scan the viewer waits for. */
  #needsAsked = -1;
  /** The open sequence number whose `opened` answer the viewer waits for, which is the only
   * answer that it shows. */
  #openAsked = -1;
  /** Whether the worker may currently hold an open or in-flight document session. */
  #workerHasDoc = false;
  /** Cancels a scheduled font warm timer before it starts. */
  #warmTimer: (() => void) | null = null;
  /** Stops the font source's fetch ahead, which an open or a disconnect ends; null while none
   * runs. */
  #warmStop: AbortController | null = null;
  /** Stops the download of the document that an open reads, which a newer open, a close or a
   * disconnect ends; null while none runs. */
  #downloadStop: AbortController | null = null;
  readonly #onBeforePrint = (): void => {
    this.preparePrintCopies();
  };

  constructor() {
    super();
    const { root, area, body } = mountShadow(this, this.#scroller);
    this.#pages = new PageLayer(area);
    this.#text = new TextShell(
      root,
      [this.#scroller, area],
      this.#controls.search,
      {
        send: (m) => {
          this.#send(m);
        },
        menu: (detail) =>
          !this.dispatchEvent(
            new CustomEvent("menu", { detail, cancelable: true }),
          ),
        select: (selected) => {
          this.#emit("selectionchange", { selected });
        },
      },
      (this.constructor as typeof FOfficeViewer).clock ?? BROWSER_CLOCK,
    );
    body.append(
      this.#outline.aside,
      this.#scroller,
      this.#outline.toggle,
      this.#controls.search.bar,
      this.#controls.status,
      this.#text.mirror,
    );
    body.before(this.#controls.header);
    root.append(this.#pages.sheets.element);
    this.#listen();
  }

  connectedCallback(): void {
    this.#text.connect();
    this.#connectWorker();
    window.addEventListener("beforeprint", this.#onBeforePrint);
    if (typeof ResizeObserver !== "undefined") {
      this.#observer = new ResizeObserver(() => {
        this.#resize();
      });
      this.#observer.observe(this.#scroller);
    }
  }

  disconnectedCallback(): void {
    this.#stopWarm();
    this.#stopDownload();
    this.#openSeq += 1;
    this.#needsAsked = -1;
    this.#openAsked = -1;
    this.#workerHasDoc = false;
    this.#opening = false;
    this.#pendingEngineProgress = null;
    window.removeEventListener("beforeprint", this.#onBeforePrint);
    this.#clearDocumentState();
    this.#text.disconnect();
    this.#observer?.disconnect();
    this.#channel.disconnect();
  }

  #clearDocumentState(): void {
    const hadFidelity = this.#fidelity !== null;
    this.#opened = null;
    this.#fidelity = null;
    this.#frame = null;
    this.#zoomKind = "fixed";
    this.#shownView = "";
    this.#printCopiesStarted = false;
    this.#gesture?.stop();
    this.#gesture = null;
    this.#pages.clear(0);
    this.#text.reset();
    this.#controls.name.textContent = "";
    this.#controls.status.textContent = "";
    this.#controls.count.textContent = "";
    this.#controls.page.value = "";
    this.#controls.page.max = "";
    if (hadFidelity) {
      this.#emit("fidelitychange", null);
    }
  }

  #connectWorker(): void {
    const ctor = this.constructor as typeof FOfficeViewer;
    this.#engineReady = false;
    this.#pendingEngineProgress = null;
    this.#progress.reset(true);
    this.#channel.connect(ctor.createWorker(), (message) => {
      this.#receive(message);
    });
    this.#ready = this.#channel
      .ask("ready", {
        kind: "init",
        ...moduleUrls((name) => this.getAttribute(name), document.baseURI),
      })
      .then((answer) => {
        this.#pendingEngineProgress = null;
        if (this.#opening) {
          // The engine's own progress may have had no size; it is done now. This counts before
          // the engine is ready, as the progress drops the engine's steps after that.
          this.#recordProgress({
            stage: "engine",
            fraction: 1,
            pagesReady: 0,
            complete: false,
          });
        }
        this.#engineReady = true;
        this.#scheduleWarm();
        return answer;
      });
    this.#ready.catch(() => undefined);
  }

  #recycleWorker(): void {
    this.#clearDocumentState();
    this.#workerHasDoc = false;
    this.#channel.disconnect();
    this.#lastMemoryBytes = 0;
    this.#connectWorker();
  }

  /** The ID of the target whose pages the viewer draws, or the engine's base target. */
  get target(): string | null {
    return this.getAttribute("target");
  }
  set target(id: string | null) {
    if (id === null) this.removeAttribute("target");
    else this.setAttribute("target", id);
  }
  /** Whether the outline panel is open. */
  get outlineOpen(): boolean {
    return this.#outline.open;
  }
  set outlineOpen(open: boolean) {
    this.#outline.setOpen(open);
  }
  /** Gives the focus to the selection, or to the pages when nothing is selected. */
  override focus(): void {
    this.#text.focus();
  }
  /** Scrolls the pages as the key `key` does, such as Space or End, with Shift as `shift` says. */
  scrollByKey(key: string, shift: boolean): boolean {
    return this.#text.scrollByKey(key, shift);
  }
  /** The page that holds the viewport's middle, counted from 0. */
  get currentPage(): number {
    return this.#frame?.currentPage ?? 0;
  }
  /** Typed rendering fidelity summary for the open document, or `null` before layout completes. */
  get fidelity(): FidelityReport | null {
    return this.#fidelity;
  }
  /** What the reader sees of the open document, or null before its first frame. */
  get view(): View | null {
    const f = this.#frame;
    return f && { zoom: this.#zoomKind, factor: f.zoom, place: f.place };
  }
  /** Shows a view of the open document, as `view` gave it: its zoom, then its place. */
  showView(view: View): void {
    this.setZoom(view.zoom, view.factor);
    if (view.place) this.#send({ kind: "place", ...view.place });
  }

  /**
   * Opens a DOCX file from bytes, a `Blob`/`File` (sliced lazily in the worker without copying
   * the whole archive into WASM linear memory), or a download, whose bytes the viewer counts in
   * the open's progress as they come while the engine starts. Shows `name` at once. Resolves with
   * the page count.
   */
  async open(
    source: ArrayBuffer | Uint8Array | Blob | DocsDownload,
    name: string,
  ): Promise<number> {
    const seq = ++this.#openSeq;
    this.#stopWarm();
    this.#stopDownload();
    try {
      if (this.#lastMemoryBytes > RECYCLE_MEMORY_BYTES) {
        this.#recycleWorker();
      }
      this.#opening = true;
      this.#beginProgress(isDownload(source));
      this.#controls.name.textContent = name;
      const bytes = isDownload(source)
        ? await this.#download(source, seq)
        : source;
      await this.#ready;
      if (seq !== this.#openSeq) {
        throw this.#replaced();
      }
      this.#controls.status.textContent = "Opening…";
      const docx: ArrayBuffer | Blob =
        bytes instanceof Blob
          ? bytes
          : bytes instanceof Uint8Array
            ? bytes.slice().buffer
            : bytes.slice(0);
      const transfer: Transferable[] =
        docx instanceof ArrayBuffer ? [docx] : [];
      this.#needsAsked = seq;
      const needs = await this.#channel.ask(
        "needs",
        { kind: "needs", docx, target: this.target },
        transfer,
      );
      if (seq !== this.#openSeq) {
        throw this.#replaced();
      }
      const fonts = await this.#fonts(
        needs.kind === "needs" ? needs.needs : [],
        seq,
      );
      if (seq !== this.#openSeq) {
        throw this.#replaced();
      }
      await this.#moreFonts(fonts, seq);
      if (seq !== this.#openSeq) {
        throw this.#replaced();
      }
      this.#openAsked = seq;
      this.#workerHasDoc = true;
      const opened = await this.#channel.ask(
        "opened",
        { kind: "open", fonts: [] },
        [],
      );
      if (seq !== this.#openSeq) {
        // A close came while this doc opened, and no open after it: the worker lets the doc go.
        // A newer open replaces it in the worker by itself.
        if (this.#closedSeq === this.#openSeq) {
          this.#closeInWorker().catch(() => undefined);
        }
        throw this.#replaced();
      }
      this.#controls.status.textContent = "";
      if (opened.kind === "opened") {
        this.#lastMemoryBytes = opened.memoryBytes ?? this.#lastMemoryBytes;
        this.#scheduleWarm();
        return opened.pageCount;
      }
      return 0;
    } catch (error) {
      if (seq === this.#openSeq) {
        const shouldCloseWorker = this.#opened !== null || this.#workerHasDoc;
        this.#clearDocumentState();
        if (shouldCloseWorker) {
          this.#closeInWorker().catch(() => undefined);
        }
        this.#fail(reason(error));
      }
      throw error;
    }
  }

  /** The error of an open that a close or a newer open replaced, in the words of the channel's
   * own error for the asks that either replaces. */
  #replaced(): Error {
    return new Error(
      this.#closedSeq === this.#openSeq
        ? "the document was closed"
        : "a newer file was opened",
    );
  }

  /** Closes the open document. The worker keeps its engine for the next document, and is
   * replaced only when the engine's memory went over 128 MiB. */
  async close(): Promise<void> {
    this.#stopDownload();
    this.#openSeq += 1;
    this.#closedSeq = this.#openSeq;
    this.#needsAsked = -1;
    this.#openAsked = -1;
    this.#opening = false;
    this.#pendingEngineProgress = null;
    const shouldCloseWorker = this.#opened !== null || this.#workerHasDoc;
    this.#clearDocumentState();
    if (!shouldCloseWorker) return;
    await this.#closeInWorker();
  }

  /** Lets the font source fetch ahead the fonts that most documents take, a moment after the
   * engine is ready or an open ended, while no open runs and the browser does not ask to save
   * data. */
  #scheduleWarm(): void {
    this.#warmTimer?.();
    const clock =
      (this.constructor as typeof FOfficeViewer).clock ?? BROWSER_CLOCK;
    this.#warmTimer = clock.after(WARM_AFTER_MS, () => {
      this.#warmTimer = null;
      const source = this.fontSource;
      if (!source?.warm || this.#warmStop || this.#opening) return;
      if (!this.isConnected || savesData()) return;
      const stop = new AbortController();
      this.#warmStop = stop;
      source
        .warm(stop.signal)
        .catch(() => undefined)
        .finally(() => {
          if (this.#warmStop === stop) this.#warmStop = null;
        });
    });
  }

  #stopWarm(): void {
    this.#warmTimer?.();
    this.#warmTimer = null;
    this.#warmStop?.abort();
    this.#warmStop = null;
  }

  /**
   * Starts the progress of an open: from its scan when the engine is ready, else from the
   * engine's progress so far, with the document's download beside the engine's start when the
   * document comes as a download.
   */
  #beginProgress(download: boolean): void {
    if (this.#engineReady) {
      this.#progress.reset(false);
    }
    this.#progress.begin(download);
    const pending = this.#pendingEngineProgress;
    this.#pendingEngineProgress = null;
    if (!this.#engineReady && pending !== null) {
      this.#emit("progress", this.#progress.update(pending));
    }
  }

  /**
   * Reads the document of `download`, with its bytes in the open's progress, until it ends or a
   * newer open, a close or a disconnect stops it.
   */
  async #download(download: DocsDownload, seq: number): Promise<Blob> {
    const stop = new AbortController();
    this.#downloadStop = stop;
    this.#controls.status.textContent = "Downloading…";
    try {
      return await readDownload(
        download,
        (snapshot) => {
          if (seq === this.#openSeq) this.#recordProgress(snapshot);
        },
        stop.signal,
      );
    } finally {
      if (this.#downloadStop === stop) this.#downloadStop = null;
    }
  }

  #stopDownload(): void {
    this.#downloadStop?.abort();
    this.#downloadStop = null;
  }

  /** Closes the doc in the worker, which keeps its engine for the next doc, and makes a new
   * worker only when the engine's memory went over the limit. */
  async #closeInWorker(): Promise<void> {
    const seq = this.#openSeq;
    this.#workerHasDoc = false;
    const closed = await this.#channel.ask("closed", { kind: "close" });
    if (closed.kind === "closed" && closed.memoryBytes > RECYCLE_MEMORY_BYTES) {
      if (seq === this.#openSeq) {
        this.#recycleWorker();
      } else {
        // A newer open started while `close` was in flight; defer recycle until next open/close.
        this.#lastMemoryBytes = closed.memoryBytes;
      }
    }
  }

  /** Starts background PNG print-copy generation on demand (for browser `Ctrl+P`). */
  preparePrintCopies(): void {
    if (!this.#opened || this.#printCopiesStarted) return;
    this.#printCopiesStarted = true;
    this.#send({
      kind: "print-copies",
      pages: this.#opened.pageCount,
      limit: printCopyLimit(this.clientWidth),
    });
  }

  async #askStatus<K extends "pdf" | "text" | "markdown">(
    kind: K,
    label: string,
  ): Promise<Extract<FromWorker, { kind: K }>> {
    this.#controls.status.textContent = label;
    try {
      const answer = await this.#channel.ask(kind, { kind });
      this.#controls.status.textContent = "";
      return answer as Extract<FromWorker, { kind: K }>;
    } catch (error) {
      this.#fail(reason(error));
      throw error;
    }
  }

  /**
   * Writes the open document's pages as F-Office's PDF, each page one PDF page of the same size
   * with the fonts that the viewer draws with, for printing. Resolves with the file's bytes.
   */
  async pdf(): Promise<ArrayBuffer> {
    const answer = await this.#askStatus("pdf", "Preparing the pages…");
    return answer.kind === "pdf" ? answer.bytes : new ArrayBuffer(0);
  }

  /** Exports the open document's body text as UTF-8 plain text. */
  async text(): Promise<string> {
    const answer = await this.#askStatus("text", "Exporting plain text…");
    return answer.kind === "text" ? answer.text : "";
  }

  /** Exports the open document's body text as UTF-8 Markdown. */
  async markdown(): Promise<string> {
    const answer = await this.#askStatus("markdown", "Exporting Markdown…");
    return answer.kind === "markdown" ? answer.markdown : "";
  }

  /**
   * Makes a new blank document named `name` with the engine's `new` tool in the viewer's worker,
   * and resolves with its bytes. The open document stays open; open the bytes to show the new
   * one. Rejects when the viewer's module has no tools.
   */
  async newDocument(name: string): Promise<ArrayBuffer> {
    await this.#ready;
    const answer = await this.#channel.ask("new", { kind: "new", name });
    if (answer.kind !== "new") {
      throw new Error("the viewer made no document");
    }
    return answer.bytes;
  }

  /** Switches the markup display mode in the active worker, preserving scroll position. */
  async setMarkupMode(mode: MarkupMode): Promise<void> {
    if (!this.#opened) {
      this.#channel.post({ kind: "markup-mode", mode });
      return;
    }
    await this.#channel.ask("markup-mode", { kind: "markup-mode", mode });
  }

  /** Returns tracked revisions of the open document with visible page boxes in points. */
  async revisions(): Promise<Revision[]> {
    if (!this.#opened) return [];
    const answer = await this.#channel.ask("revisions", { kind: "revisions" });
    return answer.kind === "revisions" ? answer.revisions : [];
  }

  /** Returns threaded comments of the open document with resolved state and anchor boxes. */
  async comments(): Promise<CommentInfo[]> {
    if (!this.#opened) return [];
    const answer = await this.#channel.ask("comments", { kind: "comments" });
    return answer.kind === "comments" ? answer.comments : [];
  }

  /** Scrolls to a page, counted from 0. */
  goToPage(index: number): void {
    this.#send({ kind: "page", index });
  }

  /** Scrolls to `page`, optionally focusing a point-space `rect` using `block` placement. */
  scrollToPageRect(
    page: number,
    rect?: Rect,
    block: ScrollBlock = "center",
  ): void {
    this.#send(
      rect
        ? { kind: "scroll-rect", page, rect, block }
        : { kind: "scroll-rect", page, block },
    );
  }

  /** Sets lazy per-page highlight overlays rendered by `f-office-docs`. */
  setHighlights(items: readonly HighlightItem[]): void {
    this.#send({ kind: "highlights", items });
  }

  /** Clears all custom highlights, or only those matching `kind`. */
  clearHighlights(kind?: string): void {
    this.#send(
      kind
        ? { kind: "clear-highlights", highlightKind: kind }
        : { kind: "clear-highlights" },
    );
  }

  /** Follows a hyperlink that a `menu` event gave: to its bookmark, with the focus on the
   * pages, or to its web or mail address in a new tab. */
  followLink(link: Link): void {
    this.#text.followLink(link);
  }

  /** Writes `text`, or the selected text when it is null, to the clipboard. */
  copyText(text: string | null): void {
    this.#text.copyText(text);
  }

  /** Selects the whole story of the last press. */
  selectAll(): void {
    this.#text.selectAll();
  }

  /** Opens the search bar with the focus in its field. */
  find(): void {
    this.#text.openSearch();
  }

  /** Sets the zoom, around the anchor or the viewport's middle. */
  setZoom(zoom: ZoomKind, factor = 1, anchor: Anchor | null = null): void {
    this.#gesture?.stop();
    this.#zoomKind = zoom;
    this.#send({ kind: "zoom", zoom, factor, anchor });
  }

  /** Zooms one step in or out, around the anchor or the viewport's middle. */
  zoomStep(inward: boolean, anchor: Anchor | null = null): void {
    this.#gesture?.stop();
    this.#zoomKind = "fixed";
    this.#send({ kind: "step", inward, anchor });
  }

  /** The font source: the element's `fontSource`, or the font folder of its `fonts`. */
  #source(): FontSource {
    return (
      this.fontSource ??
      fontFolder(
        new URL(this.getAttribute("fonts") ?? "fonts/", document.baseURI),
      )
    );
  }

  #fonts(needs: readonly FontNeed[], seq: number): Promise<ArrayBuffer[]> {
    this.#recordProgress({
      stage: "fonts",
      loaded: 0,
      ...(needs.length > 0 ? { total: needs.length } : {}),
      fraction: needs.length === 0 ? 1 : 0,
      pagesReady: 0,
      complete: false,
    });
    if (needs.length === 0) {
      return Promise.resolve([]);
    }
    const source = this.#source();
    return source(needs, (loaded, total) => {
      if (seq !== this.#openSeq) return;
      this.#recordProgress({
        stage: "fonts",
        loaded,
        total,
        fraction: total > 0 ? Math.min(1, loaded / total) : 1,
        pagesReady: 0,
        complete: false,
      });
    });
  }

  /**
   * Gives the worker the font files of the doc that opens next, and fetches the fonts that the
   * worker's scan with them names, before the open: the fonts in which the layout looks for a
   * character that the doc's faces lack, which only a scan with those faces finds, so that the
   * first layout has them and page 1 draws once. The fetch adds no progress of its own, so the
   * progress does not go back. A file that a round brings can lack a character too, and the
   * layout then looks in the next family of its list, so the rounds go on while the worker
   * names faces and the source brings files. The worker names each face of a doc once, so a
   * list that takes one family a round ends before the open, and a face that the source's file
   * does not give ends the rounds. When a fetch fails, the doc opens without its files, and the
   * late faces of its layout can still bring them.
   */
  async #moreFonts(fonts: ArrayBuffer[], seq: number): Promise<void> {
    let files = fonts;
    for (;;) {
      const more = await this.#channel.ask(
        "needs",
        { kind: "fonts", fonts: files },
        files,
      );
      if (seq !== this.#openSeq || more.kind !== "needs") return;
      if (more.needs.length === 0) return;
      files = await this.#source()(more.needs).catch(() => []);
      if (seq !== this.#openSeq || files.length === 0) return;
    }
  }

  /** Fetches from the font source the faces that the open doc's layout lacked, without a
   * progress of their own, and gives them to the worker, which lays the doc out again once when
   * one of them adds a face. When the fetch fails, the pages keep the faces that they have. */
  #lateFaces(layout: number, needs: readonly FontNeed[]): void {
    const seq = this.#openSeq;
    this.#source()(needs)
      .then((fonts) => {
        if (seq !== this.#openSeq || !this.#opened || fonts.length === 0)
          return;
        this.#channel.post({ kind: "add-fonts", layout, fonts }, fonts);
      })
      .catch(() => undefined);
  }

  #send(message: ToWorker): void {
    if (!this.#opened) return;
    if (!PASSIVE_MESSAGES.has(message.kind)) this.#programmaticScroll = true;
    this.#channel.post(message);
  }

  #receive(message: FromWorker): void {
    if (isText(message)) {
      this.#text.receive(message);
      return;
    }
    if (isAnswer(message)) {
      // The doc shows in the same task as its answer, before the worker's next message; the
      // answer of an open that a close or a newer open replaced shows nothing.
      if (message.kind === "opened" && this.#openAsked === this.#openSeq) {
        this.#open(message);
      }
      this.#channel.answer(message);
      return;
    }
    if (
      DOCUMENT_MESSAGES.has(message.kind) &&
      (!this.#opened || this.#openAsked !== this.#openSeq)
    ) {
      return;
    }
    switch (message.kind) {
      case "frame":
        this.#show(message.frame);
        return;
      case "drawing":
        this.#pages.draw(message);
        return;
      case "print-copy":
        this.#pages.sheets.take(message);
        return;
      case "progress":
        this.#recordProgress(message.progress);
        return;
      case "pages-updated":
        this.#pagesUpdated(
          message.pageCount,
          message.outline,
          message.invalidatedPages,
          message.complete,
          message.empty,
          message.fidelity ?? null,
        );
        return;
      case "fidelity":
        this.#setFidelity(message.fidelity);
        return;
      case "layout-needs":
        this.#lateFaces(message.layout, message.needs);
        return;
      case "error":
        this.#error(message.message, message.reqId);
    }
  }

  #open(opened: Opened): void {
    this.#opened = opened;
    this.#frame = null;
    this.#zoomKind = "fixed";
    this.#shownView = "";
    this.#gesture?.stop();
    this.#gesture = createZoomGesture(
      opened,
      this.#scroller,
      (s, o) => {
        this.#pages.stretch(s, o);
      },
      (factor, anchor) => {
        this.#zoomKind = "fixed";
        this.#send({ kind: "gesture", factor, anchor });
      },
      () => {
        this.#send({ kind: "gesture-end" });
      },
      (this.constructor as typeof FOfficeViewer).clock,
    );
    this.#pages.clear(opened.pageCount);
    this.#pages.setEmpty(opened.empty);
    this.#printCopiesStarted = false;
    if (this.getAttribute("print-copies") === "eager") {
      this.preparePrintCopies();
    }
    this.#text.reset();
    fillZoom(this.#controls.zoom, opened.zoomSteps);
    const complete = opened.complete ?? true;
    this.#controls.count.textContent = complete
      ? String(opened.pageCount)
      : `${String(opened.pageCount)}…`;
    this.#controls.page.max = String(opened.pageCount);
    this.#controls.page.value = opened.pageCount > 0 ? "1" : "";
    const outlined = this.#outline.open;
    this.#outline.fill(opened.outline, this.clientWidth, (index) => {
      this.#send({ kind: "heading", index });
    });
    if (this.#outline.open === outlined) {
      // A change of the outline resized the pages already.
      this.#resize();
    }
    this.onOpened();
    const initialFidelity = opened.fidelity ?? null;
    if (initialFidelity !== null || this.#fidelity !== null) {
      this.#setFidelity(initialFidelity);
    }
    this.#emit("open", {
      pageCount: opened.pageCount,
      zoomSteps: opened.zoomSteps,
      headings: opened.outline.length,
      complete,
      empty: opened.empty,
    });
  }

  #setFidelity(fidelity: FidelityReport | null): void {
    this.#fidelity = fidelity;
    this.#emit("fidelitychange", fidelity);
  }

  #pagesUpdated(
    pageCount: number,
    outline: readonly OutlineEntry[],
    invalidatedPages: readonly number[],
    complete: boolean,
    empty: boolean,
    fidelity: FidelityReport | null,
  ): void {
    if (!this.#opened) return;
    this.#opened = {
      ...this.#opened,
      pageCount,
      outline: [...outline],
      complete,
      empty,
    };
    this.#controls.count.textContent = complete
      ? String(pageCount)
      : `${String(pageCount)}…`;
    this.#controls.page.max = String(pageCount);
    this.#pages.sheets.resize(pageCount);
    this.#pages.setEmpty(empty);
    if (invalidatedPages.length > 0) {
      this.#pages.invalidate(invalidatedPages);
    }
    this.#outline.update(outline, this.clientWidth, (index) => {
      this.#send({ kind: "heading", index });
    });
    if (fidelity !== null) {
      this.#setFidelity(fidelity);
    }
    this.#emit("pageschange", {
      pageCount,
      headings: outline.length,
      complete,
      empty,
    });
  }

  /** Subclass hook called right after a document opens and resizes, before `"open"` fires. */
  protected onOpened(): void {
    // Subclasses such as FOfficeDocsElement apply declarative defaults (e.g. `zoom`) here.
  }

  #show(frame: Frame): void {
    const page = frame.currentPage;
    if (!this.#opened || page < 0 || page >= this.#opened.pageCount) {
      return;
    }
    const prev = this.#frame;
    const moved = prev?.currentPage !== page;
    if (prev?.currentHeading !== frame.currentHeading) {
      this.#outline.mark(frame.currentHeading);
    }
    this.#frame = frame;
    this.#pages.show(frame);
    this.#text.shown(frame);
    const applied = this.#programmaticScroll || prev?.zoom !== frame.zoom;
    this.#programmaticScroll = false;
    syncScroll(this.#scroller, frame.scroll, applied);
    this.#gesture?.shown(frame.zoom);
    showZoom(this.#controls.zoom, this.#zoomKind, frame.zoom);
    if (moved) {
      this.#controls.page.value = String(page + 1);
      this.#emit("pagechange", { page });
    }
    this.#viewChanged();
  }

  #viewChanged(): void {
    const view = this.view;
    const shown = JSON.stringify(view);
    if (view && shown !== this.#shownView) {
      this.#shownView = shown;
      this.#emit("viewchange", view);
    }
  }

  #resize(): void {
    const ratio = window.devicePixelRatio || 1;
    const { clientWidth: width, clientHeight: height } = this.#scroller;
    this.#send({ kind: "resize", width, height, ratio });
  }

  #error(message: string, reqId?: number): void {
    if (!this.#channel.reject(message, reqId)) this.#fail(message);
  }

  #recordProgress(raw: OpenProgress): void {
    if (raw.stage === "engine") {
      if (this.#engineReady) return;
      if (!this.#opening) {
        // The engine's progress before an open shows when an open begins.
        this.#pendingEngineProgress = raw;
        return;
      }
    } else {
      if (!this.#opening) return;
      if (raw.stage === "scan" && this.#needsAsked !== this.#openSeq) return;
      if (
        (raw.stage === "layout" || raw.stage === "render") &&
        this.#openAsked !== this.#openSeq
      ) {
        return;
      }
    }
    const progress = this.#progress.update(raw);
    if (progress.complete) {
      this.#opening = false;
    }
    this.#emit("progress", progress);
  }

  #fail(message: string): void {
    this.#opening = false;
    this.#pendingEngineProgress = null;
    this.#controls.status.textContent = message;
    this.#emit("error", { message });
  }

  #emit<K extends keyof ViewerEvents>(kind: K, detail: ViewerEvents[K]): void {
    this.dispatchEvent(new CustomEvent(kind, { detail }));
  }

  #listen(): void {
    const schedule = (run: () => void) => {
      ((this.constructor as typeof FOfficeViewer).clock ?? BROWSER_CLOCK).frame(
        run,
      );
    };
    listenToScroll(this.#scroller, schedule, (left, top) => {
      this.#send({ kind: "scroll", left, top });
    });
    listenToBar(this.#controls, this);
    this.addEventListener("keydown", (event) => {
      this.#key(event);
    });
    listenToZoomGestures(this.#scroller, () => this.#gesture);
  }

  #key(event: KeyboardEvent): void {
    const commands: ElementCommands = {
      zoomStep: (inward) => {
        this.zoomStep(inward);
      },
      actualSize: () => {
        this.setZoom("fixed", 1);
      },
      pageMenu: () => this.#text.menuAtCaret(),
    };
    if (this.#text.key(event) || takeKey(event, commands))
      event.preventDefault();
  }
}

const PASSIVE_MESSAGES = new Set<ToWorker["kind"]>(["scroll", "hover", "read"]);

/** Defines `<f-office-viewer>` once. */
export function defineViewer(): void {
  if (
    typeof customElements !== "undefined" &&
    !customElements.get("f-office-viewer")
  ) {
    customElements.define("f-office-viewer", FOfficeViewer);
  }
}
