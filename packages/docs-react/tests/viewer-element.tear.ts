/**
 * tear model test of `<f-office-docs>` / `FOfficeViewer` lifecycle under concurrent opens,
 * downloads, closes, target/font switches, disconnects, worker recycling, and stale worker
 * messages.
 *
 * Drives the real `FOfficeDocsElement` custom element in HappyDOM against a controllable stand-in
 * `WorkerLike`, controllable chunked/failing/slow `DocsDownload` streams, controllable
 * `FontSource` (including `warm(signal)`), and a deterministic `Clock`. Up to three overlapping
 * actions run per step alongside fault/timing injection.
 *
 * Invariants verified online and at rest after every step:
 *  (a) Monotonic progress bar: for the active open, `progress.fraction` never decreases and never
 *      disappears (`null`) before `complete: true`; no progress arrives after `complete: true` or
 *      while closed/disconnected (except buffered engine startup).
 *  (b) Latest-open wins: at rest, displayed name, status, page count, and active document match
 *      only the final unclosed open (or closed/empty state after close, failed download, or
 *      disconnect). Superseded opens and aborted downloads never overwrite state or emit spurious
 *      `error` events.
 *  (c) Clean cancellation: newer open, close, or disconnect cancels in-flight `readDownload`
 *      streams and `fontSource.warm` `AbortController`s; zero unhandled rejections.
 *  (d) Page-counter sanity during layout: visible page/progress state never reports impossible
 *      page numbers (`page > total`, `page < 1`, or jumping past page 1 during initial layout).
 *  (e) Worker reuse & memory-cap recycle: normal close/reopen keeps one worker; exceeding
 *      `RECYCLE_MEMORY_BYTES` (128 MiB) recycles cleanly without breaking the next open.
 *
 *   pnpm exec tear test tests/viewer-element.tear.ts --runs 200 --seed 1
 */

import "./tear-dom.js";
import {
  assert,
  choice,
  g,
  generated,
  host,
  test,
  type Choice,
} from "@anomaly/tear/mbt";
import {
  defineFOfficeDocsElement,
  FOfficeDocsElement,
  type DocsDownload,
  type DocsEvents,
  type FontSource,
} from "@f-office/docs";
import { resetTearDom } from "./tear-dom.js";

const RECYCLE_MEMORY_BYTES = 128 * 1024 * 1024;
const UNKNOWN_SIZE_CHUNK = 300 * 1024;

type WorkerLike = ReturnType<typeof FOfficeDocsElement.createWorker>;
type ToWorker = Parameters<WorkerLike["postMessage"]>[0];
type FromWorker = Parameters<NonNullable<WorkerLike["onmessage"]>>[0]["data"];
type Frame = Extract<FromWorker, { kind: "frame" }>["frame"];
type Clock = NonNullable<typeof FOfficeDocsElement.clock>;

const nextTick = (): Promise<void> =>
  new Promise((resolve) => setImmediate(resolve));

async function waitTicks(n: number): Promise<void> {
  for (let i = 0; i < n; i += 1) {
    await nextTick();
  }
}

/** Deterministic controllable clock for `FOfficeViewer` (warm timers + frames). */
class TestClock implements Clock {
  #now = 0;
  #timers = new Set<{ fn: () => void; cancelled: boolean }>();
  #frames: (() => void)[] = [];

  now = (): number => this.#now;

  frame = (run: () => void): void => {
    this.#frames.push(run);
  };

  after = (_ms: number, run: () => void): (() => void) => {
    const entry = { fn: run, cancelled: false };
    this.#timers.add(entry);
    return () => {
      entry.cancelled = true;
      this.#timers.delete(entry);
    };
  };

  fireTimers(): void {
    this.#now += 1500;
    const due = [...this.#timers];
    this.#timers.clear();
    for (const entry of due) {
      if (!entry.cancelled) {
        entry.fn();
      }
    }
  }

  flushFrames(): void {
    const due = this.#frames.splice(0);
    for (const run of due) {
      run();
    }
  }

  clear(): void {
    this.#timers.clear();
    this.#frames = [];
  }
}

type DocMeta = {
  readonly id: number;
  readonly name: string;
  readonly pageCount: number;
  readonly streaming: boolean;
  readonly fontRounds: number;
  readonly openHighMemory: boolean;
  readonly closeHighMemory: boolean;
};

/** Encodes `DocMeta` into a small DOCX byte payload so the mock worker can decode it. */
function encodeDoc(meta: DocMeta): ArrayBuffer {
  const bytes = new Uint8Array(16);
  const view = new DataView(bytes.buffer);
  view.setUint32(0, meta.id);
  bytes[4] = meta.pageCount;
  bytes[5] = meta.streaming ? 1 : 0;
  bytes[6] = meta.fontRounds;
  bytes[7] = meta.openHighMemory ? 1 : 0;
  bytes[8] = meta.closeHighMemory ? 1 : 0;
  return bytes.buffer;
}

function decodeDoc(buf: ArrayBuffer): DocMeta {
  const bytes = new Uint8Array(buf);
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const id = bytes.byteLength >= 4 ? view.getUint32(0) : 0;
  return {
    id,
    name: `doc-${String(id)}.docx`,
    pageCount: Math.max(1, bytes[4] ?? 1),
    streaming: (bytes[5] ?? 0) === 1,
    fontRounds: bytes[6] ?? 0,
    openHighMemory: (bytes[7] ?? 0) === 1,
    closeHighMemory: (bytes[8] ?? 0) === 1,
  };
}

function makeFrame(currentPage: number, pageCount: number): Frame {
  return {
    area: [800, 1200 * pageCount],
    scroll: [0, currentPage * 1200],
    zoom: 1,
    currentPage,
    currentHeading: null,
    pageCount,
    pages: [
      {
        index: currentPage,
        drawn: null,
        left: 0,
        top: currentPage * 1200,
        width: 800,
        height: 1100,
      },
    ],
    draw: [],
    drop: [],
    selection: [],
    selectionEnds: [null, null],
    matches: [],
    currentMatch: null,
    highlights: [],
    place: { page: currentPage, x: 0, y: 0 },
    needsDictionaries: false,
  };
}

type WorkerFaults = {
  readyDelay: number;
  readyKnownLength: boolean;
  needsDelay: number;
  openDelay: number;
  closeDelay: number;
  injectStale: boolean;
  failNextOpen: boolean;
  unsolicitedError: boolean;
};

/** Controllable stand-in Web Worker implementing the viewer worker protocol. */
class FakeViewerWorker implements WorkerLike {
  readonly id: number;
  onmessage: ((event: MessageEvent<FromWorker>) => void) | null = null;
  terminated = false;
  activeDoc: DocMeta | null = null;
  #stagedDoc: DocMeta | null = null;
  #fontRound = 0;
  #sessionSeq = 0;
  readonly #faults: WorkerFaults;
  readonly #pending = new Set<Promise<void>>();

  constructor(id: number, faults: WorkerFaults) {
    this.id = id;
    this.#faults = faults;
  }

  postMessage = (message: ToWorker): void => {
    if (this.terminated) return;
    const task = this.#handle(message).catch(() => undefined);
    this.#pending.add(task);
    void task.finally(() => {
      this.#pending.delete(task);
    });
  };

  terminate = (): void => {
    this.terminated = true;
    this.#sessionSeq += 1;
    this.activeDoc = null;
    this.#stagedDoc = null;
  };

  async drain(): Promise<void> {
    let guard = 0;
    while (this.#pending.size > 0 && guard < 40) {
      guard += 1;
      await Promise.all([...this.#pending]);
      await nextTick();
    }
  }

  #emit(data: FromWorker): void {
    if (this.terminated) return;
    this.onmessage?.({ data } as MessageEvent<FromWorker>);
  }

  async #handle(message: ToWorker): Promise<void> {
    if (message.kind === "init") {
      const known = this.#faults.readyKnownLength;
      const delay = this.#faults.readyDelay;
      this.#faults.readyDelay = 0;
      if (known) {
        this.#emit({
          kind: "progress",
          progress: {
            stage: "engine",
            loaded: 0,
            total: 100,
            fraction: 0,
            pagesReady: 0,
            complete: false,
          },
        });
        await waitTicks(Math.max(1, delay));
        this.#emit({
          kind: "progress",
          progress: {
            stage: "engine",
            loaded: 50,
            total: 100,
            fraction: 0.5,
            pagesReady: 0,
            complete: false,
          },
        });
      } else {
        this.#emit({
          kind: "progress",
          progress: {
            stage: "engine",
            fraction: null,
            pagesReady: 0,
            complete: false,
          },
        });
        await waitTicks(delay);
      }
      if (delay > 0) await nextTick();
      this.#emit({
        kind: "ready",
        ...(message.reqId !== undefined ? { reqId: message.reqId } : {}),
      });
      return;
    }

    if (message.kind === "needs") {
      const buf =
        message.docx instanceof Blob
          ? await message.docx.arrayBuffer()
          : message.docx;
      const doc = decodeDoc(buf);
      this.#stagedDoc = doc;
      this.#fontRound = 0;
      const delay = this.#faults.needsDelay;
      this.#faults.needsDelay = 0;
      this.#emit({
        kind: "progress",
        progress: {
          stage: "scan",
          fraction: null,
          pagesReady: 0,
          complete: false,
        },
      });
      if (delay > 0) await waitTicks(delay);
      const needs =
        doc.fontRounds > 0
          ? [
              {
                family: `Font-${String(doc.id)}-0`,
                tried: [`Font-${String(doc.id)}-0`],
                faces: ["regular" as const],
              },
            ]
          : [];
      this.#emit({
        kind: "needs",
        ...(message.reqId !== undefined ? { reqId: message.reqId } : {}),
        needs,
      });
      return;
    }

    if (message.kind === "fonts") {
      const doc = this.#stagedDoc;
      this.#fontRound += 1;
      await nextTick();
      const more =
        doc && this.#fontRound < doc.fontRounds
          ? [
              {
                family: `Font-${String(doc.id)}-${String(this.#fontRound)}`,
                tried: [`Font-${String(doc.id)}-${String(this.#fontRound)}`],
                faces: ["regular" as const],
              },
            ]
          : [];
      this.#emit({
        kind: "needs",
        ...(message.reqId !== undefined ? { reqId: message.reqId } : {}),
        needs: more,
      });
      return;
    }

    if (message.kind === "open") {
      const delay = this.#faults.openDelay;
      this.#faults.openDelay = 0;
      if (delay > 0) await waitTicks(delay);
      if (this.#faults.failNextOpen) {
        this.#faults.failNextOpen = false;
        this.#emit({
          kind: "error",
          ...(message.reqId !== undefined ? { reqId: message.reqId } : {}),
          message: "worker open failed",
        });
        return;
      }
      const doc = this.#stagedDoc ?? {
        id: 0,
        name: "unknown.docx",
        pageCount: 1,
        streaming: false,
        fontRounds: 0,
        openHighMemory: false,
        closeHighMemory: false,
      };
      const session = ++this.#sessionSeq;
      this.activeDoc = doc;
      const initialPages = doc.streaming ? 1 : doc.pageCount;
      const complete = !doc.streaming || doc.pageCount === 1;
      const memoryBytes = doc.openHighMemory
        ? RECYCLE_MEMORY_BYTES + 4096
        : 16 * 1024 * 1024;
      this.#emit({
        kind: "opened",
        ...(message.reqId !== undefined ? { reqId: message.reqId } : {}),
        pageCount: initialPages,
        outline: [],
        zoomSteps: [0.5, 1, 1.5],
        smallestZoom: 0.25,
        complete,
        empty: false,
        fontsSkipped: 0,
        memoryBytes,
      });
      this.#emit({
        kind: "frame",
        frame: makeFrame(0, initialPages),
      });

      const injectStale = this.#faults.injectStale;
      this.#faults.injectStale = false;

      if (complete) {
        this.#emit({
          kind: "progress",
          progress: {
            stage: "render",
            fraction: 1,
            pagesReady: doc.pageCount,
            complete: true,
          },
        });
        if (injectStale) {
          // Simulate late/out-of-order progress, pages-updated, and out-of-bounds frame messages.
          await nextTick();
          this.#emit({
            kind: "progress",
            progress: {
              stage: "layout",
              loaded: 1,
              total: 2,
              fraction: 0.5,
              pagesReady: 1,
              complete: false,
            },
          });
          this.#emit({
            kind: "frame",
            frame: makeFrame(doc.pageCount + 3, doc.pageCount + 4),
          });
        }
        return;
      }

      // Incremental streaming layout across pages 2..pageCount.
      const streamWork = (async () => {
        for (let p = 2; p <= doc.pageCount; p += 1) {
          await nextTick();
          if (this.terminated) return;
          const stale = session !== this.#sessionSeq;
          if (stale && !injectStale) return;
          const done = p === doc.pageCount;
          this.#emit({
            kind: "progress",
            progress: {
              stage: "layout",
              loaded: p,
              total: doc.pageCount,
              fraction: p / doc.pageCount,
              pagesReady: p,
              complete: false,
            },
          });
          this.#emit({
            kind: "pages-updated",
            pageCount: p,
            outline: [],
            invalidatedPages: [],
            complete: done,
            empty: false,
            blocksDone: p,
            blocksTotal: doc.pageCount,
            pass: 1,
          });
          if (done) {
            this.#emit({
              kind: "progress",
              progress: {
                stage: "render",
                fraction: 1,
                pagesReady: doc.pageCount,
                complete: true,
              },
            });
          }
        }
      })();
      this.#pending.add(streamWork);
      void streamWork.finally(() => {
        this.#pending.delete(streamWork);
      });
      return;
    }

    if (message.kind === "close") {
      const closingDoc = this.activeDoc;
      this.#sessionSeq += 1;
      this.activeDoc = null;
      const delay = this.#faults.closeDelay;
      this.#faults.closeDelay = 0;
      if (delay > 0) await waitTicks(delay);
      const memoryBytes = closingDoc?.closeHighMemory
        ? RECYCLE_MEMORY_BYTES + 4096
        : 16 * 1024 * 1024;
      this.#emit({
        kind: "closed",
        ...(message.reqId !== undefined ? { reqId: message.reqId } : {}),
        memoryBytes,
      });
      return;
    }

    if (message.kind === "page") {
      const doc = this.activeDoc;
      if (doc && message.index >= 0 && message.index < doc.pageCount) {
        this.#emit({
          kind: "frame",
          frame: makeFrame(message.index, doc.pageCount),
        });
      }
      return;
    }

    if (this.#faults.unsolicitedError) {
      this.#faults.unsolicitedError = false;
      this.#emit({ kind: "error", message: "background worker error" });
    }
  }
}

type DownloadKind =
  | "known-size"
  | "unknown-size"
  | "http-404"
  | "http-500"
  | "network-reject"
  | "slow";

type TrackedDownload = {
  readonly openId: number;
  readonly kind: DownloadKind;
  cancelled: boolean;
  finished: boolean;
  readonly abort: () => void;
};

function makeDownload(
  openId: number,
  meta: DocMeta,
  kind: DownloadKind,
): { download: DocsDownload; tracked: TrackedDownload } {
  const payload = new Uint8Array(encodeDoc(meta));
  let cancelled = false;
  let finished = false;
  let stopStream: (() => void) | null = null;

  const tracked: TrackedDownload = {
    openId,
    kind,
    get cancelled() {
      return cancelled;
    },
    set cancelled(value: boolean) {
      cancelled = value;
    },
    get finished() {
      return finished;
    },
    set finished(value: boolean) {
      finished = value;
    },
    abort: () => {
      stopStream?.();
    },
  };

  if (kind === "network-reject") {
    const response = (async () => {
      await waitTicks(2);
      finished = true;
      throw new Error("network failure");
    })();
    // Prevent Node unhandledRejection before readDownload attaches its handler.
    response.catch(() => undefined);
    return { download: { response }, tracked };
  }

  if (kind === "http-404" || kind === "http-500") {
    const status = kind === "http-404" ? 404 : 500;
    const response = (async () => {
      await nextTick();
      finished = true;
      return new Response("error", { status });
    })();
    return { download: { response }, tracked };
  }

  const chunkCount = kind === "slow" ? 4 : 2;
  const delayPerChunk = kind === "slow" ? 2 : 1;
  // Pad unknown-size payload so readDownload crosses UNKNOWN_SIZE_STEP and reports null fraction.
  const fullBytes =
    kind === "unknown-size"
      ? (() => {
          const big = new Uint8Array(UNKNOWN_SIZE_CHUNK + 32);
          big.set(payload, 0);
          return big;
        })()
      : payload;

  let index = 0;
  const isCancelled = (): boolean => cancelled;
  const stream = new ReadableStream<Uint8Array>({
    async pull(controller) {
      if (isCancelled()) return;
      await waitTicks(delayPerChunk);
      if (isCancelled()) return;
      if (index >= chunkCount) {
        finished = true;
        controller.close();
        return;
      }
      const start = Math.floor((index * fullBytes.byteLength) / chunkCount);
      const end =
        index === chunkCount - 1
          ? fullBytes.byteLength
          : Math.floor(((index + 1) * fullBytes.byteLength) / chunkCount);
      index += 1;
      controller.enqueue(fullBytes.slice(start, end));
    },
    cancel() {
      cancelled = true;
      finished = true;
    },
  });

  stopStream = () => {
    cancelled = true;
    finished = true;
  };

  const headers =
    kind === "known-size" || kind === "slow"
      ? { "content-length": String(fullBytes.byteLength) }
      : undefined;

  const response = (async () => {
    await nextTick();
    return new Response(stream, {
      status: 200,
      ...(headers ? { headers } : {}),
    });
  })();

  return {
    download:
      kind === "known-size"
        ? { response, size: fullBytes.byteLength }
        : { response },
    tracked,
  };
}

type WarmRun = {
  readonly signal: AbortSignal;
  aborted: boolean;
  done: boolean;
};

type FontConfig = {
  slow: boolean;
  fail: boolean;
  withWarm: boolean;
};

function makeFontSource(config: FontConfig, warmRuns: WarmRun[]): FontSource {
  const source: FontSource = async (needs, onProgress) => {
    if (config.slow) {
      await waitTicks(2);
    } else {
      await nextTick();
    }
    if (config.fail) {
      throw new Error("font fetch failed");
    }
    const total = needs.length;
    for (let i = 0; i < total; i += 1) {
      onProgress?.(i + 1, total);
      await nextTick();
    }
    return needs.map(() => new ArrayBuffer(8));
  };
  if (config.withWarm) {
    return Object.assign(source, {
      warm: async (signal: AbortSignal): Promise<void> => {
        const run: WarmRun = { signal, aborted: signal.aborted, done: false };
        warmRuns.push(run);
        signal.addEventListener(
          "abort",
          () => {
            run.aborted = true;
          },
          { once: true },
        );
        for (let i = 0; i < 6; i += 1) {
          if (signal.aborted) {
            run.aborted = true;
            run.done = true;
            return;
          }
          await nextTick();
        }
        run.done = true;
      },
    });
  }
  return source;
}

type Act =
  | {
      op: "open-bytes";
      pages: number;
      streaming: boolean;
      fontRounds: number;
      openHighMem: boolean;
      closeHighMem: boolean;
    }
  | {
      op: "open-download";
      kind: DownloadKind;
      pages: number;
      streaming: boolean;
      fontRounds: number;
    }
  | { op: "close" }
  | { op: "goto-page"; page: number }
  | { op: "set-target"; target: "word-win" | "word-mac" | "word-web" }
  | { op: "set-font-source"; slow: boolean; fail: boolean; withWarm: boolean }
  | { op: "disconnect" }
  | { op: "reconnect" }
  | { op: "trigger-warm" }
  | { op: "fault-ready"; delay: number; knownLength: boolean }
  | {
      op: "fault-worker";
      needsDelay: number;
      openDelay: number;
      closeDelay: number;
    }
  | { op: "fault-stale" }
  | { op: "fault-open-error" };

type ExpectedOutcome =
  | { kind: "empty" }
  | { kind: "open"; doc: DocMeta }
  | { kind: "failed"; name: string }
  | { kind: "disconnected" };

type Problem = { readonly check: string; readonly text: string };

type OpenProgressWindow = {
  openId: number;
  lastNumericFraction: number | null;
  completed: boolean;
};

type ViewerApp = {
  el: FOfficeDocsElement;
  clock: TestClock;
  faults: WorkerFaults;
  fontConfig: FontConfig;
  workers: FakeViewerWorker[];
  downloads: TrackedDownload[];
  warmRuns: WarmRun[];
  unhandledRejections: string[];
  onUnhandled: (reason: unknown) => void;
  nextDocId: number;
  connected: boolean;
  /** Latest lifecycle intent in action-dispatch order. */
  expected: ExpectedOutcome;
  /** Number of recycles expected from memory-cap or disconnect/reconnect. */
  expectedWorkerCount: number;
  sawMemoryCap: boolean;
  /** Active progress window tracked online across events. */
  progressWindow: OpenProgressWindow | null;
  /** Latest known page count reported by `open` / `pageschange` for active open. */
  observedPageCount: number;
  /** Whether user explicitly scrolled/navigated away from page 0 on the current doc. */
  navigatedPage: boolean;
  /** Error events emitted since the start of the latest winning operation. */
  errorEventsSinceLastOp: string[];
  /** Online invariant violations captured while events fired. */
  onlineProblems: Problem[];
  /** Number of ops run so far. */
  steps: number;
};

type Snap = {
  connected: boolean;
  hasOpenDoc: boolean;
  pageCount: number;
  problems: Problem[];
};

function shadowControls(el: FOfficeDocsElement): {
  name: string;
  status: string;
  count: string;
  pageValue: string;
  pageMax: string;
  pageBoxCount: number;
} {
  const root = el.shadowRoot;
  const name = root?.querySelector(".name")?.textContent ?? "";
  const status = root?.querySelector(".status")?.textContent ?? "";
  const pager = root?.querySelector(".pager");
  const count = pager?.querySelector("span")?.textContent ?? "";
  const pageInput = pager?.querySelector<HTMLInputElement>("input");
  const pageValue = pageInput?.value ?? "";
  const pageMax = pageInput?.max ?? "";
  const pageBoxCount = root?.querySelectorAll(".page").length ?? 0;
  return { name, status, count, pageValue, pageMax, pageBoxCount };
}

function recordProblem(app: ViewerApp, check: string, text: string): void {
  if (!app.onlineProblems.some((p) => p.check === check && p.text === text)) {
    app.onlineProblems.push({ check, text });
  }
}

function checkPageCounterOnline(app: ViewerApp, context: string): void {
  if (app.observedPageCount <= 0) return;
  const current = app.el.currentPage;
  if (current < 0 || current >= app.observedPageCount) {
    recordProblem(
      app,
      "page-counter-sanity",
      `${context}: currentPage=${String(current)} outside [0, ${String(app.observedPageCount)})`,
    );
  }
  const controls = shadowControls(app.el);
  if (controls.pageValue !== "") {
    const shownPage = Number(controls.pageValue);
    const maxPage = Number(controls.pageMax);
    if (
      !Number.isFinite(shownPage) ||
      shownPage < 1 ||
      shownPage > app.observedPageCount ||
      (Number.isFinite(maxPage) && maxPage > 0 && shownPage > maxPage)
    ) {
      recordProblem(
        app,
        "page-counter-sanity",
        `${context}: toolbar page=${controls.pageValue} out of bounds for count=${String(app.observedPageCount)} (max=${controls.pageMax})`,
      );
    }
    if (!app.navigatedPage && shownPage > 1) {
      recordProblem(
        app,
        "page-counter-sanity",
        `${context}: toolbar page jumped to ${controls.pageValue} without user navigation`,
      );
    }
  }
}

function attachListeners(app: ViewerApp): void {
  app.el.addEventListener("progress", (event: Event) => {
    const progress = (event as CustomEvent<DocsEvents["progress"]>).detail;
    const win = app.progressWindow;
    if (!win) {
      // No open is active (closed or disconnected): non-engine progress must not fire.
      if (progress.stage !== "engine") {
        recordProblem(
          app,
          "monotonic-progress",
          `progress emitted while no open is active (stage=${progress.stage}, fraction=${String(progress.fraction)}, complete=${String(progress.complete)})`,
        );
      }
      return;
    }
    if (win.completed) {
      recordProblem(
        app,
        "monotonic-progress",
        `stale progress emitted after complete:true (stage=${progress.stage}, fraction=${String(progress.fraction)}, complete=${String(progress.complete)})`,
      );
      return;
    }
    if (progress.fraction === null) {
      if (win.lastNumericFraction !== null) {
        recordProblem(
          app,
          "monotonic-progress",
          `progress.fraction disappeared to null after ${String(win.lastNumericFraction)} (stage=${progress.stage})`,
        );
      }
    } else {
      if (
        win.lastNumericFraction !== null &&
        progress.fraction + 1e-9 < win.lastNumericFraction
      ) {
        recordProblem(
          app,
          "monotonic-progress",
          `progress.fraction decreased from ${String(win.lastNumericFraction)} to ${String(progress.fraction)} (stage=${progress.stage})`,
        );
      }
      win.lastNumericFraction = progress.fraction;
    }
    if (progress.complete) {
      win.completed = true;
    }
  });

  app.el.addEventListener("open", (event) => {
    const detail = (event as CustomEvent<DocsEvents["open"]>).detail;
    app.observedPageCount = detail.pageCount;
    app.navigatedPage = false;
    checkPageCounterOnline(app, "open");
  });

  app.el.addEventListener("pageschange", (event) => {
    const detail = (event as CustomEvent<DocsEvents["pageschange"]>).detail;
    app.observedPageCount = detail.pageCount;
    checkPageCounterOnline(app, "pageschange");
  });

  app.el.addEventListener("pagechange", (event) => {
    const detail = (event as CustomEvent<DocsEvents["pagechange"]>).detail;
    if (!app.navigatedPage && detail.page > 0) {
      recordProblem(
        app,
        "page-counter-sanity",
        `pagechange jumped to page ${String(detail.page)} while page 1 should be shown`,
      );
    }
    checkPageCounterOnline(app, "pagechange");
  });

  app.el.addEventListener("error", (event: Event) => {
    const detail = (event as CustomEvent<DocsEvents["error"]>).detail;
    app.errorEventsSinceLastOp.push(detail.message);
  });
}

function isFaultAct(act: Act): boolean {
  return (
    act.op === "fault-ready" ||
    act.op === "fault-worker" ||
    act.op === "fault-stale" ||
    act.op === "fault-open-error"
  );
}

function applyFault(app: ViewerApp, act: Act): void {
  if (act.op === "fault-ready") {
    app.faults.readyDelay = act.delay;
    app.faults.readyKnownLength = act.knownLength;
  } else if (act.op === "fault-worker") {
    app.faults.needsDelay = act.needsDelay;
    app.faults.openDelay = act.openDelay;
    app.faults.closeDelay = act.closeDelay;
  } else if (act.op === "fault-stale") {
    app.faults.injectStale = true;
  } else if (act.op === "fault-open-error") {
    app.faults.failNextOpen = true;
  }
}

async function perform(app: ViewerApp, act: Act): Promise<string> {
  if (isFaultAct(act)) {
    applyFault(app, act);
    return "fault-set";
  }

  if (act.op === "set-target") {
    app.el.target = act.target;
    return "ok";
  }

  if (act.op === "set-font-source") {
    app.fontConfig = {
      slow: act.slow,
      fail: act.fail,
      withWarm: act.withWarm,
    };
    app.el.fontSource = makeFontSource(app.fontConfig, app.warmRuns);
    return "ok";
  }

  if (act.op === "trigger-warm") {
    app.clock.fireTimers();
    await nextTick();
    return "ok";
  }

  if (act.op === "goto-page") {
    if (app.expected.kind === "open" && app.connected) {
      const targetPage = Math.min(act.page, app.expected.doc.pageCount - 1);
      if (targetPage > 0) app.navigatedPage = true;
      app.el.goToPage(targetPage);
      await nextTick();
    }
    return "ok";
  }

  if (act.op === "disconnect") {
    if (!app.connected) return "already-disconnected";
    app.connected = false;
    app.expected = { kind: "disconnected" };
    app.progressWindow = null;
    app.observedPageCount = 0;
    app.navigatedPage = false;
    app.errorEventsSinceLastOp = [];
    app.el.remove();
    return "disconnected";
  }

  if (act.op === "reconnect") {
    if (app.connected) return "already-connected";
    app.connected = true;
    app.expected = { kind: "empty" };
    app.expectedWorkerCount += 1;
    app.progressWindow = null;
    app.observedPageCount = 0;
    app.navigatedPage = false;
    app.errorEventsSinceLastOp = [];
    document.body.append(app.el);
    return "reconnected";
  }

  if (act.op === "close") {
    if (!app.connected) return "disconnected";
    const wasHighCloseMem =
      app.expected.kind === "open" && app.expected.doc.closeHighMemory;
    if (wasHighCloseMem) app.sawMemoryCap = true;
    app.expected = { kind: "empty" };
    app.progressWindow = null;
    app.observedPageCount = 0;
    app.navigatedPage = false;
    app.errorEventsSinceLastOp = [];
    await app.el.close().catch(() => undefined);
    return "closed";
  }

  if (act.op === "open-bytes" || act.op === "open-download") {
    if (!app.connected) return "disconnected";
    const id = ++app.nextDocId;
    const name = `doc-${String(id)}.docx`;
    const meta: DocMeta =
      act.op === "open-bytes"
        ? {
            id,
            name,
            pageCount: act.pages,
            streaming: act.streaming,
            fontRounds: act.fontRounds,
            openHighMemory: act.openHighMem,
            closeHighMemory: act.closeHighMem,
          }
        : {
            id,
            name,
            pageCount: act.pages,
            streaming: act.streaming,
            fontRounds: act.fontRounds,
            openHighMemory: false,
            closeHighMemory: false,
          };

    if (meta.openHighMemory || meta.closeHighMemory) {
      app.sawMemoryCap = true;
    }

    const willFailDownload =
      act.op === "open-download" &&
      (act.kind === "http-404" ||
        act.kind === "http-500" ||
        act.kind === "network-reject");
    const willFailFonts = meta.fontRounds > 0 && app.fontConfig.fail;
    const willFailWorker = app.faults.failNextOpen;

    app.progressWindow = {
      openId: id,
      lastNumericFraction: null,
      completed: false,
    };
    app.observedPageCount = 0;
    app.navigatedPage = false;
    app.errorEventsSinceLastOp = [];

    if (willFailDownload || willFailFonts || willFailWorker) {
      app.expected = { kind: "failed", name };
    } else {
      app.expected = { kind: "open", doc: meta };
    }

    let source: ArrayBuffer | DocsDownload;
    if (act.op === "open-bytes") {
      source = encodeDoc(meta);
    } else {
      const built = makeDownload(id, meta, act.kind);
      app.downloads.push(built.tracked);
      source = built.download;
    }

    try {
      await app.el.open(source, name);
      // If a concurrent `set-font-source { fail: false }` fixed fonts or an earlier open consumed
      // the one-shot `failNextOpen` fault, this winning open legitimately succeeds.
      if (
        (willFailFonts || willFailWorker) &&
        !willFailDownload &&
        app.expected.kind === "failed" &&
        app.expected.name === name
      ) {
        app.expected = { kind: "open", doc: meta };
      }
      return `opened:${String(id)}`;
    } catch (error: unknown) {
      const msg = error instanceof Error ? error.message : String(error);
      // If a concurrent `set-font-source { fail: true }` ran after this open began and caused
      // `#fonts` to reject, update the expected outcome for this winning open to failed.
      if (
        msg === "font fetch failed" &&
        app.expected.kind === "open" &&
        app.expected.doc.id === id
      ) {
        app.expected = { kind: "failed", name };
      }
      return `rejected:${String(id)}`;
    }
  }

  return "noop";
}

async function drainAll(app: ViewerApp): Promise<void> {
  for (let pass = 0; pass < 3; pass += 1) {
    for (const worker of app.workers) {
      await worker.drain();
    }
    app.clock.flushFrames();
    await waitTicks(2);
  }
}

async function round(app: ViewerApp, actions: Act[]): Promise<string[]> {
  app.steps += 1;
  // Apply fault configurations first so concurrent actions in the same step experience them.
  for (const act of actions) {
    if (isFaultAct(act)) applyFault(app, act);
  }
  const replies: Promise<string>[] = [];
  for (const act of actions) {
    if (isFaultAct(act)) {
      replies.push(Promise.resolve("fault-set"));
      continue;
    }
    replies.push(perform(app, act));
    await nextTick();
  }
  return Promise.all(replies);
}

function checkAtRest(app: ViewerApp): Problem[] {
  const problems: Problem[] = [...app.onlineProblems];

  // (c) Zero unhandled rejections
  for (const msg of app.unhandledRejections) {
    problems.push({
      check: "clean-cancellation",
      text: `unhandled rejection: ${msg}`,
    });
  }

  // (c) Clean cancellation: every superseded / aborted download stream must be cancelled or finished.
  const activeOpenId =
    app.expected.kind === "open" ? app.expected.doc.id : null;
  for (const dl of app.downloads) {
    if (dl.openId !== activeOpenId && !dl.cancelled && !dl.finished) {
      problems.push({
        check: "clean-cancellation",
        text: `download for superseded open #${String(dl.openId)} (${dl.kind}) was neither cancelled nor finished`,
      });
    }
  }

  // (c) Every warm run started before a subsequent open or disconnect must be aborted or finished.
  for (const warm of app.warmRuns) {
    if (!warm.done && !warm.aborted && !app.connected) {
      problems.push({
        check: "clean-cancellation",
        text: "fontSource.warm signal was not aborted on disconnect",
      });
    }
  }

  const controls = shadowControls(app.el);
  const currentWorker = app.workers.at(-1) ?? null;

  // (b) Latest-open wins at rest
  if (app.expected.kind === "open") {
    const doc = app.expected.doc;
    if (controls.name !== doc.name) {
      problems.push({
        check: "latest-open-wins",
        text: `displayed name is "${controls.name}", expected "${doc.name}"`,
      });
    }
    if (controls.status !== "") {
      problems.push({
        check: "latest-open-wins",
        text: `status is "${controls.status}", expected "" after successful open of ${doc.name}`,
      });
    }
    if (controls.count !== String(doc.pageCount)) {
      problems.push({
        check: "latest-open-wins",
        text: `page count is "${controls.count}", expected "${String(doc.pageCount)}" for ${doc.name}`,
      });
    }
    if (currentWorker?.activeDoc?.id !== doc.id) {
      problems.push({
        check: "latest-open-wins",
        text: `worker active doc is ${String(currentWorker?.activeDoc?.id ?? "none")}, expected ${String(doc.id)}`,
      });
    }
    if (app.errorEventsSinceLastOp.length > 0) {
      problems.push({
        check: "latest-open-wins",
        text: `spurious error event(s) after winning open ${doc.name}: ${app.errorEventsSinceLastOp.join("; ")}`,
      });
    }
    // (d) Page-counter sanity at rest
    if (app.el.currentPage < 0 || app.el.currentPage >= doc.pageCount) {
      problems.push({
        check: "page-counter-sanity",
        text: `at rest currentPage=${String(app.el.currentPage)} outside [0, ${String(doc.pageCount)})`,
      });
    }
    const shownPage = Number(controls.pageValue);
    if (
      controls.pageValue !== "" &&
      (!Number.isFinite(shownPage) ||
        shownPage < 1 ||
        shownPage > doc.pageCount)
    ) {
      problems.push({
        check: "page-counter-sanity",
        text: `at rest toolbar page="${controls.pageValue}" outside 1..${String(doc.pageCount)}`,
      });
    }
  } else if (app.expected.kind === "empty") {
    if (controls.status !== "") {
      problems.push({
        check: "latest-open-wins",
        text: `status is "${controls.status}", expected "" when closed/empty`,
      });
    }
    if (controls.name !== "") {
      problems.push({
        check: "latest-open-wins",
        text: `displayed name is "${controls.name}", expected "" when closed/empty`,
      });
    }
    if (controls.count !== "") {
      problems.push({
        check: "latest-open-wins",
        text: `page count is "${controls.count}", expected "" when closed/empty`,
      });
    }
    if (app.el.view !== null || controls.pageBoxCount > 0) {
      problems.push({
        check: "latest-open-wins",
        text: `element still holds view/pages after close (pageBoxCount=${String(controls.pageBoxCount)})`,
      });
    }
    if (currentWorker?.activeDoc !== null && currentWorker !== null) {
      problems.push({
        check: "latest-open-wins",
        text: `worker still holds active doc #${String(currentWorker.activeDoc.id)} after close`,
      });
    }
    if (app.errorEventsSinceLastOp.length > 0) {
      problems.push({
        check: "latest-open-wins",
        text: `spurious error event(s) after close: ${app.errorEventsSinceLastOp.join("; ")}`,
      });
    }
  } else if (app.expected.kind === "failed") {
    if (app.errorEventsSinceLastOp.length === 0) {
      problems.push({
        check: "latest-open-wins",
        text: `expected error event for failed open of ${app.expected.name}`,
      });
    }
    if (app.el.view !== null || controls.pageBoxCount > 0) {
      problems.push({
        check: "latest-open-wins",
        text: `stale previous document remained visible after failed open of ${app.expected.name}`,
      });
    }
  } else {
    // disconnected
    if (app.el.view !== null || controls.pageBoxCount > 0) {
      problems.push({
        check: "latest-open-wins",
        text: "element still holds view/pages after disconnect",
      });
    }
    if (currentWorker && !currentWorker.terminated) {
      problems.push({
        check: "clean-cancellation",
        text: "worker was not terminated on disconnect",
      });
    }
    if (app.errorEventsSinceLastOp.length > 0) {
      problems.push({
        check: "latest-open-wins",
        text: `spurious error event(s) after disconnect: ${app.errorEventsSinceLastOp.join("; ")}`,
      });
    }
  }

  // (e) Worker reuse & memory-cap recycle
  if (!app.sawMemoryCap && app.workers.length > app.expectedWorkerCount) {
    problems.push({
      check: "worker-reuse-recycle",
      text: `created ${String(app.workers.length)} workers without exceeding RECYCLE_MEMORY_BYTES (expected at most ${String(app.expectedWorkerCount)})`,
    });
  }
  for (let i = 0; i < app.workers.length - 1; i += 1) {
    if (!app.workers[i]!.terminated) {
      problems.push({
        check: "worker-reuse-recycle",
        text: `superseded worker #${String(app.workers[i]!.id)} was not terminated on recycle`,
      });
    }
  }

  return problems;
}

const viewer = host<ViewerApp, Act, string, Snap>({
  open: async () => {
    resetTearDom();
    defineFOfficeDocsElement();
    const clock = new TestClock();
    const faults: WorkerFaults = {
      readyDelay: 0,
      readyKnownLength: true,
      needsDelay: 0,
      openDelay: 0,
      closeDelay: 0,
      injectStale: false,
      failNextOpen: false,
      unsolicitedError: false,
    };
    const workers: FakeViewerWorker[] = [];
    const warmRuns: WarmRun[] = [];
    const fontConfig: FontConfig = { slow: false, fail: false, withWarm: true };

    FOfficeDocsElement.clock = clock;
    FOfficeDocsElement.createWorker = () => {
      const worker = new FakeViewerWorker(workers.length + 1, faults);
      workers.push(worker);
      return worker;
    };

    const el = document.createElement("f-office-docs") as FOfficeDocsElement;
    el.fontSource = makeFontSource(fontConfig, warmRuns);

    const unhandledRejections: string[] = [];
    const onUnhandled = (reason: unknown): void => {
      unhandledRejections.push(
        reason instanceof Error ? reason.message : String(reason),
      );
    };
    process.on("unhandledRejection", onUnhandled);

    const app: ViewerApp = {
      el,
      clock,
      faults,
      fontConfig,
      workers,
      downloads: [],
      warmRuns,
      unhandledRejections,
      onUnhandled,
      nextDocId: 0,
      connected: true,
      expected: { kind: "empty" },
      expectedWorkerCount: 1,
      sawMemoryCap: false,
      progressWindow: null,
      observedPageCount: 0,
      navigatedPage: false,
      errorEventsSinceLastOp: [],
      onlineProblems: [],
      steps: 0,
    };

    attachListeners(app);
    document.body.append(el);
    await nextTick();
    return app;
  },

  act: (app, act) => perform(app, act),
  round: (app, actions) => round(app, actions),
  settle: (app) => drainAll(app),

  observe: (app) =>
    Promise.resolve({
      connected: app.connected,
      hasOpenDoc: app.expected.kind === "open",
      pageCount: app.expected.kind === "open" ? app.expected.doc.pageCount : 0,
      problems: checkAtRest(app),
    }),

  close: async (app) => {
    app.clock.clear();
    if (app.connected) {
      app.el.remove();
      app.connected = false;
    }
    for (const dl of app.downloads) dl.abort();
    for (const worker of app.workers) worker.terminate();
    await nextTick();
    process.off("unhandledRejection", app.onUnhandled);
    resetTearDom();
  },
});

function choices(snap: Snap): Choice<Act>[] {
  const list: Choice<Act>[] = [
    generated<Act>(
      "fault-ready",
      g.object({
        op: "fault-ready",
        delay: g.int(0, 3),
        knownLength: g.bool(),
      }),
      1,
    ),
    generated<Act>(
      "fault-worker",
      g.object({
        op: "fault-worker",
        needsDelay: g.int(0, 2),
        openDelay: g.int(0, 2),
        closeDelay: g.int(0, 2),
      }),
      2,
    ),
    choice<Act>({ op: "fault-stale" }, 2),
    choice<Act>({ op: "fault-open-error" }, 1),
  ];

  if (!snap.connected) {
    list.push(choice<Act>({ op: "reconnect" }, 6));
    return list;
  }

  list.push(
    generated<Act>(
      "open-bytes",
      g.object({
        op: "open-bytes",
        pages: g.int(1, 5),
        streaming: g.bool(),
        fontRounds: g.int(0, 2),
        openHighMem: g.element([false, false, false, true]),
        closeHighMem: g.element([false, false, false, true]),
      }),
      5,
    ),
    generated<Act>(
      "open-download",
      g.object({
        op: "open-download",
        kind: g.element<DownloadKind>([
          "known-size",
          "unknown-size",
          "slow",
          "http-404",
          "http-500",
          "network-reject",
        ]),
        pages: g.int(1, 4),
        streaming: g.bool(),
        fontRounds: g.int(0, 1),
      }),
      5,
    ),
    choice<Act>({ op: "close" }, 3),
    generated<Act>(
      "set-target",
      g.object({
        op: "set-target",
        target: g.element(["word-win", "word-mac", "word-web"] as const),
      }),
      2,
    ),
    generated<Act>(
      "set-font-source",
      g.object({
        op: "set-font-source",
        slow: g.bool(),
        fail: g.element([false, false, true]),
        withWarm: g.bool(),
      }),
      2,
    ),
    choice<Act>({ op: "trigger-warm" }, 2),
    choice<Act>({ op: "disconnect" }, 2),
  );

  if (snap.hasOpenDoc && snap.pageCount > 1) {
    list.push(
      generated<Act>(
        "goto-page",
        g.object({ op: "goto-page", page: g.int(1, snap.pageCount - 1) }),
        2,
      ),
    );
  }

  return list;
}

export default test<Act, Record<string, never>, { viewer: typeof viewer }>({
  id: "viewer-element",
  maxSteps: 12,
  concurrency: 3,
  hosts: { viewer },
  state: () => ({}),
  choices: (w) => choices(w.snapshots.viewer),
  act(w, act) {
    w.hosts.viewer.send(act);
  },
  check(w) {
    for (const problem of w.snapshots.viewer.problems) {
      assert(false, problem.check, problem.text);
    }
  },
});
