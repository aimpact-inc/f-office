import { createRef } from "react";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FOfficeDocsElement, fontFetcherToSource } from "@f-office/docs";
import {
  DocsCanvas,
  DocsDialogs,
  DocsMark,
  DocsOpenButton,
  DocsProvider,
  DocsThemeButton,
  DocsTitle,
  FOfficeDocs,
  useDocs,
} from "../src/index.js";
import { leavePage, SilentWorker } from "./page-mount.js";

afterEach(leavePage);

describe("<FOfficeDocs /> headless React 19 wrapper", () => {
  it("mounts <f-office-docs>, forwards ref and props, and wires custom events with cleanup", async () => {
    const worker = new SilentWorker();
    FOfficeDocsElement.createWorker = () => worker;
    const openSource = vi
      .spyOn(FOfficeDocsElement.prototype, "openSource")
      .mockResolvedValue(undefined);
    const applyZoom = vi
      .spyOn(FOfficeDocsElement.prototype, "applyZoomSetting")
      .mockImplementation(() => undefined);
    const setHighlights = vi
      .spyOn(FOfficeDocsElement.prototype, "setDocsHighlights")
      .mockImplementation(() => undefined);

    const onOpen = vi.fn();
    const onPagesChange = vi.fn();
    const onProgress = vi.fn();
    const onViewChange = vi.fn();
    const onPageChange = vi.fn();
    const onOutlineChange = vi.fn();
    const onSelectionChange = vi.fn();
    const onMenu = vi.fn();
    const onError = vi.fn();
    const fontSource = vi.fn(() => Promise.resolve([]));
    const ref = createRef<FOfficeDocsElement | null>();
    const file = new File(["docx"], "sample.docx");

    const { unmount } = render(
      <FOfficeDocs
        ref={ref}
        source={file}
        zoom="fit-width"
        target="word-win"
        readOnly={false}
        outlineOpen={true}
        fontSource={fontSource}
        moduleUrls={{
          module: "pkg/mod.js",
          wasm: "pkg/mod.wasm",
          dictionaries: "pkg/dict.postcard",
        }}
        highlights={[
          { page: 0, rects: [{ left: 0, top: 0, width: 10, height: 10 }] },
        ]}
        onOpen={onOpen}
        onPagesChange={onPagesChange}
        onProgress={onProgress}
        onViewChange={onViewChange}
        onPageChange={onPageChange}
        onOutlineChange={onOutlineChange}
        onSelectionChange={onSelectionChange}
        onMenu={onMenu}
        onError={onError}
      />,
    );

    const el = ref.current;
    expect(el).toBeInstanceOf(FOfficeDocsElement);
    expect(el!.getAttribute("zoom")).toBe("fit-width");
    expect(el!.getAttribute("outline-button")).toBeNull();
    expect(el!.outlineButton).toBe(false);
    expect(el!.getAttribute("module")).toBe("pkg/mod.js");
    expect(el!.getAttribute("wasm")).toBe("pkg/mod.wasm");
    expect(el!.getAttribute("dictionaries")).toBe("pkg/dict.postcard");
    expect(el!.fontSource).toBe(fontSource);
    await waitFor(() => {
      expect(openSource).toHaveBeenCalledWith(file, undefined);
      expect(applyZoom).toHaveBeenCalledWith("fit-width");
      expect(setHighlights.mock.calls.length).toBeGreaterThanOrEqual(2);
    });

    el!.dispatchEvent(
      new CustomEvent("open", {
        detail: {
          pageCount: 3,
          zoomSteps: [1],
          headings: 1,
          complete: false,
          empty: false,
        },
      }),
    );
    el!.dispatchEvent(
      new CustomEvent("pageschange", {
        detail: { pageCount: 5, headings: 2, complete: true, empty: false },
      }),
    );
    el!.dispatchEvent(
      new CustomEvent("progress", {
        detail: {
          stage: "layout",
          loaded: 20,
          total: 40,
          fraction: 0.5,
          pagesReady: 3,
          complete: false,
        },
      }),
    );
    el!.dispatchEvent(
      new CustomEvent("viewchange", {
        detail: { zoom: "fixed", factor: 1.25, place: null },
      }),
    );
    el!.dispatchEvent(new CustomEvent("pagechange", { detail: { page: 2 } }));
    el!.dispatchEvent(
      new CustomEvent("outlinechange", { detail: { open: false } }),
    );
    el!.dispatchEvent(
      new CustomEvent("selectionchange", { detail: { selected: true } }),
    );
    el!.dispatchEvent(
      new CustomEvent("error", { detail: { message: "boom" } }),
    );
    const menuEvent = new CustomEvent("menu", {
      detail: { x: 10, y: 20, link: null, selected: true },
      cancelable: true,
    });
    el!.dispatchEvent(menuEvent);

    expect(onOpen).toHaveBeenCalledWith({
      pageCount: 3,
      zoomSteps: [1],
      headings: 1,
      complete: false,
      empty: false,
    });
    expect(onPagesChange).toHaveBeenCalledWith({
      pageCount: 5,
      headings: 2,
      complete: true,
      empty: false,
    });
    expect(onProgress).toHaveBeenCalledWith({
      stage: "layout",
      loaded: 20,
      total: 40,
      fraction: 0.5,
      pagesReady: 3,
      complete: false,
    });
    expect(onViewChange).toHaveBeenCalledWith({
      zoom: "fixed",
      factor: 1.25,
      place: null,
    });
    expect(onPageChange).toHaveBeenCalledWith({ page: 2 });
    expect(onOutlineChange).toHaveBeenCalledWith({ open: false });
    expect(onSelectionChange).toHaveBeenCalledWith({ selected: true });
    expect(onError).toHaveBeenCalledWith({ message: "boom" });
    expect(onMenu).toHaveBeenCalledWith({
      x: 10,
      y: 20,
      link: null,
      selected: true,
    });
    expect(menuEvent.defaultPrevented).toBe(true);

    unmount();
    expect(ref.current).toBeNull();
    expect(worker.sent).toContain("terminate");
  });

  it("supports function refs with cleanup and leaves menu uncanceled when onMenu is omitted", () => {
    const worker = new SilentWorker();
    FOfficeDocsElement.createWorker = () => worker;
    const cleanupSpy = vi.fn();
    let seen: FOfficeDocsElement | null = null;
    const { unmount } = render(
      <FOfficeDocs
        ref={(el) => {
          seen = el;
          return cleanupSpy;
        }}
      />,
    );
    expect(seen).toBeInstanceOf(FOfficeDocsElement);
    const menuEvent = new CustomEvent("menu", {
      detail: { x: 0, y: 0, link: null, selected: false },
      cancelable: true,
    });
    seen!.dispatchEvent(menuEvent);
    expect(menuEvent.defaultPrevented).toBe(false);
    unmount();
    expect(cleanupSpy).toHaveBeenCalledTimes(1);
  });

  it("forwards zoom and outlineButton attributes, re-applies outlineOpen and highlights after openSource resolves, and closes when source becomes null", async () => {
    const worker = new SilentWorker();
    FOfficeDocsElement.createWorker = () => worker;
    let finishOpen!: () => void;
    const openSource = vi
      .spyOn(FOfficeDocsElement.prototype, "openSource")
      .mockImplementation(
        () =>
          new Promise<void>((resolve) => {
            finishOpen = resolve;
          }),
      );
    const closeSpy = vi
      .spyOn(FOfficeDocsElement.prototype, "close")
      .mockResolvedValue(undefined);
    const applyZoom = vi
      .spyOn(FOfficeDocsElement.prototype, "applyZoomSetting")
      .mockImplementation(() => undefined);
    const setOutline = vi.spyOn(
      FOfficeDocsElement.prototype,
      "outlineOpen",
      "set",
    );
    const setHighlights = vi
      .spyOn(FOfficeDocsElement.prototype, "setDocsHighlights")
      .mockImplementation(() => undefined);

    const file = new File(["docx"], "sample.docx");
    const items = [
      { page: 0, rects: [{ left: 0, top: 0, width: 10, height: 10 }] },
    ];
    const ref = createRef<FOfficeDocsElement | null>();
    const { rerender } = render(
      <FOfficeDocs
        ref={ref}
        source={file}
        zoom="fit-page"
        outlineButton={true}
        outlineOpen={true}
        highlights={items}
      />,
    );
    expect(ref.current!.getAttribute("zoom")).toBe("fit-page");
    expect(ref.current!.getAttribute("outline-button")).toBe("true");
    expect(ref.current!.outlineButton).toBe(true);
    await waitFor(() => {
      expect(openSource).toHaveBeenCalledTimes(1);
    });
    applyZoom.mockClear();
    setOutline.mockClear();
    setHighlights.mockClear();

    finishOpen();
    await waitFor(() => {
      expect(setOutline).toHaveBeenCalledWith(true);
      expect(setHighlights).toHaveBeenCalledWith(items);
    });

    rerender(
      <FOfficeDocs
        ref={ref}
        source={file}
        zoom={1.5}
        outlineButton={false}
        highlights={items}
      />,
    );
    expect(ref.current!.getAttribute("zoom")).toBe("1.5");
    expect(ref.current!.getAttribute("outline-button")).toBe("false");
    expect(ref.current!.outlineButton).toBe(false);
    expect(applyZoom).toHaveBeenCalledWith(1.5);

    rerender(<FOfficeDocs ref={ref} source={null} />);
    await waitFor(() => {
      expect(closeSpy).toHaveBeenCalledTimes(1);
    });
  });

  it("applies the zoom prop before open fires and hides the outline button under chrome=none", async () => {
    const sent: Record<string, unknown>[] = [];
    let onmessage: ((event: MessageEvent) => void) | null = null;
    FOfficeDocsElement.createWorker = () => ({
      set onmessage(fn: ((event: MessageEvent) => void) | null) {
        onmessage = fn;
      },
      get onmessage() {
        return onmessage;
      },
      postMessage(message: Record<string, unknown>) {
        sent.push(message);
        const reqId = message["reqId"];
        if (message["kind"] === "init") {
          queueMicrotask(() => {
            onmessage?.(
              new MessageEvent("message", { data: { kind: "ready", reqId } }),
            );
          });
        } else if (message["kind"] === "needs" || message["kind"] === "fonts") {
          queueMicrotask(() => {
            onmessage?.(
              new MessageEvent("message", {
                data: { kind: "needs", needs: [], reqId },
              }),
            );
          });
        } else if (message["kind"] === "open") {
          queueMicrotask(() => {
            onmessage?.(
              new MessageEvent("message", {
                data: {
                  kind: "opened",
                  pageCount: 1,
                  zoomSteps: [0.5, 1, 2],
                  empty: false,
                  outline: [{ text: "Intro", level: 0 }],
                  memoryBytes: 1024,
                  reqId,
                },
              }),
            );
          });
        }
      },
      terminate() {
        // No-op in test stand-in.
      },
    });

    const zoomSentBeforeOpen: unknown[] = [];
    const onOpen = vi.fn(() => {
      zoomSentBeforeOpen.push(
        ...sent.filter((message) => message["kind"] === "zoom"),
      );
    });
    const ref = createRef<FOfficeDocsElement | null>();
    const file = new File(["docx"], "contract.docx");
    render(
      <FOfficeDocs
        ref={ref}
        source={file}
        zoom="fit-width"
        fontSource={() => Promise.resolve([])}
        onOpen={onOpen}
      />,
    );

    await waitFor(() => {
      expect(onOpen).toHaveBeenCalledTimes(1);
    });
    expect(zoomSentBeforeOpen).toEqual([
      { kind: "zoom", zoom: "fit-width", factor: 1, anchor: null },
    ]);
    const styleText =
      ref.current!.shadowRoot!.querySelector("style")!.textContent;
    expect(styleText).toContain(
      ':host([chrome="none"]:not([outline-button])) .outline-open',
    );
    expect(ref.current!.outlineButton).toBe(false);
  });

  it("keeps main entry free of CSS imports and isolates styles.css from host :root tokens", async () => {
    const { readFileSync } = await import("node:fs");
    const { resolve } = await import("node:path");
    const distDir = resolve(import.meta.dirname, "../dist");
    const indexJs = readFileSync(resolve(distDir, "index.js"), "utf8");
    const indexDts = readFileSync(resolve(distDir, "index.d.ts"), "utf8");
    const stylesCss = readFileSync(resolve(distDir, "styles.css"), "utf8");

    expect(indexJs).not.toContain("styles.css");
    expect(indexDts).not.toContain("styles.css");
    const rootBlocks = stylesCss.match(/:root[^{]*\{[^}]*\}/g) ?? [];
    for (const block of rootBlocks) {
      expect(block).not.toMatch(
        /--(background|foreground|radius|primary|secondary|muted|accent|border|input|ring|card|popover|drop)\s*:/,
      );
    }
    expect(stylesCss).toContain(".f-office-docs-root");
    expect(stylesCss).toContain(".f-office-docs-portal");
    expect(stylesCss).toContain("--f-office-background:");
    // Ensure @layer base precedes @layer utilities so utility classes (e.g. bg-primary) override base resets.
    const baseIdx = stylesCss.indexOf("@layer base");
    const utilitiesIdx = stylesCss.indexOf("@layer utilities");
    expect(baseIdx).toBeGreaterThanOrEqual(0);
    expect(utilitiesIdx).toBeGreaterThan(baseIdx);
    // Print rules must not hardcode #root so host apps using other mount IDs stay unaffected.
    expect(stylesCss).not.toContain("#root");
    expect(stylesCss).toContain("body:has(.f-office-docs-root)");
  });

  it("caches custom fontFetcher families across opens with fresh transferable copies", async () => {
    let fetcherCalls = 0;
    const source = fontFetcherToSource((family) => {
      fetcherCalls += 1;
      return Promise.resolve(
        family.toLowerCase() === "calibri" ? new Uint8Array([4, 5, 6]) : null,
      );
    });
    const first = await source([
      { family: "Calibri", tried: ["Carlito"], faces: ["regular"] },
    ]);
    const second = await source([
      { family: "Calibri", tried: ["Carlito"], faces: ["regular"] },
    ]);
    expect(fetcherCalls).toBe(1);
    expect(first).toHaveLength(1);
    expect(second).toHaveLength(1);
    expect(second[0]).not.toBe(first[0]);
    expect([...new Uint8Array(second[0] ?? new ArrayBuffer(0))]).toEqual([
      4, 5, 6,
    ]);
  });
});

describe("<DocsProvider> composable custom header", () => {
  it("supports custom host navigation and controlled theme without site-specific props", async () => {
    const worker = new SilentWorker();
    FOfficeDocsElement.createWorker = () => worker;
    vi.spyOn(FOfficeDocsElement.prototype, "open").mockResolvedValue(1);
    const onThemeChange = vi.fn();
    const user = userEvent.setup();

    function StatusBadge() {
      const { state } = useDocs();
      return <span data-testid="doc-theme">{state.theme}</span>;
    }

    render(
      <DocsProvider
        keeper={null}
        readUrlParams={false}
        theme="dark"
        onThemeChange={onThemeChange}
        applyDocumentTheme={false}
      >
        <header>
          <a href="/">
            <DocsMark alt="Home" />
          </a>
          <DocsTitle fallback="Custom Host" />
          <StatusBadge />
          <DocsThemeButton />
          <DocsOpenButton />
        </header>
        <DocsCanvas />
        <DocsDialogs />
      </DocsProvider>,
    );

    expect(
      screen.getByRole("link", { name: "Home" }).getAttribute("href"),
    ).toBe("/");
    expect(screen.getByRole("heading", { name: "Custom Host" })).toBeDefined();
    expect(screen.getByTestId("doc-theme").textContent).toBe("dark");
    expect(document.documentElement.dataset["theme"]).toBeUndefined();
    expect(document.title).toBe("");

    // Radix portals inherit the controlled theme even when applyDocumentTheme is false.
    await user.click(screen.getByRole("menuitem", { name: "File" }));
    const menuContent = document.querySelector('[data-slot="menubar-content"]');
    expect(menuContent?.getAttribute("data-f-office-theme")).toBe("dark");
    await user.keyboard("{Escape}");

    await user.click(screen.getByRole("button", { name: "Theme: Dark" }));
    await user.click(
      await screen.findByRole("menuitemradio", { name: "System" }),
    );
    expect(onThemeChange).toHaveBeenCalledWith("system");
  });

  it("supports initialFile, fontFolderUrl, custom moduleUrls, and Edit/Zoom commands via useDocs", async () => {
    const worker = new SilentWorker();
    FOfficeDocsElement.createWorker = () => worker;
    const open = vi
      .spyOn(FOfficeDocsElement.prototype, "open")
      .mockResolvedValue(1);
    const copy = vi
      .spyOn(FOfficeDocsElement.prototype, "copyText")
      .mockImplementation(() => undefined);
    const selectAll = vi
      .spyOn(FOfficeDocsElement.prototype, "selectAll")
      .mockImplementation(() => undefined);
    const setZoom = vi
      .spyOn(FOfficeDocsElement.prototype, "setZoom")
      .mockImplementation(() => undefined);
    const user = userEvent.setup();
    const initial = new File(["bytes"], "initial.docx");

    function CommandButtons() {
      const { calls } = useDocs();
      return (
        <div>
          <button type="button" onClick={() => calls.run("copy")}>
            Run copy
          </button>
          <button type="button" onClick={() => calls.run("select-all")}>
            Run select-all
          </button>
          <button type="button" onClick={() => calls.run("actual-size")}>
            Run actual-size
          </button>
        </div>
      );
    }

    const { container } = render(
      <DocsProvider
        keeper={null}
        readUrlParams={false}
        initialFile={initial}
        fontFolderUrl="fonts/"
        moduleUrls={{
          module: "pkg/mod.js",
          wasm: "pkg/mod.wasm",
          dictionaries: "pkg/dict.postcard",
        }}
      >
        <CommandButtons />
        <DocsCanvas />
      </DocsProvider>,
    );

    await waitFor(() => {
      expect(open).toHaveBeenCalledWith(expect.anything(), "initial.docx");
    });
    const el = container.querySelector("f-office-docs");
    expect(el?.getAttribute("module")).toBe("pkg/mod.js");
    await user.click(screen.getByRole("button", { name: "Run copy" }));
    await user.click(screen.getByRole("button", { name: "Run select-all" }));
    await user.click(screen.getByRole("button", { name: "Run actual-size" }));
    expect(copy).toHaveBeenCalledWith(null);
    expect(selectAll).toHaveBeenCalledTimes(1);
    expect(setZoom).toHaveBeenCalledWith("fixed", 1);
  });

  it("throws a clear error when useDocs is called outside DocsProvider", () => {
    function Orphan() {
      useDocs();
      return null;
    }
    expect(() => render(<Orphan />)).toThrow(
      "useDocs must be used inside a <DocsProvider>",
    );
  });

  it("ignores a slower earlier picked file when a newer file is opened", async () => {
    const worker = new SilentWorker();
    FOfficeDocsElement.createWorker = () => worker;
    const openedNames: string[] = [];
    vi.spyOn(FOfficeDocsElement.prototype, "open").mockImplementation(
      (_bytes, name) => {
        openedNames.push(name);
        return Promise.resolve(1);
      },
    );

    let resolveSlow!: (buf: ArrayBuffer) => void;
    const slowFile = new File(["slow"], "slow.docx");
    vi.spyOn(slowFile, "arrayBuffer").mockImplementation(
      () =>
        new Promise<ArrayBuffer>((resolve) => {
          resolveSlow = resolve;
        }),
    );
    const fastFile = new File(["fast"], "fast.docx");

    function PickerTrigger() {
      const { openFile } = useDocs();
      return (
        <>
          <button type="button" onClick={() => openFile(slowFile)}>
            Pick slow
          </button>
          <button type="button" onClick={() => openFile(fastFile)}>
            Pick fast
          </button>
        </>
      );
    }

    const user = userEvent.setup();
    render(
      <DocsProvider keeper={null} readUrlParams={false}>
        <DocsTitle />
        <PickerTrigger />
        <DocsCanvas />
      </DocsProvider>,
    );

    await user.click(screen.getByRole("button", { name: "Pick slow" }));
    await user.click(screen.getByRole("button", { name: "Pick fast" }));
    await waitFor(() => {
      expect(screen.getByRole("heading").textContent).toBe("fast");
    });

    resolveSlow(new ArrayBuffer(4));
    await Promise.resolve();
    await Promise.resolve();
    expect(screen.getByRole("heading").textContent).toBe("fast");
    expect(openedNames).toEqual(["fast.docx"]);
  });
});
