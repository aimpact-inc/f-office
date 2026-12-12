export { DocsApp, type DocsAppProps } from "./docs-app.js";
export { DocsCanvas } from "./docs-canvas.js";
export {
  DocsProvider,
  useDocs,
  type DocsContextValue,
  type DocsProviderProps,
  type NewDocumentCall,
} from "./docs-provider.js";
export {
  PageHud,
  ZoomHud,
  type PageHudProps,
  type ZoomHudProps,
} from "./page-zoom-hud.js";
export { DocsDialogs, DocsWordmark } from "./dialogs.js";
export { FOfficeDocs, type FOfficeDocsProps } from "./f-office-docs.js";
export {
  DocsFidelityPill,
  FidelityPill,
  type FidelityPillProps,
} from "./fidelity.js";
export {
  numericZoomOptions,
  PageControls,
  ThemeButton,
  type NumericZoomOption,
  type PageControlsProps,
  type ThemeButtonProps,
} from "./controls.js";
export {
  DocsHeader,
  DocsMark,
  DocsMarkupModeSwitcher,
  DocsOpenButton,
  DocsOutlineButton,
  DocsPageControls,
  DocsReviewButton,
  DocsThemeButton,
  DocsTitle,
} from "./header.js";
export {
  MarkupModeSwitcher,
  type MarkupModeSwitcherProps,
} from "./markup-mode-switcher.js";
export { ReviewSidebar, type ReviewSidebarProps } from "./review-sidebar.js";
export {
  acceptAllRevisionsOp,
  acceptRevisionOp,
  applyReviewOperations,
  buildCommentThreads,
  collectReviewAuthors,
  deleteCommentOp,
  groupReviewItems,
  highlightForBox,
  MARKUP_MODE_OPTIONS,
  markupModeLabel,
  rejectAllRevisionsOp,
  rejectRevisionOp,
  replyCommentOp,
  revisionKindLabel,
  toggleResolveCommentOp,
  type CommentThread,
  type MarkupModeOption,
  type ReviewFilter,
  type ReviewKindFilter,
  type ReviewPageGroup,
} from "./review-actions.js";
export type { DocsReviewState, ReviewOptions } from "./use-docs-review.js";
export { DocsMenuBar } from "./menus.js";
export {
  DocsName,
  shownName,
  typedName,
  type RenameOptions,
  type RenameProp,
} from "./doc-name.js";
export { DocsStart } from "./start.js";
export {
  zoomOptions,
  type ChromeCalls,
  type ChromeState,
  type DialogKind,
  type ShownDialog,
  type ZoomOption,
} from "./chrome.js";
export {
  browserLocks,
  browserSlots,
  databaseSlots,
  folderSlots,
  KEEP_LIMIT,
  KEEP_NOTES,
  Keeper,
  KEPT_COUNT_LIMIT,
  KEPT_SIZE_LIMIT,
  openDatabase,
  sessionTabMemory,
  VIEW_DELAY,
  type Folder,
  type KeeperOptions,
  type KeepResult,
  type Kept,
  type KeptDocument,
  type Locks,
  type RecentDocument,
  type Slots,
  type TabMemory,
} from "./keep.js";
export {
  DEFAULT_F_OFFICE_VERSION,
  DEFAULT_FIDELITY_ENDPOINT,
  resolveReportFidelity,
  submitFidelityCheck,
  type FidelityAccessMode,
  type ReportFidelityContext,
  type ReportFidelityOptions,
  type ReportFidelityProp,
  type ReportFidelityResult,
  type ResolvedReportFidelity,
} from "./report-fidelity.js";
export {
  applyTheme,
  DEFAULT_THEME_STORAGE_KEY,
  loadTheme,
  nextTheme,
  saveTheme,
  THEME_NAMES,
  THEMES,
  type StorageLike,
  type Theme,
} from "./theme.js";
export {
  askedFile,
  dropFileParameter,
  fetchAskedFile,
  FILE_PARAMETER,
  fileName,
  type AskedFile,
  type FetchedFile,
} from "./url-file.js";
