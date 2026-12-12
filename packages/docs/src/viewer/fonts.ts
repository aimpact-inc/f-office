import { z } from "zod";
import type { FontNeed } from "./protocol.ts";

/**
 * Gives the font files for the fonts that a document needs: for each need, the files of the
 * first family that it has, in the order of the folder's files. A source that fetches its files
 * over the network can also fetch ahead (`warm`), while the page is idle, the files that most
 * documents take, so that their open waits for none of them; it fetches one file at a time and
 * starts no new one once `stop` is aborted.
 */
export type FontSource = {
  (
    needs: readonly FontNeed[],
    onProgress?: (loaded: number, total: number) => void,
  ): Promise<ArrayBuffer[]>;
  readonly warm?: (stop: AbortSignal) => Promise<void>;
};

/**
 * The fonts that the viewer draws with: the open fonts of the font folder, with the folder's
 * other fonts for a family that they lack (`open`, the default), or the fonts installed on the
 * reader's computer, with the folder's fonts for a family that it lacks (`installed`).
 */
export type FontMode = "open" | "installed";

/** The font mode of the page's URL (`fonts=installed`), or `open`. */
export function urlFontMode(search: string): FontMode {
  return new URLSearchParams(search).get("fonts") === "installed"
    ? "installed"
    : "open";
}

const familiesSchema = z.record(z.string(), z.array(z.string()));

/**
 * The index of a font folder: the files of each family name in lower case, and every file in
 * the order in which the engine's own tools add them; and apart, the same for the open fonts,
 * with the kind of their build.
 */
export const indexSchema = z.object({
  families: familiesSchema,
  files: z.array(z.string()).default([]),
  open: z
    .object({
      build: z.enum(["draft", "release"]),
      families: familiesSchema,
      files: z.array(z.string()).default([]),
    })
    .optional(),
});
export type FontIndex = z.infer<typeof indexSchema>;

/** The families that a need names, the asked one first, each once. */
export function candidates(need: FontNeed): string[] {
  const names =
    need.family === null ? need.tried : [need.family, ...need.tried];
  return [...new Set(names.map((name) => name.toLowerCase()))];
}

/** One side of a font folder: the files of its families, and all its files in order. */
type Side = Pick<FontIndex, "families" | "files">;

/** The sides of `index` in the order in which `mode` takes them. */
function sides(index: FontIndex, mode: FontMode): Side[] {
  const open = index.open ? [index.open] : [];
  return mode === "open" ? [...open, index] : [index, ...open];
}

/**
 * The files of each need's families that the index has: the asked family and every family that
 * the target tries for it, since the layout takes a later one for a character that an earlier
 * one lacks. They come from the first side that has one of them, the open fonts' first in the
 * mode `open`, each file once, in the order of the index's files.
 */
export function filesFor(
  index: FontIndex,
  needs: readonly FontNeed[],
  mode: FontMode = "open",
): string[] {
  const taken = sides(index, mode);
  const files = new Set<string>();
  for (const need of needs) {
    const names = candidates(need);
    const side = taken.find((one) => names.some((name) => one.families[name]));
    for (const name of names) {
      for (const file of side?.families[name] ?? []) {
        files.add(file);
      }
    }
  }
  const order = taken.flatMap((side) => side.files).filter((f) => files.has(f));
  return order.length === files.size ? order : [...files];
}

async function fetchOk(url: URL): Promise<Response> {
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(
      `${url.pathname}: the server answered HTTP ${String(response.status)}`,
    );
  }
  return response;
}

/** The URL of the file `name` of the folder at `base`, which may lie in a subfolder. */
function fileUrl(name: string, base: URL): URL {
  return new URL(name.split("/").map(encodeURIComponent).join("/"), base);
}

/** A font file of a font folder, by its name in the folder. */
export type FontFile = { name: string; data: ArrayBuffer };

/**
 * Transfer-safe async cache of `ArrayBuffer[]` entries: deduplicates concurrent loads per key,
 * evicts rejected loads so transient errors can retry, and returns fresh `.slice(0)` copies so
 * transferring buffers to a Web Worker never empties the cache.
 */
export function createBufferCache<K>(): {
  get: (key: K, load: () => Promise<ArrayBuffer[]>) => Promise<ArrayBuffer[]>;
} {
  const entries = new Map<K, Promise<ArrayBuffer[]>>();
  return {
    async get(key, load) {
      let pending = entries.get(key);
      if (!pending) {
        pending = load().catch((error: unknown) => {
          entries.delete(key);
          throw error;
        });
        entries.set(key, pending);
      }
      const buffers = await pending;
      return buffers.map((buffer) => buffer.slice(0));
    },
  };
}

/**
 * The font files of a folder on the page's server that holds `index.json` and the files that it
 * names, for the fonts that a document needs, as `mode` takes them. It reads the index once and
 * fetches each file once, and each call gets its own copies, since posting them to a worker
 * hands them over.
 */
export function fontFiles(
  base: URL,
  mode: FontMode = "open",
): (needs: readonly FontNeed[]) => Promise<FontFile[]> {
  let index: Promise<FontIndex> | null = null;
  const cache = createBufferCache<string>();
  const file = async (name: string): Promise<ArrayBuffer> => {
    const [buffer] = await cache.get(name, async () => [
      await (await fetchOk(fileUrl(name, base))).arrayBuffer(),
    ]);
    return buffer ?? new ArrayBuffer(0);
  };
  return async (needs) => {
    index ??= fetchOk(new URL("index.json", base))
      .then((response) => response.json())
      .then((data) => indexSchema.parse(data))
      .catch((error: unknown) => {
        index = null;
        throw error;
      });
    const names = filesFor(await index, needs, mode);
    const data = await Promise.all(names.map(file));
    return names.map((name, i) => ({
      name,
      data: data[i] ?? new ArrayBuffer(0),
    }));
  };
}

/** The font source of a font folder on the page's server ([`fontFiles`]). */
export function fontFolder(base: URL, mode: FontMode = "open"): FontSource {
  const files = fontFiles(base, mode);
  return async (needs) => (await files(needs)).map((one) => one.data);
}

/** A face installed on the reader's computer, as the browser's Local Font Access gives it. */
export type LocalFont = {
  readonly family: string;
  blob(): Promise<Blob>;
};

/** The browser's call that lists the installed fonts, where it has one (Chrome and Edge). */
type QueryLocalFonts = () => Promise<LocalFont[]>;

function queryLocalFonts(): QueryLocalFonts | null {
  const query = (globalThis as { queryLocalFonts?: QueryLocalFonts })
    .queryLocalFonts;
  return typeof query === "function" ? query.bind(globalThis) : null;
}

/** Whether the browser can list the fonts installed on the reader's computer. */
export function canReadInstalledFonts(): boolean {
  return queryLocalFonts() !== null;
}

/** Why the installed fonts cannot be chosen on a page that is served over HTTP. */
export const INSTALLED_FONTS_NEED_HTTPS =
  "Reading the installed fonts needs an HTTPS page; this page is served over HTTP.";

/** Why the installed fonts cannot be chosen in a browser that has no call that lists them. */
export const NO_INSTALLED_FONTS =
  "This browser cannot read the installed fonts, so the pages use the open fonts. Chrome and Edge can.";

/**
 * Why the installed fonts cannot be chosen: browsers give the call that lists them only to a
 * secure page (HTTPS or localhost), and Firefox and Safari have none.
 */
export function noInstalledFonts(): string {
  return !globalThis.isSecureContext
    ? INSTALLED_FONTS_NEED_HTTPS
    : NO_INSTALLED_FONTS;
}

/**
 * The fonts installed on the reader's computer. The browser asks the reader's permission the
 * first time, so call it from a click. The font files stay in the browser.
 *
 * @throws when the page is served over HTTP, the browser has no such call, or the reader does
 *   not give leave.
 */
export async function installedFonts(): Promise<LocalFont[]> {
  const query = queryLocalFonts();
  if (!query) {
    throw new Error(
      !globalThis.isSecureContext
        ? "this page is served over HTTP"
        : "this browser cannot read the installed fonts",
    );
  }
  return query();
}

/**
 * The font source of the installed fonts `fonts`: for each need, every face of its family when
 * it is installed (for text that names no font, of the first family tried that is installed),
 * and the files that `others` gives for the needs whose family is not installed.
 */
export function installedSource(
  fonts: readonly LocalFont[],
  others: FontSource,
): FontSource {
  const faces = new Map<string, LocalFont[]>();
  for (const font of fonts) {
    const family = font.family.toLowerCase();
    faces.set(family, [...(faces.get(family) ?? []), font]);
  }
  return async (needs) => {
    const families = new Set<string>();
    const missing: FontNeed[] = [];
    for (const need of needs) {
      const names =
        need.family === null ? candidates(need) : [need.family.toLowerCase()];
      const family = names.find((name) => faces.has(name));
      if (family) {
        families.add(family);
      } else {
        missing.push(need);
      }
    }
    const local = [...families].flatMap((family) => faces.get(family) ?? []);
    const data = await Promise.all(
      local.map(async (font) => (await font.blob()).arrayBuffer()),
    );
    return [...data, ...(missing.length > 0 ? await others(missing) : [])];
  };
}
