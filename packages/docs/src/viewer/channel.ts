import type { FromWorker, ToWorker } from "./protocol.js";

/** The calls of a worker that the element makes. */
export type WorkerLike = {
  postMessage: (message: ToWorker, transfer: Transferable[]) => void;
  terminate: () => void;
  onmessage: ((event: MessageEvent<FromWorker>) => void) | null;
};

/** A message of the worker that answers an ask. */
export type Answer = Extract<
  FromWorker,
  {
    kind:
      | "ready"
      | "needs"
      | "opened"
      | "closed"
      | "pdf"
      | "text"
      | "markdown"
      | "new"
      | "markup-mode"
      | "revisions"
      | "comments";
  }
>;

/** A message to the worker that carries a correlation request ID. */
export type AskMessage = Extract<
  ToWorker,
  {
    kind:
      | "init"
      | "needs"
      | "fonts"
      | "open"
      | "close"
      | "pdf"
      | "text"
      | "markdown"
      | "new"
      | "markup-mode"
      | "revisions"
      | "comments";
  }
>;

const ANSWER_KINDS: ReadonlySet<FromWorker["kind"]> = new Set<Answer["kind"]>([
  "ready",
  "needs",
  "opened",
  "closed",
  "pdf",
  "text",
  "markdown",
  "new",
  "markup-mode",
  "revisions",
  "comments",
]);

/** Answer kinds tied to the currently open document that a new open or close supersedes. */
const DOCUMENT_SCOPED_KINDS: ReadonlySet<Answer["kind"]> = new Set<Answer["kind"]>([
  "opened",
  "closed",
  "pdf",
  "text",
  "markdown",
  "markup-mode",
  "revisions",
  "comments",
]);

/** Whether `message` answers an ask. */
export function isAnswer(message: FromWorker): message is Answer {
  return ANSWER_KINDS.has(message.kind);
}

/** One in-flight ask waiting for the worker's correlated answer (`reqId`). */
type Waiting = {
  readonly id: number;
  readonly kind: Answer["kind"];
  readonly resolve: (message: FromWorker) => void;
  readonly reject: (error: Error) => void;
};

/**
 * The element's talk with its worker: posts messages and correlates in-flight asks by `reqId`.
 *
 * Lifecycle asks (`open`, `close`, `init`) supersede earlier overlapping asks in the same scope
 * with an accurate reason, while independent query/export asks (`needs`, `pdf`, `text`, `markdown`)
 * coexist and settle independently by `reqId`.
 */
export class WorkerChannel {
  #worker: WorkerLike | null = null;
  #pending = new Map<number, Waiting>();
  #nextId = 1;

  /** Talks with `worker`, whose messages go to `receive`. */
  connect(worker: WorkerLike, receive: (message: FromWorker) => void): void {
    worker.onmessage = (event) => {
      receive(event.data);
    };
    this.#worker = worker;
  }

  /** Ends the talk: terminates the worker and rejects every pending ask. */
  disconnect(): void {
    this.#worker?.terminate();
    this.#worker = null;
    const stale = [...this.#pending.values()];
    this.#pending.clear();
    for (const entry of stale) {
      entry.reject(new Error("the viewer was removed"));
    }
  }

  /** Posts `message` with a fresh `reqId`, and resolves with the worker's matching answer. */
  ask(
    kind: Waiting["kind"],
    message: AskMessage,
    transfer: Transferable[] = [],
  ): Promise<FromWorker> {
    return new Promise((resolve, reject) => {
      this.#supersedeFor(kind);
      const id = this.#nextId++;
      this.#pending.set(id, { id, kind, resolve, reject });
      try {
        this.post({ ...message, reqId: id }, transfer);
      } catch (error) {
        this.#pending.delete(id);
        reject(error instanceof Error ? error : new Error(String(error)));
      }
    });
  }

  /** Posts `message` with the buffers `transfer`, which it hands over. */
  post(message: ToWorker, transfer: Transferable[] = []): void {
    if (!this.#worker) {
      throw new Error("the viewer is not in a document");
    }
    this.#worker.postMessage(message, transfer);
  }

  /** Resolves the waiting ask matching `message.kind` and `message.reqId`. */
  answer(message: Answer): void {
    if (message.reqId !== undefined) {
      const entry = this.#pending.get(message.reqId);
      if (entry && entry.kind === message.kind) {
        this.#pending.delete(message.reqId);
        entry.resolve(message);
      }
      return;
    }
    // Compatibility fallback for mock workers that omit `reqId`: settle the oldest matching ask.
    for (const [id, entry] of this.#pending) {
      if (entry.kind === message.kind) {
        this.#pending.delete(id);
        entry.resolve(message);
        return;
      }
    }
  }

  /**
   * Rejects the pending ask matching `reqId` (excluding unsolicited background errors whose
   * `reqId` is undefined, and never consuming `"ready"` failures silently), returning whether an
   * ask consumed the error.
   */
  reject(message: string, reqId?: number): boolean {
    if (reqId === undefined) {
      return false;
    }
    const entry = this.#pending.get(reqId);
    if (!entry || entry.kind === "ready") {
      return false;
    }
    this.#pending.delete(reqId);
    entry.reject(new Error(message));
    return true;
  }

  #supersedeFor(incoming: Answer["kind"]): void {
    if (incoming === "opened") {
      this.#rejectMatching(
        (entry) => DOCUMENT_SCOPED_KINDS.has(entry.kind),
        "a newer file was opened",
      );
    } else if (incoming === "closed") {
      this.#rejectMatching(
        (entry) => DOCUMENT_SCOPED_KINDS.has(entry.kind),
        "the document was closed",
      );
    } else if (incoming === "ready") {
      this.#rejectMatching(
        (entry) => entry.kind === "ready",
        "the viewer was reinitialized",
      );
    }
  }

  #rejectMatching(predicate: (entry: Waiting) => boolean, reason: string): void {
    const cancelled: Waiting[] = [];
    for (const [id, entry] of this.#pending) {
      if (predicate(entry)) {
        this.#pending.delete(id);
        cancelled.push(entry);
      }
    }
    for (const entry of cancelled) {
      entry.reject(new Error(reason));
    }
  }
}
