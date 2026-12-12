/**
 * One browser profile for the keeper's tear model (tests/keep.tear.ts): the storage that its tabs
 * share, as OPFS or IndexedDB keeps it, and the pages of the tabs. Each storage call lets the next
 * event in first, as the browser answers it later; a call can wait more turns and can fail where
 * the model says, as a full or blocked store does. A page that closed or reloaded makes no more
 * calls, as its script stopped: a call after that never ends. The tabs share the browser's Web
 * Locks, and a page that stops lets its lock go, as the browser does. The profile logs every
 * write in order, so that the model can tell which act wrote what.
 */

import type { Locks, Slots } from "../src/keep.js";

/** Lets the next event in, as a call to the browser's storage does. */
export const nextEvent = (): Promise<void> =>
  new Promise((resolve) => setImmediate(resolve));

/** A page of a tab: its keeper's calls run while it lives; `died` resolves when it stops. */
export type Page = {
  readonly id: string;
  alive: boolean;
  readonly died: Promise<void>;
  readonly kill: () => void;
};

/** A new page that runs until it is killed. */
export function newPage(id: string): Page {
  let stop: () => void = () => undefined;
  const died = new Promise<void>((resolve) => {
    stop = resolve;
  });
  const page: Page = {
    id,
    alive: true,
    died,
    kill: () => {
      page.alive = false;
      stop();
    },
  };
  return page;
}

/** A write of the profile: the slot and its new data, or null for a removal. */
export type Write = {
  readonly page: string;
  readonly slot: string;
  readonly data: ArrayBuffer | null;
};

export class StorageFault extends Error {}

const never = new Promise<never>(() => undefined);

/** Whether the script of `page` stopped, which can happen while a call waits. */
const stopped = (page: Page): boolean => !page.alive;

export class Profile {
  readonly data = new Map<string, ArrayBuffer>();
  readonly writes: Write[] = [];
  /** How many calls failed by a fault of the model, by page. */
  readonly #faulted = new Map<string, number>();
  #failAt: number | null = null;
  #slowAt: number | null = null;
  #slowTurns = 0;

  /** Makes the `at`-th storage call from now (0: the next one) fail before it takes effect. */
  fail(at: number): void {
    this.#failAt = at;
  }

  /** Makes the `at`-th storage call from now wait `turns` more turns, so that other calls pass
   * it. */
  slow(at: number, turns: number): void {
    this.#slowAt = at;
    this.#slowTurns = turns;
  }

  #lockTail: Promise<void> = Promise.resolve();

  /** The browser's Web Locks as `page` sees them: one holder at a time, in the order of the
   * requests. A page that stops lets its lock go, and its work stops. */
  locks(page: Page): Locks {
    return {
      request: async <T>(_name: string, work: () => Promise<T>): Promise<T> => {
        const before = this.#lockTail;
        let release: () => void = () => undefined;
        this.#lockTail = new Promise<void>((resolve) => {
          release = resolve;
        });
        await before;
        if (stopped(page)) {
          release();
          return never;
        }
        void page.died.then(release);
        try {
          return await work();
        } finally {
          release();
        }
      },
    };
  }

  /** How many calls of `page` failed by a fault so far. */
  faulted(page: Page): number {
    return this.#faulted.get(page.id) ?? 0;
  }

  /** The storage as the keeper of `page` sees it. */
  slots(page: Page): Slots {
    return {
      read: (slot) =>
        this.#call(page, () => this.data.get(slot)?.slice(0) ?? null),
      write: (slot, data) =>
        this.#call(page, () => {
          this.data.set(slot, data.slice(0));
          this.writes.push({ page: page.id, slot, data: data.slice(0) });
        }),
      remove: (slot) =>
        this.#call(page, () => {
          if (this.data.delete(slot))
            this.writes.push({ page: page.id, slot, data: null });
        }),
      names: () => this.#call(page, () => [...this.data.keys()]),
    };
  }

  async #call<T>(page: Page, run: () => T): Promise<T> {
    if (stopped(page)) return never;
    await nextEvent();
    for (let turn = this.#delay(); turn > 0; turn -= 1) await nextEvent();
    if (stopped(page)) return never;
    if (this.#due()) {
      this.#faulted.set(page.id, this.faulted(page) + 1);
      throw new StorageFault("the browser's storage refused (a tear fault)");
    }
    return run();
  }

  #delay(): number {
    if (this.#slowAt === null) return 0;
    if (this.#slowAt > 0) {
      this.#slowAt -= 1;
      return 0;
    }
    this.#slowAt = null;
    return this.#slowTurns;
  }

  #due(): boolean {
    if (this.#failAt === null) return false;
    if (this.#failAt > 0) {
      this.#failAt -= 1;
      return false;
    }
    this.#failAt = null;
    return true;
  }
}
