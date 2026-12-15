/**
 * The calls of the WebAssembly module's session that the viewer's worker makes, and the call of
 * each message of the element that changes the view of the open document.
 */
import type { CommentInfo, Revision } from "@f-office/core";
import {
  handledSchema,
  linkSchema,
  pageLinksSchema,
  readingTextSchema,
  type FromWorker,
  type PointerInput,
  type ToWorker,
} from "./protocol.js";
import { streamPdf, type ReadAt } from "./transfer.js";

/** A drawn page of the WebAssembly module. */
export type Drawing = {
  readonly width: number;
  readonly height: number;
  readonly pixels: Uint8Array;
  takePixels?: () => Uint8Array;
  free?: () => void;
};

/** The calls of the WebAssembly module's `Session` that the worker makes. */
export type Session = {
  addFont: (data: Uint8Array) => number;
  addDictionaries: (blob: Uint8Array) => void;
  open: (docx: Uint8Array, optionsJson?: string | null) => string;
  openSource?: (
    byteLength: number,
    readAt: ReadAt,
    optionsJson?: string | null,
  ) => string;
  stageDocx?: (docx: Uint8Array, optionsJson?: string | null) => string;
  stageSource?: (
    byteLength: number,
    readAt: ReadAt,
    optionsJson?: string | null,
  ) => string;
  stagedFontNeeds?: () => string;
  beginOpenStaged?: () => string;
  stepLayout?: (maxBlocks: number) => string;
  finishLayout?: () => string;
  fontNeeds?: () => string;
  relayout?: () => string;
  setProgressiveDraft?: (enabled: boolean) => void;
  resize: (width: number, height: number, ratio: number) => void;
  scrollTo: (left: number, top: number) => void;
  goToPage: (index: number) => void;
  goToHeading: (index: number) => void;
  showPlace: (page: number, x: number, y: number) => void;
  scrollToRect?: (
    page: number,
    left?: number,
    top?: number,
    width?: number,
    height?: number,
    block?: string,
  ) => void;
  setHighlights?: (itemsJson: string) => void;
  clearHighlights?: (kind?: string) => void;
  setZoom: (kind: string, factor: number, x?: number, y?: number) => void;
  zoomStep: (inward: boolean, x?: number, y?: number) => void;
  gestureZoom: (factor: number, x?: number, y?: number) => void;
  endGesture: () => void;
  forgetRequests: () => void;
  fidelity?: () => string;
  frame: () => string;
  draw: (page: number, dpi: number) => Drawing;
  pointerDown: (
    x: number,
    y: number,
    primary: boolean,
    pointer: string,
    shift: boolean,
    command: boolean,
    time: number,
    hit: string,
  ) => string;
  pointerMove: (x: number, y: number, time: number) => string;
  pointerUp: (x: number, y: number, time: number) => string;
  pointerCancel: () => string;
  blur: () => string;
  selectAll: () => void;
  clearSelection: () => void;
  selectedText: () => string;
  overText: (x: number, y: number) => boolean;
  linkAt: (x: number, y: number) => string;
  goToBookmark: (name: string) => boolean;
  find: (query: string) => number;
  findStep: (forward: boolean) => void;
  readingText: (page: number) => string;
  pageLinks: (page: number) => string;
  pdf: () => Uint8Array;
  writePdfTo?: (onChunk: (chunk: Uint8Array) => void) => void;
  plainText?: () => string;
  markdown?: () => string;
  setMarkupMode?: (mode: string) => void;
  revisions?: () => string;
  comments?: () => string;
  printPage: (page: number, dpi: number) => Drawing;
  free?: () => void;
};

/** A message that changes the view of the open document. */
export type ViewMessage = Exclude<
  ToWorker,
  { kind: "init" | "needs" | "fonts" | "open" | "add-fonts" | "close" | "new" }
>;

/** What a view message gives besides a frame: a message to post with the buffers that it hands
 * over, and no frame when it changed nothing that a frame shows. */
export type Reply =
  | {
      readonly post?: FromWorker;
      readonly transfer?: ArrayBuffer[];
      readonly frame?: false;
    }
  | void;

/** The selected text, which the element's selection mirror holds. */
function selected(session: Session): Reply {
  return { post: { kind: "selected", text: session.selectedText() } };
}

/** The session's call for a raw pointer event, which answers what it did as JSON. */
function pointerCall(session: Session, input: PointerInput): string {
  switch (input.kind) {
    case "down":
      return session.pointerDown(
        ...input.at,
        input.primary,
        input.pointer,
        input.shift,
        input.command,
        input.time,
        input.hit,
      );
    case "move":
      return session.pointerMove(...input.at, input.time);
    case "up":
      return session.pointerUp(...input.at, input.time);
    case "cancel":
      return session.pointerCancel();
    case "blur":
      return session.blur();
  }
}

/** The session's call for each view message. */
export const VIEW_CALLS: {
  [K in ViewMessage["kind"]]: (
    session: Session,
    message: Extract<ViewMessage, { kind: K }>,
  ) => Reply;
} = {
  resize: (session, { width, height, ratio }) => {
    session.resize(width, height, ratio);
  },
  scroll: (session, { left, top }) => {
    session.scrollTo(left, top);
  },
  page: (session, { index }) => {
    session.goToPage(index);
  },
  heading: (session, { index }) => {
    session.goToHeading(index);
  },
  place: (session, { page, x, y }) => {
    session.showPlace(page, x, y);
  },
  zoom: (session, { zoom, factor, anchor }) => {
    session.setZoom(zoom, factor, ...(anchor ?? []));
  },
  step: (session, { inward, anchor }) => {
    session.zoomStep(inward, ...(anchor ?? []));
  },
  gesture: (session, { factor, anchor }) => {
    session.gestureZoom(factor, ...(anchor ?? []));
  },
  "gesture-end": (session) => {
    session.endGesture();
  },
  pointer: (session, { input }) => {
    const { changed, ended } = handledSchema.parse(
      JSON.parse(pointerCall(session, input)),
    );
    return {
      ...(ended ? selected(session) : {}),
      ...(changed ? {} : { frame: false }),
    };
  },
  "select-all": (session) => {
    session.selectAll();
    return selected(session);
  },
  "clear-selection": (session) => {
    session.clearSelection();
    return selected(session);
  },
  hover: (session, { at }) => ({
    post: {
      kind: "over-text",
      over: session.overText(...at),
      link: linkSchema.parse(JSON.parse(session.linkAt(...at))),
    },
    frame: false,
  }),
  bookmark: (session, { name }) =>
    session.goToBookmark(name) ? undefined : { frame: false },
  find: (session, { query }) => {
    session.find(query);
  },
  "find-step": (session, { forward }) => {
    session.findStep(forward);
  },
  pdf: (session) => {
    const bytes = streamPdf(session);
    return { post: { kind: "pdf", bytes }, transfer: [bytes], frame: false };
  },
  text: (session) => ({
    post: { kind: "text", text: session.plainText?.() ?? "" },
    frame: false,
  }),
  markdown: (session) => ({
    post: { kind: "markdown", markdown: session.markdown?.() ?? "" },
    frame: false,
  }),
  "markup-mode": (session, { mode }) => {
    session.setMarkupMode?.(mode);
    return { post: { kind: "markup-mode", mode } };
  },
  revisions: (session) => ({
    post: {
      kind: "revisions",
      revisions: JSON.parse(session.revisions?.() ?? "[]") as Revision[],
    },
    frame: false,
  }),
  comments: (session) => ({
    post: {
      kind: "comments",
      comments: JSON.parse(session.comments?.() ?? "[]") as CommentInfo[],
    },
    frame: false,
  }),
  // The host starts the print copies itself.
  "print-copies": () => ({ frame: false }),
  highlights: (session, { items }) => {
    session.setHighlights?.(JSON.stringify(items));
  },
  "clear-highlights": (session, { highlightKind }) => {
    session.clearHighlights?.(highlightKind);
  },
  "scroll-rect": (session, { page, rect, block }) => {
    session.scrollToRect?.(
      page,
      rect?.left,
      rect?.top,
      rect?.width,
      rect?.height,
      block,
    );
  },
  read: (session, { page }) => ({
    post: {
      kind: "reading",
      page,
      paragraphs: readingTextSchema.parse(
        JSON.parse(session.readingText(page)),
      ),
      links: pageLinksSchema.parse(JSON.parse(session.pageLinks(page))),
    },
    frame: false,
  }),
};
