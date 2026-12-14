import { z } from "zod";
import { candidates, createBufferCache, type FontSource } from "./fonts.js";
import type { FaceStyle, FontNeed } from "./protocol.js";

/** Default immutable Compatifont CDN release base URL used by public builds. */
export const DEFAULT_COMPATIFONT_CDN = "https://cdn.compatifont.com/v0.3.0";

const cdnFileSchema = z.object({
  filename: z.string(),
  sha256: z.string(),
  weight: z.number().int(),
  style: z.enum(["normal", "italic"]),
});

const cdnFamilySchema = z.object({
  slug: z.string(),
  familyName: z.string(),
  files: z.array(cdnFileSchema),
  compatibleWith: z.array(z.object({ familyName: z.string() })).default([]),
  standsInFor: z.array(z.string()).default([]),
});

export const cdnCatalogSchema = z.object({
  baseUrl: z.string().optional(),
  families: z.array(cdnFamilySchema),
});

/** A family of the font server's catalog: its folder, its name, its files and the families that
 * it stands in for. */
export type CdnFamily = z.infer<typeof cdnFamilySchema>;
/** A file of a family of the font server's catalog, with the weight and style of its face. */
type CdnFamilyFile = z.infer<typeof cdnFileSchema>;
/** The font server's catalog of families. */
export type CdnCatalog = z.infer<typeof cdnCatalogSchema>;

/**
 * The families of the font server whose regular faces the source fetches ahead while the page
 * is idle: Tinos CF for Times New Roman, Celeborn CF for Calibri, Arimo CF for Arial, and
 * Intos CF for Aptos. Their four regular faces of 7.1 MB come compressed as 2.3 MB.
 */
export const WARM_FAMILIES: readonly string[] = [
  "tinos-cf",
  "celeborn-cf",
  "arimo-cf",
  "intos-cf",
];

/** Normalizes a family name for accent-insensitive, case-insensitive lookup. */
function normalizeKey(name: string): string {
  return name
    .normalize("NFD")
    .replace(/\p{Diacritic}/gu, "")
    .trim()
    .toLowerCase();
}

function buildLookup(catalog: CdnCatalog): Map<string, CdnFamily> {
  const map = new Map<string, CdnFamily>();
  for (const family of catalog.families) {
    map.set(normalizeKey(family.slug), family);
    map.set(normalizeKey(family.familyName), family);
    for (const compat of family.compatibleWith) {
      map.set(normalizeKey(compat.familyName), family);
    }
    for (const alias of family.standsInFor) {
      const key = normalizeKey(alias);
      if (!map.has(key)) {
        map.set(key, family);
      }
    }
  }
  return map;
}

/** The family of `lookup` that `need` takes: the first of its families that the catalog has. */
function familyFor(
  lookup: Map<string, CdnFamily>,
  need: FontNeed,
): CdnFamily | undefined {
  for (const name of candidates(need)) {
    const match = lookup.get(normalizeKey(name));
    if (match) return match;
  }
  return undefined;
}

/** The families of `lookup` that `needs` take ([`familyFor`]), each family once, in the order
 * of the needs. */
function familiesFor(
  lookup: Map<string, CdnFamily>,
  needs: readonly FontNeed[],
): CdnFamily[] {
  const chosen = new Map<string, CdnFamily>();
  for (const need of needs) {
    const match = familyFor(lookup, need);
    if (match) chosen.set(match.slug, match);
  }
  return [...chosen.values()];
}

/** The file of `family` that the engine draws a face of the style `style` with: of the files
 * whose face is italic when the style is, and else of all, the one whose weight is closest to
 * 700 for a bold style and to 400 for the others; the first of equal ones. */
function faceFile(
  family: CdnFamily,
  style: FaceStyle,
): CdnFamilyFile | undefined {
  const italic = style === "italic" || style === "bold-italic";
  const weight = style === "bold" || style === "bold-italic" ? 700 : 400;
  const sloped = family.files.filter(
    (file) => (file.style === "italic") === italic,
  );
  let best: CdnFamilyFile | undefined;
  for (const file of sloped.length > 0 ? sloped : family.files) {
    if (
      !best ||
      Math.abs(file.weight - weight) < Math.abs(best.weight - weight)
    ) {
      best = file;
    }
  }
  return best;
}

/** The families of `catalog` whose files the font server's source fetches for `needs`. */
export function cdnFamiliesFor(
  catalog: CdnCatalog,
  needs: readonly FontNeed[],
): CdnFamily[] {
  return familiesFor(buildLookup(catalog), needs);
}

/** A file of the font server: the slug of its family, its name and its SHA-256. */
export type CdnFile = {
  readonly slug: string;
  readonly filename: string;
  readonly sha256: string;
};

/** The files of `lookup` that `needs` take: for each need, the file of each face style that
 * it asks for ([`faceFile`]) in the family that it takes ([`familyFor`]), each file once, in
 * the order of the needs and their styles. */
function filesFor(
  lookup: Map<string, CdnFamily>,
  needs: readonly FontNeed[],
): CdnFile[] {
  const files = new Map<string, CdnFile>();
  for (const need of needs) {
    const family = familyFor(lookup, need);
    if (!family) continue;
    for (const style of need.faces) {
      const file = faceFile(family, style);
      if (!file) continue;
      files.set(`${family.slug}/${file.filename}`, {
        slug: family.slug,
        filename: file.filename,
        sha256: file.sha256,
      });
    }
  }
  return [...files.values()];
}

/** The files of `catalog` that the font server's source fetches for `needs`. */
export function cdnFilesFor(
  catalog: CdnCatalog,
  needs: readonly FontNeed[],
): CdnFile[] {
  return filesFor(buildLookup(catalog), needs);
}

async function sha256Hex(buffer: ArrayBuffer): Promise<string> {
  const digest = await globalThis.crypto.subtle.digest("SHA-256", buffer);
  return [...new Uint8Array(digest)]
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join("");
}

async function fetchVerifiedTtf(
  url: string,
  expectedSha256: string,
  verify: boolean,
  stop?: AbortSignal,
): Promise<ArrayBuffer> {
  const response = await fetch(url, { signal: stop ?? null });
  if (!response.ok) {
    throw new Error(`${url}: HTTP ${String(response.status)}`);
  }
  const buffer = await response.arrayBuffer();
  if (verify && expectedSha256.length > 0) {
    const actual = await sha256Hex(buffer);
    if (actual !== expectedSha256.toLowerCase()) {
      throw new Error(`${url}: SHA-256 mismatch`);
    }
  }
  return buffer;
}

/**
 * Resolves a trimmed CDN base URL from a Vite environment variable (`VITE_VIEWER_FONT_CDN`),
 * returning `null` when unset or blank.
 */
export function fontCdnUrl(raw: unknown): string | null {
  if (typeof raw !== "string") {
    return null;
  }
  const trimmed = raw.trim().replace(/\/+$/, "");
  return trimmed.length > 0 ? trimmed : null;
}

/**
 * Returns the deduplicated `.ttf` URLs in `catalog` for every face of the requested family slugs
 * (defaults to {@link WARM_FAMILIES}), respecting `catalog.baseUrl` when present.
 */
export function cdnFamilyFileUrls(
  catalog: CdnCatalog,
  slugs: readonly string[] = WARM_FAMILIES,
  fallbackBase = DEFAULT_COMPATIFONT_CDN,
): string[] {
  const base = (catalog.baseUrl ?? fallbackBase).replace(/\/+$/, "");
  const lookup = buildLookup(catalog);
  const urls = new Set<string>();
  for (const slug of slugs) {
    const family = lookup.get(normalizeKey(slug));
    if (!family) continue;
    for (const file of family.files) {
      urls.add(
        `${base}/${encodeURIComponent(family.slug)}/files/${encodeURIComponent(file.filename)}`,
      );
    }
  }
  return [...urls];
}

/**
 * Fetches `catalog.json` from `baseUrl`, validates it against {@link cdnCatalogSchema}, and
 * returns the `.ttf` URLs for all faces of `slugs` (defaults to {@link WARM_FAMILIES}).
 */
export async function fetchCdnFamilyFileUrls(
  slugs: readonly string[] = WARM_FAMILIES,
  baseUrl = DEFAULT_COMPATIFONT_CDN,
): Promise<string[]> {
  const root = baseUrl.replace(/\/+$/, "");
  const res = await fetch(`${root}/catalog.json`);
  if (!res.ok) {
    throw new Error(`${root}/catalog.json: HTTP ${String(res.status)}`);
  }
  const parsed = cdnCatalogSchema.parse(await (res.json() as Promise<unknown>));
  return cdnFamilyFileUrls(parsed, slugs, root);
}

/**
 * On-demand `FontSource` backed by the immutable Compatifont CDN (`catalog.json` + verified
 * `.ttf` files). Fetches the catalog once and caches each downloaded face in memory, returning
 * fresh copies on every open because posting to the Web Worker transfers the buffers.
 */
export function compatifontCdnSource(
  baseUrl = DEFAULT_COMPATIFONT_CDN,
  verify = globalThis.isSecureContext && "subtle" in globalThis.crypto,
): FontSource {
  const root = baseUrl.replace(/\/+$/, "");
  let lookupPromise: Promise<{
    base: string;
    lookup: Map<string, CdnFamily>;
  }> | null = null;
  const cache = createBufferCache<string>();

  const loadLookup = () => {
    lookupPromise ??= fetch(`${root}/catalog.json`)
      .then((res) => {
        if (!res.ok) {
          throw new Error(`${root}/catalog.json: HTTP ${String(res.status)}`);
        }
        return res.json() as Promise<unknown>;
      })
      .then((json) => {
        const parsed = cdnCatalogSchema.parse(json);
        return {
          base: (parsed.baseUrl ?? root).replace(/\/+$/, ""),
          lookup: buildLookup(parsed),
        };
      })
      .catch((error: unknown) => {
        lookupPromise = null;
        throw error;
      });
    return lookupPromise;
  };

  // A fetch ahead passes `stop`, which ends its download at once: the cache then forgets the
  // file, and an open fetches it again with the whole of the network.
  const fetchFile = (
    base: string,
    slug: string,
    filename: string,
    sha256: string,
    stop?: AbortSignal,
  ): Promise<ArrayBuffer[]> => {
    const key = `${slug}/${filename}`;
    const url = `${base}/${encodeURIComponent(slug)}/files/${encodeURIComponent(filename)}`;
    return cache.get(key, async () => [
      await fetchVerifiedTtf(url, sha256, verify, stop),
    ]);
  };

  const source = async (
    needs: readonly FontNeed[],
    onProgress?: (loaded: number, total: number) => void,
  ): Promise<ArrayBuffer[]> => {
    const { base, lookup } = await loadLookup();
    const items = filesFor(lookup, needs);
    const total = items.length;
    let loaded = 0;
    onProgress?.(0, total);
    const jobs = items.map(async (item) => {
      const buffers = await fetchFile(
        base,
        item.slug,
        item.filename,
        item.sha256,
      );
      loaded += 1;
      onProgress?.(loaded, total);
      return buffers;
    });
    return (await Promise.all(jobs)).flat();
  };
  // The regular faces of the families that most documents take, one at a time, into the same
  // cache.
  const warm = async (stop: AbortSignal): Promise<void> => {
    const { base, lookup } = await loadLookup();
    for (const slug of WARM_FAMILIES) {
      const family = lookup.get(normalizeKey(slug));
      const file = family && faceFile(family, "regular");
      if (stop.aborted) return;
      if (file) await fetchFile(base, slug, file.filename, file.sha256, stop);
    }
  };
  return Object.assign(source, { warm });
}
