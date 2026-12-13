import { act, render, waitFor } from "@testing-library/react";
import { useEffect } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DocsDownload, FOfficeDocsElement } from "@f-office/docs";
import {
  DocsProvider,
  useDocs,
  useDocsInternal,
  type DocsContextValue,
  type DocsInternalValue,
} from "../src/docs-provider.js";
import { Keeper } from "../src/keep.js";
import { MemoryLocks, MemorySlots, MemoryTab } from "./fake.js";
import { leavePage } from "./page-mount.js";

afterEach(leavePage);

function bytesOf(tag: number): ArrayBuffer {
  const bytes = new Uint8Array([tag, 1, 2, 3]);
  return bytes.buffer;
}

function tagOf(buf: ArrayBuffer | null | undefined): number | null {
  return buf && buf.byteLength > 0 ? new Uint8Array(buf)[0]! : null;
}

class FakeElement extends EventTarget {
  target: string | null = "word-win";
  fontSource = null;
  outlineOpen = false;
  clientWidth = 1024;
  openCalls: { source: unknown; name: string }[] = [];
  #rejectMarkup: ((err: Error) => void)[] = [];
  newDocImpl: (name: string) => Promise<ArrayBuffer> = () =>
    Promise.resolve(bytesOf(99));
  markupImpl: () => Promise<void> = () => Promise.resolve();

  open = vi.fn((source: unknown, name: string) => {
    this.openCalls.push({ source, name });
    for (const rej of this.#rejectMarkup.splice(0)) {
      rej(new Error("a newer file was opened"));
    }
    return Promise.resolve(1);
  });

  close = vi.fn(() => {
    for (const rej of this.#rejectMarkup.splice(0)) {
      rej(new Error("the document was closed"));
    }
    return Promise.resolve();
  });

  setMarkupMode = vi.fn(
    () =>
      new Promise<void>((resolve, reject) => {
        this.#rejectMarkup.push(reject);
        void this.markupImpl().then(resolve, reject);
      }),
  );

  newDocument = vi.fn((name: string) => this.newDocImpl(name));
  revisions = vi.fn(() => Promise.resolve([]));
  comments = vi.fn(() => Promise.resolve([]));
  showView = vi.fn();
  setZoom = vi.fn();
  goToPage = vi.fn();
  focus = vi.fn();
}

function mountProvider(options: {
  keeper?: Keeper | null;
  review?: {
    enabled: boolean;
    initialMarkupMode?: "no-markup" | "simple-markup";
  };
  fakeEl?: FakeElement;
}) {
  const fakeEl = options.fakeEl ?? new FakeElement();
  let ctx!: { publicValue: DocsContextValue; internal: DocsInternalValue };

  function Probe() {
    const publicValue = useDocs();
    const internal = useDocsInternal();
    const { attachElement } = internal;
    ctx = { publicValue, internal };
    useEffect(() => {
      return attachElement(fakeEl as unknown as FOfficeDocsElement);
    }, [attachElement]);
    return null;
  }

  const rendered = render(
    <DocsProvider
      keeper={options.keeper ?? null}
      readUrlParams={false}
      {...(options.review ? { review: options.review } : {})}
    >
      <Probe />
    </DocsProvider>,
  );

  return {
    ...rendered,
    fakeEl,
    get ctx() {
      return ctx;
    },
  };
}

describe("DocsProvider and Keeper lifecycle race regressions", () => {
  it("closes Keeper on failed download even when an earlier keepVersion is still queued", async () => {
    const slots = new MemorySlots();
    const tab = new MemoryTab();
    const keeper = new Keeper(Promise.resolve(slots), {
      delay: 0,
      tab,
      locks: new MemoryLocks(),
    });
    const p = mountProvider({ keeper });

    act(() => {
      p.ctx.publicValue.openFile(new File([bytesOf(1)], "first.docx"));
      p.ctx.publicValue.openDownload("broken.docx", {
        response: Promise.resolve(new Response("missing", { status: 404 })),
      });
    });

    await waitFor(() => {
      expect(p.ctx.internal.file).toBeNull();
      expect(p.ctx.publicValue.dialog).not.toBeNull();
    });
    expect(await keeper.load()).toBeNull();
  });

  it("prevents a slow openFile from resurrecting after closeFile", async () => {
    let releaseBuf: ((buf: ArrayBuffer) => void) | undefined;
    const slowFile = new File([bytesOf(7)], "slow.docx");
    slowFile.arrayBuffer = () =>
      new Promise<ArrayBuffer>((resolve) => {
        releaseBuf = resolve;
      });

    const p = mountProvider({ keeper: null });
    act(() => {
      p.ctx.publicValue.openFile(slowFile);
      p.ctx.publicValue.calls.run("close");
    });

    await act(async () => {
      releaseBuf?.(bytesOf(7));
      await Promise.resolve();
    });
    expect(p.ctx.internal.file).toBeNull();
  });

  it("ignores stale makeDocument resolution when superseded by openFile or openDownload", async () => {
    let releaseNew: ((buf: ArrayBuffer) => void) | undefined;
    const fakeEl = new FakeElement();
    fakeEl.newDocImpl = () =>
      new Promise<ArrayBuffer>((resolve) => {
        releaseNew = resolve;
      });

    const p = mountProvider({ keeper: null, fakeEl });

    act(() => {
      p.ctx.publicValue.calls.run("new");
      p.ctx.publicValue.openFile(new File([bytesOf(22)], "winner.docx"));
    });

    await waitFor(() => {
      expect(p.ctx.internal.file?.name).toBe("winner.docx");
    });

    await act(async () => {
      releaseNew?.(bytesOf(11));
      await new Promise((r) => setTimeout(r, 0));
    });

    expect(p.ctx.internal.file?.name).toBe("winner.docx");
    expect(tagOf(p.ctx.internal.file?.bytes)).toBe(22);
  });

  it("does not emit unhandled rejection when readableCopy waits behind slow syncReviewOnOpen", async () => {
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown) => {
      unhandled.push(reason);
    };
    process.on("unhandledRejection", onUnhandled);
    try {
      let releaseMarkup: (() => void) | undefined;
      const fakeEl = new FakeElement();
      fakeEl.markupImpl = () =>
        new Promise<void>((resolve) => {
          releaseMarkup = resolve;
        });

      const p = mountProvider({
        keeper: null,
        fakeEl,
        review: { enabled: true, initialMarkupMode: "simple-markup" },
      });

      const aborted: DocsDownload = {
        response: Promise.reject(new DOMException("aborted", "AbortError")),
      };
      // Attach no-op handler to the caller's source promise (just like fetch abort).
      Promise.resolve(aborted.response).catch(() => undefined);

      act(() => {
        p.ctx.publicValue.openDownload("aborted.docx", aborted);
      });
      await new Promise((r) => setTimeout(r, 0));
      act(() => {
        p.ctx.publicValue.calls.run("close");
      });
      releaseMarkup?.();
      await new Promise((r) => setTimeout(r, 10));

      expect(unhandled).toEqual([]);
      expect(p.ctx.internal.file).toBeNull();
      expect(p.ctx.publicValue.dialog).toBeNull();
    } finally {
      process.off("unhandledRejection", onUnhandled);
    }
  });

  it("suppresses spurious error dialog when setMarkupMode is superseded by target switch or open", async () => {
    let releaseMarkup: (() => void) | undefined;
    const fakeEl = new FakeElement();
    fakeEl.markupImpl = () =>
      new Promise<void>((resolve) => {
        releaseMarkup = resolve;
      });

    const p = mountProvider({
      keeper: null,
      fakeEl,
      review: { enabled: true, initialMarkupMode: "no-markup" },
    });

    act(() => {
      p.ctx.publicValue.openFile(new File([bytesOf(5)], "doc.docx"));
    });
    await waitFor(() => {
      expect(p.ctx.internal.file?.name).toBe("doc.docx");
    });

    act(() => {
      p.ctx.publicValue.review.setMarkupMode("all-markup");
      p.ctx.publicValue.setTarget("word-mac");
    });
    releaseMarkup?.();
    await new Promise((r) => setTimeout(r, 10));

    expect(p.ctx.publicValue.dialog).toBeNull();
  });

  it("keeps Keeper tab coherent across queued openFile + replaceBytes while initial keeper.load() is slow", async () => {
    const slots = new MemorySlots();
    const tab = new MemoryTab();
    const locks = new MemoryLocks();
    const keeper = new Keeper(Promise.resolve(slots), {
      delay: 0,
      tab,
      locks,
    });
    await keeper.keep("old.docx", bytesOf(1));

    const held = slots.hold(/^document-.*\.json$/);
    const p = mountProvider({ keeper });
    await held.reached;

    act(() => {
      p.ctx.publicValue.openFile(new File([bytesOf(11)], "new.docx"));
    });
    await waitFor(() => {
      expect(p.ctx.internal.file?.name).toBe("new.docx");
    });
    act(() => {
      p.ctx.internal.replaceBytes(bytesOf(12));
    });
    held.release();

    await waitFor(async () => {
      const kept = await keeper.load();
      expect(kept?.name).toBe("new.docx");
      expect(tagOf(kept?.bytes)).toBe(12);
    });
  });

  it("preserves mid-download rename without corrupting the previously kept document in Keeper", async () => {
    const slots = new MemorySlots();
    const tab = new MemoryTab();
    const keeper = new Keeper(Promise.resolve(slots), {
      delay: 0,
      tab,
      locks: new MemoryLocks(),
    });
    await keeper.keep("previous.docx", bytesOf(1));

    let bodyCtrl: ReadableStreamDefaultController<Uint8Array> | undefined;
    const stream = new ReadableStream<Uint8Array>({
      start(c) {
        bodyCtrl = c;
      },
    });
    const p = mountProvider({ keeper });

    act(() => {
      p.ctx.publicValue.openDownload("incoming.docx", {
        response: Promise.resolve(new Response(stream, { status: 200 })),
      });
    });
    await waitFor(() => {
      expect(p.ctx.internal.file?.name).toBe("incoming.docx");
    });

    // Rename while bytes === null; must NOT rename "previous.docx" in Keeper.
    act(() => {
      p.ctx.publicValue.calls.rename("renamed-cloud.docx");
    });
    expect(p.ctx.internal.file?.name).toBe("renamed-cloud.docx");

    // Finish download; bytes must persist under "renamed-cloud.docx" while "previous.docx" stays intact.
    act(() => {
      bodyCtrl?.enqueue(new Uint8Array(bytesOf(9)));
      bodyCtrl?.close();
    });

    await waitFor(async () => {
      const kept = await keeper.load();
      expect(kept?.name).toBe("renamed-cloud.docx");
      expect(tagOf(kept?.bytes)).toBe(9);
    });
    const recent = await keeper.recent();
    expect(recent.map((r) => r.name)).toContain("previous.docx");
  });
});
