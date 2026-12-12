import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FOfficeDocsElement } from "@f-office/docs";
import type { NewDocumentCall } from "../src/docs-provider.js";
import { Keeper } from "../src/keep.js";
import { MemorySlots, MemoryTab } from "./fake.js";
import { files, leavePage, shown } from "./page-mount.js";

afterEach(leavePage);

/** The name of the start screen's button that runs New. */
const BLANK = "Blank document";

/** A keeper of its own slots in a tab of its own, which keeps views at once. */
function ownKeeper() {
  const slots = new MemorySlots();
  return {
    slots,
    keeper: new Keeper(Promise.resolve(slots), {
      delay: 0,
      tab: new MemoryTab(),
    }),
  };
}

/** Makes the viewer's `newDocument` answer with the bytes of `blank NAME`. */
function blankDocuments() {
  return vi
    .spyOn(FOfficeDocsElement.prototype, "newDocument")
    .mockImplementation((name: string) =>
      Promise.resolve(new TextEncoder().encode(`blank ${name}`).buffer),
    );
}

describe("New", () => {
  it("opens a blank document from the start screen and from File > New, named as Word names them, and keeps each document", async () => {
    const made = blankDocuments();
    const { keeper } = ownKeeper();
    const { open, user, menu, picker } = shown(keeper);
    await user.click(await screen.findByRole("button", { name: BLANK }));
    await waitFor(() => {
      expect(open).toHaveBeenLastCalledWith(
        expect.anything(),
        "Document1.docx",
      );
    });
    expect(made).toHaveBeenCalledWith("Document1.docx");
    fireEvent.change(picker(), { target: { files: files("report.docx") } });
    await screen.findByRole("heading", { name: "report" });
    await menu("File", "New");
    await waitFor(() => {
      expect(open).toHaveBeenLastCalledWith(
        expect.anything(),
        "Document2.docx",
      );
    });
    await waitFor(async () => {
      expect((await keeper.recent()).map((kept) => kept.name)).toEqual([
        "Document2.docx",
        "report.docx",
        "Document1.docx",
      ]);
    });
    const shownNow = await keeper.load();
    expect(shownNow && new TextDecoder().decode(shownNow.bytes)).toBe(
      "blank Document2.docx",
    );
  });

  it("runs the page's own New where the page gives one, which can make the document here, and File > New has no key", async () => {
    const made = blankDocuments();
    const calls: NewDocumentCall[] = [];
    const elsewhere = vi.fn();
    const newDocument = (call: NewDocumentCall) => {
      calls.push(call);
      if (call.documentOpen) {
        elsewhere();
      } else {
        call.makeHere();
      }
    };
    const { open, user, menu } = shown(ownKeeper().keeper, { newDocument });
    await user.click(await screen.findByRole("button", { name: BLANK }));
    await screen.findByRole("heading", { name: "Document1" });
    expect(open).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("menuitem", { name: "File" }));
    const item = await screen.findByRole("menuitem", { name: "New" });
    expect(item.textContent).toBe("New");
    await user.keyboard("{Escape}");
    await menu("File", "New");
    expect(calls.map((call) => call.documentOpen)).toEqual([false, true]);
    expect(elsewhere).toHaveBeenCalledTimes(1);
    expect(made).toHaveBeenCalledTimes(1);
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("tells the user when the new document cannot be made, and opens nothing", async () => {
    vi.spyOn(FOfficeDocsElement.prototype, "newDocument").mockRejectedValue(
      new Error("the engine made no document"),
    );
    const { user, open } = shown(ownKeeper().keeper);
    await user.click(await screen.findByRole("button", { name: BLANK }));
    expect(
      await screen.findByText("The new document could not be made"),
    ).toBeDefined();
    expect(screen.getByText(/the engine made no document/)).toBeDefined();
    expect(open).not.toHaveBeenCalled();
  });
});
