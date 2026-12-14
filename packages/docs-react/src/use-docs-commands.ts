import { useCallback, type RefObject } from "react";
import type { FOfficeDocsElement } from "@f-office/docs";
import { available, printTarget, type CommandId } from "@f-office/docs/chrome";
import type { ShownDialog } from "./chrome.js";
import { useCommandKeys } from "./page-keys.js";
import type { ExportFormat } from "./use-docs-exports.js";

export type UseDocsCommandsOptions = {
  elementRef: RefObject<FOfficeDocsElement | null>;
  pickerRef: RefObject<HTMLInputElement | null>;
  hasFile: boolean;
  hasSelection: boolean;
  exportDocument: (format: ExportFormat) => void;
  /** Makes and opens a new document. */
  newDocument: () => void;
  closeFile: () => void;
  setDialog: (dialog: ShownDialog | null) => void;
  /** Turns the title's name into a text field, where the rename is on. */
  startRename: () => void;
  /** Whether to attach global window keyboard shortcuts (default `true`). */
  shortcuts?: boolean;
};

/** Command dispatcher and keyboard shortcut binding for `<DocsProvider>`. */
export function useDocsCommands({
  elementRef,
  pickerRef,
  hasFile,
  hasSelection,
  exportDocument,
  newDocument,
  closeFile,
  setDialog,
  startRename,
  shortcuts = true,
}: UseDocsCommandsOptions): (id: CommandId) => void {
  const run = useCallback(
    (id: CommandId) => {
      const element = elementRef.current;
      switch (id) {
        case "new":
          newDocument();
          return;
        case "open":
          pickerRef.current?.click();
          return;
        case "rename":
          startRename();
          return;
        case "print":
          if (element) {
            const targetPrint = printTarget();
            element.pdf().then(targetPrint.print, targetPrint.cancel);
          }
          return;
        case "download":
        case "export-docx":
          exportDocument("docx");
          return;
        case "export-pdf":
          exportDocument("pdf");
          return;
        case "export-text":
          exportDocument("text");
          return;
        case "export-markdown":
          exportDocument("markdown");
          return;
        case "close":
          closeFile();
          return;
        case "copy":
          element?.copyText(null);
          return;
        case "select-all":
          element?.selectAll();
          return;
        case "find":
          element?.find();
          return;
        case "zoom-in":
          element?.zoomStep(true);
          return;
        case "zoom-out":
          element?.zoomStep(false);
          return;
        case "actual-size":
          element?.setZoom("fixed", 1);
          return;
        case "advanced":
          setDialog("advanced");
          return;
        case "shortcuts":
          setDialog("shortcuts");
          return;
        case "about":
          setDialog("about");
          return;
        default:
          return;
      }
    },
    [
      elementRef,
      pickerRef,
      exportDocument,
      newDocument,
      closeFile,
      setDialog,
      startRename,
    ],
  );

  const takes = (id: CommandId) => available(id, hasFile, hasSelection);
  useCommandKeys({ takes, run }, elementRef, shortcuts);

  return run;
}
