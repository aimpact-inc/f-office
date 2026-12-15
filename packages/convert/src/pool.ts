import type {
  FontNeed,
  LimitProfile,
  TargetId,
  WasmInitSource,
} from "@f-office/core";
import {
  createRecyclableWorkerRenderer,
  type WorkerDocumentInfo,
  type WorkerRendererClient,
} from "@f-office/core/worker";
import { classifyRuntimeError } from "./errors.js";
import type {
  CachedFontFace,
  ConversionStage,
  ConversionWarning,
  FontCache,
} from "./types.js";

/** Default per-file conversion timeout in milliseconds (120 seconds). */
export const DEFAULT_TIMEOUT_MS = 120_000;

/** Progress update emitted by a worker slot while converting a single document. */
export interface WorkerJobProgress {
  readonly stage: Exclude<
    ConversionStage,
    "queued" | "done" | "failed" | "cancelled"
  >;
  readonly progress: number;
  readonly pageCount?: number;
}

/** Result of converting one document inside a worker slot. */
export interface WorkerJobResult {
  readonly pdfBlob: Blob;
  readonly pageCount: number;
  readonly outputBytes: number;
  readonly warnings: readonly ConversionWarning[];
  readonly hasFontSubstitution: boolean;
}

/** Configuration for the conversion worker pool. */
export interface ConversionPoolOptions {
  readonly poolSize: number;
  readonly target: TargetId;
  readonly limits: LimitProfile;
  readonly timeoutMs: number;
  readonly recycleAboveBytes: number;
  readonly recycleAfterEveryFile: boolean;
  readonly wasmSource?: WasmInitSource;
  readonly fontCache: FontCache | null;
  readonly spawnWorker?: () => Worker;
  readonly onEngineReady?: () => void;
}

function defaultSpawnWorker(): Worker {
  return new Worker(new URL("./worker.js", import.meta.url), {
    type: "module",
  });
}

function parseWarnings(rawWarnings: readonly string[]): {
  warnings: ConversionWarning[];
  hasFontSubstitution: boolean;
} {
  let hasFontSubstitution = false;
  const warnings: ConversionWarning[] = rawWarnings.map((message) => {
    const lower = message.toLowerCase();
    if (
      lower.includes("font-substituted") ||
      lower.includes("substituted") ||
      lower.includes("font fallback") ||
      lower.includes("missing font")
    ) {
      hasFontSubstitution = true;
      return { code: "font-substituted", message };
    }
    if (lower.includes("missing-glyph") || lower.includes("missing glyph")) {
      return { code: "missing-glyph", message };
    }
    return { code: "other", message };
  });
  return { warnings, hasFontSubstitution };
}

class ConversionTimeoutError extends Error {
  constructor(timeoutMs: number) {
    super(`Conversion timed out after ${Math.round(timeoutMs / 1000)}s`);
    this.name = "ConversionTimeoutError";
  }
}

class ConversionCancelledError extends Error {
  constructor() {
    super("Conversion cancelled");
    this.name = "ConversionCancelledError";
  }
}

interface ActiveSlot {
  rawWorker: Worker | null;
  client: WorkerRendererClient | null;
  initialized: boolean;
  loadedFontKeys: Set<string>;
}

/**
 * Manages a bounded pool of recyclable `@f-office/core` Web Workers for parallel DOCX-to-PDF
 * conversion with per-file timeouts, hard worker recycle on timeout/cancel, and per-worker
 * font deduplication.
 */
export class ConversionWorkerPool {
  readonly #options: ConversionPoolOptions;
  readonly #spawnWorker: () => Worker;
  readonly #slots: ActiveSlot[];
  readonly #idleSlotIndices: number[];
  readonly #waiters: Array<(slotIndex: number) => void> = [];
  #disposed = false;
  #engineReadyNotified = false;
  #firstWorkerInit: Promise<void> | null = null;
  #firstWorkerInitSlot: ActiveSlot | null = null;
  #resolveFirstWorkerInit: (() => void) | null = null;

  constructor(options: ConversionPoolOptions) {
    this.#options = options;
    this.#spawnWorker = options.spawnWorker ?? defaultSpawnWorker;
    const count = Math.max(1, options.poolSize);
    this.#slots = Array.from({ length: count }, () => ({
      rawWorker: null,
      client: null,
      initialized: false,
      loadedFontKeys: new Set<string>(),
    }));
    this.#idleSlotIndices = Array.from({ length: count }, (_, i) => i);
  }

  get poolSize(): number {
    return this.#slots.length;
  }

  #notifyEngineReady(): void {
    if (!this.#engineReadyNotified) {
      this.#engineReadyNotified = true;
      this.#options.onEngineReady?.();
    }
  }

  #createSlotClient(slot: ActiveSlot): WorkerRendererClient {
    const trackedSpawn = (): Worker => {
      const worker = this.#spawnWorker();
      slot.rawWorker = worker;
      return worker;
    };

    const client = createRecyclableWorkerRenderer(trackedSpawn, {
      recycleAboveBytes: this.#options.recycleAboveBytes,
      onRecycled: () => {
        slot.loadedFontKeys.clear();
        return Promise.resolve();
      },
    });
    slot.client = client;
    slot.initialized = false;
    slot.loadedFontKeys.clear();
    return client;
  }

  #isDisposed(): boolean {
    return this.#disposed;
  }

  async #initSlotWithRetry(
    slot: ActiveSlot,
    isInterrupted: () => boolean,
  ): Promise<WorkerRendererClient> {
    let lastError: unknown;
    for (let attempt = 0; attempt < 2; attempt += 1) {
      if (isInterrupted() || this.#isDisposed()) {
        throw new ConversionCancelledError();
      }
      const client = slot.client ?? this.#createSlotClient(slot);
      try {
        await client.init(this.#options.wasmSource);
        slot.initialized = true;
        this.#notifyEngineReady();
        return client;
      } catch (err: unknown) {
        lastError = err;
        this.#hardRecycleSlot(slot, false);
        if (isInterrupted() || this.#isDisposed()) {
          throw new ConversionCancelledError();
        }
      }
    }
    throw lastError instanceof Error
      ? lastError
      : new Error("Failed to initialize conversion worker", {
          cause: lastError,
        });
  }

  #releaseColdStartGate(slot: ActiveSlot): void {
    if (this.#firstWorkerInitSlot !== slot) {
      return;
    }
    const resolve = this.#resolveFirstWorkerInit;
    this.#firstWorkerInit = null;
    this.#firstWorkerInitSlot = null;
    this.#resolveFirstWorkerInit = null;
    resolve?.();
  }

  /**
   * Ensures `slot` has a ready WASM worker. On cold start, staggers additional workers behind
   * the first worker's WASM initialization so Chromium downloads and compiles the WASM binary
   * once into the HTTP cache instead of racing parallel chunked transfers, and retries a failed
   * worker boot once on a fresh worker.
   */
  async #ensureReady(
    slot: ActiveSlot,
    isInterrupted: () => boolean = () => false,
  ): Promise<WorkerRendererClient> {
    if (slot.initialized && slot.client) {
      return slot.client;
    }

    if (!this.#engineReadyNotified) {
      if (this.#firstWorkerInit) {
        await this.#firstWorkerInit.catch(() => {});
        if (isInterrupted() || this.#isDisposed()) {
          throw new ConversionCancelledError();
        }
      } else {
        this.#firstWorkerInitSlot = slot;
        this.#firstWorkerInit = new Promise<void>((resolve) => {
          this.#resolveFirstWorkerInit = resolve;
        });
        try {
          return await this.#initSlotWithRetry(slot, isInterrupted);
        } finally {
          this.#releaseColdStartGate(slot);
        }
      }
    }

    return this.#initSlotWithRetry(slot, isInterrupted);
  }

  #hardRecycleSlot(slot: ActiveSlot, releaseColdStart = true): void {
    if (releaseColdStart) {
      this.#releaseColdStartGate(slot);
    }
    const raw = slot.rawWorker;
    slot.rawWorker = null;
    slot.client = null;
    slot.initialized = false;
    slot.loadedFontKeys.clear();
    if (raw) {
      try {
        raw.terminate();
      } catch {
        // Ignore terminate error if worker is already closed.
      }
    }
  }

  async #acquireSlot(): Promise<number> {
    if (this.#disposed) {
      throw new ConversionCancelledError();
    }
    const existing = this.#idleSlotIndices.shift();
    if (existing !== undefined) {
      return existing;
    }
    return new Promise<number>((resolve) => {
      this.#waiters.push(resolve);
    });
  }

  #slotAt(index: number): ActiveSlot {
    const slot = this.#slots[index];
    if (!slot) {
      throw new Error(`Invalid worker slot index ${index}`);
    }
    return slot;
  }

  #releaseSlot(slotIndex: number): void {
    if (this.#disposed) {
      this.#hardRecycleSlot(this.#slotAt(slotIndex));
      return;
    }
    const next = this.#waiters.shift();
    if (next) {
      next(slotIndex);
    } else {
      this.#idleSlotIndices.push(slotIndex);
    }
  }

  async #registerFaces(
    slot: ActiveSlot,
    client: WorkerRendererClient,
    faces: readonly CachedFontFace[],
  ): Promise<number> {
    let added = 0;
    for (const face of faces) {
      if (slot.loadedFontKeys.has(face.key)) {
        continue;
      }
      if (face.bytes.byteLength > 0) {
        await client.addFont(face.bytes);
        slot.loadedFontKeys.add(face.key);
        added += 1;
      }
    }
    return added;
  }

  /**
   * Pre-initializes one worker slot (compiling/instantiating WASM) and optionally loads
   * preloaded common fonts onto it.
   */
  async prewarm(preloadedFaces: readonly CachedFontFace[] = []): Promise<void> {
    if (this.#disposed) {
      return;
    }
    const slotIndex = await this.#acquireSlot();
    const slot = this.#slotAt(slotIndex);
    try {
      const client = await this.#ensureReady(slot);
      if (preloadedFaces.length > 0) {
        await this.#registerFaces(slot, client, preloadedFaces);
      }
    } finally {
      this.#releaseSlot(slotIndex);
    }
  }

  /**
   * Converts one DOCX/DOTX/DOCM `Blob` into a PDF `Blob` on an available worker slot.
   * Enforces the per-file timeout and aborts cleanly via `signal`, killing and recycling
   * the worker if interrupted so memory and hung WASM execution are always reclaimed.
   */
  async convertFile(
    file: Blob,
    inputName: string,
    signal: AbortSignal,
    onProgress: (update: WorkerJobProgress) => void,
  ): Promise<WorkerJobResult> {
    if (signal.aborted || this.#disposed) {
      throw new ConversionCancelledError();
    }

    const slotIndex = await this.#acquireSlot();
    const slot = this.#slotAt(slotIndex);

    const checkCancelled = (): boolean => signal.aborted || this.#disposed;
    if (checkCancelled()) {
      this.#releaseSlot(slotIndex);
      throw new ConversionCancelledError();
    }

    const runState = { interrupted: false };
    const isInterrupted = (): boolean => runState.interrupted;
    let timeoutHandle: ReturnType<typeof setTimeout> | null = null;
    let interruptCleanup: () => void = () => {};

    const interruptPromise = new Promise<never>((_, reject) => {
      const onAbort = (): void => {
        runState.interrupted = true;
        this.#hardRecycleSlot(slot);
        reject(new ConversionCancelledError());
      };

      signal.addEventListener("abort", onAbort, { once: true });

      timeoutHandle = setTimeout(() => {
        runState.interrupted = true;
        this.#hardRecycleSlot(slot);
        reject(new ConversionTimeoutError(this.#options.timeoutMs));
      }, this.#options.timeoutMs);

      interruptCleanup = () => {
        signal.removeEventListener("abort", onAbort);
        if (timeoutHandle !== null) {
          clearTimeout(timeoutHandle);
          timeoutHandle = null;
        }
      };
    });

    const work = async (): Promise<WorkerJobResult> => {
      onProgress({ stage: "reading", progress: 0.08 });
      const client = await this.#ensureReady(slot, isInterrupted);
      if (isInterrupted()) {
        throw new ConversionCancelledError();
      }

      const openOpts = {
        target: this.#options.target,
        limits: this.#options.limits,
      };

      // Pass 1: zero-copy central-directory/font discovery via FileReaderSync inside worker.
      let needs: FontNeed[];
      try {
        needs = await client.fontsNeededFile(file, openOpts);
      } catch (err: unknown) {
        const classified = classifyRuntimeError(err, inputName);
        throw new Error(classified.detail ?? classified.message, {
          cause: err,
        });
      }
      if (isInterrupted()) {
        throw new ConversionCancelledError();
      }

      onProgress({ stage: "fonts", progress: 0.25 });
      if (this.#options.fontCache && needs.length > 0) {
        try {
          const faces = await this.#options.fontCache.resolveNeeds(needs);
          if (isInterrupted()) {
            throw new ConversionCancelledError();
          }
          await this.#registerFaces(slot, client, faces);
        } catch {
          // Non-fatal: continue with embedded/already-loaded fonts and surface font warnings.
        }
      }

      onProgress({ stage: "laying-out", progress: 0.55 });
      let info: WorkerDocumentInfo = await client.openDocxFile(file, openOpts);

      try {
        // Follow-up passes for glyph-fallback families discovered during layout.
        for (let pass = 0; pass < 2; pass += 1) {
          if (isInterrupted()) {
            throw new ConversionCancelledError();
          }
          if (!this.#options.fontCache || info.fontNeeds.length === 0) {
            break;
          }
          let faces: CachedFontFace[] = [];
          try {
            faces = await this.#options.fontCache.resolveNeeds(info.fontNeeds);
          } catch {
            break;
          }
          const newlyAdded = await this.#registerFaces(slot, client, faces);
          if (newlyAdded === 0) {
            break;
          }
          await client.closeDocx(info.id);
          onProgress({
            stage: "laying-out",
            progress: pass === 0 ? 0.68 : 0.78,
          });
          info = await client.openDocxFile(file, openOpts);
        }

        if (isInterrupted()) {
          throw new ConversionCancelledError();
        }

        onProgress({
          stage: "writing",
          progress: 0.85,
          pageCount: info.pageCount,
        });
        const pdfBlob = await client.writePdfBlob(info.id);
        const { warnings, hasFontSubstitution } = parseWarnings(info.warnings);

        return {
          pdfBlob,
          pageCount: info.pageCount,
          outputBytes: pdfBlob.size,
          warnings,
          hasFontSubstitution,
        };
      } finally {
        if (!isInterrupted()) {
          try {
            await client.closeDocx(info.id);
          } catch {
            // Worker may have been recycled after an error.
          }
        }
      }
    };

    try {
      const result = await Promise.race([work(), interruptPromise]);
      if (this.#options.recycleAfterEveryFile && !isInterrupted()) {
        this.#hardRecycleSlot(slot);
      }
      return result;
    } catch (err: unknown) {
      if (
        err instanceof RangeError ||
        (err instanceof Error &&
          err.message.toLowerCase().includes("out of memory"))
      ) {
        this.#hardRecycleSlot(slot);
      }
      throw err;
    } finally {
      interruptCleanup();
      this.#releaseSlot(slotIndex);
    }
  }

  /** Terminates all worker slots and releases WebAssembly memory immediately. */
  dispose(): Promise<void> {
    this.#disposed = true;
    for (const slot of this.#slots) {
      this.#hardRecycleSlot(slot);
    }
    this.#idleSlotIndices.length = 0;
    this.#waiters.length = 0;
    return Promise.resolve();
  }
}
