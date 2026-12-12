import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { vi } from "vitest";
import { FOfficeDocsElement } from "@f-office/docs";
import { DocsApp, type DocsAppProps } from "../src/docs-app.js";
import type { Keeper } from "../src/keep.js";
import { must } from "./fake.js";

/** A worker stub that only records posted message kinds and termination. */
export class SilentWorker {
  onmessage: ((event: MessageEvent) => void) | null = null;
  readonly sent: string[] = [];
  postMessage(message: { kind: string }): void {
    this.sent.push(message.kind);
  }
  terminate(): void {
    this.sent.push("terminate");
  }
}

/** Creates 1-byte test `File` objects with the given names. */
export function files(...names: string[]): File[] {
  return names.map((name) => new File(["x"], name));
}

/** Mounts `<DocsApp />` with a silent worker and spy on `open`. */
export function shown(keeper?: Keeper, extraProps?: Partial<DocsAppProps>) {
  const worker = new SilentWorker();
  FOfficeDocsElement.createWorker = () => worker;
  const open = vi
    .spyOn(FOfficeDocsElement.prototype, "open")
    .mockResolvedValue(1);
  const user = userEvent.setup();
  const page = render(
    <DocsApp
      syncDocumentTitle
      {...(keeper !== undefined ? { keeper } : {})}
      {...extraProps}
    />,
  );
  const viewer = () =>
    must(page.container.querySelector<FOfficeDocsElement>("f-office-docs"));
  const picker = () =>
    must(page.container.querySelector<HTMLInputElement>('input[type="file"]'));
  const menu = async (title: string, item: string) => {
    await user.click(screen.getByRole("menuitem", { name: title }));
    await user.click(await screen.findByRole("menuitem", { name: item }));
  };
  return { ...page, worker, open, user, viewer, picker, menu };
}

/** Tears down rendered UI and resets browser globals between tests. */
export function leavePage(): void {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.history.replaceState(null, "", "/");
  window.localStorage.clear();
  window.sessionStorage.clear();
  delete document.documentElement.dataset["theme"];
  document.title = "";
}
