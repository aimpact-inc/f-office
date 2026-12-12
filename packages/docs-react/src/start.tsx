import { FilePlusIcon, FileUpIcon } from "lucide-react";
import { DocsWordmark } from "./dialogs.js";
import { useDocs } from "./docs-provider.js";

/**
 * Empty start view shown when no document is open: Blank document, which runs the command New
 * as File > New does, and a drop zone with the file picker.
 */
export function DocsStart() {
  const { calls } = useDocs();
  return (
    <div className="flex h-full flex-col items-center justify-center gap-10 overflow-auto p-6">
      <DocsWordmark className="h-10 w-auto sm:h-14" />
      <div className="flex w-full max-w-xl flex-col gap-4">
        <button
          type="button"
          className="flex items-center justify-center gap-3 rounded-2xl border border-border px-6 py-4 text-lg font-medium hover:border-primary focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
          onClick={() => {
            calls.run("new");
          }}
        >
          <FilePlusIcon className="size-6 text-primary" aria-hidden="true" />
          Blank document
        </button>
        <button
          type="button"
          className="flex w-full flex-col items-center gap-3 rounded-2xl border-2 border-dashed border-border bg-[var(--f-office-drop)] px-6 py-14 text-center hover:border-primary focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
          onClick={() => {
            calls.run("open");
          }}
        >
          <FileUpIcon className="size-10 text-primary" aria-hidden="true" />
          <span className="text-lg font-medium">
            Open a DOCX file or drop it here
          </span>
          <span className="text-sm text-muted-foreground">
            The file stays in this browser.
          </span>
        </button>
      </div>
    </div>
  );
}
