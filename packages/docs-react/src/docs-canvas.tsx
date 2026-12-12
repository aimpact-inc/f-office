import type { ReactNode } from "react";
import { fixedValue } from "@f-office/docs/chrome";
import { useDocs, useDocsInternal } from "./docs-provider.js";
import { PageMenu } from "./page-menu.js";
import { PageHud, ZoomHud } from "./page-zoom-hud.js";
import { ReviewSidebar } from "./review-sidebar.js";
import { DocsStart } from "./start.js";
import { cn } from "./ui/utils.js";

/**
 * Document canvas area inside {@link DocsProvider}: renders `<f-office-docs>` declaratively
 * using React 19 native custom-element support, plus the transient page and zoom HUDs,
 * right-click context menu, empty state, hint over an empty document, and drag-and-drop overlay.
 */
export function DocsCanvas({
  emptyState,
  emptyDocument,
  className,
}: {
  /** Optional custom empty state shown before a document is opened (defaults to {@link DocsStart}). */
  emptyState?: ReactNode;
  /**
   * Optional hint shown over the first page while the open document is empty, such as what to
   * do with a new document. It is never part of the document, and it goes away as soon as the
   * document has content. Its box is the page, and `--f-office-pt` is one point of the page.
   */
  emptyDocument?: ReactNode;
  className?: string;
}) {
  const { state, calls, elementRef, review } = useDocs();
  const { file, dragging, docKey, menu, moduleUrls, attachElement } =
    useDocsInternal();
  const progress = state.progress;
  const percent =
    progress?.fraction !== null && progress?.fraction !== undefined
      ? Math.max(4, Math.min(100, Math.round(progress.fraction * 100)))
      : null;
  const showReviewSidebar = review.enabled && review.open && file !== null;

  return (
    <main className={cn("relative flex min-h-0 flex-1", className)}>
      <div className="relative min-h-0 min-w-0 flex-1">
        {file !== null && progress !== null && !progress.complete && (
          <div
            role="progressbar"
            aria-label="Document loading progress"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={percent ?? undefined}
            className="pointer-events-none absolute inset-x-0 top-0 z-10 h-0.5 overflow-hidden bg-border"
          >
            <div
              className={cn(
                "h-full bg-primary transition-[width] duration-150 ease-out",
                percent === null && "w-1/3 animate-pulse",
              )}
              style={
                percent !== null ? { width: `${String(percent)}%` } : undefined
              }
            />
          </div>
        )}
        <div
          className={file !== null ? "f-office-docs-holder h-full" : "hidden"}
        >
          <f-office-docs
            ref={attachElement}
            chrome="none"
            outline-button="true"
            className="h-full"
            {...(moduleUrls?.module ? { module: moduleUrls.module } : {})}
            {...(moduleUrls?.wasm ? { wasm: moduleUrls.wasm } : {})}
            {...(moduleUrls?.dictionaries
              ? { dictionaries: moduleUrls.dictionaries }
              : {})}
          >
            {emptyDocument !== undefined ? (
              <div slot="empty-document">{emptyDocument}</div>
            ) : null}
          </f-office-docs>
        </div>
        <PageMenu request={menu} elementRef={elementRef} />
        {file !== null ? (
          <>
            <PageHud
              key={`page-hud-${String(docKey)}`}
              currentPage={state.page + 1}
              pageCount={state.pageCount}
              onJumpToPage={(page) => {
                calls.goToPage(page - 1);
              }}
            />
            <ZoomHud
              key={`zoom-hud-${String(docKey)}`}
              zoom={state.zoomFactor}
              onZoomChange={(factor) => {
                calls.setZoom(fixedValue(factor));
              }}
            />
          </>
        ) : null}
        {file === null && (emptyState ?? <DocsStart />)}
        {dragging && (
          <div className="pointer-events-none absolute inset-0 grid place-items-center bg-background/85 text-lg font-medium">
            Drop the file to open it
          </div>
        )}
      </div>
      {showReviewSidebar ? (
        <ReviewSidebar
          revisions={review.revisions}
          comments={review.comments}
          markupMode={review.markupMode}
          onMarkupModeChange={review.setMarkupMode}
          activeItemId={review.activeItemId}
          onSelectRevision={review.selectRevision}
          onSelectComment={review.selectComment}
          onAcceptRevision={(id) => {
            void review.acceptRevision(id);
          }}
          onRejectRevision={(id) => {
            void review.rejectRevision(id);
          }}
          onAcceptAll={() => {
            void review.acceptAllRevisions();
          }}
          onRejectAll={() => {
            void review.rejectAllRevisions();
          }}
          onReplyComment={(parentId, text) => {
            void review.replyComment(parentId, text);
          }}
          onToggleResolveComment={(id, resolved) => {
            void review.toggleResolveComment(id, resolved);
          }}
          onDeleteComment={(id) => {
            void review.deleteComment(id);
          }}
          busy={review.busy}
          onClose={() => {
            review.setOpen(false);
          }}
        />
      ) : null}
    </main>
  );
}
