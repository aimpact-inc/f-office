import { useCallback, useEffect, useRef, useState } from "react";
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
 * The open doc: the kept file, and its doc key, which tells it apart from other docs. A file that
 * opens under the open doc's name, such as a new version that a host loads, keeps the key, and so
 * does a new name; the state that belongs to one doc, such as a dismissed banner, keys on it.
 */
export type OpenFile = Kept & { readonly docKey: number };

export type UseDocsPersistenceResult = {
  file: OpenFile | null;
  note: string | null;
  setNote: (note: string | null) => void;
  generation: number;
  openFile: (picked: File | undefined) => void;
  /** Opens `file` as a new document of its own, such as a new blank document, also when it has
   * the open doc's name. */
  openNew: (file: File) => void;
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
  const [generation, setGeneration] = useState(0);
  const docKeys = useRef(0);
  const latest = useRef<OpenFile | null>(null);
  useEffect(() => {
    latest.current = file;
  }, [file]);

  // A file that opens under the name of the tab's doc is a new version of it, such as one that a
  // host loads after an edit or the same address after a reload, unless it opens as a new
  // document: the keeper keeps it in place of the doc's earlier version, and the viewer keeps the
  // doc's key. Any other file is a document of its own, which the keeper keeps beside the others.
  const take = useCallback(
    ({ name, bytes }: urlFile.FetchedFile, asNew = false) => {
      const current = latest.current;
      const version = !asNew && current?.name === name;
      const opened: OpenFile = {
        name,
        bytes,
        view: null,
        docKey: version ? current.docKey : ++docKeys.current,
      };
      latest.current = opened;
      setFile(opened);
      setNote(null);
      if (keeper) {
        const kept = asNew
          ? keeper.keep(name, bytes)
          : keeper.keepVersion(name, bytes);
        void kept.then((result) => {
          setNote(KEEP_NOTES[result]);
        });
      }
    },
    [keeper],
  );

  urlFile.useAskedFile(readAsked, take, onProblem);

  useEffect(() => {
    if (!initialFile) return;
    let active = true;
    void initialFile.arrayBuffer().then((bytes) => {
      if (active) {
        take({ name: initialFile.name, bytes });
      }
    });
    return () => {
      active = false;
    };
  }, [initialFile, take]);

  useEffect(() => {
    if (!keeper) return;
    void keeper.load().then((kept) => {
      if (kept && readAsked()?.kind !== "address" && !initialFile) {
        const docKey = ++docKeys.current;
        const restored = {
          name: kept.name,
          bytes: kept.bytes,
          view: kept.view,
          docKey,
        };
        setFile((opened) => opened ?? restored);
        setNote((before) => before ?? KEEP_NOTES.kept);
      }
    });
    const flush = () => void keeper.flush();
    window.addEventListener("pagehide", flush);
    return () => {
      window.removeEventListener("pagehide", flush);
    };
  }, [keeper, readAsked, initialFile]);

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
        take({ name: picked.name, bytes });
      });
    },
    [readUrlParams, take],
  );

  const openNew = useCallback(
    (made: File) => {
      ++openFileSeqRef.current;
      void made.arrayBuffer().then((bytes) => {
        if (readUrlParams) {
          urlFile.dropFileParameter();
        }
        take({ name: made.name, bytes }, true);
      });
    },
    [readUrlParams, take],
  );

  const replaceBytes = useCallback(
    (bytes: ArrayBuffer) => {
      const current = latest.current;
      if (!current) {
        return;
      }
      const replaced = { ...current, bytes };
      latest.current = replaced;
      setFile(replaced);
      if (keeper) {
        void keeper.keepVersion(current.name, bytes).then((result) => {
          setNote(KEEP_NOTES[result]);
        });
      }
    },
    [keeper],
  );

  const rename = useCallback(
    (name: string) => {
      const before = latest.current;
      if (!before || before.name === name) {
        return null;
      }
      const named = (from: string, to: string) => {
        setFile((current) =>
          current?.docKey === before.docKey && current.name === from
            ? { ...current, name: to }
            : current,
        );
        void keeper?.rename(to);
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
    if (readUrlParams) {
      urlFile.dropFileParameter();
    }
    void keeper?.close();
    latest.current = null;
    setFile(null);
    setNote(null);
    setGeneration((count) => count + 1);
  }, [keeper, readUrlParams]);

  return {
    file,
    note,
    setNote,
    generation,
    openFile,
    openNew,
    replaceBytes,
    rename,
    closeFile,
  };
}
