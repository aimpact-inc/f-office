import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FOfficeDocsElement } from "@f-office/docs";
import {
  docxFile,
  INSTALLED_FONTS_NEED_HTTPS,
  NO_INSTALLED_FONTS,
  urlTarget,
  type MenuRequest,
  type View,
} from "@f-office/docs/chrome";
import { zoomOptions } from "../src/chrome.js";
import { DocsCanvas } from "../src/docs-canvas.js";
import { DocsProvider } from "../src/docs-provider.js";
import { DocsPageControls } from "../src/header.js";
import { KEEP_NOTES, Keeper } from "../src/keep.js";
import { MemorySlots, must } from "./fake.js";
import { files, leavePage, shown } from "./page-mount.js";

const START = "Open a DOCX file or drop it here";

afterEach(leavePage);

describe("DocsApp", () => {
  it("parses URL target, picks first DOCX file, and builds zoom options", () => {
    expect(urlTarget("?target=word-mac")).toBe("word-mac");
    expect(urlTarget("?target=other")).toBe("word-win");
    expect(urlTarget("")).toBe("word-win");
    expect(docxFile(files("a.txt", "B.DOCX", "c.docx"))?.name).toBe("B.DOCX");
    expect(docxFile(null)).toBeUndefined();
    expect(zoomOptions([1, 2], "fixed:1.5").map((o) => o.label)).toEqual([
      "Fit width",
      "Fit page",
      "100%",
      "200%",
      "150%",
    ]);
    expect(zoomOptions([1], "fit-page")).toHaveLength(3);
  });

  it("opens dropped or picked files, tracks advanced target, and cleans up worker on unmount", async () => {
    const { container, unmount, worker, open, viewer, picker, menu } = shown();
    expect(screen.getByText(START)).toBeDefined();
    expect(screen.getAllByAltText("F-Office")).toHaveLength(2);
    expect(document.title).toBe("F-Office Docs");
    expect(viewer().getAttribute("chrome")).toBe("none");
    expect(viewer().getAttribute("outline-button")).toBe("true");
    expect(viewer().target).toBe("word-win");
    const pick = vi
      .spyOn(picker(), "click")
      .mockImplementation(() => undefined);
    fireEvent.click(screen.getByText(START));
    fireEvent.click(screen.getByRole("button", { name: "Open a DOCX file" }));
    expect(pick).toHaveBeenCalledTimes(2);
    await menu("Tools", "Advanced settings…");
    expect(
      screen.getByText(
        "Target: which Word the layout copies. Not ready yet: this setting exists only for testing.",
      ),
    ).toBeDefined();
    fireEvent.change(screen.getByRole("combobox", { name: "Target" }), {
      target: { value: "word-web" },
    });
    expect(window.location.search).toBe("?target=word-web");
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
    const page = must(container.firstElementChild);
    fireEvent.dragOver(page);
    expect(screen.getByText("Drop the file to open it")).toBeDefined();
    fireEvent.dragLeave(page);
    fireEvent.drop(page, { dataTransfer: { files: files("notes.txt") } });
    fireEvent.drop(page, { dataTransfer: { files: files("report.docx") } });
    await waitFor(() => {
      expect(open).toHaveBeenCalledWith(expect.anything(), "report.docx");
    });
    expect(viewer().target).toBe("word-web");
    expect(document.title).toBe("report.docx — F-Office Docs");
    expect(screen.getByRole("heading", { name: "report" })).toBeDefined();
    expect(screen.queryByText(START)).toBeNull();
    fireEvent.change(picker(), { target: { files: files("other.docx") } });
    await waitFor(() => {
      expect(open).toHaveBeenLastCalledWith(expect.anything(), "other.docx");
    });
    fireEvent.change(picker(), { target: { files: files("none.txt") } });
    unmount();
    expect(worker.sent).toEqual(["init", "terminate"]);
  });

  it("syncs page, zoom, and outline between element events, header, and View menu", async () => {
    const { viewer, menu, user, open } = shown();
    const setZoom = vi.spyOn(FOfficeDocsElement.prototype, "setZoom");
    const goToPage = vi
      .spyOn(FOfficeDocsElement.prototype, "goToPage")
      .mockImplementation(() => undefined);
    const zoomStep = vi.spyOn(FOfficeDocsElement.prototype, "zoomStep");
    const outline = vi.spyOn(
      FOfficeDocsElement.prototype,
      "outlineOpen",
      "set",
    );
    const focus = vi.spyOn(FOfficeDocsElement.prototype, "focus");
    fireEvent.drop(viewer(), {
      dataTransfer: { files: files("report.docx") },
    });
    await waitFor(() => {
      expect(open).toHaveBeenCalled();
    });
    await waitFor(() => {
      expect(setZoom).toHaveBeenCalledWith("fit-width");
    });
    const tell = (kind: string, detail: unknown) => {
      viewer().dispatchEvent(new CustomEvent(kind, { detail }));
    };
    tell("progress", {
      stage: "layout",
      loaded: 10,
      total: 40,
      fraction: 0.25,
      pagesReady: 1,
      complete: false,
    });
    tell("open", {
      pageCount: 1,
      zoomSteps: [0.5, 1, 2],
      headings: 1,
      complete: false,
    });
    expect(await screen.findByRole("progressbar")).toBeDefined();
    expect(screen.queryByRole("combobox", { name: "Zoom" })).toBeNull();
    expect(screen.queryByTestId("page-hud")).toBeNull();
    expect(screen.queryByTestId("zoom-hud")).toBeNull();
    tell("pageschange", { pageCount: 5, headings: 2, complete: true });
    await waitFor(() => {
      expect(screen.queryByRole("progressbar")).toBeNull();
    });
    tell("pagechange", { page: 2 });
    tell("viewchange", { zoom: "fixed", factor: 2, place: null });
    await user.click(screen.getByRole("button", { name: "Show outline" }));
    expect(outline).toHaveBeenCalledWith(true);
    tell("outlinechange", { open: true });
    const pageHud = await screen.findByTestId("page-hud");
    expect(pageHud.textContent).toContain("Page 3");
    expect(pageHud.textContent).toContain("of 5");
    await user.click(
      screen.getByRole("button", {
        name: "Page 3 of 5. Click to enter a page number",
      }),
    );
    const pageInput = screen.getByRole("textbox", { name: "Go to page" });
    await user.clear(pageInput);
    await user.type(pageInput, "4{Enter}");
    expect(goToPage).toHaveBeenLastCalledWith(3);
    expect(screen.queryByRole("button", { name: "Show outline" })).toBeNull();
    const zoomHud = await screen.findByTestId("zoom-hud");
    expect(zoomHud.textContent).toContain("200%");
    await user.click(
      screen.getByRole("button", {
        name: "Zoom 200%. Click to enter a zoom level",
      }),
    );
    await user.click(screen.getByRole("button", { name: "150%" }));
    expect(setZoom).toHaveBeenLastCalledWith("fixed", 1.5);
    await user.click(screen.getByRole("menuitem", { name: "View" }));
    await user.click(
      await screen.findByRole("menuitemcheckbox", { name: "Outline" }),
    );
    expect(outline).toHaveBeenCalledWith(false);
    await waitFor(() => {
      expect(focus).toHaveBeenCalled();
    });
    const zoomMenu = async (item: string, role = "menuitem") => {
      await user.click(screen.getByRole("menuitem", { name: "View" }));
      await user.click(await screen.findByRole("menuitem", { name: "Zoom" }));
      fireEvent.click(await screen.findByRole(role, { name: item }));
    };
    await zoomMenu("Zoom in");
    await waitFor(() => {
      expect(zoomStep).toHaveBeenCalledWith(true);
    });
    await zoomMenu("Zoom out");
    await waitFor(() => {
      expect(zoomStep).toHaveBeenLastCalledWith(false);
    });
    await zoomMenu("50%", "menuitemradio");
    await waitFor(() => {
      expect(setZoom).toHaveBeenLastCalledWith("fixed", 0.5);
    });
    await menu("File", "Open…");
  });

  it("still supports optional DocsPageControls when mounted explicitly", async () => {
    const open = vi
      .spyOn(FOfficeDocsElement.prototype, "open")
      .mockResolvedValue(1);
    const setZoom = vi.spyOn(FOfficeDocsElement.prototype, "setZoom");
    render(
      <DocsProvider keeper={null} readUrlParams={false}>
        <DocsPageControls className="custom-controls" />
        <DocsCanvas />
      </DocsProvider>,
    );
    expect(screen.queryByRole("combobox", { name: "Zoom" })).toBeNull();
    const viewer = must(
      document.querySelector<FOfficeDocsElement>("f-office-docs"),
    );
    fireEvent.drop(viewer, { dataTransfer: { files: files("a.docx") } });
    await waitFor(() => {
      expect(open).toHaveBeenCalled();
    });
    viewer.dispatchEvent(
      new CustomEvent("open", {
        detail: {
          pageCount: 1,
          zoomSteps: [0.5, 1, 2],
          headings: 0,
          complete: false,
        },
      }),
    );
    expect(await screen.findByText("Page 1 of 1…")).toBeDefined();
    fireEvent.change(screen.getByRole("combobox", { name: "Zoom" }), {
      target: { value: "fit-page" },
    });
    expect(setZoom).toHaveBeenLastCalledWith("fit-page", 1);
  });

  it("opens the page context menu and runs link/copy/select-all actions", async () => {
    const { viewer, user } = shown();
    const follow = vi
      .spyOn(FOfficeDocsElement.prototype, "followLink")
      .mockImplementation(() => undefined);
    const copy = vi
      .spyOn(FOfficeDocsElement.prototype, "copyText")
      .mockImplementation(() => undefined);
    const selectAll = vi
      .spyOn(FOfficeDocsElement.prototype, "selectAll")
      .mockImplementation(() => undefined);
    const link = {
      target: { kind: "external", address: "https://example.com/" },
      tooltip: null,
    } as const;
    const ask = (detail: MenuRequest) => {
      const event = new CustomEvent("menu", { detail, cancelable: true });
      viewer().dispatchEvent(event);
      return event.defaultPrevented;
    };
    const item = (name: string) => screen.findByRole("menuitem", { name });
    expect(ask({ x: 40, y: 50, link, selected: false })).toBe(true);
    expect((await item("Copy")).getAttribute("aria-disabled")).toBe("true");
    expect((await item("Copy")).textContent).toBe("CopyCtrl+C");
    await user.click(await item("Open link"));
    await waitFor(() => {
      expect(follow).toHaveBeenCalledWith(link);
    });
    ask({ x: 40, y: 50, link, selected: true });
    await user.click(await item("Copy link"));
    await waitFor(() => {
      expect(copy).toHaveBeenCalledWith("https://example.com/");
    });
    const back = {
      target: { kind: "bookmark", name: "Part" },
      tooltip: null,
    } as const;
    ask({ x: 40, y: 50, link: back, selected: true });
    await item("Open link");
    expect(screen.queryByRole("menuitem", { name: "Copy link" })).toBeNull();
    await user.click(await item("Copy"));
    await waitFor(() => {
      expect(copy).toHaveBeenCalledWith(null);
    });
    ask({ x: 40, y: 50, link: null, selected: false });
    await user.click(await item("Select all"));
    await waitFor(() => {
      expect(selectAll).toHaveBeenCalled();
    });
    expect(screen.queryByRole("menuitem", { name: "Open link" })).toBeNull();
  });

  it("switches theme from button and View menu, persists it, and opens Help dialogs", async () => {
    const { menu, user } = shown();
    const root = document.documentElement;
    expect(root.dataset["theme"]).toBeUndefined();
    await user.click(screen.getByRole("button", { name: "Theme: System" }));
    await user.click(
      await screen.findByRole("menuitemradio", { name: "Light" }),
    );
    expect(root.dataset["theme"]).toBe("light");
    expect(window.localStorage.getItem("f-office-viewer:theme")).toBe("light");
    await user.click(screen.getByRole("button", { name: "Theme: Light" }));
    await user.click(
      await screen.findByRole("menuitemradio", { name: "Dark" }),
    );
    expect(root.dataset["theme"]).toBe("dark");
    await user.click(screen.getByRole("menuitem", { name: "View" }));
    await user.click(await screen.findByRole("menuitem", { name: "Theme" }));
    fireEvent.click(
      await screen.findByRole("menuitemradio", { name: "System" }),
    );
    await waitFor(() => {
      expect(root.dataset["theme"]).toBeUndefined();
    });
    await menu("Help", "Keyboard shortcuts");
    expect(await screen.findByText("Ctrl+F")).toBeDefined();
    expect(screen.getByText("Ctrl+O")).toBeDefined();
    expect(screen.getByText("Shift+F10, Menu")).toBeDefined();
    expect(screen.getByText("Open the page menu")).toBeDefined();
    await user.keyboard("{Escape}");
    await menu("Help", "About F-Office");
    expect(
      await screen.findByText(/draws the pages of DOCX files/),
    ).toBeDefined();
  });

  it("restores kept file and view, downloads it, and keeps it on Close", async () => {
    const show = vi
      .spyOn(FOfficeDocsElement.prototype, "showView")
      .mockImplementation(() => undefined);
    const view: View = {
      zoom: "fixed",
      factor: 2,
      place: { page: 4, x: 1, y: 2 },
    };
    const slots = new MemorySlots();
    const seed = new Keeper(Promise.resolve(slots), { delay: 0 });
    await seed.keep("kept.docx", new Uint8Array([7]).buffer);
    seed.keepView(view);
    await seed.flush();
    const keeper = new Keeper(Promise.resolve(slots), { delay: 0 });
    const { unmount, open, viewer, picker, user, menu } = shown(keeper);
    await waitFor(() => {
      expect(show).toHaveBeenCalledWith(view);
    });
    expect(open).toHaveBeenCalledWith(expect.anything(), "kept.docx");
    const first = viewer();
    first.dispatchEvent(
      new CustomEvent("viewchange", { detail: { ...view, factor: 3 } }),
    );
    await waitFor(async () => {
      expect((await keeper.load())?.view?.factor).toBe(3);
    });
    const exportPdf = vi
      .spyOn(FOfficeDocsElement.prototype, "exportPdf")
      .mockResolvedValue(new Blob(["%PDF"], { type: "application/pdf" }));
    const exportText = vi
      .spyOn(FOfficeDocsElement.prototype, "exportText")
      .mockResolvedValue(new Blob(["hello\n"], { type: "text/plain" }));
    const exportMarkdown = vi
      .spyOn(FOfficeDocsElement.prototype, "exportMarkdown")
      .mockResolvedValue(new Blob(["# hello\n"], { type: "text/markdown" }));
    const url = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:kept");
    vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => undefined);
    const downloads: string[] = [];
    const save = vi
      .spyOn(HTMLAnchorElement.prototype, "click")
      .mockImplementation(function (this: HTMLAnchorElement) {
        downloads.push(this.download);
      });
    const exportItem = async (label: string) => {
      await user.click(screen.getByRole("menuitem", { name: "File" }));
      await user.click(await screen.findByRole("menuitem", { name: "Export" }));
      fireEvent.click(await screen.findByRole("menuitem", { name: label }));
    };
    await menu("File", "Download (.docx)");
    await exportItem("Microsoft Word (.docx)");
    await exportItem("PDF Document (.pdf)");
    await exportItem("Plain Text (.txt)");
    await exportItem("Markdown (.md)");
    await waitFor(() => {
      expect(downloads).toEqual([
        "kept.docx",
        "kept.docx",
        "kept.pdf",
        "kept.txt",
        "kept.md",
      ]);
    });
    expect(exportPdf).toHaveBeenCalledTimes(1);
    expect(exportText).toHaveBeenCalledTimes(1);
    expect(exportMarkdown).toHaveBeenCalledTimes(1);
    expect(url).toHaveBeenCalledTimes(5);
    expect(save).toHaveBeenCalledTimes(5);
    await user.click(screen.getByRole("menuitem", { name: "File" }));
    expect(await screen.findByText(KEEP_NOTES.kept)).toBeDefined();
    await user.click(await screen.findByRole("menuitem", { name: "Close" }));
    // Close closes the document in this tab, and the browser keeps it, as Word keeps the file.
    await waitFor(async () => {
      expect(await keeper.load()).toBeNull();
    });
    expect((await keeper.recent()).map((kept) => kept.name)).toEqual([
      "kept.docx",
    ]);
    expect(screen.getByText(START)).toBeDefined();
    // Close keeps the viewer and its worker, with the engine in it, for the next doc.
    expect(viewer()).toBe(first);
    slots.blocked = true;
    fireEvent.change(picker(), { target: { files: files("blocked.docx") } });
    await waitFor(() => {
      expect(open).toHaveBeenLastCalledWith(expect.anything(), "blocked.docx");
    });
    await user.click(screen.getByRole("menuitem", { name: "File" }));
    expect(await screen.findByText(KEEP_NOTES.failed)).toBeDefined();
    window.dispatchEvent(new Event("pagehide"));
    unmount();
  });

  it.each([
    { secure: true, why: NO_INSTALLED_FONTS },
    { secure: false, why: INSTALLED_FONTS_NEED_HTTPS },
  ])(
    "explains when installed fonts are unavailable (secure: $secure)",
    async ({ secure, why }) => {
      vi.stubGlobal("isSecureContext", secure);
      const { user, open, viewer, picker } = shown();
      fireEvent.change(picker(), { target: { files: files("report.docx") } });
      await waitFor(() => {
        expect(open).toHaveBeenCalledTimes(1);
      });
      expect(viewer().fontSource).not.toBeNull();
      await user.click(screen.getByRole("menuitem", { name: "View" }));
      await user.click(await screen.findByRole("menuitem", { name: "Fonts" }));
      const installed = await screen.findByRole("menuitemradio", {
        name: "Installed fonts",
      });
      expect(installed.getAttribute("aria-disabled")).toBe("true");
      expect(screen.getByText(why)).toBeDefined();
    },
  );

  it("switches to installed fonts after permission and persists choice in URL", async () => {
    const query = vi.fn(() =>
      Promise.resolve([
        { family: "Arial", blob: () => Promise.resolve(new Blob()) },
      ]),
    );
    vi.stubGlobal("queryLocalFonts", query);
    const { user, open, viewer, picker } = shown();
    const choose = async (name: string) => {
      await user.click(screen.getByRole("menuitem", { name: "View" }));
      await user.click(await screen.findByRole("menuitem", { name: "Fonts" }));
      fireEvent.click(await screen.findByRole("menuitemradio", { name }));
    };
    fireEvent.change(picker(), { target: { files: files("report.docx") } });
    await waitFor(() => {
      expect(open).toHaveBeenCalledTimes(1);
    });
    const openFonts = viewer().fontSource;
    await choose("Installed fonts");
    await waitFor(() => {
      expect(open).toHaveBeenCalledTimes(2);
    });
    expect(query).toHaveBeenCalledTimes(1);
    expect(window.location.search).toBe("?fonts=installed");
    expect(viewer().fontSource).not.toBe(openFonts);

    await choose("Open fonts");
    await waitFor(() => {
      expect(window.location.search).toBe("?fonts=open");
    });
    query.mockRejectedValueOnce(new Error("not allowed"));
    await choose("Installed fonts");
    await user.click(screen.getByRole("menuitem", { name: "File" }));
    expect(
      await screen.findByText(
        "The installed fonts cannot be read (not allowed), so the pages use the open fonts.",
      ),
    ).toBeDefined();
    expect(window.location.search).toBe("?fonts=open");
  });

  it("deduplicates overlapping export requests for the same format while in flight", async () => {
    const { open, picker, user } = shown();
    fireEvent.change(picker(), { target: { files: files("report.docx") } });
    await waitFor(() => {
      expect(open).toHaveBeenCalledTimes(1);
    });

    let resolveFirst!: (blob: Blob) => void;
    const firstPdf = new Promise<Blob>((resolve) => {
      resolveFirst = resolve;
    });
    const exportPdf = vi
      .spyOn(FOfficeDocsElement.prototype, "exportPdf")
      .mockReturnValueOnce(firstPdf)
      .mockResolvedValueOnce(new Blob(["%PDF-2"], { type: "application/pdf" }));
    vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:pdf");
    vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => undefined);
    const downloads: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      downloads.push(this.download);
    });

    const triggerPdfExport = async () => {
      await user.click(screen.getByRole("menuitem", { name: "File" }));
      await user.click(await screen.findByRole("menuitem", { name: "Export" }));
      fireEvent.click(
        await screen.findByRole("menuitem", { name: "PDF Document (.pdf)" }),
      );
      // Wait for Radix Menubar onCloseAutoFocus to dispatch the selected command.
      await waitFor(() => {
        expect(
          screen.queryByRole("menuitem", { name: "PDF Document (.pdf)" }),
        ).toBeNull();
      });
    };

    await triggerPdfExport();
    await triggerPdfExport();
    expect(exportPdf).toHaveBeenCalledTimes(1);

    resolveFirst(new Blob(["%PDF-1"], { type: "application/pdf" }));
    await waitFor(() => {
      expect(downloads).toEqual(["report.pdf"]);
    });

    await triggerPdfExport();
    await waitFor(() => {
      expect(exportPdf).toHaveBeenCalledTimes(2);
      expect(downloads).toEqual(["report.pdf", "report.pdf"]);
    });
  });
});
