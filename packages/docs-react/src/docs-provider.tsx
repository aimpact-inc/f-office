import {
  createContext,
  use,
  useCallback,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type DragEvent,
  type ReactNode,
  type RefObject,
} from "react";
import {
  canReadInstalledFonts,
  compatifontCdnSource,
  DEFAULT_COMPATIFONT_CDN,
  defineFOfficeDocsElement,
  fontFolder,
  installedFonts,
  installedSource,
  urlFontMode,
  type DocsDownload,
  type DocsEvents,
  type FOfficeDocsElement,
  type FidelityReport,
  type FontMode,
  type FontSource,
  type LocalFont,
  type OpenProgress,
} from "@f-office/docs";
import {
  docxFile,
  fixedValue,
  NARROW,
  readZoom,
  setUrlTarget,
  setUrlValue,
  TARGETS,
  urlTarget,
  type MenuRequest,
  type View,
  type ViewerFiles,
} from "@f-office/docs/chrome";
import type { ChromeCalls, ChromeState, ShownDialog } from "./chrome.js";
import type { RenameProp } from "./doc-name.js";
import { readableCopy, reasonOf } from "./download.js";
import { browserSlots, Keeper } from "./keep.js";
import {
  resolveReportFidelity,
  type ReportFidelityProp,
  type ResolvedReportFidelity,
} from "./report-fidelity.js";
import { useBrowserValue } from "./browser-value.js";
import {
  DEFAULT_THEME_STORAGE_KEY,
  themeAttribute,
  type Theme,
} from "./theme.js";
import { cn } from "./ui/utils.js";
import { PortalThemeContext } from "./ui/portal-theme.js";
import { useDocsCommands } from "./use-docs-commands.js";
import { DOCX_TYPE, useDocsExports } from "./use-docs-exports.js";
import { useDocsPersistence, type OpenFile } from "./use-docs-persistence.js";
import {
  useDocsReview,
  type DocsReviewState,
  type ReviewOptions,
} from "./use-docs-review.js";
import { useDocsTheme } from "./use-docs-theme.js";

let defaultKeeper: Keeper | null = null;
function getDefaultKeeper(): Keeper {
  if (!defaultKeeper) {
    defaultKeeper = new Keeper(browserSlots());
  }
  return defaultKeeper;
}

type Shown = {
  selected: boolean;
  outline: boolean;
  zoom: string;
  zoomFactor: number;
  zoomSteps: readonly number[];
  page: number;
  pageCount: number;
  layoutComplete: boolean;
  empty: boolean;
  progress: OpenProgress | null;
  fidelity: FidelityReport | null;
};

const NOTHING_SHOWN: Shown = {
  selected: false,
  outline: false,
  zoom: "fixed:1",
  zoomFactor: 1,
  zoomSteps: [],
  page: 0,
  pageCount: 0,
  layoutComplete: true,
  empty: false,
  progress: null,
  fidelity: null,
};

function zoomValue(view: View): string {
  return view.zoom === "fixed" ? fixedValue(view.factor) : view.zoom;
}

function fontsNote(error: unknown): string {
  return `The installed fonts cannot be read (${reasonOf(error)}), so the pages use the open fonts.`;
}

/** The title of a problem with a file that does not open, or with an export or a review. */
const FILE_PROBLEM = "The file cannot be opened";

/** The title of a rename whose `onRename` failed. */
const RENAME_PROBLEM = "The new name was not saved";

/** The title of a new document that the viewer could not make. */
const NEW_PROBLEM = "The new document could not be made";

/** What a host's own New (`newDocument` of the provider) gets. */
export type NewDocumentCall = {
  /** Whether a document is open in this viewer. */
  readonly documentOpen: boolean;
  /**
   * Makes a blank document with the engine's `new` tool, named Document1.docx, Document2.docx
   * and on as Word names them, and opens it in this viewer; the open doc stays kept in the
   * browser. New does this by default.
   */
  readonly makeHere: () => void;
};

/** The target that the viewer draws for when the address names none. */
const DEFAULT_TARGET = TARGETS[0].id;

export type DocsProviderProps = {
  children: ReactNode;
  /** Optional persistence keeper; pass `null` to disable browser storage. */
  keeper?: Keeper | null;
  /** Compatifont CDN base URL for open fonts (defaults to verified v0.3.0 CDN). */
  fontCdnUrl?: string;
  /** Local font folder URL override (used by dev/QA builds serving local fonts). */
  fontFolderUrl?: string | URL;
  /** Full custom font source override. */
  fontSource?: FontSource;
  /** Optional custom WASM/glue/dictionaries URLs for self-hosted builds. */
  moduleUrls?: Partial<ViewerFiles>;
  /** Controlled theme value; omit for uncontrolled theme state. */
  theme?: Theme;
  /** Controlled theme change handler. */
  onThemeChange?: (theme: Theme) => void;
  /** Whether to mirror `data-theme` on `document.documentElement` (default `true`). */
  applyDocumentTheme?: boolean;
  /** localStorage key when theme is uncontrolled (default `"f-office-viewer:theme"`). */
  themeStorageKey?: string;
  /** Whether to update `document.title` with the opened file name (default `false`). */
  syncDocumentTitle?: boolean;
  /** Whether to read `?file=`, `?target=`, and `?fonts=` from `window.location.search` (default `true`). */
  readUrlParams?: boolean;
  /** Optional initial `File` to open on mount. */
  initialFile?: File;
  /** Optional initial same-origin document URL to fetch and open on mount. */
  initialUrl?: string;
  /**
   * Controls in-app "Compare with Word…" / Fidelity Check reporting.
   * Defaults to `true` (private visibility by default). Pass `false` to hide reporting controls,
   * or pass options / a custom `onReport` callback.
   */
  reportFidelity?: ReportFidelityProp;
  /** Opt-in tracked-changes & comments review toolbar and sidebar (disabled by default). */
  review?: ReviewOptions;
  /**
   * Whether the user can rename the open doc in the title and through File > Rename: `true` (the
   * default), `false` for a doc that the user may only read, or options with `onRename`.
   */
  rename?: RenameProp;
  /**
   * What New does (File > New, and every New button that runs the command `new`). By default
   * it calls `makeHere`. A host that opens new documents elsewhere, such as in a new tab while a
   * document is open, passes its own.
   */
  newDocument?: (call: NewDocumentCall) => void;
  /**
   * Whether `<DocsProvider>` registers global window keyboard shortcuts (`Ctrl+O`, `Ctrl+P`,
   * zoom, find, etc.). Defaults to `true`; pass `false` when an embedded editor owns keyboard
   * shortcuts.
   */
  shortcuts?: boolean;
  /**
   * Optional focus target called by `calls.focusPages()` when no `<DocsCanvas>` element is
   * mounted (for example, to return keyboard focus to an embedded editor after a dialog closes).
   */
  onFocusPages?: () => void;
  className?: string;
};

/** Public context value returned by {@link useDocs}. */
export type DocsContextValue = {
  readonly state: ChromeState;
  readonly calls: ChromeCalls;
  readonly openFile: (file: File | undefined) => void;
  /**
   * Opens the doc that `download` brings, under the name `name`, at once, such as a file of the
   * host's store: the viewer shows the name and counts the bytes in its progress as they come,
   * while the engine starts. A download that fails closes the doc and tells why.
   */
  readonly openDownload: (name: string, download: DocsDownload) => void;
  readonly elementRef: RefObject<FOfficeDocsElement | null>;
  readonly target: string;
  readonly setTarget: (id: string) => void;
  readonly dialog: ShownDialog | null;
  readonly closeDialog: () => void;
  readonly fidelityOpen: boolean;
  readonly setFidelityOpen: (open: boolean) => void;
  readonly fidelityBannerDismissed: boolean;
  readonly dismissFidelityBanner: () => void;
  readonly reportFidelityEnabled: boolean;
  readonly openReportDialog: () => void;
  readonly review: DocsReviewState;
  /** Whether the user can rename the open doc: the provider's `rename` is not `false`. */
  readonly renameEnabled: boolean;
  /** Whether the title shows the open doc's name as a text field, for a rename. */
  readonly renaming: boolean;
  readonly setRenaming: (renaming: boolean) => void;
};

/** Internal wiring shared between {@link DocsProvider} and {@link DocsCanvas}. */
export type DocsInternalValue = {
  readonly file: OpenFile | null;
  readonly dragging: boolean;
  /** The key of the open doc, on which the state of one doc, such as its page and zoom hints,
   * keys; null while no doc is open. */
  readonly docKey: number | null;
  readonly menu: MenuRequest | null;
  readonly moduleUrls: Partial<ViewerFiles> | undefined;
  readonly reportFidelity: ResolvedReportFidelity | null;
  readonly attachElement: (element: FOfficeDocsElement | null) => () => void;
  readonly replaceBytes: (bytes: ArrayBuffer) => void;
};

type DocsStore = {
  readonly publicValue: DocsContextValue;
  readonly internal: DocsInternalValue;
};

const DocsContext = createContext<DocsStore | null>(null);

function useDocsStore(): DocsStore {
  const store = use(DocsContext);
  if (!store) {
    throw new Error("useDocs must be used inside a <DocsProvider>");
  }
  return store;
}

/** Reads the current F-Office Docs state and commands inside a {@link DocsProvider}. */
export function useDocs(): DocsContextValue {
  return useDocsStore().publicValue;
}

/** @internal Internal state for {@link DocsCanvas}. */
export function useDocsInternal(): DocsInternalValue {
  return useDocsStore().internal;
}

/**
 * Composable React 19 provider owning document state, commands, keyboard shortcuts, drag-and-drop,
 * file picker, optional OPFS persistence, and theme state. Pair with {@link DocsHeader},
 * {@link DocsMenuBar}, {@link DocsCanvas}, and {@link DocsDialogs} — or build your own header.
 */
export function DocsProvider({
  children,
  keeper: keeperProp,
  fontCdnUrl = DEFAULT_COMPATIFONT_CDN,
  fontFolderUrl,
  fontSource: customFontSource,
  moduleUrls,
  theme: controlledTheme,
  onThemeChange,
  applyDocumentTheme = true,
  themeStorageKey = DEFAULT_THEME_STORAGE_KEY,
  syncDocumentTitle = false,
  readUrlParams = true,
  initialFile,
  initialUrl,
  reportFidelity: reportFidelityProp,
  review: reviewProp,
  rename: renameProp,
  newDocument: newDocumentProp,
  shortcuts = true,
  onFocusPages,
  className,
}: DocsProviderProps) {
  defineFOfficeDocsElement();
  const keeper = keeperProp === undefined ? getDefaultKeeper() : keeperProp;
  const picker = useRef<HTMLInputElement>(null);
  const elementRef = useRef<FOfficeDocsElement | null>(null);

  // The address's `?target=` and `?fonts=` are read after the first render, so that the first
  // render gives the same HTML as a render on a server. A choice made here wins over them.
  const addressTarget = useBrowserValue(
    () => (readUrlParams ? urlTarget(window.location.search) : DEFAULT_TARGET),
    DEFAULT_TARGET,
  );
  const [chosenTarget, setChosenTarget] = useState<string | null>(null);
  const target = chosenTarget ?? addressTarget;
  const [dragging, setDragging] = useState(false);
  const [dialog, setDialog] = useState<ShownDialog | null>(null);
  const addressFonts = useBrowserValue<FontMode>(
    () => (readUrlParams ? urlFontMode(window.location.search) : "open"),
    "open",
  );
  const [chosenFonts, setFonts] = useState<FontMode | null>(null);
  const fonts = chosenFonts ?? addressFonts;
  const [installed, setInstalled] = useState<readonly LocalFont[] | null>(null);
  const [shown, setShown] = useState<Shown>(NOTHING_SHOWN);
  const [menu, setMenu] = useState<MenuRequest | null>(null);
  const [mountId, setMountId] = useState(0);
  const [fidelityOpenState, setFidelityOpenState] = useState<{
    scope: string;
    open: boolean;
  }>({ scope: "", open: false });
  const [dismissedBannerScope, setDismissedBannerScope] = useState<
    string | null
  >(null);

  const [theme, setTheme] = useDocsTheme({
    controlledTheme,
    onThemeChange,
    applyDocumentTheme,
    themeStorageKey,
  });

  const showProblem = useCallback((problem: string) => {
    setDialog({ title: FILE_PROBLEM, problem });
  }, []);

  const {
    file,
    note,
    setNote,
    openFile,
    openDownload,
    openNew,
    reserveOpen,
    replaceBytes,
    rename,
    closeFile,
  } = useDocsPersistence({
    keeper,
    readUrlParams,
    initialFile,
    initialUrl,
    onProblem: showProblem,
  });

  const renameEnabled = renameProp !== false;
  const onRename =
    typeof renameProp === "object" ? renameProp.onRename : undefined;
  const docKey = file?.docKey ?? null;
  // The rename belongs to one doc: a new doc ends it, and a new version of the same doc keeps it.
  const [renamingKey, setRenamingKey] = useState<number | null>(null);
  const renaming = renameEnabled && docKey !== null && renamingKey === docKey;
  const setRenaming = useCallback(
    (on: boolean) => {
      setRenamingKey(on ? docKey : null);
    },
    [docKey],
  );
  const renameFile = useCallback(
    (name: string) => {
      const next = name.trim();
      const undo = next ? rename(next) : null;
      if (!undo || !onRename) {
        return;
      }
      void (async () => {
        await onRename(next);
      })().catch((error: unknown) => {
        undo();
        setDialog({
          title: RENAME_PROBLEM,
          problem: `${reasonOf(error)} The document keeps its old name.`,
        });
      });
    },
    [rename, onRename],
  );

  const review = useDocsReview({
    options: reviewProp,
    elementRef,
    file,
    ...(moduleUrls?.wasm ? { wasmSource: moduleUrls.wasm } : {}),
    replaceBytes,
    onError: showProblem,
  });

  /** Sets the review's markup mode on `el` before an open, or gives null when it has none. */
  const syncReviewOnOpen = useEffectEvent(
    (el: FOfficeDocsElement): Promise<void> | null => {
      if (!review.enabled || review.markupMode === "no-markup") {
        return null;
      }
      return el.setMarkupMode(review.markupMode).then(
        () => undefined,
        () => undefined,
      );
    },
  );

  const refreshReviewAfterOpen = useEffectEvent(() => {
    if (review.enabled) {
      void review.refresh();
    }
  });

  const resolvedFontSource = useMemo<FontSource>(() => {
    if (customFontSource) {
      return customFontSource;
    }
    const fallback = fontFolderUrl
      ? fontFolder(
          typeof fontFolderUrl === "string"
            ? new URL(fontFolderUrl, document.baseURI)
            : fontFolderUrl,
          fonts === "installed" ? "installed" : "open",
        )
      : compatifontCdnSource(fontCdnUrl);
    return fonts === "installed" && installed
      ? installedSource(installed, fallback)
      : fallback;
  }, [customFontSource, fontFolderUrl, fontCdnUrl, fonts, installed]);

  useEffect(() => {
    if (fonts !== "installed" || installed) {
      return;
    }
    installedFonts().then(setInstalled, (error: unknown) => {
      setFonts("open");
      setNote(fontsNote(error));
    });
  }, [fonts, installed, setNote]);

  // Event listeners attached via useLayoutEffect + React 19 useEffectEvent, before the open's
  // effect below in the same commit, so that no event of an open is lost.
  const onViewChange = useEffectEvent((event: Event) => {
    const view = (event as CustomEvent<DocsEvents["viewchange"]>).detail;
    keeper?.keepView(view);
    setShown((before) => ({
      ...before,
      zoom: zoomValue(view),
      zoomFactor: view.factor,
    }));
  });
  const onOpenEvent = useEffectEvent((event: Event) => {
    const { pageCount, zoomSteps, complete, empty } = (
      event as CustomEvent<DocsEvents["open"]>
    ).detail;
    const isComplete = complete ?? true;
    setShown((before) => ({
      ...before,
      pageCount,
      zoomSteps,
      page: 0,
      layoutComplete: isComplete,
      empty,
      progress: isComplete ? null : before.progress,
    }));
    if (review.enabled) {
      void review.refresh();
    }
  });
  const onPagesChange = useEffectEvent((event: Event) => {
    const { pageCount, complete, empty } = (
      event as CustomEvent<DocsEvents["pageschange"]>
    ).detail;
    setShown((before) => ({
      ...before,
      pageCount,
      layoutComplete: complete,
      empty,
      progress: complete ? null : before.progress,
    }));
  });
  const onProgressEvent = useEffectEvent((event: Event) => {
    const progress = (event as CustomEvent<DocsEvents["progress"]>).detail;
    setShown((before) => ({
      ...before,
      progress: progress.complete ? null : progress,
    }));
  });
  const onErrorEvent = useEffectEvent(() => {
    setShown((before) =>
      before.progress === null ? before : { ...before, progress: null },
    );
  });
  const onPageChange = useEffectEvent((event: Event) => {
    const { page } = (event as CustomEvent<DocsEvents["pagechange"]>).detail;
    setShown((before) => ({ ...before, page }));
  });
  const onOutlineChange = useEffectEvent((event: Event) => {
    const { open } = (event as CustomEvent<DocsEvents["outlinechange"]>).detail;
    setShown((before) => ({ ...before, outline: open }));
  });
  const onSelectionChange = useEffectEvent((event: Event) => {
    const { selected } = (event as CustomEvent<DocsEvents["selectionchange"]>)
      .detail;
    setShown((before) => ({ ...before, selected }));
  });
  const onMenuEvent = useEffectEvent((event: Event) => {
    event.preventDefault();
    setMenu((event as CustomEvent<DocsEvents["menu"]>).detail);
  });
  const onFidelityChange = useEffectEvent((event: Event) => {
    const fidelity = (event as CustomEvent<DocsEvents["fidelitychange"]>)
      .detail;
    setShown((before) => ({ ...before, fidelity }));
  });

  const attachElement = useCallback((node: FOfficeDocsElement | null) => {
    elementRef.current = node;
    setMountId((n) => n + 1);
    return () => {
      elementRef.current = null;
      setShown(NOTHING_SHOWN);
    };
  }, []);

  useLayoutEffect(() => {
    const el = elementRef.current;
    if (!el) return;
    el.addEventListener("viewchange", onViewChange);
    el.addEventListener("open", onOpenEvent);
    el.addEventListener("pageschange", onPagesChange);
    el.addEventListener("progress", onProgressEvent);
    el.addEventListener("error", onErrorEvent);
    el.addEventListener("pagechange", onPageChange);
    el.addEventListener("outlinechange", onOutlineChange);
    el.addEventListener("selectionchange", onSelectionChange);
    el.addEventListener("menu", onMenuEvent);
    el.addEventListener("fidelitychange", onFidelityChange);
    return () => {
      el.removeEventListener("viewchange", onViewChange);
      el.removeEventListener("open", onOpenEvent);
      el.removeEventListener("pageschange", onPagesChange);
      el.removeEventListener("progress", onProgressEvent);
      el.removeEventListener("error", onErrorEvent);
      el.removeEventListener("pagechange", onPageChange);
      el.removeEventListener("outlinechange", onOutlineChange);
      el.removeEventListener("selectionchange", onSelectionChange);
      el.removeEventListener("menu", onMenuEvent);
      el.removeEventListener("fidelitychange", onFidelityChange);
    };
  }, [mountId]);

  const fidelityScope = `${target}:${fonts}:${String(docKey)}`;
  const fidelityOpen =
    file !== null &&
    fidelityOpenState.scope === fidelityScope &&
    fidelityOpenState.open;
  const fidelityBannerDismissed = dismissedBannerScope === fidelityScope;

  // The viewer opens the doc when its content changes, with the name that it has then: a new
  // name alone opens nothing again, and nor does the end of its download, which the viewer
  // reads itself. It opens the doc's bytes, or a copy of its download while that runs. The open
  // starts before the browser paints, so that the frame that first shows the doc's name shows
  // the open's progress too.
  const version = file?.version ?? null;
  const view = file?.view ?? null;
  const nameToOpen = useEffectEvent(() => file?.name ?? "");
  const hasContent = useEffectEvent((): boolean =>
    Boolean(file?.bytes || file?.download),
  );
  const contentToOpen = useEffectEvent(
    (): ArrayBuffer | DocsDownload | null => {
      if (file?.bytes) return file.bytes;
      return file?.download ? readableCopy(file.download) : null;
    },
  );
  useLayoutEffect(() => {
    const el = elementRef.current;
    if (!el || (fonts === "installed" && !installed)) {
      return;
    }
    el.target = target;
    el.fontSource = resolvedFontSource;
    // A close keeps the viewer and its worker, with the engine in it, for the next doc.
    if (version === null || !hasContent()) {
      void el.close().catch(() => undefined);
      return;
    }
    let cancelled = false;
    const openDocument = () => {
      const content = contentToOpen();
      if (!content) {
        return;
      }
      void el.open(content, nameToOpen()).then(
        () => {
          if (cancelled) {
            return;
          }
          if (view) {
            el.showView(view);
          } else if (el.clientWidth < NARROW) {
            el.setZoom("fit-width");
          }
          refreshReviewAfterOpen();
        },
        () => undefined,
      );
    };
    const synced = syncReviewOnOpen(el);
    if (synced === null) {
      openDocument();
    } else {
      void synced.then(() => {
        if (!cancelled) {
          openDocument();
        }
      });
    }
    return () => {
      cancelled = true;
    };
  }, [mountId, target, version, view, fonts, installed, resolvedFontSource]);

  useEffect(() => {
    if (!syncDocumentTitle) return;
    document.title = file ? `${file.name} — F-Office Docs` : "F-Office Docs";
  }, [file, syncDocumentTitle]);

  const exportDocument = useDocsExports({
    elementRef,
    file,
    onError: showProblem,
  });

  // Word names its new documents Document1, Document2 and on, in the order that it makes them.
  const madeCount = useRef(0);
  const makeDocument = useCallback(() => {
    const element = elementRef.current;
    if (!element) {
      return;
    }
    madeCount.current += 1;
    const name = `Document${String(madeCount.current)}.docx`;
    const isLatest = reserveOpen();
    element.newDocument(name).then(
      (bytes) => {
        if (!isLatest()) {
          return;
        }
        openNew(new File([bytes], name, { type: DOCX_TYPE }));
      },
      (error: unknown) => {
        if (!isLatest()) {
          return;
        }
        setDialog({ title: NEW_PROBLEM, problem: reasonOf(error) });
      },
    );
  }, [openNew, reserveOpen]);
  const documentOpen = file !== null;
  const newDocument = useCallback(() => {
    if (newDocumentProp) {
      newDocumentProp({ documentOpen, makeHere: makeDocument });
    } else {
      makeDocument();
    }
  }, [newDocumentProp, documentOpen, makeDocument]);

  const run = useDocsCommands({
    elementRef,
    pickerRef: picker,
    hasFile: file !== null,
    hasSelection: shown.selected,
    exportDocument,
    newDocument,
    closeFile,
    setDialog,
    startRename: () => {
      if (renameEnabled) {
        setRenaming(true);
      }
    },
    shortcuts,
  });

  const setTarget = useCallback(
    (id: string) => {
      setChosenTarget(id);
      if (readUrlParams) {
        setUrlTarget(id);
      }
    },
    [readUrlParams],
  );

  const closeDialog = useCallback(() => {
    setDialog(null);
  }, []);

  const setFidelityOpen = useCallback(
    (open: boolean) => {
      setFidelityOpenState({ scope: fidelityScope, open });
    },
    [fidelityScope],
  );

  const dismissFidelityBanner = useCallback(() => {
    setDismissedBannerScope(fidelityScope);
  }, [fidelityScope]);

  const resolvedReportFidelity = useMemo(
    () => resolveReportFidelity(reportFidelityProp),
    [reportFidelityProp],
  );

  const openReportDialog = useCallback(() => {
    if (resolvedReportFidelity === null || file === null) {
      return;
    }
    setFidelityOpenState({ scope: fidelityScope, open: false });
    setDialog("report-fidelity");
  }, [resolvedReportFidelity, file, fidelityScope]);

  const calls = useMemo<ChromeCalls>(
    () => ({
      run,
      setOutline: (outline) => {
        if (elementRef.current) {
          elementRef.current.outlineOpen = outline;
        }
      },
      setZoom: (value) => {
        const { zoom, factor } = readZoom(value);
        elementRef.current?.setZoom(zoom, factor);
      },
      goToPage: (page) => {
        elementRef.current?.goToPage(page);
      },
      setTheme,
      setFonts: (mode) => {
        if (mode === "open") {
          if (readUrlParams) {
            setUrlValue("fonts", mode);
          }
          setFonts(mode);
          return;
        }
        installedFonts().then(
          (list) => {
            if (readUrlParams) {
              setUrlValue("fonts", mode);
            }
            setInstalled(list);
            setFonts(mode);
          },
          (error: unknown) => {
            setNote(fontsNote(error));
          },
        );
      },
      focusPages: () => {
        if (elementRef.current) {
          elementRef.current.focus();
        } else {
          onFocusPages?.();
        }
      },
      rename: renameFile,
    }),
    [run, setTheme, readUrlParams, setNote, renameFile, onFocusPages],
  );

  const state = useMemo<ChromeState>(
    () => ({
      ...shown,
      fidelity: file ? shown.fidelity : null,
      name: file?.name ?? null,
      note,
      theme,
      fonts,
      installedFonts: canReadInstalledFonts(),
    }),
    [shown, file, note, theme, fonts],
  );

  const store = useMemo<DocsStore>(
    () => ({
      publicValue: {
        state,
        calls,
        openFile,
        openDownload,
        elementRef,
        target,
        setTarget,
        dialog,
        closeDialog,
        fidelityOpen,
        setFidelityOpen,
        fidelityBannerDismissed,
        dismissFidelityBanner,
        reportFidelityEnabled: resolvedReportFidelity !== null,
        openReportDialog,
        review,
        renameEnabled,
        renaming,
        setRenaming,
      },
      internal: {
        file,
        dragging,
        docKey,
        menu,
        moduleUrls,
        reportFidelity: resolvedReportFidelity,
        attachElement,
        replaceBytes,
      },
    }),
    [
      state,
      calls,
      openFile,
      openDownload,
      target,
      setTarget,
      dialog,
      closeDialog,
      fidelityOpen,
      setFidelityOpen,
      fidelityBannerDismissed,
      dismissFidelityBanner,
      resolvedReportFidelity,
      openReportDialog,
      review,
      renameEnabled,
      renaming,
      setRenaming,
      file,
      dragging,
      docKey,
      menu,
      moduleUrls,
      attachElement,
      replaceBytes,
    ],
  );

  const drop = (event: DragEvent) => {
    event.preventDefault();
    setDragging(false);
    openFile(docxFile(event.dataTransfer.files));
  };

  return (
    <DocsContext value={store}>
      <PortalThemeContext value={theme}>
        <div
          data-f-office-theme={themeAttribute(theme)}
          className={cn(
            "f-office-docs-root flex h-full min-h-0 flex-col bg-background text-foreground",
            className,
          )}
          onDragOver={(event) => {
            event.preventDefault();
            setDragging(true);
          }}
          onDragLeave={() => {
            setDragging(false);
          }}
          onDrop={drop}
        >
          {children}
          <input
            ref={picker}
            className="hidden"
            type="file"
            accept=".docx"
            aria-label="DOCX file"
            onChange={(event) => {
              openFile(docxFile(event.target.files));
              event.target.value = "";
            }}
          />
        </div>
      </PortalThemeContext>
    </DocsContext>
  );
}
