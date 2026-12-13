export {
  applyEdits,
  init,
  redline,
  type ApplyEditsOptions,
  type CommentInfo,
  type CommentPayload,
  type EditListEnvelope,
  type EditOperation,
  type EditResult,
  type MarkupMode,
  type Revision,
  type RevisionBox,
  type RevisionKind,
  type TrackChangesOptions,
  type WasmInitSource,
} from "@f-office/core";
export { createFOfficeDocs, FOfficeDocs } from "./docs.js";
export {
  LocalHttpDocumentBackend,
  type BackendDocMeta,
  type BackendLineBox,
  type BackendPageSize,
  type BackendPageWords,
  type BackendSearchHit,
  type DocumentBackend,
  type DocumentBackendCapabilities,
} from "./backend.js";
export {
  defineFOfficeDocsElement,
  DOCS_TAG_NAME,
  FOfficeDocsElement,
  fontFetcherToSource,
} from "./element.js";
export {
  compatifontCdnSource,
  DEFAULT_COMPATIFONT_CDN,
  fontCdnUrl,
} from "./viewer/compatifont-cdn.js";
export type { ViewerEvents as DocsEvents } from "./viewer/element.js";
export {
  canReadInstalledFonts,
  fontFolder,
  installedFonts,
  installedSource,
  noInstalledFonts,
  urlFontMode,
  type FontMode,
  type FontSource,
  type LocalFont,
} from "./viewer/fonts.js";
export type {
  DocsChrome,
  DocsDownload,
  DocsOptions,
  DocsSource,
  FidelityLevel,
  FidelityReport,
  FontMatchKind,
  FontStatus,
  HighlightItem,
  LoadedDocumentInfo,
  MissingGlyphGroup,
  Omission,
  OmissionDetail,
  OpenProgress,
  OpenProgressStage,
  PageRect,
  ScrollToOptions,
  ZoomSetting,
} from "./types.js";
