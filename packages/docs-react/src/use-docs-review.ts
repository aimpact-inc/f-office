import { useCallback, useRef, useState, type RefObject } from "react";
import type {
  CommentInfo,
  EditOperation,
  FOfficeDocsElement,
  MarkupMode,
  Revision,
  WasmInitSource,
} from "@f-office/docs";
import type { OpenFile } from "./use-docs-persistence.js";
import {
  acceptAllRevisionsOp,
  acceptRevisionOp,
  applyReviewOperations,
  deleteCommentOp,
  highlightForBox,
  rejectAllRevisionsOp,
  rejectRevisionOp,
  replyCommentOp,
  toggleResolveCommentOp,
} from "./review-actions.js";

export type ReviewOptions = {
  /** Enable markup mode switcher and review sidebar (default `false`). */
  readonly enabled?: boolean;
  /** Open the review sidebar initially when enabled (default `false`). */
  readonly defaultOpen?: boolean;
  /** Initial Word markup view mode (default `"no-markup"`). */
  readonly initialMarkupMode?: MarkupMode;
  /** Author name used when adding comment replies (default `"Reviewer"`). */
  readonly author?: string;
  /** Invoked with updated DOCX bytes after Accept/Reject/Reply/Resolve/Delete actions. */
  readonly onDocumentChange?: (nextDocx: Uint8Array) => void;
};

export type DocsReviewState = {
  readonly enabled: boolean;
  readonly open: boolean;
  readonly setOpen: (open: boolean) => void;
  readonly markupMode: MarkupMode;
  readonly setMarkupMode: (mode: MarkupMode) => void;
  readonly revisions: readonly Revision[];
  readonly comments: readonly CommentInfo[];
  readonly activeItemId: string | null;
  readonly busy: boolean;
  readonly refresh: () => Promise<void>;
  readonly selectRevision: (revision: Revision) => void;
  readonly selectComment: (comment: CommentInfo) => void;
  readonly acceptRevision: (id: string) => Promise<void>;
  readonly rejectRevision: (id: string) => Promise<void>;
  readonly acceptAllRevisions: () => Promise<void>;
  readonly rejectAllRevisions: () => Promise<void>;
  readonly replyComment: (parentId: string, text: string) => Promise<void>;
  readonly toggleResolveComment: (
    id: string,
    resolved: boolean,
  ) => Promise<void>;
  readonly deleteComment: (id: string) => Promise<void>;
};

export type UseDocsReviewParams = {
  readonly options: ReviewOptions | undefined;
  readonly elementRef: RefObject<FOfficeDocsElement | null>;
  readonly file: OpenFile | null;
  readonly wasmSource?: WasmInitSource;
  readonly replaceBytes: (bytes: ArrayBuffer) => void;
  readonly onError: (problem: string) => void;
};

export function useDocsReview({
  options,
  elementRef,
  file,
  wasmSource,
  replaceBytes,
  onError,
}: UseDocsReviewParams): DocsReviewState {
  const enabled = options?.enabled === true;
  const author = options?.author ?? "Reviewer";
  const onDocumentChange = options?.onDocumentChange;

  const [open, setOpen] = useState(options?.defaultOpen ?? false);
  const [markupMode, setMarkupModeState] = useState<MarkupMode>(
    options?.initialMarkupMode ?? "no-markup",
  );
  const [revisions, setRevisions] = useState<readonly Revision[]>([]);
  const [comments, setComments] = useState<readonly CommentInfo[]>([]);
  const [activeItemId, setActiveItemId] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const refreshSeqRef = useRef(0);
  const markupSeqRef = useRef(0);

  const refresh = useCallback(async () => {
    if (!enabled) {
      return;
    }
    const el = elementRef.current;
    if (!el) {
      return;
    }
    const seq = ++refreshSeqRef.current;
    try {
      const [nextRevisions, nextComments] = await Promise.all([
        el.revisions(),
        el.comments(),
      ]);
      if (seq !== refreshSeqRef.current) {
        return;
      }
      setRevisions(nextRevisions);
      setComments(nextComments);
    } catch {
      // Element may be closed or mocked without review handlers.
    }
  }, [enabled, elementRef]);

  const setMarkupMode = useCallback(
    (mode: MarkupMode) => {
      setMarkupModeState(mode);
      const el = elementRef.current;
      if (!el || !enabled) {
        return;
      }
      const seq = ++markupSeqRef.current;
      void el
        .setMarkupMode(mode)
        .then(() => {
          if (seq === markupSeqRef.current) {
            return refresh();
          }
          return undefined;
        })
        .catch((error: unknown) => {
          if (seq !== markupSeqRef.current) {
            return;
          }
          const message =
            error instanceof Error ? error.message : String(error);
          if (
            message === "a newer file was opened" ||
            message === "the document was closed" ||
            message === "the viewer was removed"
          ) {
            return;
          }
          onError(message);
        });
    },
    [elementRef, enabled, refresh, onError],
  );

  const selectRevision = useCallback(
    (revision: Revision) => {
      const itemId = `revision:${revision.id}`;
      setActiveItemId(itemId);
      const el = elementRef.current;
      const box = revision.boxes[0];
      if (!el || !box) {
        return;
      }
      el.setDocsHighlights([highlightForBox(itemId, box, "revision")]);
      el.scrollToRect(
        box.page,
        {
          left: box.left,
          top: box.top,
          width: box.width,
          height: box.height,
        },
        { block: "center" },
      );
    },
    [elementRef],
  );

  const selectComment = useCallback(
    (comment: CommentInfo) => {
      const itemId = `comment:${comment.id}`;
      setActiveItemId(itemId);
      const el = elementRef.current;
      const box = comment.boxes[0];
      if (!el || !box) {
        return;
      }
      el.setDocsHighlights([highlightForBox(itemId, box, "comment")]);
      el.scrollToRect(
        box.page,
        {
          left: box.left,
          top: box.top,
          width: box.width,
          height: box.height,
        },
        { block: "center" },
      );
    },
    [elementRef],
  );

  const runEdit = useCallback(
    async (operations: readonly EditOperation[]) => {
      // A doc whose download still runs has no bytes to edit yet.
      if (!file?.bytes) {
        return;
      }
      setBusy(true);
      try {
        const nextDocx = await applyReviewOperations(
          new Uint8Array(file.bytes),
          operations,
          wasmSource,
        );
        const copied = new Uint8Array(nextDocx.byteLength);
        copied.set(nextDocx);
        replaceBytes(copied.buffer);
        onDocumentChange?.(copied);
      } catch (error: unknown) {
        onError(error instanceof Error ? error.message : String(error));
      } finally {
        setBusy(false);
      }
    },
    [file, wasmSource, replaceBytes, onDocumentChange, onError],
  );

  const acceptRevision = useCallback(
    (id: string) => runEdit([acceptRevisionOp(id)]),
    [runEdit],
  );

  const rejectRevision = useCallback(
    (id: string) => runEdit([rejectRevisionOp(id)]),
    [runEdit],
  );

  const acceptAllRevisions = useCallback(
    () => runEdit([acceptAllRevisionsOp()]),
    [runEdit],
  );

  const rejectAllRevisions = useCallback(
    () => runEdit([rejectAllRevisionsOp()]),
    [runEdit],
  );

  const replyComment = useCallback(
    (parentId: string, text: string) =>
      runEdit([replyCommentOp(parentId, text, author)]),
    [runEdit, author],
  );

  const toggleResolveComment = useCallback(
    (id: string, resolved: boolean) =>
      runEdit([toggleResolveCommentOp(id, resolved)]),
    [runEdit],
  );

  const deleteComment = useCallback(
    (id: string) => runEdit([deleteCommentOp(id)]),
    [runEdit],
  );

  return {
    enabled,
    open,
    setOpen,
    markupMode,
    setMarkupMode,
    revisions: file ? revisions : [],
    comments: file ? comments : [],
    activeItemId: file ? activeItemId : null,
    busy,
    refresh,
    selectRevision,
    selectComment,
    acceptRevision,
    rejectRevision,
    acceptAllRevisions,
    rejectAllRevisions,
    replyComment,
    toggleResolveComment,
    deleteComment,
  };
}
