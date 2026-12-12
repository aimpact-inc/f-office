import type { Slots, TabMemory } from "../src/keep.js";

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

  read = (slot: string): Promise<ArrayBuffer | null> => {
    if (this.blocked) {
      return Promise.reject(new Error("blocked"));
    }
    return Promise.resolve(this.data.get(slot)?.slice(0) ?? null);
  };

  write = (slot: string, data: ArrayBuffer): Promise<void> => {
    if (this.blocked) {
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
