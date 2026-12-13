import type { DocsDownload } from "@f-office/docs";
import { useCallback, useEffect, useRef, useState } from "react";
import { answerBytes, readableCopy, reasonOf, stopped } from "./download.js";
import { KEEP_NOTES, type Keeper, type Kept } from "./keep.js";
import * as urlFile from "./url-file.js";

export type UseDocsPersistenceOptions = {
  keeper: Keeper | null;
  readUrlParams: boolean;
  initialFile?: File;
  initialUrl?: string;
  onProblem: (why: string) => void;
};

/**
 * The open doc: its name, its bytes or its download, its last view, and its doc key, which tells
 * it apart from other docs. A file that opens under the open doc's name, such as a new version
 * that a host loads, keeps the key, and so does a new name; the state that belongs to one doc,
 * such as a dismissed banner, keys on it.
 */
export type OpenFile = {
  readonly name: string;
  /** The doc's bytes, or null while its download runs. */
  readonly bytes: ArrayBuffer | null;
  /**
   * The doc's download while it runs, or null. Nobody reads it itself: the viewer and the
   * provider each read a copy of it ({@link readableCopy}).
   */
  readonly download: DocsDownload | null;
  readonly view: Kept["view"];
  readonly docKey: number;
  /**
   * The version of the doc's content, which a new file or a new version that a host loads
   * changes, and the end of its download does not: the viewer opens the doc again when it
   * changes.
   */
  readonly version: number;
};

/** The bytes of a file that comes now, or the download of one whose bytes come later. */
type Content =
  { readonly bytes: ArrayBuffer } | { readonly download: DocsDownload };

export type UseDocsPersistenceResult = {
  file: OpenFile | null;
  note: string | null;
  setNote: (note: string | null) => void;
  openFile: (picked: File | undefined) => void;
  /**
   * Opens the doc that `download` brings, under the name `name`, at once: the viewer counts its
   * bytes in its progress as they come, and the keeper keeps the doc when its download ends. A
   * download that fails closes the doc and tells why.
   */
  openDownload: (name: string, download: DocsDownload) => void;
  /** Opens `file` as a new document of its own, such as a new blank document, also when it has
   * the open doc's name. */
  openNew: (file: File) => void;
  /** Reserves the current open sequence before async document creation; returns whether this
   * request is still the latest open/close/replace action. */
  reserveOpen: () => () => boolean;
  replaceBytes: (bytes: ArrayBuffer) => void;
  /**
   * Gives the open doc the file name `name`, and keeps its bytes, its view and its doc key.
   * Returns a call that gives the old name back while the doc still has `name`, or `null` when
   * no doc is open or it has that name already.
   */
  rename: (name: string) => (() => void) | null;
  closeFile: () => void;
};

/** The file that `initialUrl` or the address's `?file=` asks for. */
function askedOf(
  initialUrl: string | undefined,
  readUrlParams: boolean,
): urlFile.AskedFile | null {
  if (initialUrl) {
    return urlFile.askedFile(
      `?${urlFile.FILE_PARAMETER}=${encodeURIComponent(initialUrl)}`,
      window.location.href,
    );
  }
  return readUrlParams
    ? urlFile.askedFile(window.location.search, window.location.href)
    : null;
}

/** Owns the active document file, URL `?file=` loading, initialFile, and OPFS persistence. */
export function useDocsPersistence({
  keeper,
  readUrlParams,
  initialFile,
  initialUrl,
  onProblem,
}: UseDocsPersistenceOptions): UseDocsPersistenceResult {
  const openFileSeqRef = useRef(0);
  // The asked file is read once, after the first render: the address is the browser's, and the
  // first render must give the same HTML as a render on a server.
  const [readAsked] = useState(() => {
    let read: { readonly asked: urlFile.AskedFile | null } | undefined;
    return (): urlFile.AskedFile | null => {
      read ??= { asked: askedOf(initialUrl, readUrlParams) };
      return read.asked;
    };
  });
  const [file, setFile] = useState<OpenFile | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const docKeys = useRef(0);
  const versions = useRef(0);
  const latest = useRef<OpenFile | null>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => {
    latest.current = file;
  }, [file]);

  /** Makes `opened` the open doc, now and for the calls of this render. */
  const show = useCallback((opened: OpenFile | null) => {
    latest.current = opened;
    setFile(opened);
  }, []);

  /** Keeps the doc's `bytes`, as a version of the tab's doc unless `asNew` says otherwise. */
  const keepBytes = useCallback(
    (name: string, bytes: ArrayBuffer, asNew: boolean) => {
      if (!keeper) return;
      const kept = asNew
        ? keeper.keep(name, bytes)
        : keeper.keepVersion(name, bytes);
      void kept.then((result) => {
        setNote(KEEP_NOTES[result]);
      });
    },
    [keeper],
  );

  // A file that opens under the name of the tab's doc is a new version of it, such as one that a
  // host loads after an edit or the same address after a reload, unless it opens as a new
  // document: the keeper keeps it in place of the doc's earlier version, and the viewer keeps the
  // doc's key. Any other file is a document of its own, which the keeper keeps beside the others.
  // A download's bytes come to the doc, and to the keeper, when it ends, and the viewer, which
  // reads its own copy, does not open the doc again then.
  const take = useCallback(
    (name: string, content: Content, asNew = false) => {
      const current = latest.current;
      const version = !asNew && current?.name === name;
      const opened: OpenFile = {
        name,
        bytes: "bytes" in content ? content.bytes : null,
        download: "download" in content ? content.download : null,
        view: null,
        docKey: version ? current.docKey : ++docKeys.current,
        version: ++versions.current,
      };
      show(opened);
      setNote(null);
      if (opened.bytes) {
        keepBytes(name, opened.bytes, asNew);
        return;
      }
      if (!opened.download) return;
      const came = (now: OpenFile | null): now is OpenFile =>
        now?.version === opened.version;
      void readableCopy(opened.download)
        .response.then((answer) => answerBytes(answer, name))
        .then(
          (bytes) => {
            const now = latest.current;
            if (!came(now)) return;
            show({ ...now, bytes, download: null });
            keepBytes(now.name, bytes, asNew);
          },
          (error: unknown) => {
            if (!mounted.current || !came(latest.current)) return;
            void keeper?.close();
            show(null);
            if (!stopped(error)) {
              onProblem(reasonOf(error));
            }
          },
        );
    },
    [keepBytes, keeper, onProblem, show],
  );

  const openDownload = useCallback(
    (name: string, download: DocsDownload) => {
      ++openFileSeqRef.current;
      take(name, { download });
    },
    [take],
  );

  urlFile.useAskedFile(readAsked, openDownload, onProblem);

  useEffect(() => {
    if (!initialFile) return;
    let active = true;
    void initialFile.arrayBuffer().then((bytes) => {
      if (active) {
        take(initialFile.name, { bytes });
      }
    });
    return () => {
      active = false;
    };
  }, [initialFile, take]);

  useEffect(() => {
    if (!keeper) return;
    let active = true;
    const loadSeq = openFileSeqRef.current;
    void keeper.load().then((kept) => {
      if (
        !active ||
        !kept ||
        openFileSeqRef.current !== loadSeq ||
        latest.current !== null ||
        readAsked()?.kind === "address" ||
        initialFile
      ) {
        return;
      }
      const restored: OpenFile = {
        name: kept.name,
        bytes: kept.bytes,
        download: null,
        view: kept.view,
        docKey: ++docKeys.current,
        version: ++versions.current,
      };
      show(restored);
      setNote((before) => before ?? KEEP_NOTES.kept);
    });
    const flush = () => void keeper.flush();
    window.addEventListener("pagehide", flush);
    return () => {
      active = false;
      window.removeEventListener("pagehide", flush);
    };
  }, [keeper, readAsked, initialFile, show]);

  const openFile = useCallback(
    (picked: File | undefined) => {
      if (!picked) {
        return;
      }
      const seq = ++openFileSeqRef.current;
      void picked.arrayBuffer().then((bytes) => {
        if (seq !== openFileSeqRef.current) {
          return;
        }
        if (readUrlParams) {
          urlFile.dropFileParameter();
        }
        take(picked.name, { bytes });
      });
    },
    [readUrlParams, take],
  );

  const openNew = useCallback(
    (made: File) => {
      const seq = ++openFileSeqRef.current;
      void made.arrayBuffer().then((bytes) => {
        if (seq !== openFileSeqRef.current) {
          return;
        }
        if (readUrlParams) {
          urlFile.dropFileParameter();
        }
        take(made.name, { bytes }, true);
      });
    },
    [readUrlParams, take],
  );

  const reserveOpen = useCallback(() => {
    const seq = ++openFileSeqRef.current;
    return () => seq === openFileSeqRef.current;
  }, []);

  const replaceBytes = useCallback(
    (bytes: ArrayBuffer) => {
      const current = latest.current;
      if (!current) {
        return;
      }
      ++openFileSeqRef.current;
      show({
        ...current,
        bytes,
        download: null,
        version: ++versions.current,
      });
      keepBytes(current.name, bytes, false);
    },
    [keepBytes, show],
  );

  const rename = useCallback(
    (name: string) => {
      const before = latest.current;
      if (!before || before.name === name) {
        return null;
      }
      const named = (from: string, to: string) => {
        const cur = latest.current;
        if (cur?.docKey === before.docKey && cur.name === from) {
          latest.current = { ...cur, name: to };
        }
        setFile((current) =>
          current?.docKey === before.docKey && current.name === from
            ? { ...current, name: to }
            : current,
        );
        // Only rename in Keeper once this doc's bytes have been kept; mid-download renames are
        // persisted under the new name when the download finishes.
        if (cur?.docKey === before.docKey && cur.bytes !== null) {
          void keeper?.rename(to);
        }
      };
      named(before.name, name);
      return () => {
        const now = latest.current;
        if (now?.docKey === before.docKey && now.name === name) {
          named(name, before.name);
        }
      };
    },
    [keeper],
  );

  const closeFile = useCallback(() => {
    ++openFileSeqRef.current;
    if (readUrlParams) {
      urlFile.dropFileParameter();
    }
    void keeper?.close();
    latest.current = null;
    setFile(null);
    setNote(null);
  }, [keeper, readUrlParams]);

  return {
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
  };
}
