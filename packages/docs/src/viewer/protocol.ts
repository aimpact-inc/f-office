import { z } from "zod";
import type { CommentInfo, MarkupMode, Revision } from "@f-office/core";

/** A box in CSS pixels of the scroll area. */
export const rectSchema = z.object({
  left: z.number(),
  top: z.number(),
  width: z.number(),
  height: z.number(),
});
export type Rect = z.infer<typeof rectSchema>;

/** A page point at the viewport's top left corner: the page counted from 0, and the point in
 * points from the page's top left corner. */
export const placeSchema = z.object({
  page: z.number().int(),
  x: z.number(),
  y: z.number(),
});
export type Place = z.infer<typeof placeSchema>;

/** The zoom kinds of the viewer core. */
export const zoomKindSchema = z.enum(["fixed", "fit-width", "fit-page"]);
export type ZoomKind = z.infer<typeof zoomKindSchema>;

/** What the reader sees of the open document: the zoom kind, the zoom factor, and the place,
 * which stay right at another viewport's size. */
export const viewSchema = z.object({
  zoom: zoomKindSchema,
  factor: z.number(),
  place: placeSchema.nullable(),
});
export type View = z.infer<typeof viewSchema>;

/** One placed highlight box emitted by `f-office-docs` for a page near the viewport. */
export const shownHighlightSchema = rectSchema.extend({
  id: z.string().nullable(),
  kind: z.string(),
  color: z.string().nullable(),
});
export type ShownHighlight = z.infer<typeof shownHighlightSchema>;

/** Caller-supplied highlight item in typographic points (1/72 in) from page top-left. */
export type HighlightItem = {
  readonly id?: string;
  readonly page: number;
  readonly rects: readonly Rect[];
  readonly kind?: string;
  readonly color?: string;
};

/** Vertical alignment when scrolling a page or rectangle into the viewport. */
export type ScrollBlock = "start" | "center" | "nearest";

/** What the viewer shows now, as the viewer core's frame gives it. */
export const frameSchema = z.object({
  area: z.tuple([z.number(), z.number()]),
  scroll: z.tuple([z.number(), z.number()]),
  zoom: z.number(),
  currentPage: z.number().int(),
  /** The index in the outline of the heading at the viewport's top, or null above the first. */
  currentHeading: z.number().int().nullable(),
  pageCount: z.number().int(),
  pages: z.array(
    rectSchema.extend({
      index: z.number().int(),
      drawn: z.number().int().nullable(),
    }),
  ),
  draw: z.array(z.object({ page: z.number().int(), dpi: z.number().int() })),
  drop: z.array(z.number().int()),
  selection: z.array(rectSchema),
  selectionEnds: z.tuple([rectSchema.nullable(), rectSchema.nullable()]),
  matches: z.array(z.array(rectSchema)),
  currentMatch: z.number().int().nullable(),
  highlights: z.array(shownHighlightSchema).default([]),
  place: placeSchema.nullable(),
  needsDictionaries: z.boolean(),
});
export type Frame = z.infer<typeof frameSchema>;

/** The style of a face of a font: regular, bold, italic or bold italic. */
export const faceStyleSchema = z.enum([
  "regular",
  "bold",
  "italic",
  "bold-italic",
]);
export type FaceStyle = z.infer<typeof faceStyleSchema>;

/** A font that a document's text asks for, the families that the target tries for it, and the
 * styles of the faces that the text asks for. */
export const fontNeedSchema = z.object({
  family: z.string().nullable(),
  tried: z.array(z.string()),
  faces: z.array(faceStyleSchema),
});
export type FontNeed = z.infer<typeof fontNeedSchema>;

export const fontNeedsSchema = z.array(fontNeedSchema);

/** A heading of the outline. */
export const outlineEntrySchema = z.object({
  level: z.number().int(),
  text: z.string(),
  page: z.number().int(),
});
export type OutlineEntry = z.infer<typeof outlineEntrySchema>;

/** A paragraph of a page's reading text: its text and its outline level, from 0 for the top
 * level, or null for a paragraph that is no heading. */
export const readingParagraphSchema = z.object({
  text: z.string(),
  level: z.number().int().nullable(),
});
export type ReadingParagraph = z.infer<typeof readingParagraphSchema>;

export const readingTextSchema = z.array(readingParagraphSchema);

/** Where a hyperlink goes: an address outside the document, or a bookmark of it. */
export const linkTargetSchema = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("external"), address: z.string() }),
  z.object({ kind: z.literal("bookmark"), name: z.string() }),
]);
export type LinkTarget = z.infer<typeof linkTargetSchema>;

/** A hyperlink of the text, with where it goes and its tooltip, or null away from a link. */
export const linkSchema = z
  .object({ target: linkTargetSchema, tooltip: z.string().nullable() })
  .nullable();
export type Link = NonNullable<z.infer<typeof linkSchema>>;

/** A hyperlink of a page: where it goes, its tooltip, the text that shows it, and the boxes of
 * that text on the page, as shares of the page's width and height. */
export const pageLinkSchema = z.object({
  target: linkTargetSchema,
  tooltip: z.string().nullable(),
  text: z.string(),
  boxes: z.array(rectSchema),
});
export type PageLink = z.infer<typeof pageLinkSchema>;

export const pageLinksSchema = z.array(pageLinkSchema);

/** What a right-click on a page asks a context menu for: the point of the window in CSS
 * pixels, the hyperlink under it, and whether text is selected. */
export type MenuRequest = {
  x: number;
  y: number;
  link: Link | null;
  selected: boolean;
};

/**
 * Stage of progressive document opening reported via `"progress"` events. `"engine"` and
 * `"download"` run at the same time when a document comes as a download while the engine starts.
 */
export type OpenProgressStage =
  "engine" | "download" | "scan" | "fonts" | "layout" | "render";

/** Structured progress snapshot emitted while opening and incrementally paginating a document. */
export type OpenProgress = {
  /** Current active stage. */
  stage: OpenProgressStage;
  /** Completed units in `stage` (bytes for engine and download, files/families for fonts, blocks for layout). */
  loaded?: number;
  /** Total units in `stage` when known (`undefined` if indeterminate). */
  total?: number;
  /** Overall 0..1 progress estimate, or `null` when indeterminate. */
  fraction: number | null;
  /** Number of pages currently ready to display (grows during incremental pagination). */
  pagesReady: number;
  /** Whether full-document layout has finished (`false` while remaining pages stream). */
  complete: boolean;
};

/** Overall rendering fidelity tier computed by the Rust engine. */
export const fidelityLevelSchema = z.enum(["exact", "approximate", "degraded"]);
export type FidelityLevel = z.infer<typeof fidelityLevelSchema>;

/** How a font family requested by the document was resolved for rendering. */
export const fontMatchKindSchema = z.enum([
  "missing",
  "fallback",
  "widths",
  "other-version",
  "metric-stand-in",
  "exact-stand-in",
  "native",
]);
export type FontMatchKind = z.infer<typeof fontMatchKindSchema>;

/** Resolution details for one font family requested by the document. */
export const fontStatusSchema = z.object({
  asked: z.string().nullable(),
  used: z.string().nullable(),
  version: z.string().nullable(),
  matchKind: fontMatchKindSchema,
});
export type FontStatus = z.infer<typeof fontStatusSchema>;

/** Missing (`.notdef`) characters grouped by font and Unicode block (zero raw document text). */
export const missingGlyphGroupSchema = z.object({
  font: z.string().nullable(),
  block: z.string(),
  blockLabel: z.string(),
  count: z.number().int(),
});
export type MissingGlyphGroup = z.infer<typeof missingGlyphGroupSchema>;

/** Specific human-readable feature or value note inside an omission category. */
export const omissionDetailSchema = z.object({
  label: z.string(),
  count: z.number().int(),
});
export type OmissionDetail = z.infer<typeof omissionDetailSchema>;

/** Counted summary of one category of non-font rendering omission or approximation. */
export const omissionSchema = z.object({
  kind: z.string(),
  label: z.string(),
  count: z.number().int(),
  degraded: z.boolean(),
  details: z.array(omissionDetailSchema).default([]),
});
export type Omission = z.infer<typeof omissionSchema>;

/** Typed rendering fidelity report computed in Rust and passed across the WASM/Worker border. */
export const fidelityReportSchema = z.object({
  level: fidelityLevelSchema,
  fonts: z.array(fontStatusSchema),
  missingGlyphs: z.array(missingGlyphGroupSchema),
  omissions: z.array(omissionSchema),
});
export type FidelityReport = z.infer<typeof fidelityReportSchema>;

/** What the engine says of a document that it opened. */
export const openedSchema = z.object({
  pageCount: z.number().int(),
  outline: z.array(outlineEntrySchema),
  zoomSteps: z.array(z.number()),
  /** The smallest zoom, below the first step, which a fitted zoom and a pinch reach. */
  smallestZoom: z.number(),
  /** Whether full-document pagination finished already (false while Pages 2..N stream). */
  complete: z.boolean().default(true),
  /** Whether the document is empty: its layout is complete, and none of its pages draws anything. */
  empty: z.boolean(),
  blocksDone: z.number().int().optional(),
  blocksTotal: z.number().int().optional(),
  pass: z.number().int().optional(),
  /** Final rendering fidelity report once layout is complete, or null/undefined while streaming. */
  fidelity: fidelityReportSchema.nullable().optional(),
});
export type Opened = z.infer<typeof openedSchema>;

/** Incremental layout slice result returned by `Session.stepLayout` / `Session.finishLayout`. */
export const layoutStepSchema = z.object({
  pageCount: z.number().int(),
  outline: z.array(outlineEntrySchema),
  invalidatedPages: z.array(z.number().int()),
  complete: z.boolean(),
  /** Whether the document is empty: its layout is complete, and none of its pages draws anything. */
  empty: z.boolean(),
  blocksDone: z.number().int(),
  blocksTotal: z.number().int(),
  pass: z.number().int(),
  fidelity: fidelityReportSchema.nullable().optional(),
});
export type LayoutStep = z.infer<typeof layoutStepSchema>;

/** A point of the viewport in CSS pixels, around which a zoom keeps the document still. */
export type Anchor = readonly [number, number];

/** Where a press landed: on a drawn page, in the gap around the pages, or on a scroll bar. */
export type HitKind =
  "page" | "gap" | "scroll-bar" | "start-handle" | "end-handle";

/** The kind of pointer of a press. */
export type PointerKind = "mouse" | "pen" | "touch";

/** A raw event of the pointer, for the core's input state, each time in milliseconds. */
export type PointerInput =
  | {
      kind: "down";
      at: Anchor;
      primary: boolean;
      pointer: PointerKind;
      shift: boolean;
      command: boolean;
      time: number;
      hit: HitKind;
    }
  | { kind: "move"; at: Anchor; time: number }
  | { kind: "up"; at: Anchor; time: number }
  | { kind: "cancel" }
  | { kind: "blur" };

/** What a pointer event did: whether the selection or the scroll changed, and whether it
 * ended a press of the viewer. */
export const handledSchema = z.object({
  changed: z.boolean(),
  ended: z.boolean(),
});

/** A message from the element to the worker. */
export type ToWorker =
  | {
      kind: "init";
      reqId?: number;
      module: string;
      wasm: string | null;
      dictionaries: string;
    }
  | {
      kind: "needs";
      reqId?: number;
      docx: ArrayBuffer | Blob;
      target: string | null;
    }
  | { kind: "fonts"; reqId?: number; fonts: ArrayBuffer[] }
  | { kind: "open"; reqId?: number; fonts: ArrayBuffer[] }
  | { kind: "add-fonts"; layout: number; fonts: ArrayBuffer[] }
  | { kind: "close"; reqId?: number }
  | { kind: "resize"; width: number; height: number; ratio: number }
  | { kind: "scroll"; left: number; top: number }
  | { kind: "page"; index: number }
  | { kind: "heading"; index: number }
  | ({ kind: "place" } & Place)
  | {
      kind: "zoom";
      zoom: ZoomKind;
      factor: number;
      anchor: Anchor | null;
    }
  | { kind: "step"; inward: boolean; anchor: Anchor | null }
  | { kind: "gesture"; factor: number; anchor: Anchor | null }
  | { kind: "gesture-end" }
  | { kind: "pointer"; input: PointerInput }
  | { kind: "select-all" }
  | { kind: "clear-selection" }
  | { kind: "hover"; at: Anchor }
  | { kind: "bookmark"; name: string }
  | { kind: "find"; query: string }
  | { kind: "find-step"; forward: boolean }
  | { kind: "read"; page: number }
  | { kind: "pdf"; reqId?: number }
  | { kind: "text"; reqId?: number }
  | { kind: "markdown"; reqId?: number }
  | { kind: "new"; reqId?: number; name: string }
  | { kind: "markup-mode"; reqId?: number; mode: MarkupMode }
  | { kind: "revisions"; reqId?: number }
  | { kind: "comments"; reqId?: number }
  | { kind: "print-copies"; pages: number; limit?: number }
  | { kind: "highlights"; items: readonly HighlightItem[] }
  | { kind: "clear-highlights"; highlightKind?: string }
  | {
      kind: "scroll-rect";
      page: number;
      rect?: Rect;
      block?: ScrollBlock;
    };

/** A message from the worker to the element. */
export type FromWorker =
  | { kind: "ready"; reqId?: number }
  | { kind: "needs"; reqId?: number; needs: FontNeed[] }
  | { kind: "layout-needs"; layout: number; needs: FontNeed[] }
  | ({
      kind: "opened";
      reqId?: number;
      fontsSkipped: number;
      memoryBytes?: number;
    } & Opened)
  | { kind: "closed"; reqId?: number; memoryBytes: number }
  | { kind: "frame"; frame: Frame }
  | { kind: "selected"; text: string }
  | { kind: "over-text"; over: boolean; link: Link | null }
  | {
      kind: "reading";
      page: number;
      paragraphs: ReadingParagraph[];
      links: PageLink[];
    }
  | { kind: "pdf"; reqId?: number; bytes: ArrayBuffer }
  | { kind: "text"; reqId?: number; text: string }
  | { kind: "markdown"; reqId?: number; markdown: string }
  | { kind: "new"; reqId?: number; bytes: ArrayBuffer }
  | { kind: "markup-mode"; reqId?: number; mode: MarkupMode }
  | { kind: "revisions"; reqId?: number; revisions: Revision[] }
  | { kind: "comments"; reqId?: number; comments: CommentInfo[] }
  | {
      kind: "print-copy";
      page: number;
      dpi: number;
      width: number;
      height: number;
      blob: Blob;
    }
  | {
      kind: "drawing";
      page: number;
      dpi: number;
      width: number;
      height: number;
      pixels?: ArrayBuffer;
      bitmap?: ImageBitmap;
    }
  | { kind: "progress"; progress: OpenProgress }
  | {
      kind: "pages-updated";
      pageCount: number;
      outline: OutlineEntry[];
      invalidatedPages: number[];
      complete: boolean;
      empty: boolean;
      blocksDone: number;
      blocksTotal: number;
      pass: number;
      fidelity?: FidelityReport | null;
    }
  | { kind: "fidelity"; fidelity: FidelityReport }
  | { kind: "error"; reqId?: number; message: string };

/** The message of an error, whatever was thrown. */
export function reason(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
