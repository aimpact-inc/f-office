import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi, type MockInstance } from "vitest";
import { FOfficeDocsElement, type DocsDownload } from "@f-office/docs";
import { DocsDialogs } from "../src/dialogs.js";
import { DocsCanvas } from "../src/docs-canvas.js";
import { DocsProvider, useDocs } from "../src/docs-provider.js";
import { Keeper } from "../src/keep.js";
import { MemorySlots } from "./fake.js";
import { leavePage, shown, SilentWorker } from "./page-mount.js";

afterEach(leavePage);

/** An answer whose body the test writes, and ends, when it wants. */
function answer(status = 200) {
  let body: ReadableStreamDefaultController<Uint8Array> | undefined;
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      body = controller;
    },
  });
  return {
    response: new Response(stream, { status }),
    write(...bytes: number[]) {
      body?.enqueue(new Uint8Array(bytes));
    },
    end() {
      body?.close();
    },
  };
}

/** The bytes of the download that the viewer's open number `call` got. */
async function bytesOfOpen(
  open: MockInstance<FOfficeDocsElement["open"]>,
  call: number,
): Promise<number[]> {
  const download = open.mock.calls[call]?.[0] as DocsDownload;
  const response = await download.response;
  return [...new Uint8Array(await response.arrayBuffer())];
}

/** Buttons that open `download` as a host does, and change the target, and the doc's name. */
function Host({ download }: { download: DocsDownload }) {
  const { openDownload, setTarget, state } = useDocs();
  return (
    <>
      <button
        type="button"
        onClick={() => {
          openDownload("cloud.docx", download);
        }}
      >
        Open
      </button>
      <button
        type="button"
        onClick={() => {
          setTarget("word-mac");
        }}
      >
        Mac
      </button>
      <output aria-label="Name">{state.name ?? "none"}</output>
    </>
  );
}

/** A provider with the canvas, the dialogs and the host's buttons for `download`. */
function hosted(download: DocsDownload) {
  FOfficeDocsElement.createWorker = () => new SilentWorker();
  const open = vi
    .spyOn(FOfficeDocsElement.prototype, "open")
    .mockResolvedValue(1);
  render(
    <DocsProvider keeper={null} readUrlParams={false}>
      <Host download={download} />
      <DocsCanvas />
      <DocsDialogs />
    </DocsProvider>,
  );
  return open;
}

describe("a doc that comes as a download", () => {
  it("shows an address file under its name at once, and keeps it when its download ends", async () => {
    window.history.replaceState(null, "", "/docs/?file=files/report.docx");
    const file = answer();
    vi.stubGlobal(
      "fetch",
      vi.fn(() => Promise.resolve(file.response)),
    );
    const keeper = new Keeper(Promise.resolve(new MemorySlots()), {
      delay: 0,
    });
    const { open } = shown(keeper);
    await waitFor(() => {
      expect(open).toHaveBeenCalledTimes(1);
    });
    expect(open.mock.calls[0]?.[0]).toHaveProperty("response");
    expect(open.mock.calls[0]?.[1]).toBe("report.docx");
    expect(document.title).toBe("report.docx — F-Office Docs");
    expect(await keeper.load()).toBeNull();
    file.write(1, 2);
    file.write(3);
    file.end();
    expect(await bytesOfOpen(open, 0)).toEqual([1, 2, 3]);
    await waitFor(async () => {
      expect((await keeper.load())?.name).toBe("report.docx");
    });
    const kept = await keeper.load();
    expect([...new Uint8Array(kept?.bytes ?? new ArrayBuffer(0))]).toEqual([
      1, 2, 3,
    ]);
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("shows the open's progress in the frame that first shows the doc's name", () => {
    FOfficeDocsElement.createWorker = () => new SilentWorker();
    const file = answer();
    render(
      <DocsProvider keeper={null} readUrlParams={false}>
        <Host download={{ response: Promise.resolve(file.response) }} />
        <DocsCanvas />
      </DocsProvider>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Open" }));
    expect(screen.getByRole("status", { name: "Name" }).textContent).toBe(
      "cloud.docx",
    );
    expect(
      screen.getByRole("progressbar", { name: "Document loading progress" }),
    ).toBeDefined();
  });

  it("gives each open of the viewer its own copy of a download that still runs", async () => {
    const file = answer();
    const open = hosted({ response: Promise.resolve(file.response) });
    fireEvent.click(screen.getByRole("button", { name: "Open" }));
    await waitFor(() => {
      expect(open).toHaveBeenCalledTimes(1);
    });
    expect(
      screen.getByRole("status", { name: "Name", hidden: true }).textContent,
    ).toBe("cloud.docx");
    fireEvent.click(screen.getByRole("button", { name: "Mac" }));
    await waitFor(() => {
      expect(open).toHaveBeenCalledTimes(2);
    });
    file.write(4, 5, 6);
    file.end();
    expect(await bytesOfOpen(open, 0)).toEqual([4, 5, 6]);
    expect(await bytesOfOpen(open, 1)).toEqual([4, 5, 6]);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(open).toHaveBeenCalledTimes(2);
  });

  it("closes a doc whose download fails, and tells why", async () => {
    const file = answer(404);
    const open = hosted({ response: Promise.resolve(file.response) });
    fireEvent.click(screen.getByRole("button", { name: "Open" }));
    expect(
      await screen.findByText(
        "The file cloud.docx cannot be read: the server answered HTTP 404.",
      ),
    ).toBeDefined();
    expect(
      screen.getByRole("status", { name: "Name", hidden: true }).textContent,
    ).toBe("none");
    expect(open).toHaveBeenCalledTimes(1);
  });
});
