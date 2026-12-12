/**
 * The faults that the keeper's tear model (tests/keep.tear.ts) found, each fixed at its root: the
 * tabs of a browser share one store, so their keepers take turns under one lock, each version's
 * bytes go to a slot of their own that the record names, and a page removes the bytes that no
 * record names.
 */

import { describe, expect, it } from "vitest";
import { Keeper } from "../src/keep.js";
import { MemoryLocks, MemorySlots, MemoryTab, must } from "./fake.js";

function bytes(...values: number[]): ArrayBuffer {
  return new Uint8Array(values).buffer;
}

const encode = (value: unknown) =>
  new TextEncoder().encode(JSON.stringify(value)).buffer;

/** A tab of a browser whose tabs share `slots` and `locks`. */
function tabOf(slots: MemorySlots, locks: MemoryLocks, tab = new MemoryTab()) {
  return {
    tab,
    keeper: new Keeper(Promise.resolve(slots), { delay: 0, tab, locks }),
  };
}

/** The slots of bytes in `slots`. */
const bytesSlots = (slots: MemorySlots) =>
  [...slots.data.keys()].filter((slot) => slot.endsWith(".docx"));

describe("Keeper with several tabs", () => {
  it("keeps a rename of one tab while another tab keeps a new version of the document", async () => {
    const slots = new MemorySlots();
    const locks = new MemoryLocks();
    const first = tabOf(slots, locks);
    expect(await first.keeper.keep("a.docx", bytes(1))).toBe("kept");
    const second = tabOf(slots, locks, new MemoryTab());
    expect((await second.keeper.load())?.name).toBe("a.docx");
    // The first tab reads the record for its new version and waits there; the second renames.
    const held = slots.hold(/\.json$/);
    const version = first.keeper.keepVersion("a.docx", bytes(1, 2));
    await held.reached;
    const renamed = second.keeper.rename("b.docx");
    held.release();
    expect(await version).toBe("kept");
    await renamed;
    const kept = must(await tabOf(slots, locks, first.tab).keeper.load());
    expect(kept.name).toBe("b.docx");
    expect([...new Uint8Array(kept.bytes)]).toEqual([1, 2]);
  });

  it("moves the document of the store before the per-document store once, when two tabs start at once", async () => {
    const slots = new MemorySlots();
    slots.data.set("name", encode("old.docx"));
    slots.data.set("bytes", bytes(9));
    slots.data.set("view", encode(null));
    const locks = new MemoryLocks();
    await Promise.all([
      tabOf(slots, locks).keeper.load(),
      tabOf(slots, locks).keeper.load(),
    ]);
    const recent = await tabOf(slots, locks).keeper.recent();
    expect(recent.map((document) => document.name)).toEqual(["old.docx"]);
  });

  it("moves it to one document when a move runs again after a page closed during one", async () => {
    const slots = new MemorySlots();
    slots.data.set("name", encode("old.docx"));
    slots.data.set("bytes", bytes(9));
    slots.data.set("view", encode(null));
    const locks = new MemoryLocks();
    // The first page's move writes the document, and its removal of the old entries fails.
    const remove = slots.remove;
    slots.remove = () => Promise.reject(new Error("closed"));
    await tabOf(slots, locks).keeper.load();
    slots.remove = remove;
    expect(slots.data.has("name")).toBe(true);
    await tabOf(slots, locks).keeper.load();
    const recent = await tabOf(slots, locks).keeper.recent();
    expect(recent.map((document) => document.name)).toEqual(["old.docx"]);
  });

  it("leaves no bytes of a new document whose record a full store refuses", async () => {
    const slots = new MemorySlots();
    const { keeper } = tabOf(slots, new MemoryLocks());
    slots.refuse = /\.json$/;
    expect(await keeper.keep("a.docx", bytes(1, 2, 3))).toBe("failed");
    expect(bytesSlots(slots)).toEqual([]);
  });

  it("keeps the document as it was when the record of its new version is refused", async () => {
    const slots = new MemorySlots();
    const locks = new MemoryLocks();
    const { tab, keeper } = tabOf(slots, locks);
    expect(await keeper.keep("a.docx", bytes(1))).toBe("kept");
    slots.refuse = /\.json$/;
    expect(await keeper.keepVersion("a.docx", bytes(1, 2, 3))).toBe("failed");
    slots.refuse = null;
    const kept = must(await tabOf(slots, locks, tab).keeper.load());
    expect([...new Uint8Array(kept.bytes)]).toEqual([1]);
    expect((await keeper.recent())[0]?.sizeBytes).toBe(1);
    expect(bytesSlots(slots)).toHaveLength(1);
  });

  it("removes, at a page's first call, the bytes that no record names", async () => {
    const slots = new MemorySlots();
    const locks = new MemoryLocks();
    const { tab, keeper } = tabOf(slots, locks);
    expect(await keeper.keep("a.docx", bytes(1))).toBe("kept");
    // Bytes that a page that closed during a write left.
    slots.data.set("document-gone.0.docx", bytes(5));
    expect(await tabOf(slots, locks, tab).keeper.load()).not.toBeNull();
    expect(bytesSlots(slots)).toHaveLength(1);
    expect(slots.data.has("document-gone.0.docx")).toBe(false);
  });

  it("reads a document that a keeper kept before the bytes had a slot for each version", async () => {
    const slots = new MemorySlots();
    const record = {
      id: "earlier",
      display_name: "e.docx",
      size_bytes: 2,
      view: null,
      created_at: "2026-12-12T00:00:00.000Z",
      updated_at: "2026-12-12T00:00:00.000Z",
    };
    slots.data.set("document-earlier.json", encode(record));
    slots.data.set("document-earlier.docx", bytes(4, 5));
    const { keeper } = tabOf(slots, new MemoryLocks());
    const kept = must(await keeper.open("earlier"));
    expect([...new Uint8Array(kept.bytes)]).toEqual([4, 5]);
    expect(slots.data.has("document-earlier.docx")).toBe(true);
  });
});
