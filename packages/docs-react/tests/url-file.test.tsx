import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { answerBytes } from "../src/download.js";
import { Keeper } from "../src/keep.js";
import {
  askedAnswer,
  askedFile,
  dropFileParameter,
  fileName,
} from "../src/url-file.js";
import { MemorySlots } from "./fake.js";
import { files, leavePage, shown } from "./page-mount.js";

afterEach(leavePage);

const PAGE = "https://view.example/docs/?target=word-mac";

function serve(status = 200, bytes = new Uint8Array([1, 2, 3])) {
  const read = vi.fn(() =>
    Promise.resolve(
      status === 200 ? new Response(bytes) : new Response(null, { status }),
    ),
  );
  vi.stubGlobal("fetch", read);
  return read;
}

async function keeperWithAFile(): Promise<Keeper> {
  const slots = new MemorySlots();
  const seed = new Keeper(Promise.resolve(slots), { delay: 0 });
  await seed.keep("kept.docx", new Uint8Array([7]).buffer);
  await seed.flush();
  return new Keeper(Promise.resolve(slots), { delay: 0 });
}

describe("URL ?file= loading", () => {
  it("accepts same-origin URLs and refuses cross-origin or malformed ones", () => {
    expect(askedFile("?target=word-mac", PAGE)).toBeNull();
    expect(askedFile("?file=", PAGE)).toBeNull();
    const relative = askedFile("?file=files/a%20b.docx", PAGE);
    expect(relative?.kind === "address" && relative.address.href).toBe(
      "https://view.example/docs/files/a%20b.docx",
    );
    const whole = askedFile("?file=https://view.example/x.docx", PAGE);
    expect(whole?.kind).toBe("address");
    expect(askedFile("?file=https://other.example/x.docx", PAGE)).toEqual({
      kind: "refused",
      why: "The address names a file on https://other.example. F-Office Docs opens files only from https://view.example, the site of this page.",
    });
    expect(askedFile("?file=javascript:alert(1)", PAGE)?.kind).toBe("refused");
    expect(askedFile("?file=http://[x", PAGE)).toEqual({
      kind: "refused",
      why: '"http://[x" is not an address.',
    });
  });

  it("extracts decoded filename from the URL path", () => {
    const at = (path: string) => fileName(new URL(path, PAGE));
    expect(at("/docs/report%20one.docx")).toBe("report one.docx");
    expect(at("/docs/broken%E0%A4.docx")).toBe("broken%E0%A4.docx");
    expect(at("/docs/")).toBe("document.docx");
  });

  it("answers for same-origin files, whose bytes refuse HTTP errors, and rejects cross-origin redirects", async () => {
    const address = new URL("/docs/a.docx", PAGE);
    serve();
    const answer = await askedAnswer(address);
    expect([...new Uint8Array(await answerBytes(answer, "a.docx"))]).toEqual([
      1, 2, 3,
    ]);
    serve(404);
    await expect(
      answerBytes(await askedAnswer(address), "a.docx"),
    ).rejects.toThrow(
      "The file a.docx cannot be read: the server answered HTTP 404.",
    );
    const moved = new Response(new Uint8Array([1]));
    Object.defineProperty(moved, "url", {
      value: "https://other.example/a.docx",
    });
    const read = vi.fn(() => Promise.resolve(moved));
    await expect(askedAnswer(address, undefined, read)).rejects.toThrow(
      "The address names a file on https://other.example.",
    );
  });

  it("removes only the file parameter from the URL", () => {
    window.history.replaceState(null, "", "/docs/?file=a.docx&target=word-mac");
    dropFileParameter();
    expect(window.location.search).toBe("?target=word-mac");
    window.history.replaceState(null, "", "/docs/?file=a.docx");
    dropFileParameter();
    expect(window.location.href).toBe(`${window.location.origin}/docs/`);
    dropFileParameter();
    expect(window.location.href).toBe(`${window.location.origin}/docs/`);
  });

  it("opens the URL file in place of the kept one, updates title, and clears ?file on next pick", async () => {
    window.history.replaceState(
      null,
      "",
      "/docs/?target=word-mac&file=files/report%20one.docx",
    );
    const read = serve();
    const keeper = await keeperWithAFile();
    const { open, picker } = shown(keeper);
    await waitFor(() => {
      expect(open).toHaveBeenCalledWith(expect.anything(), "report one.docx");
    });
    expect(read).toHaveBeenCalledWith(
      `${window.location.origin}/docs/files/report%20one.docx`,
      expect.anything(),
    );
    expect(open).not.toHaveBeenCalledWith(expect.anything(), "kept.docx");
    expect(document.title).toBe("report one.docx — F-Office Docs");
    await waitFor(async () => {
      expect((await keeper.load())?.name).toBe("report one.docx");
    });
    fireEvent.change(picker(), { target: { files: files("other.docx") } });
    await waitFor(() => {
      expect(open).toHaveBeenLastCalledWith(expect.anything(), "other.docx");
    });
    expect(window.location.search).toBe("?target=word-mac");
    expect(read).toHaveBeenCalledTimes(1);
  });

  it("shows an error dialog for cross-origin or unreadable URL files", async () => {
    window.history.replaceState(
      null,
      "",
      "/docs/?file=https://other.example/a.docx",
    );
    const read = serve();
    const first = shown();
    expect(
      await screen.findByRole("heading", { name: "The file cannot be opened" }),
    ).toBeDefined();
    expect(
      screen.getByText(
        `The address names a file on https://other.example. F-Office Docs opens files only from ${window.location.origin}, the site of this page.`,
      ),
    ).toBeDefined();
    expect(read).not.toHaveBeenCalled();
    expect(first.open).not.toHaveBeenCalled();
    first.unmount();
    window.history.replaceState(null, "", "/docs/?file=missing.docx");
    serve(404);
    shown();
    expect(
      await screen.findByText(
        "The file missing.docx cannot be read: the server answered HTTP 404.",
      ),
    ).toBeDefined();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
  });
});
