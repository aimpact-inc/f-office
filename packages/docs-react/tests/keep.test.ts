import { IDBFactory } from "fake-indexeddb";
import { describe, expect, it, vi } from "vitest";
import type { View } from "@f-office/docs/chrome";
import {
  browserSlots,
  databaseSlots,
  folderSlots,
  KEEP_LIMIT,
  KEPT_COUNT_LIMIT,
  KEPT_SIZE_LIMIT,
  Keeper,
  openDatabase,
  sessionTabMemory,
  type Folder,
  type KeptDocument,
  type Slots,
} from "../src/keep.js";
import { MemorySlots, MemoryTab, must } from "./fake.js";

const VIEW: View = {
  zoom: "fixed",
  factor: 1.5,
  place: { page: 3, x: -12, y: 40.5 },
};

function bytes(...values: number[]): ArrayBuffer {
  return new Uint8Array(values).buffer;
}

function notFound(): DOMException {
  return new DOMException("missing", "NotFoundError");
}

class MemoryFolder implements Folder {
  readonly files = new Map<string, ArrayBuffer>();

  getFileHandle = (name: string, options?: { create?: boolean }) => {
    if (!this.files.has(name) && !options?.create) {
      return Promise.reject(notFound());
    }
    return Promise.resolve({
      getFile: () => Promise.resolve(new Blob([must(this.files.get(name))])),
      createWritable: () =>
        Promise.resolve({
          write: (data: ArrayBuffer) => {
            this.files.set(name, data);
            return Promise.resolve();
          },
          close: () => Promise.resolve(),
        }),
    });
  };

  removeEntry = (name: string) =>
    this.files.delete(name) ? Promise.resolve() : Promise.reject(notFound());

  keys = async function* (this: MemoryFolder) {
    for (const name of [...this.files.keys()]) {
      await Promise.resolve();
      yield name;
    }
  };
}

async function roundTrip(slots: Slots): Promise<unknown[]> {
  await slots.write("bytes", bytes(1, 2, 3));
  const read = await slots.read("bytes");
  const names = await slots.names();
  await slots.remove("bytes");
  await slots.remove("bytes");
  return [
    read && [...new Uint8Array(read)],
    names,
    await slots.read("bytes"),
    await slots.names(),
  ];
}

/** A keeper of `slots` in the tab `tab`, which keeps views at once, with the clock `now`. */
function keeperOf(
  slots: MemorySlots,
  tab = new MemoryTab(),
  now: () => number = Date.now,
): Keeper {
  return new Keeper(Promise.resolve(slots), { delay: 0, tab, now });
}

/** The name, bytes and view of a kept document. */
function contents(kept: KeptDocument | null) {
  const { name, bytes: data, view } = must(kept);
  return [name, [...new Uint8Array(data)], view];
}

/** A clock that moves one second at each reading, from 2026-12-12 00:00 UTC. */
function ticking(): () => number {
  let time = Date.UTC(2026, 11, 12);
  return () => (time += 1000);
}

/** Writes a record of a document straight into `slots`, as a keeper of this version does. */
function seedRecord(
  slots: MemorySlots,
  id: string,
  sizeBytes: number,
  updatedAt: string,
): void {
  const record = {
    id,
    display_name: `${id}.docx`,
    size_bytes: sizeBytes,
    view: null,
    created_at: updatedAt,
    updated_at: updatedAt,
  };
  slots.data.set(
    `document-${id}.json`,
    new TextEncoder().encode(JSON.stringify(record)).buffer,
  );
  slots.data.set(`document-${id}.docx`, bytes(1));
}

describe("Keeper persistence", () => {
  it("keeps a file and its last view under an ID of its own, and a new file beside it", async () => {
    const slots = new MemorySlots();
    const tab = new MemoryTab();
    const keeper = keeperOf(slots, tab);
    expect(await keeper.load()).toBeNull();
    expect(await keeper.keep("a.docx", bytes(1, 2))).toBe("kept");
    const id = must(tab.value);
    expect(id).toMatch(
      /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/,
    );
    keeper.keepView({ ...VIEW, factor: 3 });
    keeper.keepView(VIEW);
    await vi.waitFor(async () => {
      expect((await keeperOf(slots, tab).load())?.view).toEqual(VIEW);
    });
    expect(contents(await keeperOf(slots, tab).load())).toEqual([
      "a.docx",
      [1, 2],
      VIEW,
    ]);
    expect(await keeper.keep("b.docx", bytes(3))).toBe("kept");
    expect(tab.value).not.toBe(id);
    expect(contents(await keeper.load())).toEqual(["b.docx", [3], null]);
    expect((await keeper.recent()).map((kept) => kept.name)).toEqual([
      "b.docx",
      "a.docx",
    ]);
    expect(contents(await keeper.open(id))).toEqual(["a.docx", [1, 2], VIEW]);
    expect(tab.value).toBe(id);
  });

  it("keeps two documents for two tabs, and a reload of each tab shows its own", async () => {
    const slots = new MemorySlots();
    const now = ticking();
    const first = new MemoryTab();
    const second = new MemoryTab();
    await keeperOf(slots, first, now).keep("first.docx", bytes(1));
    await keeperOf(slots, second, now).keep("second.docx", bytes(2));
    expect(contents(await keeperOf(slots, first, now).load())).toEqual([
      "first.docx",
      [1],
      null,
    ]);
    expect(contents(await keeperOf(slots, second, now).load())).toEqual([
      "second.docx",
      [2],
      null,
    ]);
    // A tab that has shown no document opens the one that changed last.
    const firstAgain = keeperOf(slots, first, now);
    await firstAgain.load();
    await firstAgain.keepVersion("first.docx", bytes(9));
    const fresh = new MemoryTab();
    expect(contents(await keeperOf(slots, fresh, now).load())).toEqual([
      "first.docx",
      [9],
      null,
    ]);
    expect(fresh.value).toBe(first.value);
    expect(await keeperOf(slots, new MemoryTab(), now).recent()).toHaveLength(
      2,
    );
  });

  it("keeps a file with the name of the tab's document as a new version of it, also after a reload, and any other file as a new document", async () => {
    const slots = new MemorySlots();
    const tab = new MemoryTab();
    const now = ticking();
    const keeper = keeperOf(slots, tab, now);
    expect(await keeper.keepVersion("a.docx", bytes(1))).toBe("kept");
    const id = tab.value;
    const [before] = await keeper.recent();
    const reloaded = keeperOf(slots, tab, now);
    await reloaded.load();
    expect(await reloaded.keepVersion("a.docx", bytes(2, 3))).toBe("kept");
    expect(tab.value).toBe(id);
    const [after, ...others] = await keeper.recent();
    expect(others).toEqual([]);
    expect(must(after).createdAt).toBe(must(before).createdAt);
    expect(must(after).updatedAt > must(before).updatedAt).toBe(true);
    expect([must(after).name, must(after).sizeBytes]).toEqual(["a.docx", 2]);
    // A version too large to keep leaves the tab's document as it was.
    expect(
      await keeper.keepVersion("a.docx", new ArrayBuffer(KEEP_LIMIT + 1)),
    ).toBe("too-large");
    expect(contents(await keeper.load())).toEqual(["a.docx", [2, 3], null]);
    expect(await keeper.keepVersion("b.docx", bytes(4))).toBe("kept");
    expect(tab.value).not.toBe(id);
    expect((await keeper.recent()).map((kept) => kept.name)).toEqual([
      "b.docx",
      "a.docx",
    ]);
  });

  it("closes the tab's document: a reload shows none, the document stays kept, and a new version after it is a new document", async () => {
    const slots = new MemorySlots();
    const tab = new MemoryTab();
    const keeper = keeperOf(slots, tab);
    await keeper.keep("a.docx", bytes(1));
    keeper.keepView(VIEW);
    await keeper.close();
    expect(await keeperOf(slots, tab).load()).toBeNull();
    const [kept] = await keeper.recent();
    expect(must(kept).name).toBe("a.docx");
    expect(contents(await keeper.open(must(kept).id))).toEqual([
      "a.docx",
      [1],
      VIEW,
    ]);
    await keeper.close();
    keeper.keepView(VIEW);
    await keeper.rename("none.docx");
    await keeper.keepVersion("b.docx", bytes(2));
    expect((await keeper.recent()).map((recent) => recent.name)).toEqual([
      "b.docx",
      "a.docx",
    ]);
    expect(await keeper.open("gone")).toBeNull();
  });

  it("keeps a file as a new document in a page that did not load the tab's document, though it has the same name", async () => {
    const slots = new MemorySlots();
    const tab = new MemoryTab();
    await keeperOf(slots, tab).keep("report.docx", bytes(1));
    const shown = tab.value;
    // The page opens another document of the same name without showing the tab's document.
    const page = keeperOf(slots, tab);
    page.keepView(VIEW);
    await page.rename("other.docx");
    await page.keepVersion("report.docx", bytes(2));
    expect(tab.value).not.toBe(shown);
    expect(
      (await page.recent()).map((kept) => [kept.name, kept.sizeBytes]),
    ).toEqual([
      ["report.docx", 1],
      ["report.docx", 1],
    ]);
    expect(contents(await page.open(must(shown)))).toEqual([
      "report.docx",
      [1],
      null,
    ]);
  });

  it("keeps the pending view of the document that the tab leaves", async () => {
    const slots = new MemorySlots();
    const tab = new MemoryTab();
    const keeper = new Keeper(Promise.resolve(slots), { delay: 60_000, tab });
    await keeper.keep("a.docx", bytes(1));
    const id = must(tab.value);
    keeper.keepView(VIEW);
    await keeper.keep("b.docx", bytes(2));
    expect((await keeper.open(id))?.view).toEqual(VIEW);
  });

  it("renames the tab's document and keeps its bytes and view, and renames nothing in a tab without one", async () => {
    const slots = new MemorySlots();
    const tab = new MemoryTab();
    const keeper = keeperOf(slots, tab);
    await keeper.rename("none.docx");
    expect(slots.data.size).toBe(0);
    await keeper.keep("a.docx", bytes(1, 2));
    keeper.keepView(VIEW);
    await keeper.flush();
    await keeper.rename("Plan.docx");
    expect(contents(await keeperOf(slots, tab).load())).toEqual([
      "Plan.docx",
      [1, 2],
      VIEW,
    ]);
  });

  it("drops the documents that changed first when the store holds too many", async () => {
    const slots = new MemorySlots();
    const now = ticking();
    const first = new MemoryTab();
    await keeperOf(slots, first, now).keep("first.docx", bytes(1));
    for (let made = 1; made < KEPT_COUNT_LIMIT; made += 1) {
      await keeperOf(slots, new MemoryTab(), now).keep(
        `${String(made)}.docx`,
        bytes(2),
      );
    }
    expect(await keeperOf(slots, first, now).recent()).toHaveLength(
      KEPT_COUNT_LIMIT,
    );
    await keeperOf(slots, new MemoryTab(), now).keep("last.docx", bytes(3));
    const recent = await keeperOf(slots, first, now).recent();
    expect(recent).toHaveLength(KEPT_COUNT_LIMIT);
    expect(recent.map((kept) => kept.name)).not.toContain("first.docx");
    expect(await keeperOf(slots, first, now).load()).toBeNull();
    expect(slots.data.size).toBe(2 * KEPT_COUNT_LIMIT);
  });

  it("drops the documents that changed first when the store holds too many bytes, but never the one it keeps", async () => {
    const slots = new MemorySlots();
    const third = KEPT_SIZE_LIMIT / 3;
    seedRecord(slots, "old", third, "2026-12-01T00:00:00.000Z");
    seedRecord(slots, "middle", third, "2026-12-02T00:00:00.000Z");
    seedRecord(slots, "new", third, "2026-12-03T00:00:00.000Z");
    const keeper = keeperOf(slots, new MemoryTab(), ticking());
    await keeper.keep("small.docx", bytes(1));
    expect((await keeper.recent()).map((kept) => kept.name)).toEqual([
      "small.docx",
      "new.docx",
      "middle.docx",
    ]);
    // The document that it keeps stays, also when the documents of another tab changed after it.
    seedRecord(slots, "later", KEPT_SIZE_LIMIT, "2027-01-01T00:00:00.000Z");
    await keeper.keepVersion("small.docx", bytes(2));
    expect((await keeper.recent()).map((kept) => kept.name)).toEqual([
      "small.docx",
    ]);
  });

  it("moves the one document of the earlier store once, with its view, and removes the earlier entries", async () => {
    const slots = new MemorySlots();
    const encode = (value: unknown) =>
      new TextEncoder().encode(JSON.stringify(value)).buffer;
    slots.data.set("name", encode("old.docx"));
    slots.data.set("bytes", bytes(4, 5));
    slots.data.set("view", encode(VIEW));
    const tab = new MemoryTab();
    expect(contents(await keeperOf(slots, tab).load())).toEqual([
      "old.docx",
      [4, 5],
      VIEW,
    ]);
    expect(
      [...slots.data.keys()].filter((key) => !key.startsWith("document-")),
    ).toEqual([]);
    expect(await keeperOf(slots, new MemoryTab()).recent()).toHaveLength(1);
    // Earlier entries without bytes hold no document: they go, and nothing moves.
    const partial = new MemorySlots();
    partial.data.set("name", encode("old.docx"));
    expect(await keeperOf(partial).load()).toBeNull();
    expect(partial.data.size).toBe(0);
  });

  it("refuses files above the limit and survives storage failures", async () => {
    const slots = new MemorySlots();
    const keeper = keeperOf(slots);
    await keeper.keep("a.docx", bytes(1));
    expect(await keeper.keep("big.docx", new ArrayBuffer(KEEP_LIMIT + 1))).toBe(
      "too-large",
    );
    expect(await keeper.recent()).toHaveLength(1);
    slots.blocked = true;
    expect(await keeper.keep("a.docx", bytes(1))).toBe("failed");
    expect(await keeper.load()).toBeNull();
    expect(await keeper.recent()).toEqual([]);
    await expect(keeper.close()).resolves.toBeUndefined();
    const none = new Keeper(Promise.reject(new Error("no storage")), {
      tab: new MemoryTab(),
    });
    expect(await none.keep("a.docx", bytes(1))).toBe("failed");
    expect(await none.load()).toBeNull();
  });

  it("reads a record with an unparseable view as one without a view, and skips records it cannot read", async () => {
    const slots = new MemorySlots();
    const tab = new MemoryTab();
    const keeper = keeperOf(slots, tab);
    await keeper.keep("a.docx", bytes(1));
    const name = `document-${must(tab.value)}.json`;
    const record = JSON.parse(
      new TextDecoder().decode(must(slots.data.get(name))),
    ) as Record<string, unknown>;
    slots.data.set(
      name,
      new TextEncoder().encode(
        JSON.stringify({ ...record, view: { zoom: "odd" } }),
      ).buffer,
    );
    expect((await keeper.load())?.view).toBeNull();
    slots.data.set(
      "document-broken.json",
      new TextEncoder().encode("[]").buffer,
    );
    slots.data.set(
      "document-partial.json",
      new TextEncoder().encode('{"id":"partial"}').buffer,
    );
    expect(await keeper.recent()).toHaveLength(1);
  });

  it("remembers the tab's document in sessionStorage, and in the page where it is blocked", () => {
    const tab = sessionTabMemory();
    tab.write("one");
    expect([
      tab.read(),
      sessionStorage.getItem("f-office-docs:document"),
    ]).toEqual(["one", "one"]);
    sessionStorage.clear();
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    const blocked = sessionTabMemory();
    expect(blocked.read()).toBeNull();
    blocked.write("two");
    expect(blocked.read()).toBe("two");
    vi.restoreAllMocks();
  });
});

describe("browser storage slots", () => {
  it("stores slots in an OPFS folder", async () => {
    const folder = new MemoryFolder();
    folder.files.set("other.txt", bytes(9));
    expect(await roundTrip(folderSlots(folder))).toEqual([
      [1, 2, 3],
      ["bytes"],
      null,
      [],
    ]);
    const failing = folderSlots({
      getFileHandle: () => Promise.reject(new Error("blocked")),
      removeEntry: () => Promise.reject(new Error("blocked")),
      keys: () => folder.keys(),
    });
    await expect(failing.read("name")).rejects.toThrow("blocked");
    await expect(failing.remove("name")).rejects.toThrow("blocked");
  });

  it("stores slots in IndexedDB and returns null on version errors", async () => {
    const database = must(await openDatabase(new IDBFactory()));
    expect(await roundTrip(databaseSlots(database))).toEqual([
      [1, 2, 3],
      ["bytes"],
      null,
      [],
    ]);
    database.close();
    await expect(databaseSlots(database).read("name")).rejects.toThrow();
    const newer = new IDBFactory();
    await new Promise((resolve) => {
      const request = newer.open("f-office-viewer", 2);
      request.onsuccess = () => {
        request.result.close();
        resolve(null);
      };
    });
    expect(await openDatabase(newer)).toBeNull();
  });

  it("falls back cleanly when storage APIs are absent", async () => {
    expect(await browserSlots()).toBeNull();
    vi.stubGlobal("indexedDB", new IDBFactory());
    expect(await browserSlots()).not.toBeNull();
    vi.unstubAllGlobals();
  });
});
