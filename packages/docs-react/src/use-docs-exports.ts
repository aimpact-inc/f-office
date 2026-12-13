import { useCallback, useRef, type RefObject } from "react";
import type { FOfficeDocsElement } from "@f-office/docs";
import type { OpenFile } from "./use-docs-persistence.js";

/** The media type of a Word document. */
export const DOCX_TYPE =
  "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

export type ExportFormat = "docx" | "pdf" | "text" | "markdown";

function downloadBlob(blob: Blob, name: string): void {
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  link.click();
  URL.revokeObjectURL(url);
}

function exportFilename(sourceName: string, extension: string): string {
  return `${sourceName.replace(/\.docx$/i, "")}.${extension}`;
}

export type UseDocsExportsOptions = {
  elementRef: RefObject<FOfficeDocsElement | null>;
  file: OpenFile | null;
  onError: (why: string) => void;
};

/** Handles DOCX/PDF/TXT/Markdown downloads with per-format in-flight deduplication. */
export function useDocsExports({
  elementRef,
  file,
  onError,
}: UseDocsExportsOptions): (format: ExportFormat) => void {
  const inFlightRef = useRef<Set<ExportFormat>>(new Set());

  return useCallback(
    (format: ExportFormat) => {
      if (!file) {
        return;
      }
      if (format === "docx") {
        // A doc whose download still runs has no bytes to save yet.
        if (file.bytes) {
          downloadBlob(new Blob([file.bytes], { type: DOCX_TYPE }), file.name);
        }
        return;
      }
      const element = elementRef.current;
      if (!element || inFlightRef.current.has(format)) {
        return;
      }
      let work: Promise<Blob>;
      let extension: string;
      if (format === "pdf") {
        work = element.exportPdf();
        extension = "pdf";
      } else if (format === "text") {
        work = element.exportText();
        extension = "txt";
      } else {
        work = element.exportMarkdown();
        extension = "md";
      }
      inFlightRef.current.add(format);
      void work
        .then(
          (blob) => {
            downloadBlob(blob, exportFilename(file.name, extension));
          },
          (err: unknown) => {
            onError(err instanceof Error ? err.message : String(err));
          },
        )
        .finally(() => {
          inFlightRef.current.delete(format);
        });
    },
    [elementRef, file, onError],
  );
}
