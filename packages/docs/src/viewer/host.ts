import type { MarkupMode } from "@f-office/core";
import {
  fidelityReportSchema,
  fontNeedsSchema,
  frameSchema,
  layoutStepSchema,
  openedSchema,
  reason,
  type FidelityReport,
  type FontNeed,
  type Frame,
  type FromWorker,
  type LayoutStep,
  type ToWorker,
} from "./protocol.js";

function readSessionFidelity(session: Session): FidelityReport | null {
  if (typeof session.fidelity !== "function") {
    return null;
  }
  try {
    return fidelityReportSchema.parse(JSON.parse(session.fidelity()));
  } catch {
    return null;
  }
}
import { CopyQueue } from "./print-copies.js";
import {
  VIEW_CALLS,
  type Reply,
  type Session,
  type ViewMessage,
} from "./session-calls.js";
import { blobReader, encodeDrawing, type ReadAt } from "./transfer.js";

/** Serializes an optional target ID into the JSON `OpenOptions` contract shared with `@f-office/core`. */
function sessionOptionsJson(target: string | null): string | null {
  return target !== null ? JSON.stringify({ target }) : null;
}

/** The loaded WebAssembly module. */
export type Engine = {
  fontsNeeded: (docx: Uint8Array, optionsJson?: string | null) => string;
  fontsNeededSource?: (
    byteLength: number,
    readAt: ReadAt,
    optionsJson?: string | null,
  ) => string;
  memoryBytes?: () => number;
  progressiveDraft?: boolean;
  stagedOpen?: boolean;
  session: () => Session;
  /** The bytes of a new blank document named `name`, from the engine's `new` tool; a module
   * without the engine's tools has none. */
  newDocx?: (name: string) => Promise<ArrayBuffer>;
};

/** Posts a message to the element, with the buffers or bitmaps that it hands over. */
export type Post = (message: FromWorker, transfer?: Transferable[]) => void;

/** Loads the module from the URL of its glue, with the URL of its WebAssembly file when it is
 * not the glue's own. */
export type Load = (module: string, wasm: string | null) => Promise<Engine>;

/** Fetches the bytes at a URL. */
export type Fetch = (url: string) => Promise<ArrayBuffer>;

/** Fetches with the browser's `fetch`, which keeps the data in its HTTP cache. */
export const BROWSER_FETCH: Fetch = async (url) => {
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`${url}: ${String(response.status)}`);
  }
  return response.arrayBuffer();
};

/** The word dictionaries: not asked for, being fetched, held, or failed to load. */
type Dictionaries =
  | { readonly state: "none" | "fetching" | "failed" }
  | { readonly state: "held"; readonly blob: Uint8Array };

const NOT_LOADED = "the WebAssembly module is not loaded";
const NO_DICTIONARIES: Dictionaries = { state: "none" };
const NOT_OPEN = "no document is open";

/** Why a module without the engine's tools makes no new document. */
const NO_NEW = "this module cannot make a new document";
/** Body blocks processed per background layout slice (~5-10 ms on typical docs). */
const LAYOUT_CHUNK_BLOCKS = 24;

/**
 * The worker's side of the viewer: it runs the messages of the element one after the other on
 * the session of the WebAssembly module, posts a frame after each, and then draws the pages
 * that the frames asked for, one at a time, so that a new message can come between two pages.
 * The core asks for each drawing once, so the host keeps the asks in a queue: a new ask of a
 * page replaces the older one, and the asks of pages that a frame no longer shows go, after
 * which the core forgets them and asks again when it shows them. A zoom gesture empties the
 * queue, as the core forgets its asks then. When a frame says that the document's text needs
 * the word dictionaries, the host fetches their blob once, outside the queue, gives it to the
 * session in the queue, and keeps it for the documents that open later.
 */
export class Host {
  readonly #load: Load;
  readonly #post: Post;
  readonly #later: (run: () => void) => void;
  readonly #fetch: Fetch;
  #dictionariesUrl = "";
  #dictionaries = NO_DICTIONARIES;
  #queue: Promise<void> = Promise.resolve();
  #engine: Engine | null = null;
  #session: Session | null = null;
  #stagedSession: Session | null = null;
  #sessionId = 0;
  #docx: Uint8Array | Blob | null = null;
  #target: string | null = null;
  #markupMode: MarkupMode = "no-markup";
  #drawingSession: number | null = null;
  #layoutPending = false;
  #pageCount = 0;
  #copying = false;
  #gesturing = false;
  #copyIdleTimer: ReturnType<typeof setTimeout> | null = null;
  #asked: Frame["draw"] = [];
  readonly #failed = new Set<string>();
  /** The layouts of documents that the host began, which the asks for late faces name. */
  #layouts = 0;
  /** The faces that the element was asked for, for the document that opens or is open, each
   * once. */
  readonly #askedFaces = new Set<string>();
  /** The font files of the document that opens next, which the host adds at its open when it
   * has no staged session to add them to before. */
  #heldFonts: ArrayBuffer[] = [];
  /** The font files of the document that opens next that were no font. */
  #fontsSkipped = 0;
  readonly #copies: CopyQueue;
  readonly #copyIdleMs: number;
  readonly #useImageBitmap: boolean;

  constructor(
    load: Load,
    post: Post,
    later: (run: () => void) => void = (run) => setTimeout(run, 0),
    fetchData: Fetch = BROWSER_FETCH,
    copies = new CopyQueue(),
    copyIdleMs = 0,
    useImageBitmap = false,
  ) {
    this.#load = load;
    this.#post = post;
    this.#later = later;
    this.#fetch = fetchData;
    this.#copies = copies;
    this.#copyIdleMs = copyIdleMs;
    this.#useImageBitmap = useImageBitmap;
  }

  /** Runs a message after the ones before it, and resolves when it ran. */
  handle(message: ToWorker): Promise<void> {
    const reqId = "reqId" in message ? message.reqId : undefined;
    return this.#run(() => this.#apply(message, reqId), reqId);
  }

  /** Runs `work` after the work before it, and posts the error that it throws. */
  #run(work: () => Promise<void> | void, reqId?: number): Promise<void> {
    this.#queue = this.#queue.then(async () => {
      try {
        await work();
      } catch (error: unknown) {
        this.#post({
          kind: "error",
          message: reason(error),
          ...(reqId !== undefined ? { reqId } : {}),
        });
      }
    });
    return this.#queue;
  }

  async #apply(message: ToWorker, reqId?: number): Promise<void> {
    if (message.kind === "init") {
      this.#dictionariesUrl = message.dictionaries;
      this.#engine = await this.#load(message.module, message.wasm);
      this.#post({
        kind: "ready",
        ...(reqId !== undefined ? { reqId } : {}),
      });
    } else if (message.kind === "needs") {
      await this.#needs(message.docx, message.target, reqId);
    } else if (message.kind === "fonts") {
      this.#moreNeeds(message.fonts, reqId);
    } else if (message.kind === "open") {
      await this.#open(message.fonts, reqId);
      this.#update();
      this.#askLateFaces();
    } else if (message.kind === "add-fonts") {
      this.#addFonts(message.layout, message.fonts);
    } else if (message.kind === "close") {
      this.#close(reqId);
    } else if (message.kind === "new") {
      await this.#newDocument(message.name, reqId);
    } else if (message.kind === "markup-mode") {
      this.#markupMode = message.mode;
      if (!this.#session) {
        this.#post({
          kind: "markup-mode",
          mode: message.mode,
          ...(reqId !== undefined ? { reqId } : {}),
        });
        return;
      }
      this.#failed.clear();
      this.#asked = [];
      const reply = this.#view(message);
      if (reply?.post) {
        const post =
          reqId !== undefined && isExportKind(reply.post.kind)
            ? { ...reply.post, reqId }
            : reply.post;
        this.#post(post, reply.transfer);
      }
      this.#update();
      this.#askLateFaces();
    } else {
      if (!this.#session) {
        if (isExportKind(message.kind)) {
          throw new Error(NOT_OPEN);
        }
        return;
      }
      const reply = this.#view(message);
      if (reply?.post) {
        const post =
          reqId !== undefined && isExportKind(reply.post.kind)
            ? { ...reply.post, reqId }
            : reply.post;
        this.#post(post, reply.transfer);
      }
      if (reply?.frame !== false) {
        this.#update();
      }
    }
  }

  /** Makes a new blank document named `name` with the engine's `new` tool, and posts its bytes.
   * The open document, if any, stays open. */
  async #newDocument(name: string, reqId?: number): Promise<void> {
    if (!this.#engine) {
      throw new Error(NOT_LOADED);
    }
    if (!this.#engine.newDocx) {
      throw new Error(NO_NEW);
    }
    const bytes = await this.#engine.newDocx(name);
    this.#post(
      { kind: "new", bytes, ...(reqId !== undefined ? { reqId } : {}) },
      [bytes],
    );
  }

  async #needs(
    docx: ArrayBuffer | Blob,
    target: string | null,
    reqId?: number,
  ): Promise<void> {
    if (!this.#engine) {
      throw new Error(NOT_LOADED);
    }
    this.#post({
      kind: "progress",
      progress: { stage: "scan", fraction: null, pagesReady: 0, complete: false },
    });
    this.#target = target;
    this.#stagedSession?.free?.();
    this.#stagedSession = null;
    const rawNeeds = await this.#stageOrScan(docx, target);
    const needs = fontNeedsSchema.parse(JSON.parse(rawNeeds));
    this.#askedFaces.clear();
    this.#asksFor(needs);
    this.#heldFonts = [];
    this.#fontsSkipped = 0;
    this.#post({
      kind: "needs",
      needs,
      ...(reqId !== undefined ? { reqId } : {}),
    });
  }

  async #stageOrScan(
    docx: ArrayBuffer | Blob,
    target: string | null,
  ): Promise<string> {
    const engine = this.#engine!;
    const optionsJson = sessionOptionsJson(target);
    if (engine.stagedOpen) {
      const candidate = engine.session();
      try {
        if (docx instanceof Blob) {
          const reader = candidate.stageSource ? blobReader(docx) : null;
          if (reader && candidate.stageSource) {
            this.#docx = docx;
            const raw = candidate.stageSource(docx.size, reader, optionsJson);
            this.#stagedSession = candidate;
            return raw;
          }
          if (candidate.stageDocx) {
            const bytes = new Uint8Array(await docx.arrayBuffer());
            this.#docx = bytes;
            const raw = candidate.stageDocx(bytes, optionsJson);
            this.#stagedSession = candidate;
            return raw;
          }
        } else if (candidate.stageDocx) {
          const bytes = new Uint8Array(docx);
          this.#docx = bytes;
          const raw = candidate.stageDocx(bytes, optionsJson);
          this.#stagedSession = candidate;
          return raw;
        }
        candidate.free?.();
      } catch (err) {
        candidate.free?.();
        throw err;
      }
    }
    if (docx instanceof Blob) {
      const reader = engine.fontsNeededSource ? blobReader(docx) : null;
      if (reader && engine.fontsNeededSource) {
        this.#docx = docx;
        return engine.fontsNeededSource(docx.size, reader, optionsJson);
      }
      const bytes = new Uint8Array(await docx.arrayBuffer());
      this.#docx = bytes;
      return engine.fontsNeeded(bytes, optionsJson);
    }
    const bytes = new Uint8Array(docx);
    this.#docx = bytes;
    return engine.fontsNeeded(bytes, optionsJson);
  }

  #resetSession(): void {
    this.#sessionId += 1;
    this.#session?.free?.();
    this.#session = null;
    this.#drawingSession = null;
    this.#layoutPending = false;
    this.#pageCount = 0;
    this.#asked = [];
    this.#gesturing = false;
    this.#clearCopyTimer();
    this.#copies.stop();
    this.#failed.clear();
  }

  #close(reqId?: number): void {
    this.#stagedSession?.free?.();
    this.#stagedSession = null;
    this.#resetSession();
    this.#docx = null;
    this.#post({
      kind: "closed",
      memoryBytes: this.#engine?.memoryBytes?.() ?? 0,
      ...(reqId !== undefined ? { reqId } : {}),
    });
  }

  async #open(fonts: ArrayBuffer[], reqId?: number): Promise<void> {
    if (!this.#engine || !this.#docx) {
      throw new Error(NOT_LOADED);
    }
    this.#post({
      kind: "progress",
      progress: { stage: "layout", fraction: null, pagesReady: 0, complete: false },
    });
    this.#resetSession();
    this.#layouts += 1;
    const staged = this.#stagedSession;
    this.#stagedSession = null;
    const session = staged ?? this.#engine.session();
    if (this.#engine.progressiveDraft) {
      session.setProgressiveDraft?.(true);
    }
    if (this.#markupMode !== "no-markup") {
      session.setMarkupMode?.(this.#markupMode);
    }
    if (this.#dictionaries.state === "held") {
      session.addDictionaries(this.#dictionaries.blob);
    }
    let fontsSkipped = this.#fontsSkipped;
    for (const font of [...this.#heldFonts, ...fonts]) {
      try {
        session.addFont(new Uint8Array(font));
      } catch {
        fontsSkipped += 1;
      }
    }
    this.#heldFonts = [];
    const rawOpened =
      staged && session.beginOpenStaged
        ? session.beginOpenStaged()
        : await this.#openDocx(session, this.#docx, this.#target);
    const { fidelity: openedFidelity, ...openedRest } = openedSchema.parse(
      JSON.parse(rawOpened),
    );
    const fidelity =
      openedFidelity ??
      (openedRest.complete ? readSessionFidelity(session) : null);
    this.#session = session;
    this.#pageCount = openedRest.pageCount;
    this.#layoutPending =
      !openedRest.complete && typeof session.stepLayout === "function";
    const memoryBytes = this.#engine.memoryBytes?.();
    this.#post({
      kind: "opened",
      fontsSkipped,
      ...(reqId !== undefined ? { reqId } : {}),
      ...(memoryBytes !== undefined ? { memoryBytes } : {}),
      ...openedRest,
      ...(fidelity !== null ? { fidelity } : {}),
    });
    this.#post({
      kind: "progress",
      progress: {
        stage: openedRest.complete ? "render" : "layout",
        ...(openedRest.blocksDone !== undefined
          ? { loaded: openedRest.blocksDone }
          : {}),
        ...(openedRest.blocksTotal !== undefined
          ? { total: openedRest.blocksTotal }
          : {}),
        fraction: layoutFraction(
          openedRest.blocksDone,
          openedRest.blocksTotal,
          openedRest.complete,
        ),
        pagesReady: openedRest.pageCount,
        complete: openedRest.complete,
      },
    });
    if (this.#layoutPending) {
      this.#kick();
    }
  }

  async #openDocx(
    session: Session,
    docx: Uint8Array | Blob,
    target: string | null,
  ): Promise<string> {
    const optionsJson = sessionOptionsJson(target);
    if (docx instanceof Blob) {
      const reader = session.openSource ? blobReader(docx) : null;
      if (reader && session.openSource) {
        return session.openSource(docx.size, reader, optionsJson);
      }
      return session.open(new Uint8Array(await docx.arrayBuffer()), optionsJson);
    }
    return session.open(docx, optionsJson);
  }

  #view(message: ViewMessage): Reply {
    const session = this.#openSession();
    if (
      this.#layoutPending &&
      (message.kind === "pdf" ||
        message.kind === "text" ||
        message.kind === "markdown" ||
        message.kind === "print-copies" ||
        message.kind === "find" ||
        message.kind === "bookmark" ||
        (message.kind === "page" && message.index >= this.#pageCount))
    ) {
      this.#finishLayoutNow(session);
    }
    this.#trackCopyActivity(message);
    const call = VIEW_CALLS[message.kind] as (
      session: Session,
      message: ViewMessage,
    ) => Reply;
    return call(session, message);
  }

  #finishLayoutNow(session: Session): void {
    if (!this.#layoutPending || !session.finishLayout) return;
    const step = layoutStepSchema.parse(JSON.parse(session.finishLayout()));
    this.#layoutPending = !step.complete;
    this.#emitLayoutStep(step);
  }

  #emitLayoutStep(step: LayoutStep): void {
    const stepRest = this.#postPages(step);
    this.#askLateFaces();
    this.#post({
      kind: "progress",
      progress: {
        stage: stepRest.complete ? "render" : "layout",
        loaded: stepRest.blocksDone,
        total: stepRest.blocksTotal,
        fraction: layoutFraction(
          stepRest.blocksDone,
          stepRest.blocksTotal,
          stepRest.complete,
        ),
        pagesReady: stepRest.pageCount,
        complete: stepRest.complete,
      },
    });
  }

  /**
   * Takes the font files that the element fetched for the document that opens next: adds them
   * to its staged session, or holds them for its open, and answers with the faces that the
   * staged document still lacks with them, by a scan with the session's fonts, which no ask
   * named before: the fonts in which the layout looks for a character that a face lacks, which
   * the element fetches before the open, so that the first layout has them.
   */
  #moreNeeds(fonts: readonly ArrayBuffer[], reqId?: number): void {
    const session = this.#stagedSession;
    if (session) {
      for (const font of fonts) {
        try {
          session.addFont(new Uint8Array(font));
        } catch {
          this.#fontsSkipped += 1;
        }
      }
    } else {
      this.#heldFonts.push(...fonts);
    }
    const raw = session?.stagedFontNeeds?.();
    const needs = raw
      ? this.#asksFor(fontNeedsSchema.parse(JSON.parse(raw)))
      : [];
    this.#post({
      kind: "needs",
      needs,
      ...(reqId !== undefined ? { reqId } : {}),
    });
  }

  /** Posts the pages of a layout step, and returns the step without its fidelity. */
  #postPages(step: LayoutStep): Omit<LayoutStep, "fidelity"> {
    const { fidelity: stepFidelity, ...stepRest } = step;
    this.#pageCount = stepRest.pageCount;
    const fidelity =
      stepFidelity ??
      (stepRest.complete && this.#session
        ? readSessionFidelity(this.#session)
        : null);
    this.#post({
      kind: "pages-updated",
      ...stepRest,
      ...(fidelity !== null ? { fidelity } : {}),
    });
    return stepRest;
  }

  /** Keeps the faces of `needs` as asked, and returns those that were not asked before. */
  #asksFor(needs: readonly FontNeed[]): FontNeed[] {
    const fresh: FontNeed[] = [];
    for (const need of needs) {
      const faces = need.faces.filter((face) => {
        const asked = JSON.stringify([need.family, need.tried, face]);
        if (this.#askedFaces.has(asked)) return false;
        this.#askedFaces.add(asked);
        return true;
      });
      if (faces.length > 0) fresh.push({ ...need, faces });
    }
    return fresh;
  }

  /** Asks the element for the faces that the layout of the open document looked for and
   * lacked, of the pages laid out so far, which neither the scan nor an earlier ask named. */
  #askLateFaces(): void {
    const session = this.#session;
    if (!session?.fontNeeds || !session.relayout) return;
    const needs = this.#asksFor(
      fontNeedsSchema.parse(JSON.parse(session.fontNeeds())),
    );
    if (needs.length > 0) {
      this.#post({ kind: "layout-needs", layout: this.#layouts, needs });
    }
  }

  /** Adds the font files that the element fetched for the faces of `layout`, and lays the
   * open document out again once when one of them adds a face; a file that the session has, or
   * that is no font, adds none. */
  #addFonts(layout: number, fonts: readonly ArrayBuffer[]): void {
    const session = this.#session;
    if (!session?.relayout || layout !== this.#layouts) return;
    let added = 0;
    for (const font of fonts) {
      try {
        added += session.addFont(new Uint8Array(font));
      } catch {
        // A file that is no font adds no face, as at the open.
      }
    }
    if (added === 0) return;
    this.#failed.clear();
    this.#asked = [];
    const step = layoutStepSchema.parse(JSON.parse(session.relayout()));
    this.#layoutPending = false;
    this.#postPages(step);
    this.#update();
    this.#askLateFaces();
  }

  #trackCopyActivity(message: ViewMessage): void {
    if (message.kind === "gesture") {
      this.#asked = [];
      this.#gesturing = true;
      this.#deferCopies();
    } else if (message.kind === "gesture-end") {
      this.#gesturing = false;
      this.#deferCopies();
    } else if (
      message.kind === "scroll" ||
      message.kind === "zoom" ||
      message.kind === "step"
    ) {
      this.#deferCopies();
    } else if (message.kind === "print-copies") {
      this.#copies.start(message.pages, message.limit);
      this.#deferCopies();
      this.#kick();
    }
  }

  #deferCopies(): void {
    if (this.#copyIdleMs <= 0) {
      return;
    }
    this.#clearCopyTimer();
    this.#copyIdleTimer = setTimeout(() => {
      this.#copyIdleTimer = null;
      this.#kick();
    }, this.#copyIdleMs);
  }

  #clearCopyTimer(): void {
    if (this.#copyIdleTimer !== null) {
      clearTimeout(this.#copyIdleTimer);
      this.#copyIdleTimer = null;
    }
  }

  #openSession(): Session {
    if (!this.#session) {
      throw new Error(NOT_OPEN);
    }
    return this.#session;
  }

  /** Posts the frame, takes its asks, and starts drawing when one waits. */
  #update(): void {
    const session = this.#openSession();
    const frame = frameSchema.parse(JSON.parse(session.frame()));
    this.#post({ kind: "frame", frame });
    if (frame.needsDictionaries) {
      this.#fetchDictionaries();
    }
    const shown = new Set(frame.pages.map((page) => page.index));
    const asked = frame.draw.map((request) => request.page);
    const older = this.#asked.filter(
      (request) => !asked.includes(request.page),
    );
    const kept = older.filter((request) => shown.has(request.page));
    if (kept.length < older.length) {
      session.forgetRequests();
    }
    this.#asked = [...frame.draw, ...kept].filter(
      (request) => !this.#failed.has(key(request)),
    );
    this.#kick();
  }

  /**
   * 4-lane priority scheduler:
   * 1. Interactive messages (handled eagerly via `#queue`)
   * 2. Visible screen draws (`wantsScreen`) — always preempt background layout
   * 3. Incremental layout slices (`canLayout`) — advance remaining pages in ~5-10 ms slices
   * 4. Background print copies (`canCopy`) — run only when screen draws and layout are idle
   */
  #kick(): void {
    const wantsScreen = this.#asked.length > 0;
    const canLayout = !wantsScreen && this.#layoutPending && !this.#gesturing;
    const canCopy =
      !wantsScreen &&
      !canLayout &&
      !this.#copying &&
      !this.#gesturing &&
      this.#copyIdleTimer === null &&
      this.#copies.waiting;
    if (
      this.#drawingSession === this.#sessionId ||
      (!wantsScreen && !canLayout && !canCopy)
    ) {
      return;
    }
    const sessionId = this.#sessionId;
    this.#drawingSession = sessionId;
    this.#later(() => {
      if (this.#drawingSession === sessionId) {
        this.#drawingSession = null;
      }
      if (this.#sessionId !== sessionId) {
        return;
      }
      if (this.#asked.length > 0) {
        this.#drawNext(sessionId);
      } else if (this.#layoutPending && !this.#gesturing) {
        this.#stepLayout(sessionId);
      } else {
        this.#drawNext(sessionId);
      }
    });
  }

  #stepLayout(sessionId: number): void {
    const session = this.#session;
    if (!session || this.#sessionId !== sessionId || !session.stepLayout) {
      this.#layoutPending = false;
      return;
    }
    try {
      const step = layoutStepSchema.parse(
        JSON.parse(session.stepLayout(LAYOUT_CHUNK_BLOCKS)),
      );
      this.#layoutPending = !step.complete;
      this.#emitLayoutStep(step);
      this.#update();
    } catch (error: unknown) {
      this.#layoutPending = false;
      this.#post({ kind: "error", message: reason(error) });
    }
  }

  /** Draws the next print copy outside the message queue while no screen drawing waits, so
   * background PNG encoding never blocks scroll, zoom or screen redraws. */
  #copyNext(session: Session): void {
    if (this.#copying) {
      return;
    }
    this.#copying = true;
    void this.#copies
      .next(session)
      .then((copy) => {
        if (copy && this.#session === session) {
          this.#post(copy);
        }
      })
      .finally(() => {
        this.#copying = false;
        this.#kick();
      });
  }

  /** Fetches the word dictionaries once, and gives them to the session in the queue. */
  #fetchDictionaries(): void {
    if (this.#dictionaries.state !== "none") {
      return;
    }
    this.#dictionaries = { state: "fetching" };
    const url = this.#dictionariesUrl;
    void this.#fetch(url).then(
      (buffer) =>
        this.#run(() => {
          const blob = new Uint8Array(buffer);
          this.#session?.addDictionaries(blob);
          this.#dictionaries = { state: "held", blob };
        }),
      (error: unknown) => {
        this.#dictionaries = { state: "failed" };
        this.#post({ kind: "error", message: reason(error) });
      },
    );
  }

  #drawNext(sessionId: number): void {
    const session = this.#session;
    const next = this.#asked.shift();
    if (!session || this.#sessionId !== sessionId) {
      return;
    }
    if (!next) {
      this.#copyNext(session);
      return;
    }
    try {
      const encoded = encodeDrawing(
        next.page,
        next.dpi,
        session.draw(next.page, next.dpi),
        this.#useImageBitmap,
      );
      if (encoded instanceof Promise) {
        this.#drawingSession = sessionId;
        void encoded
          .then(({ message, transfer }) => {
            if (this.#sessionId === sessionId && this.#session === session) {
              this.#post(message, transfer);
            } else {
              message.bitmap?.close();
            }
          })
          .catch((error: unknown) => {
            if (this.#sessionId === sessionId) {
              this.#failed.add(key(next));
              this.#post({ kind: "error", message: reason(error) });
            }
          })
          .finally(() => {
            if (this.#drawingSession === sessionId) {
              this.#drawingSession = null;
            }
            if (this.#sessionId === sessionId && this.#session === session) {
              this.#update();
            } else if (this.#session !== null) {
              this.#kick();
            }
          });
        return;
      }
      this.#post(encoded.message, encoded.transfer);
    } catch (error) {
      this.#failed.add(key(next));
      this.#post({ kind: "error", message: reason(error) });
    }
    this.#update();
  }
}

function isExportKind(
  kind: ToWorker["kind"] | FromWorker["kind"],
): kind is "pdf" | "text" | "markdown" | "markup-mode" | "revisions" | "comments" {
  return (
    kind === "pdf" ||
    kind === "text" ||
    kind === "markdown" ||
    kind === "markup-mode" ||
    kind === "revisions" ||
    kind === "comments"
  );
}

function key(request: Frame["draw"][number]): string {
  return `${String(request.page)}@${String(request.dpi)}`;
}

function layoutFraction(
  done: number | undefined,
  total: number | undefined,
  complete: boolean,
): number | null {
  if (complete) return 1;
  if (done !== undefined && total !== undefined && total > 0) {
    return Math.min(0.99, done / total);
  }
  return null;
}
