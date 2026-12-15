// The viewer's Web Worker: it loads the WebAssembly module whose URL the element sends (or
// `@f-office/core` by default) and runs the element's messages on it with the host.
import { BROWSER_FETCH, Host } from "./host.js";
import { CopyQueue } from "./print-copies.js";
import type { Session } from "./session-calls.js";
import type { FromWorker, ToWorker } from "./protocol.js";
import type { ReadAt } from "./transfer.js";
import type * as Core from "@f-office/core";

/** Idle cooldown (ms) after scroll/zoom before background print-copy encoding resumes. */
const PRINT_COPY_IDLE_MS = 800;

type SessionCtor = {
  new (): Session;
  fontsNeeded: (docx: Uint8Array, optionsJson?: string | null) => string;
  fontsNeededSource?: (
    byteLength: number,
    readAt: ReadAt,
    optionsJson?: string | null,
  ) => string;
};

/** The parts of the module's JavaScript glue that the worker uses. */
type GlueModule = {
  default: (init?: {
    module_or_path: string | Response;
  }) => Promise<{ memory?: WebAssembly.Memory } | undefined>;
  Session: SessionCtor;
};

/** The parts of `@f-office/core` used when `module` is `"@f-office/core"`. */
type CoreModule = {
  init: (source?: string | Response) => Promise<void>;
  wasmMemoryBytes?: () => number;
  Session: SessionCtor;
  callTool: typeof Core.callTool;
};

/** The bytes of a new blank document named `name`, from the `new` tool of `core`. */
async function newDocx(core: CoreModule, name: string): Promise<ArrayBuffer> {
  const result = await core.callTool("new", { file: name });
  const made = result.written[0];
  if (result.failed || !made) {
    throw new Error(result.text || "the engine made no document");
  }
  return made.bytes.slice().buffer;
}

/**
 * Fetches `wasmUrl` with a streaming byte counter that posts `"engine"` progress updates while
 * preserving `WebAssembly.instantiateStreaming` zero-copy compilation.
 */
async function fetchWasmWithProgress(
  wasmUrl: string,
  post: (message: FromWorker) => void,
): Promise<Response> {
  const response = await fetch(wasmUrl);
  if (!response.ok || !response.body || typeof TransformStream === "undefined") {
    return response;
  }
  const contentLength = Number(response.headers.get("content-length") ?? 0);
  const total = Number.isFinite(contentLength) && contentLength > 0 ? contentLength : undefined;
  let loaded = 0;
  let lastPost = 0;
  const emit = (force = false) => {
    const now = performance.now();
    if (!force && now - lastPost < 50) return;
    lastPost = now;
    post({
      kind: "progress",
      progress: {
        stage: "engine",
        loaded,
        ...(total !== undefined ? { total } : {}),
        fraction: total !== undefined ? Math.min(1, loaded / total) : null,
        pagesReady: 0,
        complete: false,
      },
    });
  };
  emit(true);
  const counter = new TransformStream<Uint8Array, Uint8Array>({
    transform(chunk, controller) {
      loaded += chunk.byteLength;
      emit();
      controller.enqueue(chunk);
    },
    flush() {
      emit(true);
    },
  });
  return new Response(response.body.pipeThrough(counter), {
    status: response.status,
    statusText: response.statusText,
    headers: response.headers,
  });
}

const postMessageToHost = (message: FromWorker, transfer: Transferable[] = []) => {
  self.postMessage(message, { transfer });
};

const host = new Host(
  async (url, wasm) => {
    const wasmSource =
      wasm !== null ? await fetchWasmWithProgress(wasm, postMessageToHost) : undefined;
    if (url === "@f-office/core") {
      if (!wasmSource) {
        postMessageToHost({
          kind: "progress",
          progress: { stage: "engine", fraction: null, pagesReady: 0, complete: false },
        });
      }
      const core = (await import("@f-office/core")) as unknown as CoreModule;
      await core.init(wasmSource);
      return {
        fontsNeeded: (docx, optionsJson) =>
          core.Session.fontsNeeded(docx, optionsJson),
        ...(core.Session.fontsNeededSource
          ? {
              fontsNeededSource: (len, readAt, optionsJson) =>
                core.Session.fontsNeededSource!(len, readAt, optionsJson),
            }
          : {}),
        memoryBytes: () => core.wasmMemoryBytes?.() ?? 0,
        progressiveDraft: true,
        stagedOpen: typeof core.Session.prototype?.stageDocx === "function",
        session: () => new core.Session(),
        newDocx: (name) => newDocx(core, name),
      };
    }
    const module = (await import(/* @vite-ignore */ url)) as GlueModule;
    const output = await module.default(
      wasmSource === undefined ? undefined : { module_or_path: wasmSource },
    );
    const memory = output?.memory;
    return {
      fontsNeeded: (docx, optionsJson) =>
        module.Session.fontsNeeded(docx, optionsJson),
      ...(module.Session.fontsNeededSource
        ? {
            fontsNeededSource: (len, readAt, optionsJson) =>
              module.Session.fontsNeededSource!(len, readAt, optionsJson),
          }
        : {}),
      memoryBytes: () => memory?.buffer.byteLength ?? 0,
      progressiveDraft: true,
      stagedOpen: typeof module.Session.prototype?.stageDocx === "function",
      session: () => new module.Session(),
    };
  },
  postMessageToHost,
  (run) => setTimeout(run, 0),
  BROWSER_FETCH,
  new CopyQueue(),
  PRINT_COPY_IDLE_MS,
  true,
);

self.onmessage = (event: MessageEvent<ToWorker>) => {
  void host.handle(event.data);
};
