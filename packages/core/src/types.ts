/**
 * Built-in Microsoft Word rendering targets.
 *
 * `"word-win"` (Microsoft Word for Windows) is the default and only stable target in v0.1.
 * Preview targets (`"word-mac"`, `"word-web"`) require building `f-office-wasm` with
 * `--features preview-targets`.
 */
export type TargetId = "word-win" | (string & {});

/** Resource limit preset when opening a DOCX file. */
export type LimitProfile = "default" | "mobile";

/** How tracked changes and comments are displayed during layout. */
export type MarkupMode =
  | "no-markup"
  | "simple-markup"
  | "all-markup"
  | "original";

/** Options when opening a DOCX file. */
export interface OpenOptions {
  /** Word target whose layout to reproduce. Defaults to `"word-win"`. */
  target?: TargetId;
  /**
   * Additional font families installed on the target machine for this document only.
   * Supply their font files separately with `Renderer.addFont` or `loadFontsFor`.
   */
  installedFonts?: readonly string[];
  /**
   * Local clock timestamp (`YYYY-MM-DDTHH:MM:SSZ`) for `DATE` and `TIME` fields.
   * When omitted, fields show the cached result stored in the DOCX file.
   */
  now?: string;
  /**
   * Resource limits preset (`"default"` or `"mobile"`). Use `"mobile"` on phones and
   * memory-constrained browser tabs to fail gracefully before exhausting tab memory.
   */
  limits?: LimitProfile;
  /**
   * Markup display mode for tracked changes and comments.
   * Defaults to `"no-markup"`.
   */
  markupMode?: MarkupMode;
}

/** A rectangular pixel tile on a rasterized page, in whole pixels at the requested DPI. */
export interface PixelRegion {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** A font family requested by a document and the ordered fallback families tried for it. */
export interface FontNeed {
  /** Requested family name, or `null` when the text names no family. */
  family: string | null;
  /** Families tried by the target, in priority order. */
  tried: string[];
  /** The styles of the faces that the text asks for, each once, in the order regular, bold,
   * italic, bold italic. */
  faces: FaceStyle[];
}

/** One of the four styles of a family's faces by which a run asks for a face. */
export type FaceStyle = "regular" | "bold" | "italic" | "bold-italic";

/** A heading entry in the document outline. */
export interface OutlineEntry {
  /** Heading depth from 0 (top level) to 8. */
  level: number;
  /** Single-line heading text. */
  text: string;
  /** Zero-based page index where the heading starts. */
  page: number;
  /** Stable body paragraph address (for example `"p12"`). */
  address: string;
}

/** Dimensions of a page in typographic points (1/72 inch). */
export interface PageSizePoints {
  width: number;
  height: number;
}

/** An upright text run on a page, in points from the top-left corner. */
export interface TextRun {
  text: string;
  size: number;
  left: number;
  top: number;
  width: number;
  height: number;
  baseline: number;
  glyphLefts: Float64Array;
  glyphWidths: Float64Array;
  glyphEnds: Uint32Array;
}

/** An axis-aligned rectangle on a page in typographic points (1/72 inch) from top-left. */
export interface PageRect {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Options for whole-document text search over the compact text map. */
export interface SearchOptions {
  /** Match exact character case when `true`. Defaults to `false`. */
  caseSensitive?: boolean;
  /** Require word boundaries around each match when `true`. Defaults to `false`. */
  wholeWord?: boolean;
  /** Optional cap on the number of returned matches. */
  maxResults?: number;
}

/** Logical UTF-16 character range of a search match within its paragraph. */
export interface SearchRange {
  /** Zero-based paragraph index within the matched story. */
  paragraph: number;
  /** Start offset in UTF-16 code units within the paragraph text. */
  start: number;
  /** Exclusive end offset in UTF-16 code units within the paragraph text. */
  end: number;
  /** Stable paragraph address when present (for example `"p12"`). */
  address?: string;
}

/** One search match returned by `Document.search()` / `WorkerRendererClient.search()`. */
export interface SearchMatch {
  /** Zero-based page index where the match starts. */
  page: number;
  /** Highlight rectangles on `page` in typographic points (1/72 inch). */
  rects: PageRect[];
  /** Paragraph index, UTF-16 offsets, and optional stable address. */
  range: SearchRange;
  /** Short surrounding context excerpt from the matched paragraph. */
  snippet: string;
}

/**
 * Async callback that fetches font file bytes (`.ttf`, `.otf`, `.ttc`, `.otc`, or full-table
 * `.woff2`) for a family.
 */
export type FontFetcher = (
  family: string,
) => Promise<Uint8Array[] | Uint8Array | null | undefined>;

/** Optional source override passed to `init()`. */
export type WasmInitSource =
  | URL
  | string
  | Request
  | Response
  | BufferSource
  | WebAssembly.Module;

/** Plain RGBA page image returned by the Web Worker client. */
export interface RenderedPageData {
  width: number;
  height: number;
  pixels: Uint8ClampedArray;
  warnings: string[];
}

/**
 * Synchronous random-access byte source for opening DOCX archives without copying the full file
 * into WebAssembly linear memory (for example, backed by `FileReaderSync` over `Blob.slice()` or
 * an OPFS `FileSystemSyncAccessHandle` in a Web Worker).
 */
export interface ByteSource {
  /** Total archive size in bytes. */
  readonly byteLength: number;
  /** Reads up to `length` bytes starting at `offset` (returns an empty array at EOF). */
  readAt(offset: number, length: number): Uint8Array;
}

/** Callback invoked with each streamed chunk of PDF bytes by `Document.writePdfTo()`. */
export type PdfChunkCallback = (chunk: Uint8Array) => void;

/** Kind of a tracked revision collected from a DOCX document. */
export type RevisionKind =
  | "insert"
  | "delete"
  | "move-from"
  | "move-to"
  | "paragraph-delete"
  | "paragraph-insert"
  | "row-insert"
  | "row-delete"
  | "format-change"
  | "other";

/** Bounding rectangle on a specific zero-based page, in typographic points (1/72 inch). */
export interface RevisionBox extends PageRect {
  /** Zero-based index of the page containing this rectangle. */
  page: number;
}

/** A tracked revision inspected from an open `Document`. */
export interface Revision {
  /** Revision identifier (`w:id`). */
  id: string;
  /** Kind of tracked change. */
  kind: RevisionKind;
  /** Author recorded on `w:author`. */
  author: string;
  /** Optional ISO 8601 timestamp recorded on `w:date`. */
  date: string | null;
  /** Body block address (for example `"p12"`), or `null` outside the body. */
  address: string | null;
  /** Plain text inserted, deleted, or affected. */
  text: string;
  /** Laid-out bounding boxes on visible pages (empty when hidden under the active markup mode). */
  boxes: RevisionBox[];
}

/** A comment (root or threaded reply) inspected from an open `Document`. */
export interface CommentInfo {
  /** Comment identifier (`w:id`). */
  id: string;
  /** Parent comment identifier when this comment is a reply, or `null` for a root thread. */
  parentId: string | null;
  /** Comment author (`w:author`). */
  author: string;
  /** Optional author initials (`w:initials`). */
  initials: string | null;
  /** Optional ISO 8601 timestamp (`w:date`). */
  date: string | null;
  /** Plain text of the comment's paragraphs joined by `\n`. */
  text: string;
  /** Whether the comment thread is marked resolved (`w15:done="1"`). */
  resolved: boolean;
  /** Body address of the anchored paragraph, or `null` when unanchored in the body. */
  anchorAddress: string | null;
  /** Plain text inside the comment's anchor range, if any. */
  anchorText: string | null;
  /** Laid-out bounding boxes covering the anchored text. */
  boxes: RevisionBox[];
}

/** Tracked-changes authoring options passed to `applyEdits()` or `redline()`. */
export interface TrackChangesOptions {
  /** Author attributed to generated `w:ins` / `w:del` / `*PrChange` elements. */
  author: string;
  /** Optional ISO 8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`). */
  date?: string;
  /** When `true`, ensures `<w:trackRevisions/>` is present in `word/settings.xml`. */
  enableInSettings?: boolean;
}

/** Comment payload attached to an `add` edit operation. */
export interface CommentPayload {
  /** Author name (defaults to `ApplyEditsOptions.author` when omitted). */
  author?: string;
  /** Optional author initials. */
  initials?: string;
  /** Optional ISO 8601 UTC timestamp. */
  date?: string;
  /** Plain text of the comment. */
  value: string;
}

/** Patch operation after RFC 5261 XML Patch plus review verbs (`accept` / `reject`). */
export interface EditOperation {
  op: "add" | "replace" | "remove" | "accept" | "reject";
  part?: string;
  at?: string;
  text?: string;
  pos?: "before" | "after" | "prepend" | "append";
  value?: string;
  expect?: string;
  comment?: CommentPayload;
  resolved?: boolean;
  rel?: { from: string; id: string };
}

/** Envelope form for an edit list combining optional `track_changes` with `edits`. */
export interface EditListEnvelope {
  track_changes?: {
    author: string;
    date?: string;
    enable_in_settings?: boolean;
  };
  edits: EditOperation[];
}

/** Options passed to `applyEdits()`. */
export interface ApplyEditsOptions {
  /** Default author for comments that omit `comment.author`. */
  author?: string;
  /** Record content mutations as tracked changes (`w:ins` / `w:del`). */
  trackChanges?: TrackChangesOptions;
}

/** Result returned by `applyEdits()` and `redline()`. */
export interface EditResult {
  /** Updated DOCX package bytes. */
  docx: Uint8Array;
  /** Distinct warning messages emitted while patching. */
  warnings: string[];
}

/** A file of a call of a base tool of `foffice`, by its path from the root of the host's store. */
export interface ToolFile {
  /** The path, such as `Reports/2026/summary.docx`. */
  path: string;
  /** The bytes of the file. */
  bytes: Uint8Array;
}

/**
 * The files that a host gives a call of a base tool: the files that it reads, and the other
 * paths of the store in the folders that it writes into, which a call without `overwrite` refuses
 * to write. `toolNeeds()` names both.
 */
export interface ToolCallFiles {
  files?: ToolFile[];
  /**
   * The paths of `folderReads` of `toolNeeds()` at which the store holds a folder: the call reads
   * each as a folder, whose files are those of `files` under it.
   */
  folders?: string[];
  taken?: string[];
}

/**
 * How a call of a base tool stands to the layout of the pages, which needs fonts:
 * - `required`: it lays out pages and fails without fonts, with the error kind `no-fonts`, so
 *   `Renderer.callTool()` runs it;
 * - `optional`: it runs without the layout, and its reply gives what only the layout gives, such
 *   as page numbers, only from `Renderer.callTool()`;
 * - `none`: it runs without the layout and gains nothing from it.
 */
export type ToolLayoutNeed = "required" | "optional" | "none";

/** What a call of a base tool needs of its host. */
export interface ToolNeeds {
  /** How the call stands to the layout of the pages. */
  layout: ToolLayoutNeed;
  /**
   * Whether the call sends HTTP requests through `fetch` of its options, as `report` sends its
   * file to Fidelity Check.
   */
  network: boolean;
  /**
   * The files that the call reads, by their paths from the root of the store; a path of
   * `folderReads` may name a folder.
   */
  reads: string[];
  /**
   * The paths of `reads` that the call reads as a folder where the store holds a folder, such as
   * the `file` of `convert`. The host then gives the folder in `folders` of the call's files, and
   * in their `files` each file under it, at any depth, whose extension is one of
   * `folderExtensions`. The call writes the files of each folder under it into the same folder
   * under a folder of `folders`, so the host gives the taken paths at any depth under those.
   */
  folderReads: string[];
  /** The extensions of the files that the call reads in a folder, such as `docx`, in any case. */
  folderExtensions: string[];
  /** The folders that the call may write files into; the root is the empty path. */
  folders: string[];
  /**
   * The fonts that the layout of the call looks for and that the renderer lacks, each once, with
   * the families that the target tries for each: those of the Word files that the call reads and
   * of the file that it makes, such as the file of `edit`, also in a dry run. None from
   * `toolNeeds()`, which has no fonts, none while a file of `reads` is missing, and none when the
   * call lays out no pages. `loadFontsForCall()` fetches them.
   */
  fonts: FontNeed[];
}

/**
 * What a host gives a call of a base tool besides its files: how it sends the HTTP requests that
 * the call needs, such as the upload of `report` to Fidelity Check, and the time of the call. The
 * call keeps every rule of the exchange; the host only moves the bytes.
 */
export interface ToolCallOptions {
  /**
   * Sends a request and gives its response; the global `fetch` when not given. A host refuses a
   * request, such as one to an origin that it does not serve, by throwing: the call then fails
   * with the error kind `network`.
   */
  fetch?: (request: Request) => Promise<Response>;
  /**
   * The time of the call, which `edit` writes as the date of the comments and the tracked
   * changes that its call and its edit list give no date; the clock of the host when not given.
   */
  now?: Date;
}

/** A block of the result of a call of a base tool after its JSON. */
export type ToolBlock =
  | { kind: "file"; path: string; mediaType: string }
  | { kind: "text"; text: string }
  | { kind: "image"; mediaType: "image/png"; png: Uint8Array };

/** The result of a call of a base tool. */
export interface ToolCallResult {
  /** Whether the call failed. */
  failed: boolean;
  /**
   * The JSON of the result's structured content (the reply, the warnings, the next step and what
   * each image shows), or the error of a call that failed, as `error[KIND]: MESSAGE`.
   */
  text: string;
  /** The blocks after the JSON, in order: none when the call failed. */
  blocks: ToolBlock[];
  /** The files that the call wrote, in order, which the host keeps in its store. */
  written: ToolFile[];
}
