import wasmInit from "./wasm/f_office_wasm.js";
import { initWithDefaultLoader } from "./core.js";
import type { WasmInitSource } from "./types.js";

export {
  applyEdits,
  callTool,
  createBlobSource,
  createMemorySource,
  createOpfsSource,
  Document,
  Drawing,
  loadFontsFor,
  loadFontsForCall,
  PageImage,
  redline,
  Renderer,
  Session,
  toolNeeds,
  wasmMemoryBytes,
  type ApplyEditsOptions,
  type ByteSource,
  type CommentInfo,
  type CommentPayload,
  type EditListEnvelope,
  type EditOperation,
  type EditResult,
  type FaceStyle,
  type FontFetcher,
  type FontNeed,
  type LimitProfile,
  type MarkupMode,
  type OpenOptions,
  type OpfsSyncAccessHandle,
  type OutlineEntry,
  type PageRect,
  type PageSizePoints,
  type PdfChunkCallback,
  type PixelRegion,
  type RenderedPageData,
  type Revision,
  type RevisionBox,
  type RevisionKind,
  type SearchMatch,
  type SearchOptions,
  type SearchRange,
  type TargetId,
  type TextRun,
  type ToolBlock,
  type ToolCallFiles,
  type ToolCallOptions,
  type ToolCallResult,
  type ToolFile,
  type ToolLayoutNeed,
  type ToolNeeds,
  type TrackChangesOptions,
  type WasmInitSource,
} from "./core.js";

/**
 * Initializes the F-Office WebAssembly module in browsers and Web Workers. Safe to call multiple
 * times; subsequent calls resolve immediately once initialized.
 */
export function init(source?: WasmInitSource): Promise<void> {
  return initWithDefaultLoader(
    (wasmUrl) => wasmInit({ module_or_path: wasmUrl }),
    source,
  );
}
