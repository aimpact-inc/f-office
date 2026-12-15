import {
  applyEdits,
  createBlobSource,
  createOpfsSource,
  Document,
  init,
  type OpfsSyncAccessHandle,
  redline,
  Renderer,
  wasmMemoryBytes,
} from "./browser.js";
import type {
  ApplyEditsOptions,
  CommentInfo,
  EditListEnvelope,
  EditOperation,
  EditResult,
  FontNeed,
  OpenOptions,
  OutlineEntry,
  PageSizePoints,
  PixelRegion,
  RenderedPageData,
  Revision,
  SearchMatch,
  SearchOptions,
  TargetId,
  TextRun,
  TrackChangesOptions,
  WasmInitSource,
} from "./types.js";

type WorkerPayload =
  | { op: "init"; source?: WasmInitSource }
  | { op: "addFont"; data: Uint8Array }
  | { op: "addArtPictures"; data: Uint8Array }
  | { op: "fontsNeeded"; docx: Uint8Array; options?: OpenOptions }
  | { op: "fontsNeededFile"; file: Blob; options?: OpenOptions }
  | { op: "fontsNeededOpfs"; path: string; options?: OpenOptions }
  | { op: "targets" }
  | { op: "openDocx"; docx: Uint8Array; options?: OpenOptions }
  | { op: "openDocxFile"; file: Blob; options?: OpenOptions }
  | { op: "openDocxOpfs"; path: string; options?: OpenOptions }
  | { op: "closeDocx"; docId: number }
  | { op: "renderPage"; docId: number; page: number; dpi: number }
  | {
      op: "renderRegion";
      docId: number;
      page: number;
      region: PixelRegion;
      dpi: number;
    }
  | { op: "writePdf"; docId: number }
  | { op: "exportPdf"; docId: number }
  | { op: "writePdfBlob"; docId: number }
  | { op: "textRuns"; docId: number; page: number }
  | { op: "revisions"; docId: number }
  | { op: "comments"; docId: number }
  | {
      op: "applyEdits";
      docx: Uint8Array;
      edits: EditOperation[] | EditListEnvelope;
      options?: ApplyEditsOptions;
    }
  | {
      op: "redline";
      originalDocx: Uint8Array;
      revisedDocx: Uint8Array;
      options: TrackChangesOptions;
    }
  | { op: "search"; docId: number; query: string; options?: SearchOptions }
  | { op: "memoryBytes" }
  | { op: "dispose" };

type WorkerRequest = WorkerPayload & { id: number };

type WorkerResponse =
  | { id: number; ok: true; value: unknown }
  | { id: number; ok: false; error: string };

/** Metadata returned when a document is opened inside the worker. */
export interface WorkerDocumentInfo {
  id: number;
  pageCount: number;
  pageSizes: PageSizePoints[];
  outline: OutlineEntry[];
  warnings: string[];
  fontNeeds: FontNeed[];
}

/** Async client communicating with an F-Office Web Worker. */
export interface WorkerRendererClient {
  init(source?: WasmInitSource): Promise<void>;
  targets(): Promise<TargetId[]>;
  fontsNeeded(docx: Uint8Array, options?: OpenOptions): Promise<FontNeed[]>;
  /** Lists fonts requested by a `File`/`Blob` using zero-copy `FileReaderSync` slicing. */
  fontsNeededFile(file: Blob, options?: OpenOptions): Promise<FontNeed[]>;
  /** Lists fonts requested by a DOCX file in Origin Private File System (OPFS). */
  fontsNeededOpfs(path: string, options?: OpenOptions): Promise<FontNeed[]>;
  addFont(data: Uint8Array): Promise<number>;
  addArtPictures(data: Uint8Array): Promise<number>;
  openDocx(docx: Uint8Array, options?: OpenOptions): Promise<WorkerDocumentInfo>;
  /** Opens a `File`/`Blob` via `File.slice()` inside the worker without copying bytes into WASM. */
  openDocxFile(file: Blob, options?: OpenOptions): Promise<WorkerDocumentInfo>;
  /** Opens a DOCX file from OPFS via `FileSystemSyncAccessHandle` without copying into WASM. */
  openDocxOpfs(path: string, options?: OpenOptions): Promise<WorkerDocumentInfo>;
  renderPage(docId: number, page: number, dpi: number): Promise<RenderedPageData>;
  renderRegion(
    docId: number,
    page: number,
    region: PixelRegion,
    dpi: number,
  ): Promise<RenderedPageData>;
  writePdf(docId: number): Promise<Uint8Array>;
  /** Exports all laid-out pages as a PDF respecting the document's active `markupMode`. */
  exportPdf(docId: number): Promise<Uint8Array>;
  /** Streams PDF chunks out of WASM directly into a `Blob` without a contiguous WASM buffer. */
  writePdfBlob(docId: number): Promise<Blob>;
  textRuns(docId: number, page: number): Promise<TextRun[]>;
  /** Returns tracked revisions of `docId` with laid-out page boxes in points. */
  revisions(docId: number): Promise<Revision[]>;
  /** Returns threaded comments of `docId` with resolved state and anchor page boxes. */
  comments(docId: number): Promise<CommentInfo[]>;
  /** Applies an atomic edit list (direct, tracked, accept/reject, or comments) in the worker. */
  applyEdits(
    docx: Uint8Array,
    edits: EditOperation[] | EditListEnvelope,
    options?: ApplyEditsOptions,
  ): Promise<EditResult>;
  /** Computes a deterministic tracked-change redline DOCX from `originalDocx` to `revisedDocx`. */
  redline(
    originalDocx: Uint8Array,
    revisedDocx: Uint8Array,
    options: TrackChangesOptions,
  ): Promise<EditResult>;
  /** Searches all stories of the document over the compact text map without rendering pages. */
  search(
    docId: number,
    query: string,
    options?: SearchOptions,
  ): Promise<SearchMatch[]>;
  memoryBytes(): Promise<number>;
  closeDocx(docId: number): Promise<void>;
  dispose(): Promise<void>;
}

/** Options for automatic Web Worker memory reclamation on mobile/constrained browsers. */
export interface RecyclableWorkerOptions {
  /**
   * Reclaim WebAssembly linear memory by recycling the Worker whenever the last open document
   * is closed and WASM linear memory has grown past this threshold (bytes).
   * Defaults to `128 * 1024 * 1024` (128 MiB).
   */
  recycleAboveBytes?: number;
  /** Optional hook invoked after a worker recycle to re-register fonts on the fresh worker. */
  onRecycled?: (client: WorkerRendererClient) => Promise<void>;
}

/** Wraps a dedicated Web Worker running `@f-office/core/worker` in a typed async API. */
export function createWorkerRenderer(worker: Worker): WorkerRendererClient {
  let nextId = 1;
  const pending = new Map<
    number,
    { resolve: (value: unknown) => void; reject: (err: Error) => void }
  >();

  worker.addEventListener("message", (event: MessageEvent<WorkerResponse>) => {
    const msg = event.data;
    const entry = pending.get(msg.id);
    if (!entry) {
      return;
    }
    pending.delete(msg.id);
    if (msg.ok) {
      entry.resolve(msg.value);
    } else {
      entry.reject(new Error(msg.error));
    }
  });

  const call = <T>(
    payload: WorkerPayload,
    transfer?: Transferable[],
  ): Promise<T> => {
    const id = nextId++;
    return new Promise<T>((resolve, reject) => {
      pending.set(id, {
        resolve: (value) => resolve(value as T),
        reject,
      });
      const message = { id, ...payload } as WorkerRequest;
      if (transfer && transfer.length > 0) {
        worker.postMessage(message, transfer);
      } else {
        worker.postMessage(message);
      }
    });
  };

  return {
    init: (source) =>
      call<void>(source === undefined ? { op: "init" } : { op: "init", source }),
    targets: () => call<TargetId[]>({ op: "targets" }),
    fontsNeeded: (docx, options) =>
      call<FontNeed[]>(
        options === undefined
          ? { op: "fontsNeeded", docx }
          : { op: "fontsNeeded", docx, options },
      ),
    fontsNeededFile: (file, options) =>
      call<FontNeed[]>(
        options === undefined
          ? { op: "fontsNeededFile", file }
          : { op: "fontsNeededFile", file, options },
      ),
    fontsNeededOpfs: (path, options) =>
      call<FontNeed[]>(
        options === undefined
          ? { op: "fontsNeededOpfs", path }
          : { op: "fontsNeededOpfs", path, options },
      ),
    addFont: (data) => call<number>({ op: "addFont", data }),
    addArtPictures: (data) => call<number>({ op: "addArtPictures", data }),
    openDocx: (docx, options) =>
      call<WorkerDocumentInfo>(
        options === undefined
          ? { op: "openDocx", docx }
          : { op: "openDocx", docx, options },
      ),
    openDocxFile: (file, options) =>
      call<WorkerDocumentInfo>(
        options === undefined
          ? { op: "openDocxFile", file }
          : { op: "openDocxFile", file, options },
      ),
    openDocxOpfs: (path, options) =>
      call<WorkerDocumentInfo>(
        options === undefined
          ? { op: "openDocxOpfs", path }
          : { op: "openDocxOpfs", path, options },
      ),
    renderPage: (docId, page, dpi) =>
      call<RenderedPageData>({ op: "renderPage", docId, page, dpi }),
    renderRegion: (docId, page, region, dpi) =>
      call<RenderedPageData>({ op: "renderRegion", docId, page, region, dpi }),
    writePdf: (docId) => call<Uint8Array>({ op: "writePdf", docId }),
    exportPdf: (docId) => call<Uint8Array>({ op: "exportPdf", docId }),
    writePdfBlob: (docId) => call<Blob>({ op: "writePdfBlob", docId }),
    textRuns: (docId, page) => call<TextRun[]>({ op: "textRuns", docId, page }),
    revisions: (docId) => call<Revision[]>({ op: "revisions", docId }),
    comments: (docId) => call<CommentInfo[]>({ op: "comments", docId }),
    applyEdits: (docx, edits, options) =>
      call<EditResult>(
        options === undefined
          ? { op: "applyEdits", docx, edits }
          : { op: "applyEdits", docx, edits, options },
      ),
    redline: (originalDocx, revisedDocx, options) =>
      call<EditResult>({ op: "redline", originalDocx, revisedDocx, options }),
    search: (docId, query, options) =>
      call<SearchMatch[]>(
        options === undefined
          ? { op: "search", docId, query }
          : { op: "search", docId, query, options },
      ),
    memoryBytes: () => call<number>({ op: "memoryBytes" }),
    closeDocx: (docId) => call<void>({ op: "closeDocx", docId }),
    dispose: () => call<void>({ op: "dispose" }),
  };
}

/**
 * Wraps a worker factory (`() => new Worker(...)`) so that WebAssembly linear memory—which
 * can grow but never shrink—is transparently returned to the OS by recycling the worker when
 * all open documents are closed and memory exceeds `recycleAboveBytes` (default 128 MiB).
 */
export function createRecyclableWorkerRenderer(
  spawnWorker: () => Worker,
  options: RecyclableWorkerOptions = {},
): WorkerRendererClient {
  const recycleAboveBytes = options.recycleAboveBytes ?? 128 * 1024 * 1024;
  let worker = spawnWorker();
  let inner = createWorkerRenderer(worker);
  let lastInitSource: WasmInitSource | undefined;
  let initialized = false;
  const openDocs = new Set<number>();

  const recycleIfNeeded = async (): Promise<void> => {
    if (openDocs.size > 0 || !initialized) {
      return;
    }
    const bytes = await inner.memoryBytes();
    if (bytes <= recycleAboveBytes) {
      return;
    }
    worker.terminate();
    worker = spawnWorker();
    inner = createWorkerRenderer(worker);
    await inner.init(lastInitSource);
    if (options.onRecycled) {
      await options.onRecycled(inner);
    }
  };

  return {
    init: async (source) => {
      lastInitSource = source;
      initialized = true;
      await inner.init(source);
    },
    targets: () => inner.targets(),
    fontsNeeded: (docx, openOpts) => inner.fontsNeeded(docx, openOpts),
    fontsNeededFile: (file, openOpts) => inner.fontsNeededFile(file, openOpts),
    fontsNeededOpfs: (path, openOpts) => inner.fontsNeededOpfs(path, openOpts),
    addFont: (data) => inner.addFont(data),
    addArtPictures: (data) => inner.addArtPictures(data),
    openDocx: async (docx, openOpts) => {
      const info = await inner.openDocx(docx, openOpts);
      openDocs.add(info.id);
      return info;
    },
    openDocxFile: async (file, openOpts) => {
      const info = await inner.openDocxFile(file, openOpts);
      openDocs.add(info.id);
      return info;
    },
    openDocxOpfs: async (path, openOpts) => {
      const info = await inner.openDocxOpfs(path, openOpts);
      openDocs.add(info.id);
      return info;
    },
    renderPage: (docId, page, dpi) => inner.renderPage(docId, page, dpi),
    renderRegion: (docId, page, region, dpi) =>
      inner.renderRegion(docId, page, region, dpi),
    writePdf: (docId) => inner.writePdf(docId),
    exportPdf: (docId) => inner.exportPdf(docId),
    writePdfBlob: (docId) => inner.writePdfBlob(docId),
    textRuns: (docId, page) => inner.textRuns(docId, page),
    revisions: (docId) => inner.revisions(docId),
    comments: (docId) => inner.comments(docId),
    applyEdits: (docx, edits, editOpts) => inner.applyEdits(docx, edits, editOpts),
    redline: (originalDocx, revisedDocx, redlineOpts) =>
      inner.redline(originalDocx, revisedDocx, redlineOpts),
    search: (docId, query, searchOpts) => inner.search(docId, query, searchOpts),
    memoryBytes: () => inner.memoryBytes(),
    closeDocx: async (docId) => {
      openDocs.delete(docId);
      await inner.closeDocx(docId);
      await recycleIfNeeded();
    },
    dispose: async () => {
      openDocs.clear();
      await inner.dispose();
      worker.terminate();
    },
  };
}

// Worker-side entrypoint when loaded directly as a module Web Worker.
if (
  typeof self !== "undefined" &&
  typeof (self as unknown as DedicatedWorkerGlobalScope).postMessage === "function" &&
  typeof window === "undefined"
) {
  const scope = self as unknown as DedicatedWorkerGlobalScope;
  let renderer: Renderer | null = null;
  let nextDocId = 1;
  const docs = new Map<number, { doc: Document; opfsHandle?: OpfsSyncAccessHandle }>();

  const openOpfsSyncHandle = async (path: string): Promise<OpfsSyncAccessHandle> => {
    const segments = path.split("/").filter((part) => part.length > 0);
    if (segments.length === 0) {
      throw new Error("OPFS path must not be empty");
    }
    let dir = await navigator.storage.getDirectory();
    for (let i = 0; i < segments.length - 1; i += 1) {
      dir = await dir.getDirectoryHandle(segments[i]!);
    }
    const fileHandle = (await dir.getFileHandle(
      segments[segments.length - 1]!,
    )) as FileSystemFileHandle & {
      createSyncAccessHandle(): Promise<OpfsSyncAccessHandle>;
    };
    return fileHandle.createSyncAccessHandle();
  };

  const registerDoc = (
    doc: Document,
    opfsHandle?: OpfsSyncAccessHandle,
  ): WorkerDocumentInfo => {
    const id = nextDocId++;
    docs.set(id, opfsHandle ? { doc, opfsHandle } : { doc });
    return {
      id,
      pageCount: doc.pageCount(),
      pageSizes: doc.pageSizes(),
      outline: doc.outline(),
      warnings: doc.warnings(),
      fontNeeds: doc.fontNeeds(),
    };
  };

  const rejectStaleTargetField = (req: WorkerRequest): void => {
    if ("target" in req && (req as { target?: unknown }).target !== undefined) {
      throw new Error(
        `stale worker message for ${req.op}: pass options?: OpenOptions instead of target`,
      );
    }
  };

  const requireRenderer = (): Renderer => {
    if (renderer === null) {
      renderer = new Renderer();
    }
    return renderer;
  };

  const requireDoc = (docId: number): Document => {
    const entry = docs.get(docId);
    if (!entry) {
      throw new Error(`document ${docId} is not open`);
    }
    return entry.doc;
  };

  scope.addEventListener("message", async (event: MessageEvent<WorkerRequest>) => {
    const req = event.data;
    try {
      let value: unknown;
      let transfer: Transferable[] = [];
      switch (req.op) {
        case "init":
          await init(req.source);
          requireRenderer();
          value = undefined;
          break;
        case "targets":
          value = Renderer.targets();
          break;
        case "fontsNeeded":
          rejectStaleTargetField(req);
          value = Renderer.fontsNeeded(req.docx, req.options);
          break;
        case "fontsNeededFile":
          rejectStaleTargetField(req);
          value = Renderer.fontsNeededSource(createBlobSource(req.file), req.options);
          break;
        case "fontsNeededOpfs": {
          rejectStaleTargetField(req);
          const handle = await openOpfsSyncHandle(req.path);
          try {
            value = Renderer.fontsNeededSource(createOpfsSource(handle), req.options);
          } finally {
            handle.close();
          }
          break;
        }
        case "addFont":
          value = requireRenderer().addFont(req.data);
          break;
        case "addArtPictures":
          value = requireRenderer().addArtPictures(req.data);
          break;
        case "openDocx":
          value = registerDoc(requireRenderer().openDocx(req.docx, req.options));
          break;
        case "openDocxFile":
          value = registerDoc(
            requireRenderer().openDocxSource(createBlobSource(req.file), req.options),
          );
          break;
        case "openDocxOpfs": {
          const handle = await openOpfsSyncHandle(req.path);
          try {
            const doc = requireRenderer().openDocxSource(
              createOpfsSource(handle),
              req.options,
            );
            value = registerDoc(doc, handle);
          } catch (err) {
            handle.close();
            throw err;
          }
          break;
        }
        case "renderPage": {
          const page = requireDoc(req.docId).renderPage(req.page, req.dpi);
          try {
            const pixels = page.pixels;
            value = {
              width: page.width,
              height: page.height,
              pixels,
              warnings: page.warnings(),
            } satisfies RenderedPageData;
            transfer = [pixels.buffer];
          } finally {
            page.free();
          }
          break;
        }
        case "renderRegion": {
          const page = requireDoc(req.docId).renderRegion(
            req.page,
            req.region,
            req.dpi,
          );
          try {
            const pixels = page.pixels;
            value = {
              width: page.width,
              height: page.height,
              pixels,
              warnings: page.warnings(),
            } satisfies RenderedPageData;
            transfer = [pixels.buffer];
          } finally {
            page.free();
          }
          break;
        }
        case "memoryBytes":
          value = wasmMemoryBytes();
          break;
        case "writePdf":
        case "exportPdf": {
          const pdf =
            req.op === "exportPdf"
              ? requireDoc(req.docId).exportPdf()
              : requireDoc(req.docId).writePdf();
          value = pdf;
          transfer = [pdf.buffer];
          break;
        }
        case "writePdfBlob": {
          const chunks: BlobPart[] = [];
          requireDoc(req.docId).writePdfTo((chunk) => {
            chunks.push(new Uint8Array(chunk));
          });
          value = new Blob(chunks, { type: "application/pdf" });
          break;
        }
        case "textRuns":
          value = requireDoc(req.docId).textRuns(req.page);
          break;
        case "revisions":
          value = requireDoc(req.docId).revisions();
          break;
        case "comments":
          value = requireDoc(req.docId).comments();
          break;
        case "applyEdits": {
          const res = applyEdits(req.docx, req.edits, req.options);
          value = res;
          transfer = [res.docx.buffer];
          break;
        }
        case "redline": {
          const res = redline(req.originalDocx, req.revisedDocx, req.options);
          value = res;
          transfer = [res.docx.buffer];
          break;
        }
        case "search":
          value = requireDoc(req.docId).search(req.query, req.options);
          break;
        case "closeDocx": {
          const entry = docs.get(req.docId);
          if (entry) {
            docs.delete(req.docId);
            entry.doc.free();
            entry.opfsHandle?.close();
          }
          value = undefined;
          break;
        }
        case "dispose":
          for (const entry of docs.values()) {
            entry.doc.free();
            entry.opfsHandle?.close();
          }
          docs.clear();
          if (renderer) {
            renderer.free();
            renderer = null;
          }
          value = undefined;
          break;
      }
      scope.postMessage({ id: req.id, ok: true, value } satisfies WorkerResponse, transfer);
    } catch (err) {
      const error = err instanceof Error ? err.message : String(err);
      scope.postMessage({ id: req.id, ok: false, error } satisfies WorkerResponse);
    }
  });
}
