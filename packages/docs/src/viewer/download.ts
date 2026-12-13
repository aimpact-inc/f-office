import type { OpenProgress } from "./protocol.js";

/**
 * A document whose bytes come over the network, such as a file that a host fetches from its
 * store: the viewer shows its name at once and counts its bytes in the open's progress as they
 * come, while the engine starts.
 */
export type DocsDownload = {
  /** The answer whose body holds the document, as `fetch` gives it. */
  readonly response: Response | Promise<Response>;
  /** The document's size in bytes, when the host knows it and the answer may not say it. */
  readonly size?: number;
};

/** Whether `source` is a download, not the document's bytes. */
export function isDownload(
  source: ArrayBuffer | Uint8Array | Blob | DocsDownload,
): source is DocsDownload {
  return (
    !(source instanceof ArrayBuffer) &&
    !(source instanceof Uint8Array) &&
    !(source instanceof Blob)
  );
}

/** How many reports of progress a download of a known size gives at most. */
const REPORTS = 100;

/** The bytes after which a download of an unknown size reports its progress again. */
const UNKNOWN_SIZE_STEP = 256 * 1024;

/** The length that `response`'s header gives, or undefined without one. */
function declaredLength(response: Response): number | undefined {
  const header = response.headers.get("content-length");
  const length = header === null ? Number.NaN : Number(header);
  return Number.isSafeInteger(length) && length > 0 ? length : undefined;
}

/**
 * A snapshot of a download that has `loaded` of `total` bytes, or of an unknown total: no bytes
 * are none done, and an empty document is done, whatever the other number is.
 */
function downloadProgress(
  loaded: number,
  total: number | undefined,
): OpenProgress {
  return {
    stage: "download",
    loaded,
    ...(total === undefined ? {} : { total }),
    fraction:
      total === 0
        ? 1
        : loaded === 0
          ? 0
          : total === undefined
            ? null
            : Math.min(1, loaded / total),
    pagesReady: 0,
    complete: false,
  };
}

/**
 * Reads the document of `download` into a `Blob`, and reports the bytes read with `progress`:
 * at the start, before the server answers, so that the open shows its progress at once; again
 * when the answer gives the size; each hundredth of a known size (or each 256 KiB of an unknown
 * one); and at the end. A stop of `signal` cancels the read. Rejects when the server answered
 * with an error.
 */
export async function readDownload(
  download: DocsDownload,
  progress: (snapshot: OpenProgress) => void,
  signal: AbortSignal,
): Promise<Blob> {
  progress(downloadProgress(0, download.size));
  const response = await download.response;
  if (signal.aborted) {
    response.body?.cancel().catch(() => undefined);
    signal.throwIfAborted();
  }
  if (!response.ok) {
    throw new Error(
      `the file cannot be read: the server answered HTTP ${String(response.status)}`,
    );
  }
  const total = download.size ?? declaredLength(response);
  if (total !== download.size) progress(downloadProgress(0, total));
  const body = response.body;
  if (!body) {
    const whole = await response.blob();
    signal.throwIfAborted();
    progress(downloadProgress(whole.size, whole.size));
    return whole;
  }
  const step = total === undefined ? UNKNOWN_SIZE_STEP : total / REPORTS;
  const reader = body.getReader();
  const cancel = (): void => {
    reader.cancel().catch(() => undefined);
  };
  signal.addEventListener("abort", cancel, { once: true });
  try {
    const chunks: Uint8Array<ArrayBuffer>[] = [];
    let loaded = 0;
    let reported = 0;
    for (;;) {
      const { done, value } = await reader.read();
      signal.throwIfAborted();
      if (done) break;
      chunks.push(value);
      loaded += value.byteLength;
      if (loaded - reported >= step) {
        reported = loaded;
        progress(downloadProgress(loaded, total));
      }
    }
    progress(downloadProgress(loaded, loaded));
    return new Blob(chunks);
  } finally {
    signal.removeEventListener("abort", cancel);
  }
}
