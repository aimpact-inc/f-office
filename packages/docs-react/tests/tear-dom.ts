/**
 * Minimal HappyDOM bootstrap for Node-hosted `@anomaly/tear` models that mount real custom
 * elements (`<f-office-docs>`) and React trees (`<DocsProvider>`).
 *
 * Import this module FIRST before importing `@f-office/docs`, `react-dom`, or
 * `@testing-library/react`, because `FOfficeViewer` captures `HTMLElement` at module evaluation
 * time. Node's native `Response`, `ReadableStream`, `Blob`, `File`, `AbortController`,
 * `AbortSignal`, and `DOMException` are preserved so `instanceof` checks in download helpers
 * match Node's fetch/streams primitives.
 */

import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/docs/" });

const INSTALL_KEYS = [
  "window",
  "self",
  "document",
  "customElements",
  "HTMLElement",
  "HTMLDivElement",
  "HTMLSpanElement",
  "HTMLButtonElement",
  "HTMLInputElement",
  "HTMLSelectElement",
  "HTMLOptionElement",
  "HTMLAnchorElement",
  "HTMLCanvasElement",
  "HTMLTextAreaElement",
  "HTMLIFrameElement",
  "SVGElement",
  "Element",
  "Node",
  "Text",
  "Comment",
  "CharacterData",
  "Document",
  "DocumentFragment",
  "ShadowRoot",
  "EventTarget",
  "Event",
  "CustomEvent",
  "UIEvent",
  "MouseEvent",
  "KeyboardEvent",
  "PointerEvent",
  "FocusEvent",
  "InputEvent",
  "WheelEvent",
  "TouchEvent",
  "MutationObserver",
  "DOMRect",
  "DOMRectReadOnly",
  "navigator",
  "location",
  "history",
  "localStorage",
  "sessionStorage",
  "getComputedStyle",
  "requestAnimationFrame",
  "cancelAnimationFrame",
  "devicePixelRatio",
] as const;

const globalRecord = globalThis as Record<string, unknown>;
const windowRecord = win as unknown as Record<string, unknown>;

for (const key of INSTALL_KEYS) {
  const value = windowRecord[key];
  if (value === undefined) continue;
  const desc = Object.getOwnPropertyDescriptor(globalThis, key);
  if (!desc || desc.configurable) {
    Object.defineProperty(globalThis, key, {
      value,
      writable: true,
      configurable: true,
    });
  } else if (desc.writable) {
    globalRecord[key] = value;
  }
}

// HappyDOM does not always ship ResizeObserver globally; provide a benign stub.
if (typeof globalRecord["ResizeObserver"] === "undefined") {
  class StubResizeObserver {
    observe(): void {
      // No-op in headless tear trials.
    }
    unobserve(): void {
      // No-op in headless tear trials.
    }
    disconnect(): void {
      // No-op in headless tear trials.
    }
  }
  globalRecord["ResizeObserver"] = StubResizeObserver;
  windowRecord["ResizeObserver"] = StubResizeObserver;
}

// Ensure URL.createObjectURL / revokeObjectURL exist for export tests.
if (typeof URL.createObjectURL !== "function") {
  let blobSeq = 0;
  URL.createObjectURL = () => `blob:tear-${String(++blobSeq)}`;
}
if (typeof URL.revokeObjectURL !== "function") {
  URL.revokeObjectURL = () => undefined;
}

// Prevent HappyDOM from navigating `window.location` to `blob:` URLs when `useDocsExports`
// triggers programmatic `<a download>.click()`.
if (typeof HTMLAnchorElement !== "undefined") {
  HTMLAnchorElement.prototype.click = function click(): void {
    // No-op in headless tear trials.
  };
}

/** Resets document body, URL, storage, and title cleanly between tear trials. */
export function resetTearDom(url = "http://localhost/docs/"): void {
  document.body.innerHTML = "";
  document.title = "";
  delete document.documentElement.dataset["theme"];
  window.history.replaceState(null, "", url);
  window.localStorage.clear();
  window.sessionStorage.clear();
}

export { win as tearWindow };
