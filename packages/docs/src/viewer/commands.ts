/**
 * The commands of the viewer in one table, with their names and keys. The menu bar, the page
 * menu, the key handlers of the page and of the viewer element, the keys beside the menu items
 * and the Keyboard shortcuts dialog all read it, so that they cannot disagree. Ctrl is Cmd on a
 * Mac, as in Word.
 */

/** A command of the viewer. */
export type CommandId =
  | "new"
  | "open"
  | "rename"
  | "print"
  | "download"
  | "export-pdf"
  | "export-docx"
  | "export-text"
  | "export-markdown"
  | "close"
  | "copy"
  | "select-all"
  | "find"
  | "zoom-in"
  | "zoom-out"
  | "actual-size"
  | "page-menu"
  | "advanced"
  | "shortcuts"
  | "about";

/**
 * A key of a command: the key's value as `KeyboardEvent.key` gives it, in any case, whether it
 * takes the command key (Ctrl, or Cmd on a Mac), and whether it takes Shift, or works with
 * Shift or without (`any`, for a key such as `+` that needs Shift on some layouts). An
 * alternate key also works, and the menus and the dialog name the key before it.
 */
type Key = {
  readonly key: string;
  readonly command: boolean;
  readonly shift: boolean | "any";
  readonly alternate: boolean;
};

/**
 * Who takes a command's keys: the viewer page (`page`); the viewer element while the focus is
 * in it, and the page for it while the focus is elsewhere in the page and not in a field
 * (`pages`); the viewer element alone (`element`); or the browser, which turns the key into an
 * event that the element takes, such as a copy (`browser`).
 */
export type Taker = "page" | "pages" | "element" | "browser";

/** What a command needs before it can run: nothing, an open file, or text selected in it. */
type Need = "nothing" | "file" | "selection";

/** A command: its name in the menus and the dialog, its keys, who takes them, and what it
 * needs. */
type Command = {
  readonly name: string;
  readonly keys: readonly Key[];
  readonly taker: Taker;
  readonly needs: Need;
};

/** The key `key` with the command key, as `shift` says Shift, and an alternate one when
 * `alternate` is set. */
const command = (
  key: string,
  shift: Key["shift"] = false,
  alternate = false,
): Key => ({ key, command: true, shift, alternate });

/** The commands of the viewer. */
export const COMMANDS: Readonly<Record<CommandId, Command>> = {
  // New takes no key: the browser keeps Ctrl+N for a new window.
  new: { name: "New", keys: [], taker: "page", needs: "nothing" },
  open: {
    name: "Open…",
    keys: [command("o")],
    taker: "page",
    needs: "nothing",
  },
  rename: { name: "Rename", keys: [], taker: "page", needs: "file" },
  print: { name: "Print…", keys: [command("p")], taker: "page", needs: "file" },
  download: {
    name: "Download (.docx)",
    keys: [],
    taker: "page",
    needs: "file",
  },
  "export-pdf": {
    name: "PDF Document (.pdf)",
    keys: [],
    taker: "page",
    needs: "file",
  },
  "export-docx": {
    name: "Microsoft Word (.docx)",
    keys: [],
    taker: "page",
    needs: "file",
  },
  "export-text": {
    name: "Plain Text (.txt)",
    keys: [],
    taker: "page",
    needs: "file",
  },
  "export-markdown": {
    name: "Markdown (.md)",
    keys: [],
    taker: "page",
    needs: "file",
  },
  close: { name: "Close", keys: [], taker: "page", needs: "file" },
  copy: {
    name: "Copy",
    keys: [command("c")],
    taker: "browser",
    needs: "selection",
  },
  "select-all": {
    name: "Select all",
    keys: [command("a")],
    taker: "pages",
    needs: "file",
  },
  find: { name: "Find…", keys: [command("f")], taker: "pages", needs: "file" },
  "zoom-in": {
    name: "Zoom in",
    keys: [command("+", "any"), command("=", "any", true)],
    taker: "pages",
    needs: "file",
  },
  "zoom-out": {
    name: "Zoom out",
    keys: [command("-", "any")],
    taker: "pages",
    needs: "file",
  },
  "actual-size": {
    name: "Zoom to 100%",
    keys: [command("0")],
    taker: "pages",
    needs: "file",
  },
  "page-menu": {
    name: "Open the page menu",
    keys: [
      { key: "F10", command: false, shift: true, alternate: false },
      { key: "ContextMenu", command: false, shift: "any", alternate: false },
    ],
    taker: "element",
    needs: "file",
  },
  advanced: {
    name: "Advanced settings…",
    keys: [],
    taker: "page",
    needs: "nothing",
  },
  shortcuts: {
    name: "Keyboard shortcuts",
    keys: [],
    taker: "page",
    needs: "nothing",
  },
  about: { name: "About F-Office", keys: [], taker: "page", needs: "nothing" },
};

/** Whether command `id` can run while a file is open as `file` says, with text selected in it
 * as `selected` says. */
export function available(
  id: CommandId,
  file: boolean,
  selected: boolean,
): boolean {
  const { needs } = COMMANDS[id];
  return needs === "nothing" || (file && (needs === "file" || selected));
}

/** Whether the platform's command key is Cmd, as on a Mac, from the browser's user agent. */
export function commandIsCmd(userAgent: string): boolean {
  return userAgent.includes("Mac");
}

/** The keys of a key event that the table reads. */
export type KeyPress = Pick<
  KeyboardEvent,
  "key" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey"
>;

function matches(key: Key, event: KeyPress): boolean {
  return (
    event.key.toLowerCase() === key.key.toLowerCase() &&
    (event.ctrlKey || event.metaKey) === key.command &&
    (key.shift === "any" || key.shift === event.shiftKey) &&
    !event.altKey
  );
}

/** The command whose key `event` is, or null. */
export function commandOfKey(event: KeyPress): CommandId | null {
  for (const [id, { keys }] of Object.entries(COMMANDS)) {
    if (keys.some((key) => matches(key, event))) {
      return id as CommandId;
    }
  }
  return null;
}

/** Where the focus of a key event is: in the viewer element, in a field, such as a text field
 * or a list, or in a dialog. */
export type KeyPlace = {
  readonly inViewer: boolean;
  readonly inField: boolean;
  readonly inDialog: boolean;
};

/** The command that the viewer page runs for the key `event` at `place`: its own commands
 * outside a dialog, and the element's commands of the pages while the focus is elsewhere and not
 * in a field; null for the keys that others take. */
export function pageCommand(
  event: KeyPress,
  place: KeyPlace,
): CommandId | null {
  const id = commandOfKey(event);
  if (id === null || place.inDialog) {
    return null;
  }
  const { taker } = COMMANDS[id];
  const forPages = taker === "pages" && !place.inViewer && !place.inField;
  return taker === "page" || forPages ? id : null;
}

/** The names of keys that are not one character: on a Mac, and elsewhere. */
const KEY_NAMES: Readonly<Record<string, readonly [string, string]>> = {
  "+": ["+", "Plus"],
  "-": ["−", "Minus"],
  ContextMenu: ["Menu", "Menu"],
};

/** The value of `key` with a character key in capitals, such as `O` or `F10`. */
const capital = (key: Key): string =>
  key.key.length === 1 ? key.key.toUpperCase() : key.key;

/** The name of the key of `key`: its character in capitals, or its name, on a Mac and elsewhere. */
function keyName(key: Key, mac: boolean): string {
  const names = KEY_NAMES[key.key];
  return names ? names[mac ? 0 : 1] : capital(key);
}

/** The text of `key` in the platform's form: `⌘O` on a Mac, `Ctrl+O` elsewhere. */
export function keyText(key: Key, mac: boolean): string {
  const shift = key.shift === true;
  const name = keyName(key, mac);
  if (mac) {
    return `${shift ? "⇧" : ""}${key.command ? "⌘" : ""}${name}`;
  }
  return `${key.command ? "Ctrl+" : ""}${shift ? "Shift+" : ""}${name}`;
}

/** The texts of the keys of command `id` that the menus and the dialog name, in order. */
export function keyTexts(id: CommandId, mac: boolean): string[] {
  return COMMANDS[id].keys
    .filter((key) => !key.alternate)
    .map((key) => keyText(key, mac));
}

/** The ARIA names of the keys whose names in `KeyboardEvent.key` ARIA spells otherwise. */
const ARIA_NAMES: Readonly<Record<string, string>> = { "+": "Plus" };

/** The keys of command `id` that the menus name, as the attribute `aria-keyshortcuts` writes
 * them, such as `Control+O`, or undefined for a command without keys. */
export function ariaKeys(id: CommandId, mac: boolean): string | undefined {
  const keys = COMMANDS[id].keys
    .filter((key) => !key.alternate)
    .map((key) =>
      [
        key.command ? (mac ? "Meta" : "Control") : "",
        key.shift === true ? "Shift" : "",
        ARIA_NAMES[key.key] ?? capital(key),
      ]
        .filter((part) => part !== "")
        .join("+"),
    );
  return keys.length > 0 ? keys.join(" ") : undefined;
}

/** The rows of the Keyboard shortcuts dialog: the keys of each command that has keys, with
 * its name, and then the other keys of the pages. */
export function shortcutRows(mac: boolean): (readonly [string, string])[] {
  const commands = (Object.keys(COMMANDS) as CommandId[])
    .map((id) => [keyTexts(id, mac).join(", "), COMMANDS[id].name] as const)
    .filter(([keys]) => keys !== "");
  return [...commands, ...otherKeys(mac)];
}

/** The keys that are no command of a menu, with what they do, for the Keyboard shortcuts
 * dialog; the viewer element takes them. */
export function otherKeys(
  mac: boolean,
): readonly (readonly [string, string])[] {
  return [
    ["Enter, Shift+Enter", "Next and previous match in the search"],
    ["Escape", "Clear the selection or close the search"],
    ["Arrows, Page Up, Page Down, Space", "Scroll"],
    ["Home, End", "Go to the start or the end"],
    [`${mac ? "⌘" : "Ctrl"}+Click`, "Follow a link"],
  ];
}
