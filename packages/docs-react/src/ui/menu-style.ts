// The looks that the menus of the menu bar and the context menus share. Every item keeps the
// column of the check mark on its left, whether it can be checked or not, so that the text of
// all the items of a menu starts in one column, as in Word's menus.

/** An item of a menu: its text starts after the check column (`pl-8`). */
export const MENU_ITEM =
  "relative flex cursor-default select-none items-center gap-2 rounded-md py-1.5 pl-8 pr-2 text-sm outline-none focus:bg-accent focus:text-accent-foreground data-[disabled]:pointer-events-none data-[disabled]:opacity-50";

/** The check column of an item: where the check mark or the dot of a checked item shows. */
export const MENU_CHECK_COLUMN =
  "absolute left-2 flex size-4 items-center justify-center";

/** The panel of a menu. */
export const MENU_PANEL =
  "f-office-docs-portal z-50 min-w-48 overflow-hidden rounded-lg border border-border bg-popover p-1 text-popover-foreground shadow-lg";

/** A line between groups of items. */
export const MENU_SEPARATOR = "-mx-1 my-1 h-px bg-border";

/** A label of a menu, whose text starts in the column of the items' text. */
export const MENU_LABEL = "py-1.5 pl-8 pr-2 text-xs text-muted-foreground";
