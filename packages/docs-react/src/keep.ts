import { parseView, type View } from "@f-office/docs/chrome";

/** The largest file kept across reloads, in bytes: 50 MB. */
export const KEEP_LIMIT = 50_000_000;

/** The most documents that the browser keeps: as many as Word's list of recent documents shows. */
export const KEPT_COUNT_LIMIT = 50;

/** The most bytes that the kept documents take together: 500 MB. */
export const KEPT_SIZE_LIMIT = 500_000_000;

/** How long the view stays still before persisting it, in milliseconds. */
export const VIEW_DELAY = 400;

/** A file that the viewer shows: its name, its bytes, and its last view. */
export type Kept = {
  readonly name: string;
  readonly bytes: ArrayBuffer;
  readonly view: View | null;
};

/** A document kept in this browser: its file, under the ID that the keeper gave it. */
export type KeptDocument = Kept & { readonly id: string };

/** A document of the recent list: a kept document without its bytes. */
export type RecentDocument = {
  readonly id: string;
  readonly name: string;
  readonly sizeBytes: number;
  /** When the document was first kept, as an ISO 8601 time in UTC. */
  readonly createdAt: string;
  /** When the document, its name or its view last changed, as an ISO 8601 time in UTC. */
  readonly updatedAt: string;
};

/** Outcome of attempting to persist an opened file across reloads. */
export type KeepResult = "kept" | "too-large" | "failed";

/** User-facing note describing persistence status. */
export const KEEP_NOTES: Record<KeepResult, string> = {
  kept: "Kept in this browser",
  "too-large": `Not kept across a reload: larger than ${String(KEEP_LIMIT / 1_000_000)} MB`,
  failed: "Not kept across a reload: the browser's storage is blocked or full",
};

/** Browser storage of named entries of bytes. */
export type Slots = {
  read: (name: string) => Promise<ArrayBuffer | null>;
  write: (name: string, data: ArrayBuffer) => Promise<void>;
  remove: (name: string) => Promise<void>;
  /** The names of the stored entries. */
  names: () => Promise<string[]>;
};

/**
 * Locks that every tab of the browser shares, as the browser's Web Locks: `request` runs `work`
 * once no other holder of the lock `name` runs, and lets the lock go when `work` ends or its page
 * closes.
 */
export type Locks = {
  request: <T>(name: string, work: () => Promise<T>) => Promise<T>;
};

/** The browser's Web Locks; where it has none, no lock, and the keeper's own queue orders the
 * work of its page alone. */
export function browserLocks(): Locks {
  const locks =
    typeof navigator === "undefined"
      ? undefined
      : (navigator as Partial<Navigator>).locks;
  return locks
    ? { request: (name, work) => locks.request(name, () => work()) }
    : { request: (_name, work) => work() };
}

/**
 * Which kept document a browser tab shows: its ID, `""` after the tab closed its document, or
 * `null` in a tab that has shown none yet. A reload keeps it, and another tab has its own.
 */
export type TabMemory = {
  read: () => string | null;
  write: (value: string) => void;
};

/** The value of {@link TabMemory} after the tab closed its document. */
const CLOSED = "";

/** The key of the tab's document in `sessionStorage`. */
const TAB_KEY = "f-office-docs:document";

/** The tab's memory in `sessionStorage`, or a memory of this page alone where it is blocked. */
export function sessionTabMemory(): TabMemory {
  let own: string | null = null;
  return {
    read: () => {
      try {
        return sessionStorage.getItem(TAB_KEY);
      } catch {
        return own;
      }
    },
    write: (value) => {
      own = value;
      try {
        sessionStorage.setItem(TAB_KEY, value);
      } catch {
        // The page's own memory holds it.
      }
    },
  };
}

/** The stored record of a kept document, without its bytes; its keys are those it is stored
 * with. */
type DocumentRecord = {
  readonly id: string;
  readonly display_name: string;
  readonly size_bytes: number;
  readonly view: View | null;
  readonly created_at: string;
  readonly updated_at: string;
  /** The slot of its bytes: each version has a slot of its own, so that a version whose record
   * is not written leaves the document as it was. */
  readonly bytes_name: string;
};

const recordName = (id: string) => `document-${id}.json`;
/** The slot of the bytes of a document that a keeper kept before the bytes had a slot for each
 * version, which its record does not name. */
const firstBytesName = (id: string) => `document-${id}.docx`;
const versionBytesName = (id: string, version: string) =>
  `document-${id}.${version}.docx`;
const RECORD_NAME = /^document-(.+)\.json$/;
const BYTES_NAME = /^document-.+\.docx$/;

/** The lock under which the keepers of all tabs of the browser take turns. */
const LOCK = "f-office-viewer-keeper";

/** The ID of the document that keepers before the per-document store kept, once it is moved: one
 * ID, so that a move that runs again, after a page closed during one, keeps one document. */
const OLD_DOCUMENT_ID = "00000000-0000-7000-8000-000000000000";

/** The entries of the one document that keepers before the per-document store kept. */
const OLD_ENTRIES = ["name", "bytes", "view"] as const;

function encode(value: unknown): ArrayBuffer {
  return new TextEncoder().encode(JSON.stringify(value)).slice().buffer;
}

function decodeJson(data: ArrayBuffer | null): unknown {
  if (data === null) {
    return null;
  }
  return JSON.parse(new TextDecoder().decode(data)) as unknown;
}

/** The record that `data` holds, or `null` when it holds none. */
function decodeRecord(data: ArrayBuffer | null): DocumentRecord | null {
  const value = decodeJson(data);
  if (typeof value !== "object" || value === null) {
    return null;
  }
  const fields = value as Record<string, unknown>;
  const { id, display_name, size_bytes, created_at, updated_at } = fields;
  if (
    typeof id !== "string" ||
    typeof display_name !== "string" ||
    typeof size_bytes !== "number" ||
    typeof created_at !== "string" ||
    typeof updated_at !== "string"
  ) {
    return null;
  }
  const view = fields.view === null ? null : parseView(fields.view);
  const bytes_name =
    typeof fields.bytes_name === "string"
      ? fields.bytes_name
      : firstBytesName(id);
  return {
    id,
    display_name,
    size_bytes,
    view,
    created_at,
    updated_at,
    bytes_name,
  };
}

/** A UUIDv7 of the time `ms`: the time in its first 48 bits, then random bits. */
function uuidV7(ms: number): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  for (let at = 5, rest = ms; at >= 0; at -= 1, rest = Math.floor(rest / 256)) {
    bytes[at] = rest % 256;
  }
  bytes[6] = 0x70 | ((bytes[6] ?? 0) & 0x0f);
  bytes[8] = 0x80 | ((bytes[8] ?? 0) & 0x3f);
  const hex = [...bytes]
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

/** Options of a {@link Keeper}. */
export type KeeperOptions = {
  /** How long the view stays still before it is kept, in milliseconds. */
  delay?: number;
  /** Which document this tab shows; `sessionStorage` by default. */
  tab?: TabMemory;
  /** The time now, in milliseconds since 1970. */
  now?: () => number;
  /** The locks that the tabs of the browser share; the browser's Web Locks by default. */
  locks?: Locks;
};

/**
 * Keeps the documents that the viewer opens in browser-private storage (OPFS with IndexedDB
 * fallback), each under its own ID with its last view, so that a reload reopens the tab's
 * document and no document replaces another. The oldest documents go first when the store holds
 * more than {@link KEPT_COUNT_LIMIT} documents or {@link KEPT_SIZE_LIMIT} bytes. Calls never
 * throw and execute in order, and the keepers of all tabs of the browser take turns under one
 * lock, so that no tab writes over a change that another tab made meanwhile.
 */
export class Keeper {
  readonly #slots: Promise<Slots | null>;
  readonly #delay: number;
  readonly #tab: TabMemory;
  readonly #now: () => number;
  readonly #locks: Locks;
  #queue: Promise<unknown> = Promise.resolve();
  /** The ID of the kept document that this page shows: one that it loaded, opened or kept. */
  #shown: string | null = null;
  /** The active document ID in FIFO queue order inside `#run` (tracks async `keepVersion` IDs). */
  #queuedShown: string | null = null;
  /** Monotonic counter incremented synchronously on each open/keep/close to guard stale `#tab` writes. */
  #epoch = 0;
  #moved = false;
  #tidied = false;
  #lastTime = 0;
  #pending: { readonly id: string; readonly view: View } | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined = undefined;

  constructor(
    slots: Promise<Slots | null>,
    {
      delay = VIEW_DELAY,
      tab = sessionTabMemory(),
      now = Date.now,
      locks = browserLocks(),
    }: KeeperOptions = {},
  ) {
    this.#slots = slots.catch(() => null);
    this.#delay = delay;
    this.#tab = tab;
    this.#now = now;
    this.#locks = locks;
  }

  /**
   * Loads the tab's document: the one that it showed before a reload, nothing after it closed
   * its document, and in a tab that has shown none, the document that changed last. Resolves
   * with `null` when there is none or storage cannot be read.
   */
  load(): Promise<KeptDocument | null> {
    const epoch = this.#epoch;
    return this.#run(null, async (slots) => {
      const shown = this.#tab.read();
      if (shown === CLOSED) {
        return null;
      }
      if (shown !== null) {
        return this.#show(await this.#read(slots, shown), epoch);
      }
      const newest = (await this.#records(slots))[0];
      if (!newest || this.#tab.read() !== null) {
        return null;
      }
      if (epoch === this.#epoch) {
        this.#tab.write(newest.id);
      }
      return this.#show(await this.#read(slots, newest.id), epoch);
    });
  }

  /** Loads the kept document `id` and makes it the tab's document; `null` when it is gone. */
  open(id: string): Promise<KeptDocument | null> {
    if (this.#pending) {
      void this.flush();
    }
    this.#epoch += 1;
    this.#shown = id;
    this.#tab.write(id);
    return this.#run(null, (slots) => {
      this.#queuedShown = id;
      return this.#read(slots, id);
    });
  }

  /** The kept documents, the one that changed last first. */
  recent(): Promise<RecentDocument[]> {
    return this.#run([], async (slots) =>
      (await this.#records(slots)).map((record) => ({
        id: record.id,
        name: record.display_name,
        sizeBytes: record.size_bytes,
        createdAt: record.created_at,
        updatedAt: record.updated_at,
      })),
    );
  }

  /** Keeps a document that the tab opens as a new document of its own, such as a new blank
   * document, and makes it the tab's document. The documents kept before stay kept. */
  keep(name: string, bytes: ArrayBuffer): Promise<KeepResult> {
    this.#epoch += 1;
    const id = this.#newDocument();
    return this.#write(name, bytes, () => {
      this.#queuedShown = id;
      return Promise.resolve(id);
    });
  }

  /**
   * Keeps a file that the page opens: when the document that the page shows has the name
   * `name`, as a new version of it, such as the same file opened again after a reload or the
   * version that a host loads after an edit; otherwise as a new document of its own, which
   * becomes the tab's document. A document of the tab that the page did not load stays as it
   * is.
   */
  keepVersion(name: string, bytes: ArrayBuffer): Promise<KeepResult> {
    const epoch = ++this.#epoch;
    return this.#write(name, bytes, async (slots) => {
      const shown = this.#queuedShown;
      const record = shown
        ? decodeRecord(await slots.read(recordName(shown)))
        : null;
      if (shown && record?.display_name === name) {
        if (epoch === this.#epoch) {
          this.#shown = shown;
          this.#tab.write(shown);
        }
        return shown;
      }
      const id = this.#newDocument(epoch === this.#epoch);
      this.#queuedShown = id;
      return id;
    });
  }

  /** Gives the document that the page shows a new name, and keeps its bytes and its view. */
  rename(name: string): Promise<void> {
    return this.#run(undefined, async (slots) => {
      const shown = this.#queuedShown;
      if (shown) {
        await this.#change(slots, shown, (record) => ({
          ...record,
          display_name: name,
        }));
      }
    });
  }

  /** Keeps the view of the document that the page shows once scrolling and zooming settle for
   * the delay. */
  keepView(view: View): void {
    const shown = this.#shown;
    if (!shown) {
      return;
    }
    clearTimeout(this.#timer);
    this.#pending = { id: shown, view };
    this.#timer = setTimeout(() => void this.flush(), this.#delay);
  }

  /** Keeps a pending view at once (e.g. on `pagehide`). */
  flush(): Promise<void> {
    const pending = this.#pending;
    clearTimeout(this.#timer);
    this.#timer = undefined;
    this.#pending = null;
    return this.#run(undefined, async (slots) => {
      if (pending) {
        await this.#change(slots, pending.id, (record) => ({
          ...record,
          view: pending.view,
        }));
      }
    });
  }

  /** Closes the tab's document: a reload of the tab shows none, and the document stays kept. */
  close(): Promise<void> {
    const epoch = ++this.#epoch;
    void this.flush();
    this.#shown = null;
    this.#tab.write(CLOSED);
    return this.#run(undefined, () => {
      this.#queuedShown = null;
      if (epoch === this.#epoch) {
        this.#shown = null;
        this.#tab.write(CLOSED);
      }
      return Promise.resolve();
    });
  }

  /** Makes `kept` the document that the page shows. */
  #show(kept: KeptDocument | null, epoch: number): KeptDocument | null {
    if (kept) {
      this.#queuedShown = kept.id;
      if (epoch === this.#epoch) {
        this.#shown = kept.id;
      }
    }
    return kept;
  }

  /** Makes a new document the tab's document, and gives its ID. The pending view of the
   * document that the tab leaves is kept. */
  #newDocument(activate = true): string {
    if (this.#pending) {
      void this.flush();
    }
    const id = uuidV7(this.#now());
    if (activate) {
      this.#shown = id;
      this.#tab.write(id);
    }
    return id;
  }

  /** A time after every time that this keeper gave before, as an ISO 8601 time in UTC. */
  #time(): string {
    this.#lastTime = Math.max(this.#now(), this.#lastTime + 1);
    return new Date(this.#lastTime).toISOString();
  }

  /** Keeps `bytes` under the name `name` as the document whose ID `idOf` gives, in the queue. A
   * file larger than {@link KEEP_LIMIT} is not kept, and the tab's document stays the one that
   * `idOf` gave. */
  #write(
    name: string,
    bytes: ArrayBuffer,
    idOf: (slots: Slots) => Promise<string>,
  ): Promise<KeepResult> {
    const copy = bytes.byteLength > KEEP_LIMIT ? null : bytes.slice(0);
    return this.#run<KeepResult>("failed", async (slots) => {
      const id = await idOf(slots);
      if (!copy) {
        return "too-large";
      }
      const before = decodeRecord(await slots.read(recordName(id)));
      const time = this.#time();
      await this.#writeDocument(slots, copy, {
        id,
        display_name: name,
        size_bytes: copy.byteLength,
        view: before?.view ?? null,
        created_at: before?.created_at ?? time,
        updated_at: time,
      });
      if (before) {
        await removeLeftover(slots, before.bytes_name);
      }
      await this.#trim(slots, id);
      return "kept";
    });
  }

  /** Writes `bytes` to a slot of their own and then the record that names them. When the record
   * is not written, the bytes go again and the document stays as it was. */
  async #writeDocument(
    slots: Slots,
    bytes: ArrayBuffer,
    record: Omit<DocumentRecord, "bytes_name">,
  ): Promise<void> {
    const bytesName = versionBytesName(record.id, uuidV7(this.#now()));
    await slots.write(bytesName, bytes);
    try {
      await slots.write(
        recordName(record.id),
        encode({ ...record, bytes_name: bytesName } satisfies DocumentRecord),
      );
    } catch (error) {
      await removeLeftover(slots, bytesName);
      throw error;
    }
  }

  async #change(
    slots: Slots,
    id: string,
    change: (record: DocumentRecord) => DocumentRecord,
  ): Promise<void> {
    const record = decodeRecord(await slots.read(recordName(id)));
    if (record) {
      await slots.write(
        recordName(id),
        encode({ ...change(record), updated_at: this.#time() }),
      );
    }
  }

  async #read(slots: Slots, id: string): Promise<KeptDocument | null> {
    const record = decodeRecord(await slots.read(recordName(id)));
    const bytes = record && (await slots.read(record.bytes_name));
    return record && bytes
      ? { id, name: record.display_name, bytes, view: record.view }
      : null;
  }

  /** The records of the kept documents, the one that changed last first. */
  async #records(slots: Slots): Promise<DocumentRecord[]> {
    const records: DocumentRecord[] = [];
    for (const name of await slots.names()) {
      const id = RECORD_NAME.exec(name)?.[1];
      const record =
        id === undefined ? null : decodeRecord(await slots.read(name));
      if (record) {
        records.push(record);
      }
    }
    return records.sort((a, b) => b.updated_at.localeCompare(a.updated_at));
  }

  /** Removes the oldest documents but `kept` while the store holds too many or too much. */
  async #trim(slots: Slots, kept: string): Promise<void> {
    const records = await this.#records(slots);
    let count = records.length;
    let size = records.reduce((sum, record) => sum + record.size_bytes, 0);
    for (const record of records.reverse()) {
      if (count <= KEPT_COUNT_LIMIT && size <= KEPT_SIZE_LIMIT) {
        return;
      }
      if (record.id !== kept) {
        await slots.remove(record.bytes_name);
        await slots.remove(recordName(record.id));
        count -= 1;
        size -= record.size_bytes;
      }
    }
  }

  /** Moves the one document that keepers before the per-document store kept into the store, as
   * a document of its own, once. */
  async #move(slots: Slots): Promise<void> {
    if (this.#moved) {
      return;
    }
    this.#moved = true;
    const name = decodeJson(await slots.read("name"));
    const bytes = await slots.read("bytes");
    if (typeof name === "string" && bytes !== null) {
      const view = decodeJson(await slots.read("view"));
      const time = this.#time();
      await this.#writeDocument(slots, bytes, {
        id: OLD_DOCUMENT_ID,
        display_name: name,
        size_bytes: bytes.byteLength,
        view: view === null ? null : parseView(view),
        created_at: time,
        updated_at: time,
      });
    }
    for (const entry of OLD_ENTRIES) {
      await slots.remove(entry);
    }
  }

  /** Removes, once for each page, the bytes that no record names: those of a version whose record
   * was not written, of a page that closed while it wrote, or of a removal that failed. It runs
   * under the lock, so no other tab writes meanwhile. */
  async #tidy(slots: Slots): Promise<void> {
    if (this.#tidied) {
      return;
    }
    this.#tidied = true;
    const named = new Set(
      (await this.#records(slots)).map((record) => record.bytes_name),
    );
    for (const name of await slots.names()) {
      if (BYTES_NAME.test(name) && !named.has(name)) {
        await slots.remove(name);
      }
    }
  }

  #run<T>(fallback: T, work: (slots: Slots) => Promise<T>): Promise<T> {
    const run = this.#queue.then(() =>
      this.#locks.request(LOCK, async () => {
        const slots = await this.#slots;
        if (!slots) {
          return fallback;
        }
        await this.#move(slots);
        // What the tidy-up leaves after a failure, the next page removes.
        await this.#tidy(slots).catch(() => undefined);
        return await work(slots);
      }),
    );
    const result = run.catch(() => fallback);
    this.#queue = result;
    return result;
  }
}

/** Removes `name`, bytes that no record names any more; when that fails, the next page removes
 * them. */
async function removeLeftover(slots: Slots, name: string): Promise<void> {
  await slots.remove(name).catch(() => undefined);
}

/** Minimal OPFS directory interface needed by {@link folderSlots}. */
export type Folder = {
  getFileHandle: (
    name: string,
    options?: { create?: boolean },
  ) => Promise<{
    getFile: () => Promise<Blob>;
    createWritable: () => Promise<{
      write: (data: ArrayBuffer) => Promise<void>;
      close: () => Promise<void>;
    }>;
  }>;
  removeEntry: (name: string) => Promise<void>;
  keys: () => AsyncIterable<string>;
};

function missing(error: unknown): boolean {
  return error instanceof DOMException && error.name === "NotFoundError";
}

/** Stores entries as `.bin` files in an OPFS folder. */
export function folderSlots(folder: Folder): Slots {
  const file = (name: string) => `${name}.bin`;
  return {
    read: async (name) => {
      try {
        const handle = await folder.getFileHandle(file(name));
        return await (await handle.getFile()).arrayBuffer();
      } catch (error) {
        if (missing(error)) {
          return null;
        }
        throw error;
      }
    },
    write: async (name, data) => {
      const handle = await folder.getFileHandle(file(name), { create: true });
      const writable = await handle.createWritable();
      await writable.write(data);
      await writable.close();
    },
    remove: async (name) => {
      await folder.removeEntry(file(name)).catch((error: unknown) => {
        if (!missing(error)) {
          throw error;
        }
      });
    },
    names: async () => {
      const names: string[] = [];
      for await (const name of folder.keys()) {
        if (name.endsWith(".bin")) {
          names.push(name.slice(0, -".bin".length));
        }
      }
      return names;
    },
  };
}

const DATABASE = "f-office-viewer";
const STORE = "kept";

/** Stores entries in an IndexedDB object store. */
export function databaseSlots(database: IDBDatabase): Slots {
  const run = <T>(
    mode: IDBTransactionMode,
    work: (store: IDBObjectStore) => IDBRequest<T>,
  ) =>
    new Promise<T>((resolve, reject) => {
      const transaction = database.transaction(STORE, mode);
      const request = work(transaction.objectStore(STORE));
      transaction.oncomplete = () => {
        resolve(request.result);
      };
      transaction.onerror = transaction.onabort = () => {
        reject(transaction.error ?? new Error("the browser's storage refused"));
      };
    });
  return {
    read: async (name) => {
      const data: unknown = await run("readonly", (store) => store.get(name));
      return data instanceof ArrayBuffer ? data : null;
    },
    write: async (name, data) => {
      await run("readwrite", (store) => store.put(data, name));
    },
    remove: async (name) => {
      await run("readwrite", (store) => store.delete(name));
    },
    names: async () => {
      const keys = await run("readonly", (store) => store.getAllKeys());
      return keys.filter((key): key is string => typeof key === "string");
    },
  };
}

/** Opens the IndexedDB database, returning `null` when blocked. */
export function openDatabase(factory: IDBFactory): Promise<IDBDatabase | null> {
  return new Promise((resolve) => {
    const request = factory.open(DATABASE, 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore(STORE);
    };
    request.onsuccess = () => {
      resolve(request.result);
    };
    request.onerror = () => {
      resolve(null);
    };
  });
}

/** Browser-private storage: OPFS when writable, IndexedDB fallback, or `null` when unavailable. */
export async function browserSlots(): Promise<Slots | null> {
  try {
    if (
      typeof FileSystemFileHandle !== "undefined" &&
      "createWritable" in FileSystemFileHandle.prototype
    ) {
      const root = await navigator.storage.getDirectory();
      return folderSlots(
        await root.getDirectoryHandle(DATABASE, { create: true }),
      );
    }
  } catch {
    // Fall through to IndexedDB.
  }
  try {
    if (typeof indexedDB !== "undefined") {
      const database = await openDatabase(indexedDB);
      return database && databaseSlots(database);
    }
  } catch {
    return null;
  }
  return null;
}
