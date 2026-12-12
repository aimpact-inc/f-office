import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { shownName, typedName } from "../src/doc-name.js";
import type { DocsAppProps } from "../src/docs-app.js";
import { Keeper } from "../src/keep.js";
import { MemorySlots, must } from "./fake.js";
import { files, leavePage, shown } from "./page-mount.js";

afterEach(leavePage);

/** Mounts the app with a keeper of its own, and opens `report.docx` in it. */
async function opened(props: Partial<DocsAppProps> = {}) {
  const slots = new MemorySlots();
  const page = shown(new Keeper(Promise.resolve(slots), { delay: 0 }), props);
  fireEvent.change(page.picker(), { target: { files: files("report.docx") } });
  await screen.findByRole("heading", { name: "report" });
  // The viewer opens the bytes after the title shows, once the review state is in step.
  await waitFor(() => {
    expect(page.open).toHaveBeenCalledTimes(1);
  });
  return { ...page, slots };
}

/** The text field of the rename. */
const field = () =>
  screen.getByRole<HTMLInputElement>("textbox", { name: "Rename" });

describe("the name of the open doc", () => {
  it("shows without .docx, and keeps the extension of what the user types", () => {
    expect(shownName("report.docx")).toBe("report");
    expect(shownName("Report.DOCX")).toBe("Report");
    expect(shownName(".docx")).toBe(".docx");
    expect(shownName("Plan")).toBe("Plan");
    expect(typedName("  Plan  ", "report.docx")).toBe("Plan.docx");
    expect(typedName("Plan.DOCX", "report.docx")).toBe("Plan.DOCX");
    expect(typedName("Plan", "Draft")).toBe("Plan");
    expect(typedName("   ", "report.docx")).toBeNull();
  });

  it("turns into a text field with the name selected on a click, and Enter keeps the new name without opening the doc again", async () => {
    const { user, open, slots } = await opened();
    expect(open).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "report" }));
    const input = field();
    expect(document.activeElement).toBe(input);
    expect([input.value, input.selectionStart, input.selectionEnd]).toEqual([
      "report",
      0,
      6,
    ]);
    // The field is as wide as its text: its own width of one character adds nothing.
    expect(input.size).toBe(1);
    await user.keyboard("Plan{Enter}");
    expect(screen.getByRole("heading", { name: "Plan" })).toBeDefined();
    // Enter goes back to the document, as in Word and Google Docs.
    expect(document.activeElement?.localName).toBe("f-office-docs");
    expect(document.title).toBe("Plan.docx — F-Office Docs");
    expect(open).toHaveBeenCalledTimes(1);
    // A reload opens the kept copy under the new name.
    await waitFor(async () => {
      const kept = await new Keeper(Promise.resolve(slots)).load();
      expect(kept?.name).toBe("Plan.docx");
    });
  });

  it("keeps the old name on Escape and on an empty field, and the new one on a click elsewhere", async () => {
    const { user } = await opened();
    await user.click(screen.getByRole("button", { name: "report" }));
    await user.keyboard("Other{Escape}");
    expect(screen.getByRole("heading", { name: "report" })).toBeDefined();
    expect(document.activeElement?.localName).toBe("f-office-docs");
    await user.click(screen.getByRole("button", { name: "report" }));
    await user.keyboard("{Backspace}{Enter}");
    expect(screen.getByRole("heading", { name: "report" })).toBeDefined();
    await user.click(screen.getByRole("button", { name: "report" }));
    await user.keyboard("Draft");
    await user.click(document.body);
    expect(screen.getByRole("heading", { name: "Draft" })).toBeDefined();
  });

  it("turns into the text field through File > Rename", async () => {
    const { menu } = await opened();
    await menu("File", "Rename");
    await waitFor(() => {
      expect(document.activeElement).toBe(field());
    });
    expect(field().value).toBe("report");
  });

  it("tells onRename the new file name, and takes the old name back with the reason when it fails", async () => {
    const onRename = vi
      .fn<(name: string) => Promise<void>>()
      .mockResolvedValueOnce(undefined)
      .mockRejectedValueOnce(new Error("The server is offline."));
    const { user } = await opened({ rename: { onRename } });
    await user.click(screen.getByRole("button", { name: "report" }));
    await user.keyboard("Plan{Enter}");
    expect(onRename).toHaveBeenLastCalledWith("Plan.docx");
    await user.click(screen.getByRole("button", { name: "Plan" }));
    await user.keyboard("Final{Enter}");
    expect(onRename).toHaveBeenLastCalledWith("Final.docx");
    expect(
      await screen.findByRole("heading", {
        name: "The new name was not saved",
      }),
    ).toBeDefined();
    expect(
      screen.getByText(
        "The server is offline. The document keeps its old name.",
      ),
    ).toBeDefined();
    // The dialog hides the page from the accessibility tree; the tab shows the name back.
    expect(document.title).toBe("Plan.docx — F-Office Docs");
  });

  it("is plain text, and File has no Rename, where the rename is off", async () => {
    const { user } = await opened({ rename: false });
    expect(screen.queryByRole("button", { name: "report" })).toBeNull();
    await user.click(screen.getByRole("menuitem", { name: "File" }));
    await screen.findByRole("menuitem", { name: "Open…" });
    expect(screen.queryByRole("menuitem", { name: "Rename" })).toBeNull();
    expect(must(screen.getByRole("heading", { name: "report" }))).toBeDefined();
  });
});
