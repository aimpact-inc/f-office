import type { Locks, Slots, TabMemory } from "../src/keep.js";

/** Asserts that `value` is neither null nor undefined. */
export function must<T>(value: T | null | undefined): T {
  if (value === null || value === undefined) {
    throw new Error("expected a value");
  }
  return value;
}

/** In-memory storage slots for Keeper tests. */
export class MemorySlots implements Slots {
  readonly data = new Map<string, ArrayBuffer>();
  blocked = false;
  /** The slots whose writes fail, as in a full store. */
  refuse: RegExp | null = null;
  /** A read that waits until the test lets it go. */
  #held: { slot: RegExp; reach: () => void; released: Promise<void> } | null =
    null;

  /** Holds the next read of a slot that `slot` matches until `release` is called; `reached`
   * resolves when the read comes. */
  hold(slot: RegExp): { reached: Promise<void>; release: () => void } {
    let reach: () => void = () => undefined;
    let release: () => void = () => undefined;
    const reached = new Promise<void>((resolve) => (reach = resolve));
    const released = new Promise<void>((resolve) => (release = resolve));
    this.#held = { slot, reach, released };
    return { reached, release };
  }

  read = async (slot: string): Promise<ArrayBuffer | null> => {
    if (this.blocked) {
      throw new Error("blocked");
    }
    const held = this.#held;
    if (held?.slot.test(slot)) {
      this.#held = null;
      held.reach();
      await held.released;
    }
    return this.data.get(slot)?.slice(0) ?? null;
  };

  write = (slot: string, data: ArrayBuffer): Promise<void> => {
    if (this.blocked || this.refuse?.test(slot)) {
      return Promise.reject(new Error("blocked"));
    }
    this.data.set(slot, data.slice(0));
    return Promise.resolve();
  };

  remove = (slot: string): Promise<void> => {
    if (this.blocked) {
      return Promise.reject(new Error("blocked"));
    }
    this.data.delete(slot);
    return Promise.resolve();
  };

  names = (): Promise<string[]> => {
    if (this.blocked) {
      return Promise.reject(new Error("blocked"));
    }
    return Promise.resolve([...this.data.keys()]);
  };
}

/** The memory of one browser tab, which a reload keeps, for Keeper tests. */
export class MemoryTab implements TabMemory {
  value: string | null = null;

  read = (): string | null => this.value;

  write = (value: string): void => {
    this.value = value;
  };
}

/** Locks that the keepers of one test share, as the tabs of a browser share its Web Locks: one
 * holder at a time, in the order of the requests. */
export class MemoryLocks implements Locks {
  #tail: Promise<void> = Promise.resolve();

  request = async <T>(_name: string, work: () => Promise<T>): Promise<T> => {
    const before = this.#tail;
    let release: () => void = () => undefined;
    this.#tail = new Promise<void>((resolve) => (release = resolve));
    await before;
    try {
      return await work();
    } finally {
      release();
    }
  };
}
