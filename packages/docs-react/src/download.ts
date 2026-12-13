import type { DocsDownload } from "@f-office/docs";

/**
 * A download of the same document that its reader may read: a copy of the answer of `download`,
 * which nobody reads itself, so that each open of the viewer and the provider's own read get the
 * whole body.
 */
export function readableCopy(
  download: DocsDownload,
): DocsDownload & { readonly response: Promise<Response> } {
  return {
    response: Promise.resolve(download.response).then((answer) =>
      answer.clone(),
    ),
    ...(download.size === undefined ? {} : { size: download.size }),
  };
}

/** The bytes of the document `name` in `answer`, or a rejection that says why there are none. */
export async function answerBytes(
  answer: Response,
  name: string,
): Promise<ArrayBuffer> {
  if (!answer.ok) {
    throw new Error(
      `The file ${name} cannot be read: the server answered HTTP ${String(answer.status)}.`,
    );
  }
  return answer.arrayBuffer();
}

/** What `error` says, as a sentence for the reader. */
export function reasonOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Whether `error` is the end of a read that its caller stopped. */
export function stopped(error: unknown): boolean {
  return error instanceof DOMException && error.name === "AbortError";
}
