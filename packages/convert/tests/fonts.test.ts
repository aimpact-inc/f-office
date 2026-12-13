import { createHash } from "node:crypto";
import { describe, expect, it, vi } from "vitest";
import { COMMON_PRELOAD_FAMILIES, createFontCache } from "../src/fonts.js";

function sha256(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function requestUrl(input: RequestInfo | URL): string {
  if (typeof input === "string") {
    return input;
  }
  if (input instanceof URL) {
    return input.toString();
  }
  return input.url;
}

function createFakeCacheStorage(): {
  storage: CacheStorage;
  entries: Map<string, Response>;
  deletedBuckets: string[];
} {
  const entries = new Map<string, Response>();
  const deletedBuckets: string[] = [];

  const cache = {
    match(request: RequestInfo | URL) {
      const found = entries.get(requestUrl(request));
      return Promise.resolve(found ? found.clone() : undefined);
    },
    put(request: RequestInfo | URL, response: Response) {
      entries.set(requestUrl(request), response.clone());
      return Promise.resolve();
    },
    add: vi.fn(),
    addAll: vi.fn(),
    delete: vi.fn(),
    keys: vi.fn(),
    matchAll: vi.fn(),
  } as unknown as Cache;

  const storage: CacheStorage = {
    open() {
      return Promise.resolve(cache);
    },
    delete(name: string) {
      deletedBuckets.push(name);
      entries.clear();
      return Promise.resolve(true);
    },
    has: vi.fn(),
    keys: vi.fn(),
    match: vi.fn(),
  };

  return { storage, entries, deletedBuckets };
}

describe("createFontCache", () => {
  const calibriBytes = new Uint8Array([0, 1, 0, 0, 10, 20, 30, 40]);
  const arimoBytes = new Uint8Array([0, 1, 0, 0, 50, 60, 70, 80]);

  const catalogPayload = {
    baseUrl: "https://cdn.compatifont.com/v0.3.0",
    families: [
      {
        slug: "carlito",
        familyName: "Carlito",
        compatibleWith: [{ familyName: "Calibri" }],
        standsInFor: ["Aptos"],
        files: [
          { filename: "Carlito-Regular.ttf", sha256: sha256(calibriBytes) },
        ],
      },
      {
        slug: "arimo-cf",
        familyName: "Arimo CF",
        compatibleWith: [{ familyName: "Arial" }],
        standsInFor: [],
        files: [
          { filename: "ArimoCF-Regular.ttf", sha256: sha256(arimoBytes) },
        ],
      },
    ],
  };

  it("persists fonts in Cache Storage and stays on custom self-hosted baseUrl", async () => {
    const { storage, entries } = createFakeCacheStorage();
    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = requestUrl(input);
      if (url === "/fonts/catalog.json") {
        return Promise.resolve(
          new Response(JSON.stringify(catalogPayload), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          }),
        );
      }
      if (url === "/fonts/carlito/files/Carlito-Regular.ttf") {
        return Promise.resolve(new Response(calibriBytes, { status: 200 }));
      }
      if (url === "/fonts/arimo-cf/files/ArimoCF-Regular.ttf") {
        return Promise.resolve(new Response(arimoBytes, { status: 200 }));
      }
      return Promise.resolve(new Response("not found", { status: 404 }));
    }) as unknown as typeof fetch;

    const cache1 = createFontCache({
      baseUrl: "/fonts/",
      cacheName: "test-fonts-v1",
      verifySha256: true,
      fetchImpl,
      cacheStorage: storage,
    });

    const faces1 = await cache1.resolveNeeds([
      { family: "Calibri", tried: ["Calibri", "Carlito"], faces: ["regular"] },
      { family: "Arial", tried: ["Arial"], faces: ["regular"] },
    ]);
    expect(faces1.map((f) => f.key)).toEqual([
      "carlito/Carlito-Regular.ttf",
      "arimo-cf/ArimoCF-Regular.ttf",
    ]);
    expect(faces1[0]!.bytes).toEqual(calibriBytes);
    expect(entries.has("/fonts/catalog.json")).toBe(true);
    expect(entries.has("/fonts/carlito/files/Carlito-Regular.ttf")).toBe(true);
    // Must never bounce to cdn.compatifont.com when self-hosted baseUrl was given
    expect(fetchImpl).not.toHaveBeenCalledWith(
      expect.stringContaining("cdn.compatifont.com"),
    );

    // Second cache instance backed by the same Cache Storage should hit persistent cache with 0 network fetches
    const fetchImpl2 = vi.fn(() =>
      Promise.reject(new Error("network should not be called")),
    ) as unknown as typeof fetch;

    const cache2 = createFontCache({
      baseUrl: "/fonts",
      cacheName: "test-fonts-v1",
      verifySha256: true,
      fetchImpl: fetchImpl2,
      cacheStorage: storage,
    });
    const faces2 = await cache2.preloadCommon(COMMON_PRELOAD_FAMILIES, {
      force: true,
    });
    expect(faces2.length).toBe(2);
    expect(fetchImpl2).not.toHaveBeenCalled();

    await cache2.clear();
    expect(entries.size).toBe(0);
  });

  it("rejects corrupted font bytes when SHA-256 verification fails", async () => {
    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = requestUrl(input);
      if (url.endsWith("/catalog.json")) {
        return Promise.resolve(
          new Response(JSON.stringify(catalogPayload), { status: 200 }),
        );
      }
      return Promise.resolve(
        new Response(new Uint8Array([9, 9, 9, 9]), { status: 200 }),
      );
    }) as unknown as typeof fetch;

    const cache = createFontCache({
      baseUrl: "/fonts",
      verifySha256: true,
      fetchImpl,
      cacheStorage: null,
    });

    await expect(
      cache.resolveNeeds([
        { family: "Calibri", tried: ["Calibri"], faces: ["regular"] },
      ]),
    ).rejects.toThrow("SHA-256 mismatch");
  });

  it("handles empty needs, HTTP errors, and Cache Storage fallback cleanly", async () => {
    const fetchImpl = vi.fn(() =>
      Promise.resolve(new Response("boom", { status: 500 })),
    ) as unknown as typeof fetch;

    const cache = createFontCache({
      baseUrl: "/fonts",
      verifySha256: false,
      fetchImpl,
      cacheStorage: null,
    });

    expect(await cache.resolveNeeds([])).toEqual([]);
    await expect(
      cache.resolveNeeds([
        { family: null, tried: ["Calibri"], faces: ["regular"] },
      ]),
    ).rejects.toThrow("HTTP 500");

    // Broken Cache Storage falls back cleanly to network
    const brokenStorage = {
      open: () => Promise.reject(new Error("storage unavailable")),
      delete: () => Promise.reject(new Error("delete blocked")),
      has: vi.fn(),
      keys: vi.fn(),
      match: vi.fn(),
    } as unknown as CacheStorage;
    const okFetch = vi.fn((input: RequestInfo | URL) => {
      const url = requestUrl(input);
      if (url.endsWith("/catalog.json")) {
        return Promise.resolve(
          new Response(JSON.stringify(catalogPayload), { status: 200 }),
        );
      }
      return Promise.resolve(new Response(calibriBytes, { status: 200 }));
    }) as unknown as typeof fetch;

    const fallbackCache = createFontCache({
      baseUrl: "/fonts",
      verifySha256: false,
      fetchImpl: okFetch,
      cacheStorage: brokenStorage,
    });
    const faces = await fallbackCache.resolveNeeds([
      { family: "Aptos", tried: ["Aptos"], faces: ["regular"] },
    ]);
    expect(faces.length).toBe(1);
    await fallbackCache.clear();

    // When baseUrl is omitted, uses catalog.baseUrl if present and handles missing families gracefully
    const defaultUrlFetch = vi.fn((input: RequestInfo | URL) => {
      const url = requestUrl(input);
      if (url.endsWith("/catalog.json")) {
        return Promise.resolve(
          new Response(JSON.stringify(catalogPayload), { status: 200 }),
        );
      }
      return Promise.resolve(new Response(calibriBytes, { status: 200 }));
    }) as unknown as typeof fetch;
    const defaultCache = createFontCache({
      verifySha256: false,
      fetchImpl: defaultUrlFetch,
      cacheStorage: null,
    });
    expect(
      await defaultCache.resolveNeeds([
        { family: "NoSuchFont", tried: ["NoSuchFont"], faces: ["regular"] },
      ]),
    ).toEqual([]);
    const preloaded = await defaultCache.preloadCommon(["Calibri", "Missing"]);
    expect(preloaded.length).toBe(1);
  });
});
