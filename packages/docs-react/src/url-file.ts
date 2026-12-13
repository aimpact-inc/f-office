import type { DocsDownload } from "@f-office/docs";
import { useEffectEvent, useLayoutEffect } from "react";

/** Query parameter naming a same-origin DOCX file to open (`?file=URL`). */
export const FILE_PARAMETER = "file";

/** Parsed URL file request: a validated same-origin URL, or a refusal reason. */
export type AskedFile =
  | { readonly kind: "address"; readonly address: URL }
  | { readonly kind: "refused"; readonly why: string };

function otherSite(address: URL, page: URL): string {
  return `The address names a file on ${address.origin}. F-Office Docs opens files only from ${page.origin}, the site of this page.`;
}

/** Parses `?file=URL` against `page`, allowing only same-origin URLs. */
export function askedFile(search: string, page: string): AskedFile | null {
  const value = new URLSearchParams(search).get(FILE_PARAMETER);
  if (value === null || value === "") {
    return null;
  }
  const site = new URL(page);
  let address: URL;
  try {
    address = new URL(value, site);
  } catch {
    return { kind: "refused", why: `"${value}" is not an address.` };
  }
  return address.origin === site.origin
    ? { kind: "address", address }
    : { kind: "refused", why: otherSite(address, site) };
}

/** Decoded filename from the last segment of `address`. */
export function fileName(address: URL): string {
  const last = address.pathname.split("/").pop() ?? "";
  let name = last;
  try {
    name = decodeURIComponent(last);
  } catch {
    // Keep broken escape sequences verbatim.
  }
  return name || "document.docx";
}

/**
 * The server's answer for a same-origin document, whose body its readers read as it comes;
 * rejects a redirect to another site. Whether the answer holds the document is for its readers.
 */
export async function askedAnswer(
  address: URL,
  signal?: AbortSignal,
  read: typeof fetch = fetch,
): Promise<Response> {
  const response = await read(address.href, signal ? { signal } : {});
  const reached = response.url ? new URL(response.url) : address;
  if (reached.origin !== address.origin) {
    throw new Error(otherSite(reached, address));
  }
  return response;
}

/** Removes the `file` query parameter from the current URL while preserving other params. */
export function dropFileParameter(): void {
  const params = new URLSearchParams(window.location.search);
  if (!params.has(FILE_PARAMETER)) {
    return;
  }
  params.delete(FILE_PARAMETER);
  const rest = params.toString();
  window.history.replaceState(
    null,
    "",
    rest ? `?${rest}` : window.location.pathname,
  );
}

/**
 * Opens the file that `readAsked` gives as a download, once, before the browser paints the first
 * render, so that the page shows the doc's name from its first frame and never the start page
 * (using React 19 `useEffectEvent` so callbacks need not be memoized).
 */
export function useAskedFile(
  readAsked: () => AskedFile | null,
  open: (name: string, download: DocsDownload) => void,
  refuse: (why: string) => void,
): void {
  const onOpen = useEffectEvent(open);
  const onRefuse = useEffectEvent(refuse);
  useLayoutEffect(() => {
    const asked = readAsked();
    if (asked?.kind === "refused") {
      onRefuse(asked.why);
    }
    if (asked?.kind !== "address") {
      return;
    }
    const stop = new AbortController();
    onOpen(fileName(asked.address), {
      response: askedAnswer(asked.address, stop.signal),
    });
    return () => {
      stop.abort();
    };
  }, [readAsked]);
}
