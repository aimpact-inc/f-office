/**
 * tear model test of React `<DocsProvider>` + `useDocsPersistence` + `useDocsExports` +
 * `useDocsReview` lifecycle under overlapping file opens, downloads, new documents, byte
 * replacements, renames, mid-download target switches, closes, exports, review markup mode
 * switches, and initial `keeper.load()` / `?file=` boot races.
 *
 * Drives the real React provider in HappyDOM against a controllable fake `<f-office-docs>`,
 * controllable `Keeper` storage, and controllable `DocsDownload` streams. Up to three overlapping
 * actions run per step alongside delay/failure injection.
 *
 * Invariants verified online and at rest after every step:
 *  (a) Coherent single open doc: file state (`name`, `docKey`, `version`, `bytes`, `download`),
 *      element open content/name, and Keeper agree at rest.
 *  (b) No double-open on download completion: when a download finishes, `bytes` transitions
 *      `null -> ArrayBuffer` and persists to Keeper without incrementing `version` or calling
 *      `el.open` a second time.
 *  (c) Zero stale overwrites: slow `openFile`, `keeper.load()`, `openNew`, or older `openDownload`
 *      resolving after a newer open/replace/close never overwrites current doc or fires a stale
 *      error.
 *  (d) Failed vs aborted download: non-aborted failure closes the doc (if still current) and shows
 *      an error; aborted/superseded download stays quiet and never closes a newer doc.
 *  (e) Mid-download target switch: re-opens via `readableCopy` without throwing `"Body is unusable"`
 *      and persists bytes once.
 *  (f) Export while downloading (`bytes === null`) is a safe no-op.
 *
 *   pnpm exec tear test tests/provider-lifecycle.tear.ts --runs 200 --seed 1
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
import type {
  DocsDownload,
  FOfficeDocsElement,
  FontSource,
  MarkupMode,
} from "@f-office/docs";
import { act, createElement, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import {
  DocsProvider,
  useDocs,
  useDocsInternal,
  type DocsContextValue,
  type DocsInternalValue,
} from "../src/docs-provider.js";
import { Keeper, type Slots } from "../src/keep.js";
import type { OpenFile } from "../src/use-docs-persistence.js";
import { MemoryLocks, MemoryTab } from "./fake.js";
import { resetTearDom } from "./tear-dom.js";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const nextTick = (): Promise<void> =>
  new Promise((resolve) => setImmediate(resolve));

async function waitTicks(n: number): Promise<void> {
  for (let i = 0; i < n; i += 1) {
    await nextTick();
  }
}

/** Encodes a numeric token into an `ArrayBuffer` so we can trace bytes across element & Keeper. */
function bytesOf(token: number): ArrayBuffer {
  const bytes = new Uint8Array(8 + (token % 7)).fill(3);
  const view = new DataView(bytes.buffer);
  view.setUint32(0, token);
  return bytes.buffer;
}

function tokenOf(buf: ArrayBuffer | null | undefined): number | null {
  if (!buf || buf.byteLength < 4) return null;
  return new DataView(buf).getUint32(0);
}

/** Controllable storage slots for `Keeper`, with per-operation delay injection. */
class DelayedSlots implements Slots {
  readonly data = new Map<string, ArrayBuffer>();
  readDelay = 0;
  writeDelay = 0;
  keepWriteTokens: number[] = [];

  read = async (slot: string): Promise<ArrayBuffer | null> => {
    const delay = this.readDelay;
    await waitTicks(Math.max(1, delay));
    return this.data.get(slot)?.slice(0) ?? null;
  };

  write = async (slot: string, data: ArrayBuffer): Promise<void> => {
    const delay = this.writeDelay;
    await waitTicks(Math.max(1, delay));
    this.data.set(slot, data.slice(0));
    if (slot.endsWith(".docx")) {
      const tok = tokenOf(data);
      if (tok !== null) this.keepWriteTokens.push(tok);
    }
  };

  remove = async (slot: string): Promise<void> => {
    await nextTick();
    this.data.delete(slot);
  };

  names = async (): Promise<string[]> => {
    await nextTick();
    return [...this.data.keys()];
  };
}

type OpenCallRecord = {
  readonly callId: number;
  readonly kind: "bytes" | "download";
  readonly name: string;
  readonly target: string | null;
  token: number | null;
  error: string | null;
  settled: boolean;
};

/**
 * Controllable fake `<f-office-docs>` element attached to `<DocsProvider>` via `attachElement`.
 * Models real `WorkerChannel` superseding semantics (`open`/`close` reject in-flight
 * `setMarkupMode`), reads `DocsDownload` copies via `response.arrayBuffer()`, and tracks every
 * open/close/export call.
 */
class FakeDocsElement extends EventTarget {
  target: string | null = "word-win";
  fontSource: FontSource | null = null;
  outlineOpen = false;
  clientWidth = 1024;

  openDelay = 2;
  markupDelay = 1;
  newDocDelay = 2;

  readonly openCalls: OpenCallRecord[] = [];
  closeCount = 0;
  openedToken: number | null = null;
  openedName: string | null = null;
  openedTarget: string | null = null;
  bodyErrors: string[] = [];

  #openSeq = 0;
  #pendingMarkupRejects = new Set<(err: Error) => void>();
  readonly #inflight = new Set<Promise<void>>();
  readonly #nextNewToken: () => number;

  constructor(nextNewToken: () => number) {
    super();
    this.#nextNewToken = nextNewToken;
  }

  #rejectMarkup(reason: string): void {
    const list = [...this.#pendingMarkupRejects];
    this.#pendingMarkupRejects.clear();
    for (const reject of list) reject(new Error(reason));
  }

  open = (
    source: ArrayBuffer | Uint8Array | Blob | DocsDownload,
    name: string,
  ): Promise<number> => {
    const seq = ++this.#openSeq;
    const isDl =
      !(source instanceof ArrayBuffer) &&
      !(source instanceof Uint8Array) &&
      !(source instanceof Blob);
    const rec: OpenCallRecord = {
      callId: seq,
      kind: isDl ? "download" : "bytes",
      name,
      target: this.target,
      token: null,
      error: null,
      settled: false,
    };
    this.openCalls.push(rec);
    this.#rejectMarkup("a newer file was opened");

    const work = (async (): Promise<number> => {
      try {
        let buf: ArrayBuffer;
        if (isDl) {
          const response = await source.response;
          if (!response.ok) {
            throw new Error(
              `the file cannot be read: the server answered HTTP ${String(response.status)}`,
            );
          }
          buf = await response.arrayBuffer();
        } else if (source instanceof Blob) {
          buf = await source.arrayBuffer();
        } else if (source instanceof Uint8Array) {
          buf = source.slice().buffer;
        } else {
          buf = source.slice(0);
        }
        await waitTicks(this.openDelay);
        const tok = tokenOf(buf);
        rec.token = tok;
        rec.settled = true;
        if (seq !== this.#openSeq) {
          throw new Error("a newer file was opened");
        }
        this.openedToken = tok;
        this.openedName = name;
        this.openedTarget = rec.target;
        this.dispatchEvent(
          new CustomEvent("open", {
            detail: {
              pageCount: 1,
              zoomSteps: [1],
              headings: 0,
              complete: true,
              empty: false,
            },
          }),
        );
        return 1;
      } catch (error: unknown) {
        const msg = error instanceof Error ? error.message : String(error);
        rec.error = msg;
        rec.settled = true;
        if (/body.*unusable|already.*used|disturbed|locked/i.test(msg)) {
          this.bodyErrors.push(`open #${String(seq)} (${name}): ${msg}`);
        }
        if (seq === this.#openSeq) {
          this.openedToken = null;
          this.openedName = null;
          this.openedTarget = null;
          this.dispatchEvent(
            new CustomEvent("error", { detail: { message: msg } }),
          );
        }
        throw error;
      }
    })();
    const tracked = work.then(
      () => undefined,
      () => undefined,
    );
    this.#inflight.add(tracked);
    void tracked.finally(() => {
      this.#inflight.delete(tracked);
    });
    return work;
  };

  close = async (): Promise<void> => {
    this.#openSeq += 1;
    this.closeCount += 1;
    this.#rejectMarkup("the document was closed");
    this.openedToken = null;
    this.openedName = null;
    this.openedTarget = null;
    await nextTick();
  };

  setMarkupMode = (): Promise<void> => {
    const delay = this.markupDelay;
    if (delay <= 0) {
      return Promise.resolve();
    }
    return new Promise<void>((resolve, reject) => {
      let settled = false;
      const fail = (err: Error) => {
        if (settled) return;
        settled = true;
        this.#pendingMarkupRejects.delete(fail);
        reject(err);
      };
      this.#pendingMarkupRejects.add(fail);
      void waitTicks(delay).then(() => {
        if (settled) return;
        settled = true;
        this.#pendingMarkupRejects.delete(fail);
        resolve();
      });
    });
  };

  newDocument = async (): Promise<ArrayBuffer> => {
    const tok = this.#nextNewToken();
    await waitTicks(this.newDocDelay);
    return bytesOf(tok);
  };

  revisions = (): Promise<never[]> => Promise.resolve([]);
  comments = (): Promise<never[]> => Promise.resolve([]);
  showView = (): void => undefined;
  setZoom = (): void => undefined;
  goToPage = (): void => undefined;
  focus = (): void => undefined;
  exportPdf = (): Promise<Blob> => Promise.resolve(new Blob(["%PDF"]));
  exportText = (): Promise<Blob> => Promise.resolve(new Blob(["txt"]));
  exportMarkdown = (): Promise<Blob> => Promise.resolve(new Blob(["# md"]));

  async drain(): Promise<void> {
    let guard = 0;
    while (this.#inflight.size > 0 && guard < 40) {
      guard += 1;
      await Promise.all([...this.#inflight]);
      await nextTick();
    }
  }
}

type DownloadVariant =
  | "chunked-ok"
  | "slow-ok"
  | "http-404"
  | "http-500"
  | "network-abort"
  | "network-error";

type LiveDownload = {
  readonly token: number;
  readonly name: string;
  readonly variant: DownloadVariant;
  readonly download: DocsDownload;
  readonly done: Promise<void>;
};

function makeDownload(
  token: number,
  name: string,
  variant: DownloadVariant,
): LiveDownload {
  let markDone: () => void = () => undefined;
  const done = new Promise<void>((resolve) => {
    markDone = resolve;
  });

  if (variant === "network-abort") {
    const response = (async () => {
      await waitTicks(2);
      markDone();
      throw new DOMException("The operation was aborted.", "AbortError");
    })();
    response.catch(() => undefined);
    return { token, name, variant, download: { response }, done };
  }

  if (variant === "network-error") {
    const response = (async () => {
      await waitTicks(2);
      markDone();
      throw new Error("connection reset");
    })();
    response.catch(() => undefined);
    return { token, name, variant, download: { response }, done };
  }

  if (variant === "http-404" || variant === "http-500") {
    const status = variant === "http-404" ? 404 : 500;
    const response = (async () => {
      await waitTicks(2);
      markDone();
      return new Response("err", { status });
    })();
    return { token, name, variant, download: { response }, done };
  }

  const payload = new Uint8Array(bytesOf(token));
  const chunks = variant === "slow-ok" ? 4 : 2;
  const chunkDelay = variant === "slow-ok" ? 2 : 1;
  let idx = 0;
  const stream = new ReadableStream<Uint8Array>({
    async pull(controller) {
      await waitTicks(chunkDelay);
      if (idx >= chunks) {
        controller.close();
        markDone();
        return;
      }
      const start = Math.floor((idx * payload.byteLength) / chunks);
      const end =
        idx === chunks - 1
          ? payload.byteLength
          : Math.floor(((idx + 1) * payload.byteLength) / chunks);
      idx += 1;
      controller.enqueue(payload.slice(start, end));
    },
    cancel() {
      markDone();
    },
  });

  const response = new Response(stream, {
    status: 200,
    headers: { "content-length": String(payload.byteLength) },
  });
  return {
    token,
    name,
    variant,
    download: { response: Promise.resolve(response), size: payload.byteLength },
    done,
  };
}

/** Creates a `File` whose `arrayBuffer()` resolves after `delay` ticks so concurrent opens can race. */
function makeSlowFile(token: number, name: string, delay: number): File {
  const buf = bytesOf(token);
  const file = new File([buf], name);
  file.arrayBuffer = async (): Promise<ArrayBuffer> => {
    await waitTicks(delay);
    return buf.slice(0);
  };
  return file;
}

type Act =
  | { op: "open-file"; delay: number; sameName: boolean }
  | { op: "open-download"; variant: DownloadVariant; sameName: boolean }
  | { op: "open-new"; sameName: boolean }
  | { op: "replace-bytes" }
  | { op: "rename"; failRemote: boolean }
  | { op: "set-target"; target: "word-win" | "word-mac" | "word-web" }
  | { op: "close" }
  | { op: "export-docx" }
  | { op: "set-markup-mode"; mode: MarkupMode }
  | { op: "dismiss-dialog" }
  | {
      op: "set-delays";
      markupDelay: number;
      keeperDelay: number;
      newDocDelay: number;
    };

type Problem = { readonly check: string; readonly text: string };

type DownloadOpenTracker = {
  readonly version: number;
  readonly token: number;
  readonly openCallsAtStart: number;
  targetSwitchesWhileDownloading: number;
  completedBytesObserved: boolean;
  checkedNoDoubleOpen: boolean;
};

type ProviderSnapshot = {
  publicValue: DocsContextValue;
  internal: DocsInternalValue;
};

type ProviderApp = {
  root: Root;
  container: HTMLDivElement;
  fakeEl: FakeDocsElement;
  slots: DelayedSlots;
  tab: MemoryTab;
  keeper: Keeper;
  latest: ProviderSnapshot | null;
  downloads: LiveDownload[];
  downloadTrackers: Map<number, DownloadOpenTracker>;
  /** Expected final outcome of the latest winning lifecycle action. */
  nextToken: number;
  bootMode: number;
  initialKeptToken: number | null;
  initialUrlToken: number | null;
  userActed: boolean;
  /** Latest expected active doc token/name/closed state when deterministic. */
  lastWinningOp:
    | { kind: "none" }
    | {
        kind: "open";
        token: number;
        name: string;
        isDownload: boolean;
        variant?: DownloadVariant;
      }
    | { kind: "closed" };
  /** Tracks exports recorded via URL.createObjectURL. */
  exportedBlobs: Blob[];
  origCreateObjectUrl: typeof URL.createObjectURL;
  origFetch: typeof globalThis.fetch;
  onUnhandled: (reason: unknown) => void;
  unhandledRejections: string[];
  /** Online invariant violations captured during render/actions. */
  onlineProblems: Problem[];
  /** Previous file snapshot seen by render observer to detect version bumps on download completion. */
  prevFile: OpenFile | null;
  /** Whether an unexpected non-abort failure happened on the current winning download. */
  expectFailureDialog: boolean;
  /** Dialog object reference before the latest winning op, so we only flag NEW error dialogs. */
  dialogBeforeLastOp: DocsContextValue["dialog"];
  /** Whether a rename remote callback is configured to fail for the next rename. */
  failNextRename: boolean;
};

type Snap = {
  hasFile: boolean;
  isDownloading: boolean;
  hasDialog: boolean;
  problems: Problem[];
};

function recordProblem(app: ProviderApp, check: string, text: string): void {
  if (!app.onlineProblems.some((p) => p.check === check && p.text === text)) {
    app.onlineProblems.push({ check, text });
  }
}

async function flushReact(ticks = 2): Promise<void> {
  for (let i = 0; i < ticks; i += 1) {
    await act(async () => {
      await nextTick();
    });
  }
}

async function settleAll(app: ProviderApp): Promise<void> {
  // Drain all downloads, fake element tasks, keeper writes, and React commits until quiet.
  for (let round = 0; round < 6; round += 1) {
    await act(async () => {
      await Promise.all(app.downloads.map((d) => d.done));
      await app.fakeEl.drain();
      await app.keeper.flush();
      await waitTicks(3);
    });
  }
  await flushReact(3);
}

function performSync(app: ProviderApp, actItem: Act): Promise<string> {
  const snap = app.latest;
  if (!snap) return Promise.resolve("unmounted");

  if (actItem.op === "set-delays") {
    app.fakeEl.markupDelay = actItem.markupDelay;
    app.fakeEl.newDocDelay = actItem.newDocDelay;
    app.slots.readDelay = actItem.keeperDelay;
    app.slots.writeDelay = actItem.keeperDelay;
    return Promise.resolve("delays-set");
  }

  if (actItem.op === "dismiss-dialog") {
    snap.publicValue.closeDialog();
    app.expectFailureDialog = false;
    return Promise.resolve("dismissed");
  }

  if (actItem.op === "export-docx") {
    const file = snap.internal.file;
    const beforeExports = app.exportedBlobs.length;
    const beforeDialog = snap.publicValue.dialog;
    snap.publicValue.calls.run("export-docx");
    const afterExports = app.exportedBlobs.length;
    if (file !== null && file.bytes === null && afterExports > beforeExports) {
      recordProblem(
        app,
        "export-while-downloading",
        `export('docx') triggered download while file.bytes === null for ${file.name}`,
      );
    }
    if (
      file !== null &&
      file.bytes === null &&
      beforeDialog === null &&
      app.latest?.publicValue.dialog !== null
    ) {
      recordProblem(
        app,
        "export-while-downloading",
        "export('docx') while downloading produced an error dialog",
      );
    }
    return Promise.resolve("exported");
  }

  if (actItem.op === "set-markup-mode") {
    snap.publicValue.review.setMarkupMode(actItem.mode);
    return Promise.resolve(`markup:${actItem.mode}`);
  }

  if (actItem.op === "set-target") {
    const file = snap.internal.file;
    if (file && file.bytes === null && file.download !== null) {
      const tracker = app.downloadTrackers.get(file.version);
      if (tracker && snap.publicValue.target !== actItem.target) {
        tracker.targetSwitchesWhileDownloading += 1;
      }
    }
    snap.publicValue.setTarget(actItem.target);
    return Promise.resolve(`target:${actItem.target}`);
  }

  if (actItem.op === "close") {
    app.userActed = true;
    app.expectFailureDialog = false;
    app.dialogBeforeLastOp = snap.publicValue.dialog;
    app.lastWinningOp = { kind: "closed" };
    snap.publicValue.calls.run("close");
    return Promise.resolve("closed");
  }

  if (actItem.op === "rename") {
    const file = snap.internal.file;
    if (!file) return Promise.resolve("no-file");
    const tok = ++app.nextToken;
    const nextName = `renamed-${String(tok)}.docx`;
    app.failNextRename = actItem.failRemote;
    const renamingWinningDoc =
      app.lastWinningOp.kind === "open" &&
      (tokenOf(file.bytes) === app.lastWinningOp.token ||
        (file.bytes === null &&
          app.lastWinningOp.isDownload &&
          file.name === app.lastWinningOp.name));
    snap.publicValue.calls.rename(nextName);
    if (
      !actItem.failRemote &&
      renamingWinningDoc &&
      app.lastWinningOp.kind === "open"
    ) {
      app.lastWinningOp = { ...app.lastWinningOp, name: nextName };
    }
    return Promise.resolve(`renamed:${nextName}`);
  }

  if (actItem.op === "replace-bytes") {
    const file = snap.internal.file;
    if (!file) return Promise.resolve("no-file");
    const tok = ++app.nextToken;
    app.userActed = true;
    app.expectFailureDialog = false;
    app.dialogBeforeLastOp = snap.publicValue.dialog;
    app.lastWinningOp = {
      kind: "open",
      token: tok,
      name: file.name,
      isDownload: false,
    };
    snap.internal.replaceBytes(bytesOf(tok));
    return Promise.resolve(`replaced:${String(tok)}`);
  }

  if (actItem.op === "open-file") {
    const tok = ++app.nextToken;
    const currentName = snap.internal.file?.name ?? null;
    const name =
      actItem.sameName && currentName
        ? currentName
        : `file-${String(tok)}.docx`;
    app.userActed = true;
    app.expectFailureDialog = false;
    app.dialogBeforeLastOp = snap.publicValue.dialog;
    app.lastWinningOp = { kind: "open", token: tok, name, isDownload: false };
    snap.publicValue.openFile(makeSlowFile(tok, name, actItem.delay));
    return Promise.resolve(`open-file:${String(tok)}`);
  }

  if (actItem.op === "open-download") {
    const tok = ++app.nextToken;
    const currentName = snap.internal.file?.name ?? null;
    const name =
      actItem.sameName && currentName ? currentName : `dl-${String(tok)}.docx`;
    const live = makeDownload(tok, name, actItem.variant);
    app.downloads.push(live);
    app.userActed = true;
    const isNonAbortFailure =
      actItem.variant === "http-404" ||
      actItem.variant === "http-500" ||
      actItem.variant === "network-error";
    app.expectFailureDialog = isNonAbortFailure;
    app.dialogBeforeLastOp = snap.publicValue.dialog;
    app.lastWinningOp = {
      kind: "open",
      token: tok,
      name,
      isDownload: true,
      variant: actItem.variant,
    };
    snap.publicValue.openDownload(name, live.download);
    return Promise.resolve(`open-download:${String(tok)}:${actItem.variant}`);
  }

  // `open-new`
  app.userActed = true;
  app.expectFailureDialog = false;
  snap.publicValue.calls.run("new");
  // Exact token will be assigned by FakeDocsElement.newDocument.
  app.lastWinningOp = { kind: "none" };
  return Promise.resolve("open-new");
}

async function round(app: ProviderApp, actions: Act[]): Promise<string[]> {
  // Apply delay adjustments first.
  for (const item of actions) {
    if (item.op === "set-delays") {
      await performSync(app, item);
    }
  }
  const replies: string[] = [];
  for (const item of actions) {
    if (item.op === "set-delays") {
      replies.push("delays-set");
      continue;
    }
    await act(async () => {
      replies.push(await performSync(app, item));
      await nextTick();
    });
  }
  await settleAll(app);
  return replies;
}

async function checkAtRest(app: ProviderApp): Promise<Problem[]> {
  const problems: Problem[] = [...app.onlineProblems];

  for (const msg of app.unhandledRejections) {
    problems.push({
      check: "no-unhandled-rejection",
      text: `unhandled rejection: ${msg}`,
    });
  }

  // (e) Mid-download target switch: never throw "Body is unusable"
  for (const err of app.fakeEl.bodyErrors) {
    problems.push({
      check: "mid-download-target-switch",
      text: err,
    });
  }

  // (e) Mid-download target switch: each downloaded token persisted to Keeper at most once
  const writeCounts = new Map<number, number>();
  for (const tok of app.slots.keepWriteTokens) {
    writeCounts.set(tok, (writeCounts.get(tok) ?? 0) + 1);
  }
  for (const tracker of app.downloadTrackers.values()) {
    if (
      tracker.targetSwitchesWhileDownloading > 0 &&
      tracker.completedBytesObserved
    ) {
      const writes = writeCounts.get(tracker.token) ?? 0;
      if (writes !== 1) {
        problems.push({
          check: "mid-download-target-switch",
          text: `download token ${String(tracker.token)} with ${String(tracker.targetSwitchesWhileDownloading)} mid-download target switch(es) persisted ${String(writes)} times (expected 1)`,
        });
      }
    }
  }

  const snap = app.latest;
  if (!snap) return problems;

  const file = snap.internal.file;
  const state = snap.publicValue.state;
  const dialog = snap.publicValue.dialog;
  const kept = await app.keeper.load();

  // (a) Coherent single open doc: file state, UI state, fake element, and Keeper must agree at rest.
  if (file !== null) {
    if (state.name !== file.name) {
      problems.push({
        check: "coherent-single-doc",
        text: `state.name="${String(state.name)}" disagrees with file.name="${file.name}"`,
      });
    }
    if (file.download !== null) {
      problems.push({
        check: "coherent-single-doc",
        text: `file.download is still non-null at rest for ${file.name}`,
      });
    }
    if (file.bytes === null) {
      problems.push({
        check: "coherent-single-doc",
        text: `file.bytes is null at rest for ${file.name}`,
      });
    }
    const fileTok = tokenOf(file.bytes);
    if (fileTok !== null && app.fakeEl.openedToken !== fileTok) {
      problems.push({
        check: "coherent-single-doc",
        text: `element opened token=${String(app.fakeEl.openedToken)} disagrees with file token=${String(fileTok)} (${file.name})`,
      });
    }
    if (app.fakeEl.openedTarget !== snap.publicValue.target) {
      problems.push({
        check: "coherent-single-doc",
        text: `element opened target="${String(app.fakeEl.openedTarget)}" disagrees with provider target="${snap.publicValue.target}"`,
      });
    }
    if (!kept) {
      problems.push({
        check: "coherent-single-doc",
        text: `Keeper has no kept doc at rest while file="${file.name}" (token=${String(fileTok)}) is open`,
      });
    } else {
      if (kept.name !== file.name) {
        problems.push({
          check: "coherent-single-doc",
          text: `Keeper kept name="${kept.name}" disagrees with file.name="${file.name}"`,
        });
      }
      const keptTok = tokenOf(kept.bytes);
      if (fileTok !== null && keptTok !== fileTok) {
        problems.push({
          check: "coherent-single-doc",
          text: `Keeper kept token=${String(keptTok)} disagrees with file token=${String(fileTok)} (${file.name})`,
        });
      }
    }
  } else {
    // No file open at rest
    if (state.name !== null) {
      problems.push({
        check: "coherent-single-doc",
        text: `state.name="${state.name}" while file is null`,
      });
    }
    if (app.fakeEl.openedToken !== null) {
      problems.push({
        check: "coherent-single-doc",
        text: `element still has opened token=${String(app.fakeEl.openedToken)} while file is null`,
      });
    }
    if (kept !== null && app.userActed) {
      problems.push({
        check: "coherent-single-doc",
        text: `Keeper still restores "${kept.name}" (token=${String(tokenOf(kept.bytes))}) after doc closed/failed`,
      });
    }
  }

  const newFileErrorDialog =
    dialog !== null &&
    dialog !== app.dialogBeforeLastOp &&
    typeof dialog === "object" &&
    dialog.title === "The file cannot be opened"
      ? dialog
      : null;

  // (c) Zero stale overwrites & (d) Failed vs aborted download
  if (app.lastWinningOp.kind === "closed") {
    if (file !== null) {
      problems.push({
        check: "no-stale-overwrite",
        text: `expected closed (file === null), but "${file.name}" (token=${String(tokenOf(file.bytes))}) overwrote/resurrected it`,
      });
    }
    if (newFileErrorDialog !== null) {
      problems.push({
        check: "failed-vs-aborted-download",
        text: `unexpected error dialog after close: "${newFileErrorDialog.problem}"`,
      });
    }
  } else if (app.lastWinningOp.kind === "open") {
    const win = app.lastWinningOp;
    const isNonAbortFailure =
      win.isDownload &&
      (win.variant === "http-404" ||
        win.variant === "http-500" ||
        win.variant === "network-error");
    const isAbort = win.isDownload && win.variant === "network-abort";

    if (isNonAbortFailure) {
      if (file !== null) {
        problems.push({
          check: "failed-vs-aborted-download",
          text: `non-aborted download failure (${String(win.variant)}) did not close doc (still showing "${file.name}")`,
        });
      }
      if (app.expectFailureDialog && newFileErrorDialog === null) {
        problems.push({
          check: "failed-vs-aborted-download",
          text: `non-aborted download failure (${String(win.variant)}) did not show an error dialog`,
        });
      }
    } else if (isAbort) {
      if (newFileErrorDialog !== null) {
        problems.push({
          check: "failed-vs-aborted-download",
          text: `aborted download showed spurious error dialog: "${newFileErrorDialog.problem}"`,
        });
      }
    } else {
      // Winning op should succeed with win.token and win.name
      if (file === null) {
        problems.push({
          check: "no-stale-overwrite",
          text: `expected winning open "${win.name}" (token=${String(win.token)}), but file is null`,
        });
      } else {
        const tok = tokenOf(file.bytes);
        if (tok !== win.token) {
          problems.push({
            check: "no-stale-overwrite",
            text: `expected winning token=${String(win.token)} ("${win.name}"), got token=${String(tok)} ("${file.name}")`,
          });
        }
        if (file.name !== win.name) {
          problems.push({
            check: "no-stale-overwrite",
            text: `expected winning name="${win.name}", got "${file.name}"`,
          });
        }
      }
      if (newFileErrorDialog !== null) {
        problems.push({
          check: "no-stale-overwrite",
          text: `spurious error dialog while winning open "${win.name}" succeeded: "${newFileErrorDialog.problem}"`,
        });
      }
    }
  }

  return problems;
}

function observeCommittedFile(app: ProviderApp, cur: OpenFile | null): void {
  const prev = app.prevFile;
  app.prevFile = cur;

  if (cur && cur.bytes === null && cur.download !== null) {
    if (!app.downloadTrackers.has(cur.version)) {
      const matchingDl = app.downloads.find((d) => d.download === cur.download);
      app.downloadTrackers.set(cur.version, {
        version: cur.version,
        token: matchingDl?.token ?? -1,
        openCallsAtStart: app.fakeEl.openCalls.length,
        targetSwitchesWhileDownloading: 0,
        completedBytesObserved: false,
        checkedNoDoubleOpen: false,
      });
    }
  }

  if (
    prev &&
    cur &&
    prev.docKey === cur.docKey &&
    prev.bytes === null &&
    prev.download !== null &&
    cur.bytes !== null &&
    cur.download === null
  ) {
    const tracker = app.downloadTrackers.get(prev.version);
    if (
      tracker &&
      !tracker.checkedNoDoubleOpen &&
      tokenOf(cur.bytes) === tracker.token
    ) {
      tracker.completedBytesObserved = true;
      tracker.checkedNoDoubleOpen = true;
      if (cur.version !== prev.version) {
        recordProblem(
          app,
          "no-double-open-on-download",
          `download completion incremented file.version from ${String(prev.version)} to ${String(cur.version)}`,
        );
      }
      const extraOpens =
        app.fakeEl.openCalls.length -
        tracker.openCallsAtStart -
        tracker.targetSwitchesWhileDownloading;
      // At start, useLayoutEffect may or may not have run before this useEffect captured openCallsAtStart,
      // so count calls with this exact download vs calls after bytes arrived: check no bytes-open happened.
      const bytesOpensForDoc = app.fakeEl.openCalls
        .slice(tracker.openCallsAtStart)
        .filter((c) => c.kind === "bytes" && c.name === cur.name);
      if (bytesOpensForDoc.length > 0 && extraOpens > 0) {
        recordProblem(
          app,
          "no-double-open-on-download",
          `download completion for ${cur.name} triggered an extra el.open(bytes) call`,
        );
      }
    }
  }
}

function Harness({
  fakeEl,
  onSnapshot,
  onCommit,
}: {
  fakeEl: FakeDocsElement;
  onSnapshot: (snap: ProviderSnapshot) => void;
  onCommit: (file: OpenFile | null) => void;
}): null {
  const publicValue = useDocs();
  const internal = useDocsInternal();
  const { attachElement, file } = internal;

  // Attach fake element once on mount.
  useEffect(() => {
    return attachElement(fakeEl as unknown as FOfficeDocsElement);
  }, [attachElement, fakeEl]);

  // Publish latest snapshot and check (b) no double-open on download completion after every commit.
  useEffect(() => {
    onSnapshot({ publicValue, internal });
    onCommit(file);
  });

  return null;
}

const providerHost = host<ProviderApp, Act, string, Snap>({
  open: async (ctx) => {
    const bootMode = Number(ctx.seed % 4n);
    const url =
      bootMode === 2 || bootMode === 3
        ? "http://localhost/docs/?file=files/url-boot.docx"
        : "http://localhost/docs/";
    resetTearDom(url);

    const slots = new DelayedSlots();
    const tab = new MemoryTab();
    const locks = new MemoryLocks();
    const keeper = new Keeper(Promise.resolve(slots), {
      delay: 1_000_000,
      tab,
      locks,
    });

    let initialKeptToken: number | null = null;
    if (bootMode === 1 || bootMode === 2) {
      // Seed Keeper before mount, then slow down reads so initial keeper.load() races with actions!
      initialKeptToken = 1;
      await keeper.keep("kept-initial.docx", bytesOf(initialKeptToken));
      slots.keepWriteTokens = [];
      slots.readDelay = 3;
    }

    const tokenBox = { value: 10 };
    const fakeEl = new FakeDocsElement(() => ++tokenBox.value);

    const exportedBlobs: Blob[] = [];
    const origCreateObjectUrl = URL.createObjectURL;
    URL.createObjectURL = (obj: Blob | MediaSource): string => {
      if (obj instanceof Blob) exportedBlobs.push(obj);
      return `blob:tear-export-${String(exportedBlobs.length)}`;
    };

    const downloads: LiveDownload[] = [];
    let initialUrlToken: number | null = null;
    const origFetch = globalThis.fetch;
    if (bootMode === 2 || bootMode === 3) {
      initialUrlToken = 2;
      const urlDl = makeDownload(initialUrlToken, "url-boot.docx", "slow-ok");
      downloads.push(urlDl);
      globalThis.fetch = () => Promise.resolve(urlDl.download.response);
    }

    const unhandledRejections: string[] = [];
    const onUnhandled = (reason: unknown): void => {
      unhandledRejections.push(
        reason instanceof Error ? reason.message : String(reason),
      );
    };
    process.on("unhandledRejection", onUnhandled);

    const container = document.createElement("div");
    document.body.append(container);
    const root = createRoot(container);

    const app: ProviderApp = {
      root,
      container,
      fakeEl,
      slots,
      tab,
      keeper,
      latest: null,
      downloads,
      downloadTrackers: new Map(),
      get nextToken() {
        return tokenBox.value;
      },
      set nextToken(v: number) {
        tokenBox.value = v;
      },
      bootMode,
      initialKeptToken,
      initialUrlToken,
      userActed: false,
      lastWinningOp: { kind: "none" },
      exportedBlobs,
      origCreateObjectUrl,
      origFetch,
      onUnhandled,
      unhandledRejections,
      onlineProblems: [],
      prevFile: null,
      expectFailureDialog: false,
      dialogBeforeLastOp: null,
      failNextRename: false,
    };

    // Mount WITHOUT waiting for keeper.load() or ?file= to finish so step 1 races with them!
    await act(async () => {
      root.render(
        createElement(DocsProvider, {
          keeper,
          readUrlParams: true,
          review: { enabled: true, initialMarkupMode: "no-markup" },
          rename: {
            onRename: async () => {
              const shouldFail = app.failNextRename;
              app.failNextRename = false;
              await nextTick();
              if (shouldFail) throw new Error("server refused rename");
            },
          },
          children: createElement(Harness, {
            fakeEl,
            onSnapshot: (snap) => {
              app.latest = snap;
            },
            onCommit: (file) => {
              observeCommittedFile(app, file);
            },
          }),
        }),
      );
      await Promise.resolve();
    });

    return app;
  },

  act: async (app, item) => {
    let reply = "noop";
    await act(async () => {
      reply = await performSync(app, item);
    });
    await settleAll(app);
    return reply;
  },

  round: (app, actions) => round(app, actions),

  observe: async (app) => {
    // At boot (step 0 before any user action), settle if no actions ran yet? No — keep boot
    // pending for step 1 so step 1 races with keeper.load() / ?file=! Only run full rest
    // assertions once a step has run (or observe online problems at step 0).
    const problems =
      app.userActed || (app.downloads.length === 0 && app.bootMode === 0)
        ? await checkAtRest(app)
        : [...app.onlineProblems];
    const file = app.latest?.internal.file ?? null;
    return {
      hasFile: file !== null,
      isDownloading:
        file !== null && file.bytes === null && file.download !== null,
      hasDialog: app.latest?.publicValue.dialog !== null,
      problems,
    };
  },

  close: async (app) => {
    await act(async () => {
      app.root.unmount();
      await nextTick();
    });
    URL.createObjectURL = app.origCreateObjectUrl;
    globalThis.fetch = app.origFetch;
    process.off("unhandledRejection", app.onUnhandled);
    resetTearDom();
  },
});

function choices(snap: Snap): Choice<Act>[] {
  const list: Choice<Act>[] = [
    generated<Act>(
      "open-file",
      g.object({
        op: "open-file",
        delay: g.int(0, 4),
        sameName: g.bool(),
      }),
      5,
    ),
    generated<Act>(
      "open-download",
      g.object({
        op: "open-download",
        variant: g.element<DownloadVariant>([
          "chunked-ok",
          "slow-ok",
          "http-404",
          "http-500",
          "network-abort",
          "network-error",
        ]),
        sameName: g.bool(),
      }),
      5,
    ),
    generated<Act>(
      "open-new",
      g.object({ op: "open-new", sameName: g.bool() }),
      3,
    ),
    generated<Act>(
      "set-target",
      g.object({
        op: "set-target",
        target: g.element(["word-win", "word-mac", "word-web"] as const),
      }),
      3,
    ),
    choice<Act>({ op: "close" }, 3),
    generated<Act>(
      "set-markup-mode",
      g.object({
        op: "set-markup-mode",
        mode: g.element<MarkupMode>([
          "no-markup",
          "simple-markup",
          "all-markup",
          "original",
        ]),
      }),
      2,
    ),
    generated<Act>(
      "set-delays",
      g.object({
        op: "set-delays",
        markupDelay: g.int(0, 3),
        keeperDelay: g.int(0, 3),
        newDocDelay: g.int(0, 4),
      }),
      2,
    ),
    choice<Act>({ op: "export-docx" }, 2),
  ];

  if (snap.hasFile) {
    list.push(
      choice<Act>({ op: "replace-bytes" }, 3),
      generated<Act>(
        "rename",
        g.object({
          op: "rename",
          failRemote: g.element([false, false, true]),
        }),
        3,
      ),
    );
  }
  if (snap.hasDialog) {
    list.push(choice<Act>({ op: "dismiss-dialog" }, 2));
  }

  return list;
}

export default test<
  Act,
  Record<string, never>,
  { provider: typeof providerHost }
>({
  id: "provider-lifecycle",
  maxSteps: 12,
  concurrency: 3,
  hosts: { provider: providerHost },
  state: () => ({}),
  choices: (w) => choices(w.snapshots.provider),
  act(w, item) {
    w.hosts.provider.send(item);
  },
  check(w) {
    for (const problem of w.snapshots.provider.problems) {
      assert(false, problem.check, problem.text);
    }
  },
});
