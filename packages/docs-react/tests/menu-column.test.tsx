import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { must } from "./fake.js";
import { files, leavePage, shown } from "./page-mount.js";

afterEach(leavePage);

/** The items and labels of a menu's panel. */
function rows(menu: Element): Element[] {
  return [
    ...menu.querySelectorAll(
      '[role="menuitem"], [role="menuitemcheckbox"], [role="menuitemradio"], [data-slot="menubar-label"]',
    ),
  ];
}

/** Expects every item and label of `menu` to keep the check column on its left, so that its
 * text starts in the column of the other items' text. */
function expectColumn(menu: Element, name: string): void {
  for (const row of rows(menu)) {
    expect(row.classList.contains("pl-8"), `${name}: ${row.textContent}`).toBe(
      true,
    );
  }
}

/** Shows the viewer with an open doc, so that no item of a menu is dimmed for want of one. */
async function opened() {
  const shownPage = shown();
  fireEvent.drop(shownPage.viewer(), {
    dataTransfer: { files: files("report.docx") },
  });
  await waitFor(() => {
    expect(shownPage.open).toHaveBeenCalled();
  });
  return shownPage;
}

describe("the check column of the viewer's menus", () => {
  it("keeps every item and label of every menu and submenu of the menu bar in it", async () => {
    const { user } = await opened();
    const seen: string[] = [];
    for (const title of ["File", "Edit", "View", "Tools", "Help"]) {
      await user.click(screen.getByRole("menuitem", { name: title }));
      const menu = await screen.findByRole("menu");
      expectColumn(menu, title);
      seen.push(title);
      const subs = [
        ...menu.querySelectorAll<HTMLElement>(
          '[aria-haspopup="menu"]:not([data-disabled])',
        ),
      ];
      for (const sub of subs) {
        const name = `${title} > ${sub.textContent}`;
        sub.focus();
        await user.keyboard("{ArrowRight}");
        const panels = await waitFor(() => {
          const all = screen.getAllByRole("menu");
          expect(all).toHaveLength(2);
          return all;
        });
        expectColumn(must(panels[1]), name);
        seen.push(name);
        await user.keyboard("{ArrowLeft}");
        await waitFor(() => {
          expect(screen.getAllByRole("menu")).toHaveLength(1);
        });
      }
      await user.keyboard("{Escape}");
      await waitFor(() => {
        expect(screen.queryByRole("menu")).toBeNull();
      });
    }
    expect(seen).toEqual([
      "File",
      "File > Export",
      "Edit",
      "View",
      "View > Zoom",
      "View > Fonts",
      "View > Theme",
      "Tools",
      "Help",
    ]);
  });

  it("parts Outline from the submenus of View with a separator", async () => {
    const { user } = await opened();
    await user.click(screen.getByRole("menuitem", { name: "View" }));
    const outline = await screen.findByRole("menuitemcheckbox", {
      name: "Outline",
    });
    expect(outline.nextElementSibling?.getAttribute("role")).toBe("separator");
  });

  it("keeps every item of the page's context menu in it", async () => {
    const { viewer } = await opened();
    viewer().dispatchEvent(
      new CustomEvent("menu", {
        detail: {
          x: 40,
          y: 50,
          link: {
            target: { kind: "external", address: "https://example.com/" },
            tooltip: null,
          },
          selected: true,
        },
        cancelable: true,
      }),
    );
    await screen.findByRole("menuitem", { name: "Open link" });
    const menu = screen.getByRole("menu", { name: "Page" });
    expect(rows(menu).length).toBeGreaterThan(2);
    expectColumn(menu, "Page");
  });
});
