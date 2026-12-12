/**
 * tear model test of the browser keeper with several tabs: up to three tabs of one browser share
 * its storage (tests/keep-browser.ts); each tab opens, reloads and closes, keeps a new document or
 * a file that it opens, renames its document, keeps its view, opens a recent document and closes
 * its document. Three acts run at a time, each an event of its own, while storage calls come late
 * or fail. A run may start from the store of the keepers before the per-document store. After
 * each step the model checks the store at rest:
 *
 * - a confirmed change stays: the name, the view and the bytes of each document are those of the
 *   last confirmed change of them, or of a change after it that failed;
 * - each document's record and bytes agree: the bytes exist and have the record's size;
 * - no bytes stay that no record names, once a later page has loaded;
 * - the document of the store before the per-document store is moved once.
 *
 *   pnpm exec tear test tests/keep.tear.ts --runs 200
 */

import {
  assert,
  choice,
  g,
  generated,
  host,
  test,
  type Choice,
} from "@anomaly/tear/mbt";
import type { View } from "@f-office/docs/chrome";
import { Keeper } from "../src/keep.js";
import { MemoryTab } from "./fake.js";
import { newPage, nextEvent, Profile, type Page } from "./keep-browser.js";

type Key = string;

/** What a tab does. */
type TabAct =
  | {
      op: "reload" | "tab-close" | "new" | "rename" | "view" | "close-doc";
      tab: Key;
    }
  | { op: "file"; tab: Key; same: boolean }
  | { op: "open"; tab: Key; nth: number };

type KeepAct = { op: "tab-open" } | { op: "old-store" } | TabAct;

type StorageAct =
  { op: "fail"; at: number } | { op: "slow"; at: number; turns: number };

type Act = KeepAct | StorageAct;

type Reply = { status: "ok" | "failed" | "gone"; value?: string };

type Tab = {
  key: Key;
  memory: MemoryTab;
  page: Page;
  keeper: Keeper;
  open: boolean;
};

/** A change of one field of a document that an act asked for, by its token. */
type Change = {
  field: Field;
  token: string;
  /** Whether the act confirmed it: null while it runs or after its page went. */
  confirmed: boolean | null;
};

type Field = "name" | "view" | "bytes";

type Browser = {
  profile: Profile;
  tabs: Tab[];
  pages: number;
  tokens: number;
  changes: Change[];
  /** The token of the bytes of the document of the store before the per-document store, if a run
   * made one. */
  old: string | null;
  /** The length of the write log when each load that ended started. */
  loads: number[];
  clock: number;
};

type Snap = {
  open: Key[];
  made: number;
  old: boolean;
  /** What the store at rest breaks, by the check's name. */
  problems: { check: string; text: string }[];
};

function newKeeper(
  browser: Browser,
  memory: MemoryTab,
): { page: Page; keeper: Keeper } {
  browser.pages += 1;
  const page = newPage(`p${String(browser.pages)}`);
  const keeper = new Keeper(Promise.resolve(browser.profile.slots(page)), {
    delay: 1_000_000,
    tab: memory,
    now: () => browser.clock,
    locks: browser.profile.locks(page),
  });
  return { page, keeper };
}

/** A new token: the number that the name, the view or the bytes of a change carry. */
function token(browser: Browser): number {
  browser.tokens += 1;
  return browser.tokens;
}

const nameOf = (token: number) => `d${String(token)}.docx`;

const viewOf = (token: number): View => ({
  zoom: "fixed",
  factor: 1,
  place: { page: token, x: 0, y: 0 },
});

/** Bytes that carry `token` in their first two bytes, of a size that varies with it. */
function bytesOf(token: number): ArrayBuffer {
  const bytes = new Uint8Array(4 + (token % 5)).fill(7);
  bytes[0] = token % 256;
  bytes[1] = Math.floor(token / 256) % 256;
  return bytes.buffer;
}

const tokenOfBytes = (data: ArrayBuffer): string => {
  const bytes = new Uint8Array(data);
  return String((bytes[0] ?? 0) + 256 * (bytes[1] ?? 0));
};

type Record_ = {
  id: string;
  display_name: string;
  size_bytes: number;
  view: View | null;
  /** The slot of its bytes. */
  bytes_name: string;
};

/** The record in `data`; a record of a keeper before the bytes had a slot for each version
 * names no slot, and its bytes are at `document-<id>.docx`. */
function decodeRecord(data: ArrayBuffer): Record_ | null {
  try {
    const record = JSON.parse(new TextDecoder().decode(data)) as Omit<
      Record_,
      "bytes_name"
    > & { bytes_name?: string };
    return {
      ...record,
      bytes_name: record.bytes_name ?? `document-${record.id}.docx`,
    };
  } catch {
    return null;
  }
}

const RECORD = /^document-(.+)\.json$/;
/** The bytes of a document: one slot for each version, `document-<id>.<version>.docx`, or
 * `document-<id>.docx` from a keeper before that. */
const BYTES = /^document-([^.]+)(?:\.[^.]+)?\.docx$/;

/** The tokens that a record or bytes of `id` carry, field by field. */
function tokensOf(
  slot: string,
  data: ArrayBuffer,
): { id: string; field: Field; token: string }[] {
  const bytes = BYTES.exec(slot);
  if (bytes?.[1] !== undefined)
    return [{ id: bytes[1], field: "bytes", token: tokenOfBytes(data) }];
  const record = RECORD.exec(slot);
  const value = record?.[1] === undefined ? null : decodeRecord(data);
  if (!record?.[1] || !value) return [];
  const found = [
    { id: record[1], field: "name" as Field, token: value.display_name },
  ];
  const page = value.view?.place?.page;
  if (page !== undefined)
    found.push({ id: record[1], field: "view", token: String(page) });
  return found;
}

/** Runs `work` of `tab` and gives its reply: "gone" when the tab's page went first. A change that
 * it asked for is confirmed when the act ends with no storage fault of its page and not "failed". */
async function runOf(
  browser: Browser,
  tab: Tab,
  work: () => Promise<Reply>,
  changes: Change[] = [],
): Promise<Reply> {
  const page = tab.page;
  const faults = browser.profile.faulted(page);
  browser.changes.push(...changes);
  const reply = await Promise.race([
    work(),
    page.died.then((): Reply => ({ status: "gone" })),
  ]);
  if (reply.status === "gone") return reply;
  const confirmed =
    reply.status === "ok" && browser.profile.faulted(page) === faults;
  for (const change of changes) change.confirmed = confirmed;
  return reply;
}

const keepReply = (result: string): Reply => ({
  status: result === "kept" ? "ok" : "failed",
});

/** The name of the document that `tab` shows now, as the store holds it. */
function shownName(browser: Browser, tab: Tab): string | null {
  const id = tab.memory.value;
  const data = id ? browser.profile.data.get(`document-${id}.json`) : undefined;
  return data ? (decodeRecord(data)?.display_name ?? null) : null;
}

/** Loads the tab's document in its new page; a load that no fault hit counts as one after which
 * no bytes stay that no record names. */
async function load(browser: Browser, tab: Tab): Promise<Reply> {
  const start = browser.profile.writes.length;
  const faults = browser.profile.faulted(tab.page);
  const reply = await runOf(browser, tab, async () => {
    const kept = await tab.keeper.load();
    return { status: "ok", value: kept?.id ?? "none" };
  });
  if (reply.status === "ok" && browser.profile.faulted(tab.page) === faults)
    browser.loads.push(start);
  return reply;
}

function openTab(browser: Browser): Promise<Reply> {
  const memory = new MemoryTab();
  const { page, keeper } = newKeeper(browser, memory);
  const tab: Tab = {
    key: `t${String(browser.tabs.length)}`,
    memory,
    page,
    keeper,
    open: true,
  };
  browser.tabs.push(tab);
  return load(browser, tab);
}

function reload(browser: Browser, tab: Tab): Promise<Reply> {
  tab.page.kill();
  const { page, keeper } = newKeeper(browser, tab.memory);
  tab.page = page;
  tab.keeper = keeper;
  return load(browser, tab);
}

function keepFile(browser: Browser, tab: Tab, same: boolean): Promise<Reply> {
  const n = token(browser);
  const shown = same ? shownName(browser, tab) : null;
  const name = shown ?? nameOf(n);
  const changes: Change[] = [
    { field: "bytes", token: String(n), confirmed: null },
  ];
  if (shown === null)
    changes.push({ field: "name", token: name, confirmed: null });
  return runOf(
    browser,
    tab,
    async () => keepReply(await tab.keeper.keepVersion(name, bytesOf(n))),
    changes,
  );
}

function keepNew(browser: Browser, tab: Tab): Promise<Reply> {
  const n = token(browser);
  return runOf(
    browser,
    tab,
    async () => keepReply(await tab.keeper.keep(nameOf(n), bytesOf(n))),
    [
      { field: "bytes", token: String(n), confirmed: null },
      { field: "name", token: nameOf(n), confirmed: null },
    ],
  );
}

function rename(browser: Browser, tab: Tab): Promise<Reply> {
  const n = token(browser);
  return runOf(
    browser,
    tab,
    async () => {
      await tab.keeper.rename(nameOf(n));
      return { status: "ok" };
    },
    [{ field: "name", token: nameOf(n), confirmed: null }],
  );
}

function keepView(browser: Browser, tab: Tab): Promise<Reply> {
  const n = token(browser);
  return runOf(
    browser,
    tab,
    async () => {
      tab.keeper.keepView(viewOf(n));
      await tab.keeper.flush();
      return { status: "ok" };
    },
    [{ field: "view", token: String(n), confirmed: null }],
  );
}

function openRecent(browser: Browser, tab: Tab, nth: number): Promise<Reply> {
  return runOf(browser, tab, async () => {
    const recent = await tab.keeper.recent();
    const chosen = recent[nth % Math.max(recent.length, 1)];
    if (!chosen) return { status: "ok", value: "none" };
    const kept = await tab.keeper.open(chosen.id);
    return { status: kept ? "ok" : "failed", value: chosen.id };
  });
}

/** The store of the keepers before the per-document store: one document under fixed names. */
function oldStore(browser: Browser): Reply {
  const n = token(browser);
  const encode = (value: unknown) =>
    new TextEncoder().encode(JSON.stringify(value)).buffer;
  browser.old = String(n);
  browser.profile.data.set("name", encode(nameOf(n)));
  browser.profile.data.set("bytes", bytesOf(n));
  browser.profile.data.set("view", encode(null));
  return { status: "ok" };
}

function tabAct(browser: Browser, tab: Tab, act: TabAct): Promise<Reply> {
  switch (act.op) {
    case "reload":
      return reload(browser, tab);
    case "tab-close":
      tab.page.kill();
      tab.open = false;
      return Promise.resolve({ status: "ok" });
    case "new":
      return keepNew(browser, tab);
    case "file":
      return keepFile(browser, tab, act.same);
    case "rename":
      return rename(browser, tab);
    case "view":
      return keepView(browser, tab);
    case "open":
      return openRecent(browser, tab, act.nth);
    case "close-doc":
      return runOf(browser, tab, async () => {
        await tab.keeper.close();
        return { status: "ok" };
      });
  }
}

function perform(browser: Browser, act: KeepAct): Promise<Reply> {
  browser.clock += 1;
  if (act.op === "tab-open") return openTab(browser);
  if (act.op === "old-store") return Promise.resolve(oldStore(browser));
  const tab = browser.tabs.find((item) => item.key === act.tab && item.open);
  if (!tab) return Promise.resolve({ status: "gone" });
  return tabAct(browser, tab, act);
}

const isStorageAct = (act: Act): act is StorageAct =>
  act.op === "fail" || act.op === "slow";

function prepare(browser: Browser, act: StorageAct): void {
  if (act.op === "fail") browser.profile.fail(act.at);
  else browser.profile.slow(act.at, act.turns);
}

/** Starts each act as an event of its own: the next starts once the one before waits. */
async function round(browser: Browser, actions: Act[]): Promise<Reply[]> {
  for (const act of actions) if (isStorageAct(act)) prepare(browser, act);
  const replies: Promise<Reply>[] = [];
  for (const act of actions) {
    replies.push(
      isStorageAct(act)
        ? Promise.resolve({ status: "ok" })
        : perform(browser, act),
    );
    await nextEvent();
  }
  return Promise.all(replies);
}

/** Where each token of a field was first written, in the order of the write log. */
function firstWrites(
  browser: Browser,
): Map<string, { id: string; at: number }> {
  const first = new Map<string, { id: string; at: number }>();
  browser.profile.writes.forEach((write, at) => {
    if (write.data === null) return;
    for (const found of tokensOf(write.slot, write.data)) {
      const key = `${found.field}:${found.token}`;
      if (!first.has(key)) first.set(key, { id: found.id, at });
    }
  });
  return first;
}

/** The token that each field of each document holds now. */
function current(browser: Browser): Map<string, string> {
  const now = new Map<string, string>();
  for (const { id, record } of records(browser)) {
    now.set(`${id}:name`, record.display_name);
    const page = record.view?.place?.page;
    if (page !== undefined) now.set(`${id}:view`, String(page));
    const bytes = browser.profile.data.get(record.bytes_name);
    if (bytes) now.set(`${id}:bytes`, tokenOfBytes(bytes));
  }
  return now;
}

/** The records of the store, by their documents' ids. */
function records(browser: Browser): { id: string; record: Record_ }[] {
  const found: { id: string; record: Record_ }[] = [];
  for (const [slot, data] of browser.profile.data) {
    const id = RECORD.exec(slot)?.[1];
    const record = id === undefined ? null : decodeRecord(data);
    if (id !== undefined && record) found.push({ id, record });
  }
  return found;
}

/** A confirmed change stays: each field holds the token of the last confirmed change of it in
 * the write log, or of a change after it that the keeper did not confirm. */
function lostChanges(browser: Browser): string[] {
  const first = firstWrites(browser);
  const now = current(browser);
  const byField = new Map<
    string,
    { token: string; at: number; confirmed: boolean | null }[]
  >();
  for (const change of browser.changes) {
    const write = first.get(`${change.field}:${change.token}`);
    if (!write) continue;
    const key = `${write.id}:${change.field}`;
    const list = byField.get(key) ?? [];
    list.push({
      token: change.token,
      at: write.at,
      confirmed: change.confirmed,
    });
    byField.set(key, list);
  }
  const lost: string[] = [];
  for (const [key, list] of byField) {
    const held = now.get(key);
    if (held === undefined) continue;
    const last = list
      .filter((item) => item.confirmed === true)
      .sort((a, b) => b.at - a.at)[0];
    if (!last) continue;
    const allowed = list.filter(
      (item) => item === last || (item.confirmed !== true && item.at > last.at),
    );
    if (!allowed.some((item) => item.token === held))
      lost.push(
        `${key} holds ${held}, though ${last.token} was confirmed after it`,
      );
  }
  return lost;
}

/** Each record's bytes exist and have its size. */
function torn(browser: Browser): string[] {
  const found: string[] = [];
  for (const { id, record } of records(browser)) {
    const bytes = browser.profile.data.get(record.bytes_name);
    if (!bytes) found.push(`${id} has a record and no bytes`);
    else if (bytes.byteLength !== record.size_bytes)
      found.push(
        `${id} has ${String(bytes.byteLength)} bytes, its record says ${String(record.size_bytes)}`,
      );
  }
  return found;
}

/** For each bytes slot, where in the write log no record named it any more: its own write, or
 * the record write or removal that left it. */
function unnamedSince(browser: Browser): Map<string, number> {
  const named = new Map<string, string>();
  const since = new Map<string, number>();
  const leave = (id: string, at: number) => {
    const slot = named.get(id);
    if (slot !== undefined) since.set(slot, at);
    named.delete(id);
  };
  browser.profile.writes.forEach((write, at) => {
    const id = RECORD.exec(write.slot)?.[1];
    if (id === undefined) {
      if (BYTES.test(write.slot)) since.set(write.slot, at);
      return;
    }
    const record = write.data === null ? null : decodeRecord(write.data);
    if (record?.bytes_name === named.get(id)) return;
    leave(id, at);
    if (record) {
      named.set(id, record.bytes_name);
      since.delete(record.bytes_name);
    }
  });
  return since;
}

/** Bytes that no record names, and that no record named when a page loaded since: no page
 * removed them. */
function leftovers(browser: Browser): string[] {
  const loaded = Math.max(-1, ...browser.loads);
  const named = new Set(
    records(browser).map(({ record }) => record.bytes_name),
  );
  const since = unnamedSince(browser);
  const found: string[] = [];
  for (const slot of browser.profile.data.keys()) {
    if (!BYTES.test(slot) || named.has(slot)) continue;
    if ((since.get(slot) ?? -1) < loaded)
      found.push(
        `${slot} has no record, and a page loaded after no record named it`,
      );
  }
  return found;
}

/** The document of the store before the per-document store is in the store once at most: no two
 * documents hold its bytes, which only its move writes. */
function movedTwice(browser: Browser): string[] {
  if (browser.old === null) return [];
  let copies = 0;
  for (const { record } of records(browser)) {
    const bytes = browser.profile.data.get(record.bytes_name);
    if (bytes && tokenOfBytes(bytes) === browser.old) copies += 1;
  }
  return copies > 1
    ? [`the old store's document is kept ${String(copies)} times`]
    : [];
}

function observe(browser: Browser): Snap {
  const problems = [
    ...lostChanges(browser).map((text) => ({ check: "confirmed-kept", text })),
    ...torn(browser).map((text) => ({ check: "record-and-bytes", text })),
    ...leftovers(browser).map((text) => ({ check: "no-leftover-bytes", text })),
    ...movedTwice(browser).map((text) => ({ check: "moved-once", text })),
  ];
  return {
    open: browser.tabs.filter((tab) => tab.open).map((tab) => tab.key),
    made: browser.tabs.length,
    old: browser.old !== null,
    problems,
  };
}

const browser = host<Browser, Act, Reply, Snap>({
  open: () =>
    Promise.resolve({
      profile: new Profile(),
      tabs: [],
      pages: 0,
      tokens: 0,
      changes: [],
      old: null,
      loads: [],
      clock: Date.parse("2026-12-13T00:00:00Z"),
    }),
  async act(app, act) {
    if (!isStorageAct(act)) return perform(app, act);
    prepare(app, act);
    return { status: "ok" };
  },
  round: (app, actions) => round(app, actions),
  observe: (app) => Promise.resolve(observe(app)),
});

function choices(snap: Snap): Choice<Act>[] {
  const list: Choice<Act>[] = [
    generated<Act>("fail", g.object({ op: "fail", at: g.int(0, 9) }), 2),
    generated<Act>(
      "slow",
      g.object({ op: "slow", at: g.int(0, 9), turns: g.int(1, 3) }),
      2,
    ),
  ];
  if (snap.made === 0 && !snap.old) list.push(choice<Act>({ op: "old-store" }));
  if (snap.open.length < 3 && snap.made < 6)
    list.push(choice<Act>({ op: "tab-open" }, 3));
  for (const tab of snap.open) {
    list.push(choice<Act>({ op: "new", tab }));
    list.push(choice<Act>({ op: "file", tab, same: true }, 2));
    list.push(choice<Act>({ op: "file", tab, same: false }));
    list.push(choice<Act>({ op: "rename", tab }, 2));
    list.push(choice<Act>({ op: "view", tab }, 2));
    list.push(
      generated<Act>(
        `open:${tab}`,
        g.object({ op: "open", tab, nth: g.int(0, 4) }),
      ),
    );
    list.push(choice<Act>({ op: "close-doc", tab }));
    list.push(choice<Act>({ op: "reload", tab }));
    list.push(choice<Act>({ op: "tab-close", tab }));
  }
  return list;
}

export default test<Act, Record<string, never>, { browser: typeof browser }>({
  id: "keep",
  maxSteps: 12,
  concurrency: 3,
  hosts: { browser },
  state: () => ({}),
  choices: (w) => choices(w.snapshots.browser),
  act(w, act) {
    w.hosts.browser.send(act);
  },
  check(w) {
    for (const problem of w.snapshots.browser.problems)
      assert(false, problem.check, problem.text);
  },
});
