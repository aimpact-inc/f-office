import { afterEach, describe, expect, it, vi } from "vitest";
import {
  defineFOfficeDocsElement,
  FOfficeDocsElement,
  type DocsDownload,
  type DocsEvents,
  type OpenProgress,
} from "@f-office/docs";
import { leavePage } from "./page-mount.js";

const RECYCLE_MEMORY_BYTES = 128 * 1024 * 1024;

type WorkerLike = ReturnType<typeof FOfficeDocsElement.createWorker>;
type ToWorker = Parameters<WorkerLike["postMessage"]>[0];
type FromWorker = Parameters<NonNullable<WorkerLike["onmessage"]>>[0]["data"];
type Frame = Extract<FromWorker, { kind: "frame" }>["frame"];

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

class MockWorker implements WorkerLike {
  onmessage: ((event: MessageEvent<FromWorker>) => void) | null = null;
  readonly sent: ToWorker[] = [];
  terminated = false;
  onMessageHandler: ((msg: ToWorker, worker: MockWorker) => void) | null = null;

  postMessage = (message: ToWorker): void => {
    this.sent.push(message);
    this.onMessageHandler?.(message, this);
  };

  terminate = (): void => {
    this.terminated = true;
  };

  emit(data: FromWorker): void {
    if (this.terminated) return;
    this.onmessage?.({ data } as MessageEvent<FromWorker>);
  }
}

function shadowControls(el: FOfficeDocsElement) {
  const root = el.shadowRoot!;
  const pager = root.querySelector(".pager")!;
  return {
    name: root.querySelector(".name")!.textContent,
    status: root.querySelector(".status")!.textContent,
    count: pager.querySelector("span")!.textContent,
    page: pager.querySelector<HTMLInputElement>("input")!,
  };
}

function mountViewer(
  handler: (msg: ToWorker, worker: MockWorker, workerIndex: number) => void,
) {
  defineFOfficeDocsElement();
  const workers: MockWorker[] = [];
  FOfficeDocsElement.createWorker = () => {
    const worker = new MockWorker();
    const index = workers.length;
    worker.onMessageHandler = (msg, w) => handler(msg, w, index);
    workers.push(worker);
    return worker;
  };
  const el = document.createElement("f-office-docs") as FOfficeDocsElement;
  el.fontSource = () => Promise.resolve([]);
  document.body.append(el);
  return { el, workers };
}

afterEach(() => {
  FOfficeDocsElement.clock = undefined;
  leavePage();
});

describe("FOfficeViewer lifecycle race regressions", () => {
  it("clears toolbar name, status, page count, and page input on close (including mid-download)", async () => {
    const { el } = mountViewer((msg, worker) => {
      if (msg.kind === "init") {
        worker.emit({ kind: "ready", reqId: msg.reqId });
      } else if (msg.kind === "needs" || msg.kind === "fonts") {
        worker.emit({ kind: "needs", reqId: msg.reqId, needs: [] });
      } else if (msg.kind === "open") {
        worker.emit({
          kind: "opened",
          reqId: msg.reqId,
          pageCount: 5,
          outline: [],
          zoomSteps: [1],
          smallestZoom: 0.25,
          complete: true,
          empty: false,
          fontsSkipped: 0,
        });
        worker.emit({ kind: "frame", frame: makeFrame(3, 5) });
      } else if (msg.kind === "close") {
        worker.emit({ kind: "closed", reqId: msg.reqId, memoryBytes: 1024 });
      }
    });

    await el.open(new Uint8Array([1, 2, 3]), "report.docx");
    expect(shadowControls(el).name).toBe("report.docx");
    expect(shadowControls(el).count).toBe("5");
    expect(shadowControls(el).page.value).toBe("4");

    await el.close();
    expect(shadowControls(el).name).toBe("");
    expect(shadowControls(el).status).toBe("");
    expect(shadowControls(el).count).toBe("");
    expect(shadowControls(el).page.value).toBe("");
    expect(shadowControls(el).page.max).toBe("");

    // Closing while a download is in flight must also clear "Downloading…" and filename.
    let releaseResponse: ((res: Response) => void) | undefined;
    const download: DocsDownload = {
      response: new Promise<Response>((resolve) => {
        releaseResponse = resolve;
      }),
    };
    const pendingOpen = el.open(download, "slow.docx").catch(() => undefined);
    await Promise.resolve();
    expect(shadowControls(el).status).toBe("Downloading…");
    await el.close();
    expect(shadowControls(el).name).toBe("");
    expect(shadowControls(el).status).toBe("");
    releaseResponse?.(new Response(new Uint8Array([1]), { status: 200 }));
    await pendingOpen;
  });

  it("drops stale progress messages after complete:true, after close, and from superseded opens", async () => {
    const { el, workers } = mountViewer((msg, worker) => {
      if (msg.kind === "init") {
        worker.emit({ kind: "ready", reqId: msg.reqId });
      } else if (msg.kind === "needs" || msg.kind === "fonts") {
        worker.emit({ kind: "needs", reqId: msg.reqId, needs: [] });
      } else if (msg.kind === "open") {
        worker.emit({
          kind: "opened",
          reqId: msg.reqId,
          pageCount: 2,
          outline: [],
          zoomSteps: [1],
          smallestZoom: 0.25,
          complete: true,
          empty: false,
          fontsSkipped: 0,
        });
        worker.emit({
          kind: "progress",
          progress: {
            stage: "render",
            fraction: 1,
            pagesReady: 2,
            complete: true,
          },
        });
      } else if (msg.kind === "close") {
        worker.emit({ kind: "closed", reqId: msg.reqId, memoryBytes: 1024 });
      }
    });

    const events: OpenProgress[] = [];
    el.addEventListener("progress", (ev: Event) => {
      events.push((ev as CustomEvent<DocsEvents["progress"]>).detail);
    });

    await el.open(new Uint8Array([1]), "first.docx");
    const countAfterComplete = events.length;
    expect(events.at(-1)?.complete).toBe(true);
    expect(events.at(-1)?.fraction).toBe(1);

    // Late layout progress arriving after complete:true must be ignored (must not rewind to 0.99).
    workers[0]!.emit({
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
    expect(events.length).toBe(countAfterComplete);

    // Progress arriving while closed must also be ignored.
    await el.close();
    workers[0]!.emit({
      kind: "progress",
      progress: {
        stage: "scan",
        fraction: null,
        pagesReady: 0,
        complete: false,
      },
    });
    expect(events.length).toBe(countAfterComplete);
  });

  it("closes a leaked worker session when a superseded open finishes before a failing download", async () => {
    let releaseOpen1: (() => void) | undefined;
    let closeCalls = 0;
    const { el } = mountViewer((msg, worker) => {
      if (msg.kind === "init") {
        worker.emit({ kind: "ready", reqId: msg.reqId });
      } else if (msg.kind === "needs" || msg.kind === "fonts") {
        worker.emit({ kind: "needs", reqId: msg.reqId, needs: [] });
      } else if (msg.kind === "open") {
        releaseOpen1 = () => {
          worker.emit({
            kind: "opened",
            reqId: msg.reqId,
            pageCount: 1,
            outline: [],
            zoomSteps: [1],
            smallestZoom: 0.25,
            complete: true,
            empty: false,
            fontsSkipped: 0,
          });
        };
      } else if (msg.kind === "close") {
        closeCalls += 1;
        worker.emit({ kind: "closed", reqId: msg.reqId, memoryBytes: 1024 });
      }
    });

    const open1 = el
      .open(new Uint8Array([1]), "one.docx")
      .catch(() => undefined);
    await vi.waitFor(() => {
      expect(releaseOpen1).toBeDefined();
    });

    // Supersede open1 with a download that fails HTTP 404 before posting `{ kind: "open" }`.
    const open2 = el
      .open(
        { response: Promise.resolve(new Response("nope", { status: 404 })) },
        "two.docx",
      )
      .catch(() => undefined);
    releaseOpen1?.();
    await Promise.all([open1, open2]);

    expect(closeCalls).toBeGreaterThanOrEqual(1);
    await el.close();
    expect(closeCalls).toBeGreaterThanOrEqual(1);
  });

  it("resets page input to 1 on shorter doc open and ignores out-of-bounds stale frames", async () => {
    let nextPages = 5;
    const { el, workers } = mountViewer((msg, worker) => {
      if (msg.kind === "init") {
        worker.emit({ kind: "ready", reqId: msg.reqId });
      } else if (msg.kind === "needs" || msg.kind === "fonts") {
        worker.emit({ kind: "needs", reqId: msg.reqId, needs: [] });
      } else if (msg.kind === "open") {
        worker.emit({
          kind: "opened",
          reqId: msg.reqId,
          pageCount: nextPages,
          outline: [],
          zoomSteps: [1],
          smallestZoom: 0.25,
          complete: true,
          empty: false,
          fontsSkipped: 0,
        });
      }
    });

    await el.open(new Uint8Array([1]), "long.docx");
    workers[0]!.emit({ kind: "frame", frame: makeFrame(4, 5) });
    expect(shadowControls(el).page.value).toBe("5");

    // Open a 1-page doc; before its frame arrives, page input must already reset to "1".
    nextPages = 1;
    await el.open(new Uint8Array([2]), "short.docx");
    expect(shadowControls(el).page.value).toBe("1");
    expect(shadowControls(el).page.max).toBe("1");

    // A stale out-of-bounds frame (page 4 of 5) must be ignored.
    workers[0]!.emit({ kind: "frame", frame: makeFrame(4, 5) });
    expect(el.currentPage).toBe(0);
    expect(shadowControls(el).page.value).toBe("1");
  });

  it("defers memory-cap worker recycle if a newer open started while close was in flight", async () => {
    let releaseClose: (() => void) | undefined;
    const { el, workers } = mountViewer((msg, worker) => {
      if (msg.kind === "init") {
        worker.emit({ kind: "ready", reqId: msg.reqId });
      } else if (msg.kind === "needs" || msg.kind === "fonts") {
        worker.emit({ kind: "needs", reqId: msg.reqId, needs: [] });
      } else if (msg.kind === "open") {
        worker.emit({
          kind: "opened",
          reqId: msg.reqId,
          pageCount: 1,
          outline: [],
          zoomSteps: [1],
          smallestZoom: 0.25,
          complete: true,
          empty: false,
          fontsSkipped: 0,
        });
      } else if (msg.kind === "close") {
        releaseClose = () => {
          worker.emit({
            kind: "closed",
            reqId: msg.reqId,
            memoryBytes: RECYCLE_MEMORY_BYTES + 4096,
          });
        };
      }
    });

    await el.open(new Uint8Array([1]), "first.docx");
    const closing = el.close().catch(() => undefined);
    await vi.waitFor(() => {
      expect(releaseClose).toBeDefined();
    });

    // Start a newer download open while `"closed"` is still in flight; when high-memory `"closed"`
    // arrives before the download finishes, it must NOT terminate the worker underneath the open.
    let resolveDownload: ((r: Response) => void) | undefined;
    const opening = el.open(
      {
        response: new Promise<Response>((resolve) => {
          resolveDownload = resolve;
        }),
      },
      "second.docx",
    );
    releaseClose?.();
    await closing;
    expect(workers.length).toBe(1);
    expect(workers[0]!.terminated).toBe(false);

    resolveDownload?.(new Response(new Uint8Array([2]), { status: 200 }));
    await expect(opening).resolves.toBe(1);
    expect(workers.length).toBe(1);

    // The deferred memory cap still recycles on the subsequent open cleanly.
    await expect(el.open(new Uint8Array([3]), "third.docx")).resolves.toBe(1);
    expect(workers.length).toBe(2);
    expect(workers[0]!.terminated).toBe(true);
  });

  it("skips invoking fontSource when needs is empty and cancels aborted download stream body", async () => {
    const fontSpy = vi.fn(() => Promise.reject(new Error("CDN offline")));
    const { el } = mountViewer((msg, worker) => {
      if (msg.kind === "init") {
        worker.emit({ kind: "ready", reqId: msg.reqId });
      } else if (msg.kind === "needs" || msg.kind === "fonts") {
        worker.emit({ kind: "needs", reqId: msg.reqId, needs: [] });
      } else if (msg.kind === "open") {
        worker.emit({
          kind: "opened",
          reqId: msg.reqId,
          pageCount: 1,
          outline: [],
          zoomSteps: [1],
          smallestZoom: 0.25,
          complete: true,
          empty: false,
          fontsSkipped: 0,
        });
      } else if (msg.kind === "close") {
        worker.emit({ kind: "closed", reqId: msg.reqId, memoryBytes: 1024 });
      }
    });
    el.fontSource = fontSpy;

    // Document needing zero fonts opens cleanly even if fontSource would reject.
    await expect(el.open(new Uint8Array([1]), "nofonts.docx")).resolves.toBe(1);
    expect(fontSpy).not.toHaveBeenCalled();

    // Aborting a download whose response resolves late still cancels its ReadableStream body.
    let streamCancelled = false;
    const stream = new ReadableStream<Uint8Array>({
      pull() {
        return new Promise(() => undefined);
      },
      cancel() {
        streamCancelled = true;
      },
    });
    let resolveResp: ((r: Response) => void) | undefined;
    const pending = el
      .open(
        {
          response: new Promise<Response>((r) => {
            resolveResp = r;
          }),
        },
        "aborted.docx",
      )
      .catch(() => undefined);
    await el.close();
    resolveResp?.(new Response(stream, { status: 200 }));
    await pending;
    expect(streamCancelled).toBe(true);
  });
});
