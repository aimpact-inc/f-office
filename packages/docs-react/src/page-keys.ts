import { useEffect, useEffectEvent, type RefObject } from "react";
import type { FOfficeDocsElement } from "@f-office/docs";
import {
  pageCommand,
  type CommandId,
  type KeyPlace,
} from "@f-office/docs/chrome";

function keyPlace(
  event: KeyboardEvent,
  docs: FOfficeDocsElement | null,
): KeyPlace {
  const path = event.composedPath();
  const first = path[0];
  return {
    inViewer: docs !== null && path.includes(docs),
    inField:
      first instanceof HTMLInputElement ||
      first instanceof HTMLSelectElement ||
      first instanceof HTMLTextAreaElement,
    inDialog: path.some(
      (node) =>
        node instanceof Element && node.getAttribute("role") === "dialog",
    ),
  };
}

function idleScroll(
  event: KeyboardEvent,
  docs: FOfficeDocsElement | null,
): boolean {
  const idle =
    event.target === document.body || event.target === document.documentElement;
  const plain = !(event.ctrlKey || event.metaKey || event.altKey);
  if (
    !docs ||
    !idle ||
    !plain ||
    !docs.scrollByKey(event.key, event.shiftKey)
  ) {
    return false;
  }
  docs.focus();
  return true;
}

/** Command guard and runner for {@link useCommandKeys}. */
export type KeyCommands = {
  readonly takes: (id: CommandId) => boolean;
  readonly run: (id: CommandId) => void;
};

/**
 * Listens for page-level document shortcuts (Ctrl+O, Ctrl+P, zoom, find, etc.) and idle scroll
 * keys using React 19 `useEffectEvent` so the window listener stays stable across renders.
 * Pass `enabled = false` when another surface (such as an embedded editor) owns keyboard handling.
 */
export function useCommandKeys(
  commands: KeyCommands,
  docsRef: RefObject<FOfficeDocsElement | null>,
  enabled = true,
): void {
  const onKeyDown = useEffectEvent((event: KeyboardEvent) => {
    if (event.defaultPrevented) {
      return;
    }
    const element = docsRef.current;
    if (idleScroll(event, element)) {
      event.preventDefault();
      return;
    }
    const id = pageCommand(event, keyPlace(event, element));
    if (id !== null && commands.takes(id)) {
      event.preventDefault();
      commands.run(id);
    }
  });

  useEffect(() => {
    if (!enabled) {
      return;
    }
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [enabled]);
}
