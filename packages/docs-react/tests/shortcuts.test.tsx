import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DocsProvider, useDocs } from "../src/docs-provider.js";
import { leavePage } from "./page-mount.js";

afterEach(leavePage);

function FocusTrigger() {
  const { calls } = useDocs();
  return (
    <button type="button" onClick={calls.focusPages}>
      Focus pages
    </button>
  );
}

describe("DocsProvider editor integration options", () => {
  it("skips global window keyboard shortcuts when shortcuts is false", () => {
    const { container, rerender } = render(
      <DocsProvider keeper={null} shortcuts={false}>
        <div>Editor surface</div>
      </DocsProvider>,
    );
    const picker = container.querySelector(
      'input[type="file"]',
    ) as HTMLInputElement;
    const click = vi.spyOn(picker, "click").mockImplementation(() => undefined);

    const suppressed = new KeyboardEvent("keydown", {
      key: "o",
      ctrlKey: true,
      bubbles: true,
      cancelable: true,
    });
    window.dispatchEvent(suppressed);
    expect(suppressed.defaultPrevented).toBe(false);
    expect(click).not.toHaveBeenCalled();

    // Re-enabling shortcuts attaches the window listener cleanly.
    rerender(
      <DocsProvider keeper={null} shortcuts>
        <div>Viewer surface</div>
      </DocsProvider>,
    );
    const active = new KeyboardEvent("keydown", {
      key: "o",
      ctrlKey: true,
      bubbles: true,
      cancelable: true,
    });
    window.dispatchEvent(active);
    expect(active.defaultPrevented).toBe(true);
    expect(click).toHaveBeenCalledTimes(1);
  });

  it("delegates calls.focusPages to onFocusPages when DocsCanvas is not mounted", () => {
    const onFocusPages = vi.fn();
    render(
      <DocsProvider keeper={null} shortcuts={false} onFocusPages={onFocusPages}>
        <FocusTrigger />
      </DocsProvider>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Focus pages" }));
    expect(onFocusPages).toHaveBeenCalledTimes(1);
  });
});
