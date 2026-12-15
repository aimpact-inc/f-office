import type { FontNeed } from "@f-office/core";
import { describe, expect, it, vi } from "vitest";
import { OLE_MAGIC, ZIP_MAGIC } from "../src/errors.js";
import {
  CONVERSION_ERROR_KINDS,
  CONVERSION_STAGES,
  createBatchConverter,
  type ConversionStage,
  type FontCache,
} from "../src/index.js";

interface FakeWorkerBehavior {
  readonly delayMs?: number;
  readonly initDelayMs?: number;
  readonly hang?: boolean;
  readonly memoryBytes?: number;
  readonly warnings?: string[];
  readonly pageCount?: number;
  readonly failInitMessage?: string;
  readonly failOpenMessage?: string;
  readonly onInitStart?: () => void;
  readonly onInitEnd?: () => void;
  readonly fontNeedsFirstPass?: Array<{
    family: string | null;
    tried: string[];
  }>;
  readonly fontNeedsAfterOpen?: Array<{
    family: string | null;
    tried: string[];
  }>;
}

class FakeCoreWorker {
  readonly listeners = new Set<(event: MessageEvent) => void>();
  terminated = false;
  addFontCalls = 0;
  openCalls = 0;
  #behavior: FakeWorkerBehavior;
  #nextDocId = 1;

  constructor(behavior: FakeWorkerBehavior = {}) {
    this.#behavior = behavior;
  }

  addEventListener(
    type: string,
    listener: (event: MessageEvent) => void,
  ): void {
    if (type === "message") {
      this.listeners.add(listener);
    }
  }

  removeEventListener(
    type: string,
    listener: (event: MessageEvent) => void,
  ): void {
    if (type === "message") {
      this.listeners.delete(listener);
    }
  }

  terminate(): void {
    this.terminated = true;
    this.listeners.clear();
  }

  postMessage(msg: { id: number; op: string; [key: string]: unknown }): void {
    if (this.terminated || this.#behavior.hang) {
      return;
    }
    const delay =
      msg.op === "init" && this.#behavior.initDelayMs !== undefined
        ? this.#behavior.initDelayMs
        : (this.#behavior.delayMs ?? 0);
    if (msg.op === "init") {
      this.#behavior.onInitStart?.();
    }
    setTimeout(() => {
      if (this.terminated) {
        return;
      }
      const reply = (payload: {
        id: number;
        ok: boolean;
        value?: unknown;
        error?: string;
      }) => {
        for (const listener of this.listeners) {
          listener({ data: payload } as MessageEvent);
        }
      };

      switch (msg.op) {
        case "init":
          this.#behavior.onInitEnd?.();
          if (this.#behavior.failInitMessage) {
            reply({
              id: msg.id,
              ok: false,
              error: this.#behavior.failInitMessage,
            });
            return;
          }
          reply({ id: msg.id, ok: true, value: undefined });
          return;
        case "fontsNeededFile":
          if ("target" in msg) {
            reply({ id: msg.id, ok: false, error: "stale target field" });
            return;
          }
          reply({
            id: msg.id,
            ok: true,
            value: this.#behavior.fontNeedsFirstPass ?? [
              { family: "Calibri", tried: ["Calibri", "Carlito"] },
            ],
          });
          return;
        case "addFont":
          this.addFontCalls += 1;
          reply({ id: msg.id, ok: true, value: 1 });
          return;
        case "openDocxFile": {
          if (this.#behavior.failOpenMessage) {
            reply({
              id: msg.id,
              ok: false,
              error: this.#behavior.failOpenMessage,
            });
            return;
          }
          this.openCalls += 1;
          const id = this.#nextDocId++;
          const remaining =
            this.openCalls === 1
              ? (this.#behavior.fontNeedsAfterOpen ?? [])
              : [];
          reply({
            id: msg.id,
            ok: true,
            value: {
              id,
              pageCount: this.#behavior.pageCount ?? 3,
              pageSizes: [{ width: 612, height: 792 }],
              outline: [],
              warnings: this.#behavior.warnings ?? [],
              fontNeeds: remaining,
            },
          });
          return;
        }
        case "writePdfBlob":
          reply({
            id: msg.id,
            ok: true,
            value: new Blob(["%PDF-1.7\nmock\n%%EOF\n"], {
              type: "application/pdf",
            }),
          });
          return;
        case "closeDocx":
        case "dispose":
          reply({ id: msg.id, ok: true, value: undefined });
          return;
        case "memoryBytes":
          reply({
            id: msg.id,
            ok: true,
            value: this.#behavior.memoryBytes ?? 16 * 1024 * 1024,
          });
          return;
        default:
          reply({ id: msg.id, ok: false, error: `unknown op ${msg.op}` });
      }
    }, delay);
  }
}

function makeFakeDocx(name = "report.docx"): File {
  return new File([ZIP_MAGIC, new Uint8Array(64)], name, {
    type: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  });
}

async function waitFor(
  predicate: () => boolean,
  timeoutMs = 2000,
): Promise<void> {
  const start = Date.now();
  while (!predicate()) {
    if (Date.now() - start > timeoutMs) {
      throw new Error("Timed out waiting for converter condition");
    }
    await new Promise((r) => setTimeout(r, 10));
  }
}

describe("createBatchConverter + ConversionWorkerPool", () => {
  it("converts a batch in order with monotonic progress, font dedup, and collision suffixing", async () => {
    const workers: FakeCoreWorker[] = [];
    const fontCache: FontCache = {
      baseUrl: "/fonts",
      cacheName: "test-v1",
      resolveNeeds: vi.fn((needs: readonly FontNeed[]) =>
        Promise.resolve(
          needs.map((n) => ({
            key: `${n.family ?? "default"}/regular.ttf`,
            family: n.family ?? "Carlito",
            filename: "regular.ttf",
            bytes: new Uint8Array([0, 1, 0, 0]),
          })),
        ),
      ),
      preloadCommon: vi.fn(() =>
        Promise.resolve([
          {
            key: "Calibri/regular.ttf",
            family: "Carlito",
            filename: "regular.ttf",
            bytes: new Uint8Array([0, 1, 0, 0]),
          },
        ]),
      ),
      clear: vi.fn(() => Promise.resolve()),
    };

    const converter = createBatchConverter({
      poolSize: 1,
      fontCache,
      recycleAfterEveryFile: false,
      spawnWorker: () => {
        const w = new FakeCoreWorker({
          delayMs: 5,
          pageCount: 4,
          warnings: ["font-substituted: MissingFont -> Carlito"],
          fontNeedsAfterOpen: [{ family: "Symbol", tried: ["Symbol"] }],
        });
        workers.push(w);
        return w as unknown as Worker;
      },
    });

    const stageHistory = new Map<string, ConversionStage[]>();
    const progressHistory = new Map<string, number[]>();
    converter.subscribe(() => {
      for (const item of converter.getSnapshot().items) {
        const stages = stageHistory.get(item.id) ?? [];
        if (stages[stages.length - 1] !== item.stage) {
          stages.push(item.stage);
          stageHistory.set(item.id, stages);
        }
        const progs = progressHistory.get(item.id) ?? [];
        progs.push(item.progress);
        progressHistory.set(item.id, progs);
      }
    });

    await converter.prewarm({ force: true });
    expect(converter.getSnapshot().engineReady).toBe(true);

    converter.addFiles([
      makeFakeDocx("report.docx"),
      makeFakeDocx("report.docx"),
      new File([OLE_MAGIC, new Uint8Array(32)], "legacy.doc"),
    ]);

    await waitFor(() => {
      const s = converter.getSnapshot().summary;
      return s.done === 2 && s.failed === 1;
    });

    const snap = converter.getSnapshot();
    expect(snap.items.map((i) => i.outputName)).toEqual([
      "report.pdf",
      "report (2).pdf",
      "legacy.pdf",
    ]);

    const first = snap.items[0]!;
    expect(first.stage).toBe("done");
    expect(first.pageCount).toBe(4);
    expect(first.hasFontSubstitution).toBe(true);
    expect(first.pdfBlob).not.toBeNull();

    // Monotonic progress check
    const firstProgress = progressHistory.get(first.id) ?? [];
    for (let i = 1; i < firstProgress.length; i += 1) {
      expect(firstProgress[i]!).toBeGreaterThanOrEqual(firstProgress[i - 1]!);
    }
    expect(stageHistory.get(first.id)).toEqual([
      "queued",
      "reading",
      "fonts",
      "laying-out",
      "writing",
      "done",
    ]);

    // Legacy .doc classified immediately without touching the worker
    expect(snap.items[2]!.error?.kind).toBe("old-doc");
    expect(snap.items[2]!.error?.retryable).toBe(false);
    expect(converter.retry(snap.items[2]!.id)).toBe(false);

    // Per-worker font deduplication: Calibri prewarmed + Symbol added once on first doc,
    // second doc adds 0 fonts!
    expect(workers.length).toBe(1);
    expect(workers[0]!.addFontCalls).toBe(2);

    // ZIP build works directly from converter
    const zip = await converter.buildZip();
    expect(zip.size).toBeGreaterThan(0);

    // Clear removes all rows and frees references
    converter.clear();
    expect(converter.getSnapshot().items).toEqual([]);
    await converter.dispose();
  });

  it("kills and recycles a timed-out worker and recovers for the next file", async () => {
    const workers: FakeCoreWorker[] = [];
    let spawnCount = 0;

    const converter = createBatchConverter({
      poolSize: 1,
      timeoutMs: 40,
      fontCache: null,
      recycleAfterEveryFile: false,
      spawnWorker: () => {
        spawnCount += 1;
        const w = new FakeCoreWorker(
          spawnCount === 1 ? { hang: true } : { delayMs: 5, pageCount: 2 },
        );
        workers.push(w);
        return w as unknown as Worker;
      },
    });

    const [hung] = converter.addFiles([makeFakeDocx("hung.docx")]);
    await waitFor(() => converter.getSnapshot().summary.failed === 1);

    const failedItem = converter.getSnapshot().items[0]!;
    expect(failedItem.error?.kind).toBe("timeout");
    expect(failedItem.error?.retryable).toBe(true);
    expect(workers[0]!.terminated).toBe(true);

    // Retry spawns a fresh worker and succeeds
    expect(converter.retry(hung!.id)).toBe(true);
    await waitFor(() => converter.getSnapshot().summary.done === 1);
    expect(workers.length).toBe(2);
    expect(converter.getSnapshot().items[0]!.pageCount).toBe(2);

    await converter.dispose();
  });

  it("supports cancelling an active job and removing rows cleanly", async () => {
    const workers: FakeCoreWorker[] = [];
    const converter = createBatchConverter({
      poolSize: 1,
      fontCache: null,
      spawnWorker: () => {
        const w = new FakeCoreWorker({ hang: true });
        workers.push(w);
        return w as unknown as Worker;
      },
    });

    const [item] = converter.addFiles([makeFakeDocx("slow.docx")]);
    await waitFor(() => workers.length === 1);
    converter.cancel(item!.id);

    expect(converter.getSnapshot().items[0]!.stage).toBe("cancelled");
    expect(workers[0]!.terminated).toBe(true);

    converter.remove(item!.id);
    expect(converter.getSnapshot().items.length).toBe(0);
    await converter.dispose();
  });

  it("surfaces too-large limit errors cleanly", async () => {
    const converter = createBatchConverter({
      poolSize: 1,
      fontCache: null,
      spawnWorker: () =>
        new FakeCoreWorker({
          failOpenMessage: "package breaks the limit on the total size",
        }) as unknown as Worker,
    });

    converter.addFiles([makeFakeDocx("giant.docx")]);
    await waitFor(() => converter.getSnapshot().summary.failed === 1);
    expect(converter.getSnapshot().items[0]!.error?.kind).toBe("too-large");
    expect(converter.getSnapshot().items[0]!.error?.retryable).toBe(false);
    await converter.dispose();
  });

  it("handles recycleAfterEveryFile, OOM recycle, streamZip, saveToDirectory, and post-dispose guards", async () => {
    const workers: FakeCoreWorker[] = [];
    let attempt = 0;

    const converter = createBatchConverter({
      poolSize: 1,
      fontCache: null,
      recycleAfterEveryFile: true,
      spawnWorker: () => {
        attempt += 1;
        const w = new FakeCoreWorker(
          attempt === 1
            ? { failOpenMessage: "out of memory while laying out page" }
            : {
                delayMs: 2,
                pageCount: 1,
                warnings: ["missing-glyph: U+1F600"],
              },
        );
        workers.push(w);
        return w as unknown as Worker;
      },
    });

    const [item] = converter.addFiles([
      { file: makeFakeDocx("memo.docx"), relativePath: "Team/memo.docx" },
    ]);
    await waitFor(() => converter.getSnapshot().summary.failed === 1);
    expect(converter.getSnapshot().items[0]!.error?.kind).toBe("out-of-memory");
    expect(workers[0]!.terminated).toBe(true);

    // Retry succeeds and recycles after completion because recycleAfterEveryFile is true
    expect(converter.retry(item!.id)).toBe(true);
    await waitFor(() => converter.getSnapshot().summary.done === 1);
    expect(workers[1]!.terminated).toBe(true);
    expect(converter.getSnapshot().items[0]!.warnings[0]?.code).toBe(
      "missing-glyph",
    );

    // Cancelling or retrying a completed item is a no-op
    converter.cancel(item!.id);
    expect(converter.retry(item!.id)).toBe(false);

    // streamZip works directly from converter
    const stream = converter.streamZip();
    const zipBytes = new Uint8Array(await new Response(stream).arrayBuffer());
    expect(zipBytes.slice(0, 4)).toEqual(ZIP_MAGIC);

    // saveToDirectory works directly from converter
    const written: string[] = [];
    const mockDir = {
      kind: "directory",
      name: "out",
      getDirectoryHandle: vi.fn(() => Promise.resolve(mockDir)),
      getFileHandle: vi.fn((name: string) => {
        written.push(name);
        return Promise.resolve({
          kind: "file",
          name,
          createWritable: () =>
            Promise.resolve({
              write: () => Promise.resolve(),
              close: () => Promise.resolve(),
            }),
        });
      }),
    } as unknown as FileSystemDirectoryHandle;
    const saved = await converter.saveToDirectory(mockDir);
    expect(saved.written).toBe(1);
    expect(written).toEqual(["memo.pdf"]);

    await converter.dispose();
    // Adding files after dispose returns empty array
    expect(converter.addFiles([makeFakeDocx("after.docx")])).toEqual([]);
  });

  it("queues across multiple workers concurrently and handles non-fatal font cache errors", async () => {
    let activeWorkers = 0;
    let peakWorkers = 0;
    const failingFontCache: FontCache = {
      baseUrl: "/fonts",
      cacheName: "fail-v1",
      resolveNeeds: vi.fn(() => Promise.reject(new Error("offline"))),
      preloadCommon: vi.fn(() => Promise.reject(new Error("offline"))),
      clear: vi.fn(() => Promise.resolve()),
    };

    const converter = createBatchConverter({
      poolSize: 2,
      fontCache: failingFontCache,
      recycleAfterEveryFile: false,
      spawnWorker: () => {
        activeWorkers += 1;
        peakWorkers = Math.max(peakWorkers, activeWorkers);
        const w = new FakeCoreWorker({ delayMs: 15, pageCount: 2 });
        return w as unknown as Worker;
      },
    });

    await converter.prewarm({ force: true });
    converter.addFiles([
      makeFakeDocx("a.docx"),
      makeFakeDocx("b.docx"),
      makeFakeDocx("c.docx"),
    ]);

    await waitFor(() => converter.getSnapshot().summary.done === 3);
    expect(peakWorkers).toBe(2);
    expect(converter.getSnapshot().summary.downloadable).toBe(3);

    // Unknown id cancel/remove/retry are safe no-ops
    converter.cancel("missing");
    converter.remove("missing");
    expect(converter.retry("missing")).toBe(false);

    await converter.dispose();
  });

  it("staggers cold WASM worker startup, retries worker init once, and exports stage/error const arrays", async () => {
    expect(CONVERSION_STAGES).toContain("queued");
    expect(CONVERSION_STAGES).toContain("done");
    expect(CONVERSION_ERROR_KINDS).toContain("old-doc");
    expect(CONVERSION_ERROR_KINDS).toContain("password-protected");

    const initEvents: string[] = [];
    let spawnCount = 0;

    const converter = createBatchConverter({
      poolSize: 2,
      fontCache: null,
      recycleAfterEveryFile: false,
      spawnWorker: () => {
        spawnCount += 1;
        const id = spawnCount;
        // First spawned worker fails init once (simulating chunked WASM compile abort);
        // retry spawns worker 2 which succeeds before worker 3 starts initializing.
        const worker = new FakeCoreWorker({
          initDelayMs: id === 2 ? 25 : 2,
          delayMs: 2,
          failInitMessage: id === 1 ? "WebAssembly.compile aborted" : undefined,
          onInitStart: () => initEvents.push(`start:${id}`),
          onInitEnd: () => initEvents.push(`end:${id}`),
        });
        return worker as unknown as Worker;
      },
    });

    converter.addFiles([makeFakeDocx("one.docx"), makeFakeDocx("two.docx")]);
    await waitFor(() => converter.getSnapshot().summary.done === 2);

    // Worker 3 (second slot) must not start init until slot 0 finishes its cold-start init (end:2).
    const end2 = initEvents.indexOf("end:2");
    const start3 = initEvents.indexOf("start:3");
    expect(end2).toBeGreaterThan(-1);
    expect(start3).toBeGreaterThan(end2);
    expect(converter.getSnapshot().summary.failed).toBe(0);

    await converter.dispose();
  });
});
