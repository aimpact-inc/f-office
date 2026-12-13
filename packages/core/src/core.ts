import wasmInit, {
  applyEdits as rawApplyEdits,
  callTool as rawCallTool,
  Document as RawDocument,
  Drawing,
  PageImage as RawPageImage,
  redline as rawRedline,
  Renderer as RawRenderer,
  Session,
  ToolFiles as RawToolFiles,
  toolNeeds as rawToolNeeds,
  type FontNeed as RawFontNeed,
  type OutlineEntry as RawOutlineEntry,
  type SearchMatch as RawSearchMatch,
  type TextRun as RawTextRun,
  type ToolBlock as RawToolBlock,
  type ToolCall as RawToolCall,
  type ToolNeeds as RawToolNeeds,
  type ToolResult as RawToolResult,
} from "./wasm/f_office_wasm.js";

export { Drawing, Session };
import type {
  ApplyEditsOptions,
  ByteSource,
  CommentInfo,
  CommentPayload,
  EditListEnvelope,
  EditOperation,
  EditResult,
  FaceStyle,
  FontFetcher,
  FontNeed,
  LimitProfile,
  MarkupMode,
  OpenOptions,
  OutlineEntry,
  PageRect,
  PageSizePoints,
  PdfChunkCallback,
  PixelRegion,
  Revision,
  RevisionBox,
  RevisionKind,
  SearchMatch,
  SearchOptions,
  SearchRange,
  TargetId,
  TextRun,
  ToolBlock,
  ToolCallFiles,
  ToolCallOptions,
  ToolCallResult,
  ToolFile,
  ToolLayoutNeed,
  ToolNeeds,
  TrackChangesOptions,
  WasmInitSource,
} from "./types.js";

export type {
  ApplyEditsOptions,
  ByteSource,
  CommentInfo,
  CommentPayload,
  EditListEnvelope,
  EditOperation,
  EditResult,
  FaceStyle,
  FontFetcher,
  FontNeed,
  LimitProfile,
  MarkupMode,
  OpenOptions,
  OutlineEntry,
  PageRect,
  PageSizePoints,
  PdfChunkCallback,
  PixelRegion,
  RenderedPageData,
  Revision,
  RevisionBox,
  RevisionKind,
  SearchMatch,
  SearchOptions,
  SearchRange,
  TargetId,
  TextRun,
  ToolBlock,
  ToolCallFiles,
  ToolCallOptions,
  ToolCallResult,
  ToolFile,
  ToolLayoutNeed,
  ToolNeeds,
  TrackChangesOptions,
  WasmInitSource,
} from "./types.js";

export {
  createBlobSource,
  createMemorySource,
  createOpfsSource,
  type OpfsSyncAccessHandle,
} from "./source.js";

function serializeOpenOptions(
  targetOrOptions?: TargetId | OpenOptions,
): string | undefined {
  if (targetOrOptions === undefined) {
    return undefined;
  }
  if (typeof targetOrOptions === "string") {
    return JSON.stringify({ target: targetOrOptions });
  }
  return JSON.stringify(targetOrOptions);
}

let initPromise: Promise<void> | null = null;
let wasmMemory: WebAssembly.Memory | null = null;

/**
 * Returns the current byte length of the WebAssembly linear memory buffer, or `0` before
 * `init()` completes. Useful for monitoring peak memory on mobile browsers.
 */
export function wasmMemoryBytes(): number {
  return wasmMemory ? wasmMemory.buffer.byteLength : 0;
}

/** @internal Shared initializer parameterized by the runtime-specific default WASM loader. */
export function initWithDefaultLoader(
  loadDefault: (wasmUrl: URL) => Promise<{ memory: WebAssembly.Memory }>,
  source?: WasmInitSource,
): Promise<void> {
  if (initPromise !== null && source === undefined) {
    return initPromise;
  }
  const pending = (async () => {
    if (source !== undefined) {
      const output = await wasmInit({ module_or_path: source });
      wasmMemory = output.memory;
      return;
    }
    const wasmUrl = new URL("./wasm/f_office_wasm_bg.wasm", import.meta.url);
    const output = await loadDefault(wasmUrl);
    wasmMemory = output.memory;
  })();
  if (source === undefined) {
    initPromise = pending;
  }
  return pending;
}

/** The four face styles, in the order in which a font need names them. */
const FACE_STYLES: readonly FaceStyle[] = [
  "regular",
  "bold",
  "italic",
  "bold-italic",
];

/** The face style that the engine names `name`; an unknown name is an error. */
function faceStyle(name: string): FaceStyle {
  const style = FACE_STYLES.find((one) => one === name);
  if (style === undefined) {
    throw new Error(`the engine named an unknown face style: ${name}`);
  }
  return style;
}

function unwrapFontNeeds(raw: RawFontNeed[]): FontNeed[] {
  const out: FontNeed[] = [];
  for (const item of raw) {
    try {
      out.push({
        family: item.family ?? null,
        tried: item.tried,
        faces: item.faces.map(faceStyle),
      });
    } finally {
      item.free();
    }
  }
  return out;
}

function unwrapOutline(raw: RawOutlineEntry[]): OutlineEntry[] {
  const out: OutlineEntry[] = [];
  for (const item of raw) {
    try {
      out.push({
        level: item.level,
        text: item.text,
        page: item.page,
        address: item.address,
      });
    } finally {
      item.free();
    }
  }
  return out;
}

function unwrapTextRuns(raw: RawTextRun[]): TextRun[] {
  const out: TextRun[] = [];
  for (const item of raw) {
    try {
      out.push({
        text: item.text,
        size: item.size,
        left: item.left,
        top: item.top,
        width: item.width,
        height: item.height,
        baseline: item.baseline,
        glyphLefts: item.glyphLefts,
        glyphWidths: item.glyphWidths,
        glyphEnds: item.glyphEnds,
      });
    } finally {
      item.free();
    }
  }
  return out;
}

function unwrapSearchMatches(raw: RawSearchMatch[]): SearchMatch[] {
  const out: SearchMatch[] = [];
  for (const item of raw) {
    try {
      const flat = item.rects;
      const rects: PageRect[] = [];
      for (let i = 0; i + 3 < flat.length; i += 4) {
        rects.push({
          left: flat[i]!,
          top: flat[i + 1]!,
          width: flat[i + 2]!,
          height: flat[i + 3]!,
        });
      }
      const range: SearchRange = {
        paragraph: item.paragraph,
        start: item.start,
        end: item.end,
      };
      const address = item.address;
      if (address !== undefined) {
        range.address = address;
      }
      out.push({
        page: item.page,
        rects,
        range,
        snippet: item.snippet,
      });
    } finally {
      item.free();
    }
  }
  return out;
}

/** A rendered page image (RGBA bytes, dimensions, and drawing warnings). */
export class PageImage implements Disposable {
  readonly #raw: RawPageImage;
  #cachedPixels: Uint8ClampedArray | null = null;

  constructor(raw: RawPageImage) {
    this.#raw = raw;
  }

  /** Width in pixels. */
  get width(): number {
    return this.#raw.width;
  }

  /** Height in pixels. */
  get height(): number {
    return this.#raw.height;
  }

  /** Distinct warnings produced while drawing this page. */
  warnings(): string[] {
    return this.#raw.warnings();
  }

  /**
   * RGBA pixels copied out of WebAssembly memory, cached on first read so repeated
   * accesses do not copy the buffer again.
   */
  get pixels(): Uint8ClampedArray {
    let cached = this.#cachedPixels;
    if (cached === null) {
      cached = this.#raw.pixels;
      this.#cachedPixels = cached;
    }
    return cached;
  }

  /** Builds a browser `ImageData` backed by this page's RGBA pixels. */
  toImageData(): ImageData {
    const data = new Uint8ClampedArray(this.pixels);
    return new ImageData(data, this.width, this.height);
  }

  /** Releases WebAssembly memory held by this page image. */
  free(): void {
    this.#raw.free();
  }

  [Symbol.dispose](): void {
    this.free();
  }
}

/** A laid-out DOCX document. Page indices are zero-based. */
export class Document implements Disposable {
  readonly #raw: RawDocument;

  constructor(raw: RawDocument) {
    this.#raw = raw;
  }

  /** Distinct layout warnings (such as substituted fonts or missing pictures). */
  warnings(): string[] {
    return this.#raw.warnings();
  }

  /**
   * Fonts looked up during layout that were missing from the renderer, including
   * glyph-fallback families discovered after primary fonts were loaded.
   */
  fontNeeds(): FontNeed[] {
    return unwrapFontNeeds(this.#raw.fontNeeds());
  }

  /** Number of laid-out pages. */
  pageCount(): number {
    return this.#raw.pageCount();
  }

  /** Width in pixels of page `index` when rendered at `dpi`. */
  pageWidth(index: number, dpi: number): number {
    return this.#raw.pageWidth(index, dpi);
  }

  /** Height in pixels of page `index` when rendered at `dpi`. */
  pageHeight(index: number, dpi: number): number {
    return this.#raw.pageHeight(index, dpi);
  }

  /** Width and height in points of every page in order. */
  pageSizes(): PageSizePoints[] {
    const flat = this.#raw.pageSizes();
    const out: PageSizePoints[] = [];
    for (let i = 0; i + 1 < flat.length; i += 2) {
      out.push({ width: flat[i]!, height: flat[i + 1]! });
    }
    return out;
  }

  /** Upright text runs of page `index` in painting order. */
  textRuns(index: number): TextRun[] {
    return unwrapTextRuns(this.#raw.textRuns(index));
  }

  /** Document headings in reading order. */
  outline(): OutlineEntry[] {
    return unwrapOutline(this.#raw.outline());
  }

  /** Tracked revisions collected from the document, with visible page boxes in points. */
  revisions(): Revision[] {
    return JSON.parse(this.#raw.revisions()) as Revision[];
  }

  /** Threaded comments collected from the document, with resolved state and anchor page boxes. */
  comments(): CommentInfo[] {
    return JSON.parse(this.#raw.comments()) as CommentInfo[];
  }

  /**
   * Searches all stories of the document over the compact text map without rendering offscreen
   * pages, returning lightweight `{ page, rects, range, snippet }` matches.
   */
  search(query: string, options?: SearchOptions): SearchMatch[] {
    return unwrapSearchMatches(
      this.#raw.search(
        query,
        options?.caseSensitive,
        options?.wholeWord,
        options?.maxResults,
      ),
    );
  }

  /** Renders page `index` at `dpi` pixels per inch on a white background. */
  renderPage(index: number, dpi: number): PageImage {
    return new PageImage(this.#raw.renderPage(index, dpi));
  }

  /**
   * Renders only the rectangular pixel tile `region` of page `index` at `dpi` pixels per inch.
   * Ideal for mobile viewports and high-zoom viewing with constant memory.
   */
  renderRegion(index: number, region: PixelRegion, dpi: number): PageImage {
    return new PageImage(
      this.#raw.renderRegion(
        index,
        region.x,
        region.y,
        region.width,
        region.height,
        dpi,
      ),
    );
  }

  /** Writes all pages to a PDF file with fonts subset and embedded. */
  writePdf(): Uint8Array {
    return this.#raw.writePdf();
  }

  /** Exports all laid-out pages to a PDF respecting the active `markupMode`. */
  exportPdf(): Uint8Array {
    return this.#raw.exportPdf();
  }

  /**
   * Streams all pages as PDF 1.7 chunks into `onChunk` without allocating the full PDF in
   * WebAssembly linear memory. Returns distinct PDF warnings.
   */
  writePdfTo(onChunk: PdfChunkCallback): string[] {
    return this.#raw.writePdfTo(onChunk);
  }

  /** Releases WebAssembly memory held by this document. */
  free(): void {
    this.#raw.free();
  }

  [Symbol.dispose](): void {
    this.free();
  }
}

/** Holds loaded fonts and opens DOCX documents into laid-out pages. */
export class Renderer implements Disposable {
  readonly #raw: RawRenderer;

  constructor() {
    this.#raw = new RawRenderer();
  }

  /** Returns the supported Word target IDs. */
  static targets(): TargetId[] {
    return RawRenderer.targets() as TargetId[];
  }

  /**
   * Lists fonts requested by a DOCX file before any font is added.
   * Accepts a target ID string (default `"word-win"`) or an `OpenOptions` object
   * (for example `{ target: "word-win", installedFonts: ["Carlito"] }`).
   */
  static fontsNeeded(
    docx: Uint8Array,
    targetOrOptions?: TargetId | OpenOptions,
  ): FontNeed[] {
    return unwrapFontNeeds(
      RawRenderer.fontsNeededWithOptions(
        docx,
        serializeOpenOptions(targetOrOptions),
      ),
    );
  }

  /**
   * Lists fonts requested by a DOCX file read lazily from a random-access `ByteSource` without
   * copying the archive into WebAssembly linear memory.
   * Accepts a target ID string (default `"word-win"`) or an `OpenOptions` object.
   */
  static fontsNeededSource(
    source: ByteSource,
    targetOrOptions?: TargetId | OpenOptions,
  ): FontNeed[] {
    return unwrapFontNeeds(
      RawRenderer.fontsNeededSourceWithOptions(
        source.byteLength,
        (offset: number, length: number) => source.readAt(offset, length),
        serializeOpenOptions(targetOrOptions),
      ),
    );
  }

  /**
   * Adds all faces from an OpenType font or collection (`.ttf`, `.otf`, `.ttc`, `.otc`) or a
   * WOFF2 webfont (`.woff2`). Full-table WOFF2 preserves exact Word layout metrics; web-subsetted
   * WOFF2 may omit glyphs or OpenType tables.
   */
  addFont(data: Uint8Array): number {
    return this.#raw.addFont(data);
  }

  /** Adds art page border pictures. */
  addArtPictures(data: Uint8Array): number {
    return this.#raw.addArtPictures(data);
  }

  /** Lays out a DOCX file with the fonts currently added to this renderer. */
  openDocx(docx: Uint8Array, options?: OpenOptions): Document {
    const raw = this.#raw.openDocxWithOptions(
      docx,
      serializeOpenOptions(options),
    );
    return new Document(raw);
  }

  /**
   * Lays out a DOCX file read lazily from a random-access `ByteSource` (such as
   * `createBlobSource(file)` or `createOpfsSource(handle)` inside a Web Worker) without copying
   * the full archive into WebAssembly linear memory.
   */
  openDocxSource(source: ByteSource, options?: OpenOptions): Document {
    const raw = this.#raw.openDocxSourceWithOptions(
      source.byteLength,
      (offset: number, length: number) => source.readAt(offset, length),
      serializeOpenOptions(options),
    );
    return new Document(raw);
  }

  /**
   * Runs a call of the base tool `name` of `foffice` (as `foffice-mcp.json` lists them) with
   * `args` on `files`, laid out with the fonts and hyphenation patterns of this renderer, and
   * sends the HTTP requests that the call needs with `options.fetch`. A call that fails gives a
   * result whose `failed` is set; this rejects only when no tool has the name, `args` are not its
   * arguments, or a file, a folder or a taken path has no path of the store.
   */
  async callTool(
    name: string,
    args: Record<string, unknown>,
    files?: ToolCallFiles,
    options?: ToolCallOptions,
  ): Promise<ToolCallResult> {
    return finishToolCall(
      this.#raw.callTool(
        name,
        JSON.stringify(args),
        rawToolFiles(files),
        callTime(options),
      ),
      options,
    );
  }

  /**
   * What a call of the base tool `name` of `foffice` with `args` on `files` needs of the host,
   * as `toolNeeds()` gives it, with the fonts that its layout looks for and that this renderer
   * lacks: those of the Word files of `files` and of the file that the call makes, such as the
   * file of `edit`. The host gives the files of `reads`, adds a face of each font that it can get
   * and asks again, until nothing that it can get is missing; `loadFontsForCall()` does it for
   * the fonts. This rejects as `callTool()` does.
   */
  toolNeeds(
    name: string,
    args: Record<string, unknown>,
    files?: ToolCallFiles,
  ): ToolNeeds {
    const rawFiles = rawToolFiles(files);
    try {
      return unwrapToolNeeds(
        this.#raw.toolNeeds(name, JSON.stringify(args), rawFiles),
      );
    } finally {
      rawFiles.free();
    }
  }

  /** Releases WebAssembly memory held by this renderer. */
  free(): void {
    this.#raw.free();
  }

  [Symbol.dispose](): void {
    this.free();
  }
}

/**
 * Fetches, for each need of `needs`, the first family of its `tried` list that `fetchFont` gives,
 * and adds its faces to `renderer`, trying each family once across calls that share `attempted`;
 * pushes each family that it added to `added` and gives how many it added.
 */
async function fetchFontNeeds(
  renderer: Renderer,
  needs: FontNeed[],
  fetchFont: FontFetcher,
  attempted: Set<string>,
  added: string[],
): Promise<number> {
  let addedHere = 0;
  for (const need of needs) {
    for (const family of need.tried) {
      const key = family.toLowerCase();
      if (attempted.has(key)) {
        continue;
      }
      attempted.add(key);
      const result = await fetchFont(family);
      if (!result) {
        continue;
      }
      const files = Array.isArray(result) ? result : [result];
      let loaded = false;
      for (const bytes of files) {
        if (bytes.byteLength > 0) {
          renderer.addFont(bytes);
          loaded = true;
        }
      }
      if (loaded) {
        added.push(family);
        addedHere += 1;
        break;
      }
    }
  }
  return addedHere;
}

/**
 * Discovers the fonts requested by `docx` (including glyph-fallback families),
 * fetches each missing family once via `fetchFont`, and registers them on `renderer`.
 */
export async function loadFontsFor(
  renderer: Renderer,
  docx: Uint8Array,
  fetchFont: FontFetcher,
  options?: OpenOptions,
): Promise<string[]> {
  const attempted = new Set<string>();
  const added: string[] = [];

  await fetchFontNeeds(
    renderer,
    Renderer.fontsNeeded(docx, options),
    fetchFont,
    attempted,
    added,
  );

  // Second pass catches fallback fonts requested for glyphs absent from the primary fonts.
  for (let pass = 0; pass < 3; pass += 1) {
    const doc = renderer.openDocx(docx, options);
    let remaining: FontNeed[];
    try {
      remaining = doc.fontNeeds();
    } finally {
      doc.free();
    }
    if (remaining.length === 0) {
      break;
    }
    const newlyAdded = await fetchFontNeeds(
      renderer,
      remaining,
      fetchFont,
      attempted,
      added,
    );
    if (newlyAdded === 0) {
      break;
    }
  }

  return added;
}

/**
 * Fetches the fonts that a call of the base tool `name` with `args` on `files` lays out with and
 * that `renderer` lacks, each family once via `fetchFont`, and adds them to `renderer`: it asks
 * `renderer.toolNeeds()` and fetches the fonts that it names, and asks again until it names no
 * family that it has not tried. So the call draws with every font that it needs, also the fonts
 * of the file that it makes, such as the math font of an equation that `edit` adds. Gives the
 * families that it added.
 */
export async function loadFontsForCall(
  renderer: Renderer,
  name: string,
  args: Record<string, unknown>,
  files: ToolCallFiles | undefined,
  fetchFont: FontFetcher,
): Promise<string[]> {
  const attempted = new Set<string>();
  const added: string[] = [];
  for (;;) {
    const needs = renderer.toolNeeds(name, args, files).fonts;
    if ((await fetchFontNeeds(renderer, needs, fetchFont, attempted, added)) === 0) {
      return added;
    }
  }
}

/**
 * Applies an atomic list of edit operations (direct, tracked changes, accept/reject, or comment
 * thread operations) to a DOCX archive and returns the updated DOCX bytes and warnings.
 */
export function applyEdits(
  docx: Uint8Array,
  edits: EditOperation[] | EditListEnvelope,
  options?: ApplyEditsOptions,
): EditResult {
  const editsJson = JSON.stringify(edits);
  const trackJson =
    options?.trackChanges === undefined
      ? undefined
      : JSON.stringify(options.trackChanges);
  const raw = rawApplyEdits(docx, editsJson, options?.author, trackJson);
  try {
    return {
      docx: raw.takeDocx(),
      warnings: raw.warnings(),
    };
  } finally {
    raw.free();
  }
}

/**
 * Computes a deterministic tracked-change redline DOCX from `originalDocx` to `revisedDocx`,
 * preserving untouched OPC parts byte-for-byte.
 */
export function redline(
  originalDocx: Uint8Array,
  revisedDocx: Uint8Array,
  options: TrackChangesOptions,
): EditResult {
  const raw = rawRedline(
    originalDocx,
    revisedDocx,
    options.author,
    options.date,
    options.enableInSettings,
  );
  try {
    return {
      docx: raw.takeDocx(),
      warnings: raw.warnings(),
    };
  } finally {
    raw.free();
  }
}

/**
 * What a call of the base tool `name` of `foffice` with `args` needs of its host: how it stands to
 * the layout of the pages, which needs fonts, whether it sends HTTP requests, the files that it
 * reads and the folders that it may write into. Its fonts are none: `Renderer.toolNeeds()` gives
 * them.
 */
export function toolNeeds(
  name: string,
  args: Record<string, unknown>,
): ToolNeeds {
  return unwrapToolNeeds(rawToolNeeds(name, JSON.stringify(args)));
}

/** The needs of `raw`, with the WebAssembly memory of `raw` released. */
function unwrapToolNeeds(raw: RawToolNeeds): ToolNeeds {
  try {
    return {
      layout: layoutNeed(raw.layout),
      network: raw.network,
      reads: raw.reads,
      folderReads: raw.folderReads,
      folderExtensions: raw.folderExtensions,
      folders: raw.folders,
      fonts: unwrapFontNeeds(raw.fonts),
    };
  } finally {
    raw.free();
  }
}

/** The layout need of `toolNeeds()` that the WebAssembly module names `name`. */
function layoutNeed(name: string): ToolLayoutNeed {
  if (name === "required" || name === "optional" || name === "none") {
    return name;
  }
  throw new Error(`a layout need "${name}" that this package does not know`);
}

/**
 * Runs a call of the base tool `name` of `foffice` with `args` on `files`, without fonts, as a
 * server does, and sends the HTTP requests that the call needs with `options.fetch`: a call whose
 * layout need is `required` fails with the error kind `no-fonts`, and `Renderer.callTool()` runs
 * it instead; a call whose need is `optional` gives no page numbers.
 */
export async function callTool(
  name: string,
  args: Record<string, unknown>,
  files?: ToolCallFiles,
  options?: ToolCallOptions,
): Promise<ToolCallResult> {
  return finishToolCall(
    rawCallTool(
      name,
      JSON.stringify(args),
      rawToolFiles(files),
      callTime(options),
    ),
    options,
  );
}

/** The time of a call in milliseconds since 1970: `options.now`, or the host's clock. */
function callTime(options: ToolCallOptions | undefined): number {
  return (options?.now ?? new Date()).getTime();
}

/** The WebAssembly files of a call, which the call takes over. */
function rawToolFiles(files: ToolCallFiles | undefined): RawToolFiles {
  const raw = new RawToolFiles();
  for (const file of files?.files ?? []) {
    raw.addFile(file.path, file.bytes);
  }
  for (const path of files?.folders ?? []) {
    raw.addFolder(path);
  }
  for (const path of files?.taken ?? []) {
    raw.addTaken(path);
  }
  return raw;
}

/**
 * Runs `raw` to its result: sends each HTTP request that the call gives, after its delay, with
 * `options.fetch`, and gives the call the response, or why none came, until the call is done.
 * The WebAssembly memory of the call is released.
 */
async function finishToolCall(
  raw: RawToolCall,
  options: ToolCallOptions | undefined,
): Promise<ToolCallResult> {
  const send = options?.fetch ?? ((request: Request) => globalThis.fetch(request));
  try {
    for (let next = raw.request; next !== undefined; next = raw.request) {
      let request: Request;
      let delayMs: number;
      try {
        const body = next.body;
        request = new Request(next.url, {
          method: next.method,
          headers: next.headers as [string, string][],
          body: body.length > 0 ? new Uint8Array(body) : null,
        });
        delayMs = next.delayMs;
      } finally {
        next.free();
      }
      if (delayMs > 0) {
        await new Promise((resolve) => setTimeout(resolve, delayMs));
      }
      let status: number;
      let body: Uint8Array;
      try {
        const response = await send(request);
        status = response.status;
        body = new Uint8Array(await response.arrayBuffer());
      } catch (error) {
        raw.fail(error instanceof Error ? error.message : String(error));
        continue;
      }
      raw.respond(status, body);
    }
    return unwrapToolResult(raw.takeResult());
  } finally {
    raw.free();
  }
}

/** The result of a call, with the WebAssembly memory of its result released. */
function unwrapToolResult(raw: RawToolResult): ToolCallResult {
  try {
    const blocks = raw.takeBlocks().map(unwrapToolBlock);
    const written = raw.takeWritten().map((file) => {
      try {
        return { path: file.path, bytes: file.bytes };
      } finally {
        file.free();
      }
    });
    return { failed: raw.failed, text: raw.takeText(), blocks, written };
  } finally {
    raw.free();
  }
}

/** A block of a result, with its WebAssembly memory released. */
function unwrapToolBlock(raw: RawToolBlock): ToolBlock {
  try {
    const kind = raw.kind;
    if (kind === "file" && raw.path !== undefined && raw.mediaType !== undefined) {
      return { kind, path: raw.path, mediaType: raw.mediaType };
    }
    if (kind === "text" && raw.text !== undefined) {
      return { kind, text: raw.text };
    }
    if (kind === "image" && raw.png !== undefined) {
      return { kind, mediaType: "image/png", png: raw.png };
    }
    throw new Error(`a block of the kind "${kind}" that this package does not know`);
  } finally {
    raw.free();
  }
}
