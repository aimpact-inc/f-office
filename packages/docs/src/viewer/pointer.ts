import { commandIsCmd } from "./commands.js";
import type { Clock } from "./gesture.js";
import { followKey } from "./links.js";
import type { Anchor, HitKind, PointerInput, PointerKind } from "./protocol.js";

/** What the pointer tells its viewer, each point in CSS pixels of the viewport. */
export type PointerCalls = {
  /** A raw event of a press, for the core's input state. */
  input: (input: PointerInput) => void;
  /** A move without a press, at most once an animation frame. */
  hover: (at: Anchor) => void;
  /** A press of a mouse's or a pen's main button on a page, with its keys: true when it
   * followed a link, and the press is then no press of the core. */
  follow: (keys: { ctrlKey: boolean; metaKey: boolean }) => boolean;
};

/** The hit kinds of the elements that a press can land on, the handles first. */
const HIT_ELEMENTS: readonly (readonly [string, HitKind])[] = [
  [".handle.start", "start-handle"],
  [".handle.end", "end-handle"],
  [".page", "page"],
];

/**
 * Where a press at `at` of `scroller` landed: on a handle of the selection or a drawn page when
 * its `target` lies in one, else on a scroll bar when it lies past the scroller's client box,
 * else in the gap around the pages. An overlay scroll bar lies inside the client box, but its
 * target is the scroller.
 */
export function hitOf(
  scroller: HTMLElement,
  target: EventTarget | null,
  at: Anchor,
): HitKind {
  const element = target instanceof Element ? target : null;
  const hit = HIT_ELEMENTS.find(([selector]) => element?.closest(selector));
  if (hit) {
    return hit[1];
  }
  const [x, y] = at;
  const past = x >= scroller.clientWidth || y >= scroller.clientHeight;
  return past ? "scroll-bar" : "gap";
}

function kindOf(pointerType: string): PointerKind {
  return pointerType === "pen" || pointerType === "touch"
    ? pointerType
    : "mouse";
}

type Down = Extract<PointerInput, { kind: "down" }>;

/** Whether the viewer takes the press `down` from the browser, as the core does: the main
 * button of a mouse or a pen on a page, or any pointer on a handle. */
function claims(down: Down): boolean {
  const handle = down.hit === "start-handle" || down.hit === "end-handle";
  return (
    down.primary &&
    (handle || (down.pointer !== "touch" && down.hit === "page"))
  );
}

/** Whether the core follows the press `down`: one that the viewer takes, or a touch on a page,
 * which the browser keeps, so that it scrolls, while the core times a long press. */
function follows(down: Down): boolean {
  return (
    claims(down) ||
    (down.primary && down.pointer === "touch" && down.hit === "page")
  );
}

/**
 * Sends the raw events of the presses over `scroller` to the core, which decides what they
 * select: every press with where it landed, and for a press that the core follows, its point
 * on each animation frame, its release, and its end when the platform cancels it, takes its
 * capture or the window loses the focus. A press that the viewer takes has the pointer
 * captured; a touch on a page stays the browser's, with no `preventDefault` and no capture, so
 * that it scrolls, and the browser's cancel then ends it. Any other press is the browser's
 * alone. A touch opens no context menu. The moves without a press go to `hover`, for the
 * cursor. A press that follows a link (`follow`) is no press of the core; another press with
 * the command key (Cmd on a Mac, Ctrl elsewhere) selects a sentence.
 */
export function listenToPointer(
  scroller: HTMLElement,
  calls: PointerCalls,
  clock: Clock,
): void {
  const view = scroller.ownerDocument.defaultView;
  const mac = commandIsCmd(view?.navigator.userAgent ?? "");
  let pointer: Anchor = [0, 0];
  let pressed = false;
  let hovering = false;
  let moveFrame = false;
  let touched = false;
  const at = (event: PointerEvent): Anchor => {
    const box = scroller.getBoundingClientRect();
    return [event.clientX - box.left, event.clientY - box.top];
  };
  const nextFrame = (): void => {
    if (!moveFrame) {
      moveFrame = true;
      clock.frame(move);
    }
  };
  const move = (): void => {
    moveFrame = false;
    if (pressed) {
      calls.input({ kind: "move", at: pointer, time: clock.now() });
      nextFrame();
    }
  };
  const end = (input: PointerInput): void => {
    if (pressed) {
      pressed = false;
      view?.removeEventListener("blur", blur);
      calls.input(input);
    }
  };
  const blur = (): void => {
    end({ kind: "blur" });
  };
  const cancel = (): void => {
    end({ kind: "cancel" });
  };
  const claimPress = (event: PointerEvent, down: Down): void => {
    if (claims(down)) {
      event.preventDefault();
      capture(scroller, event.pointerId);
      scroller.focus({ preventScroll: true });
    }
    pressed = true;
    view?.addEventListener("blur", blur);
    nextFrame();
  };
  scroller.addEventListener("pointerdown", (event) => {
    if (event.pointerType === "touch" && pressed) {
      cancel();
      return;
    }
    pointer = at(event);
    const down = {
      kind: "down",
      at: pointer,
      primary: event.button === 0,
      pointer: kindOf(event.pointerType),
      shift: event.shiftKey,
      command: followKey(event, mac),
      time: clock.now(),
      hit: hitOf(scroller, event.target, pointer),
    } as const;
    touched = down.pointer === "touch";
    if (claims(down) && down.hit === "page" && calls.follow(event)) {
      event.preventDefault();
      return;
    }
    calls.input(down);
    if (follows(down)) {
      claimPress(event, down);
    }
  });
  scroller.addEventListener("pointermove", (event) => {
    pointer = at(event);
    if (pressed || hovering || event.pointerType === "touch") {
      return;
    }
    hovering = true;
    clock.frame(() => {
      hovering = false;
      calls.hover(pointer);
    });
  });
  scroller.addEventListener("pointerup", (event) => {
    end({ kind: "up", at: at(event), time: clock.now() });
  });
  scroller.addEventListener("pointercancel", cancel);
  scroller.addEventListener("lostpointercapture", cancel);
  scroller.addEventListener("contextmenu", (event) => {
    if (touched) {
      event.preventDefault();
    }
  });
}

/** Sends the pointer's later events to `element`, where the browser can. */
function capture(element: HTMLElement, pointerId: number): void {
  try {
    element.setPointerCapture(pointerId);
  } catch {
    // A pointer that is no longer active cannot be captured, and needs no capture.
  }
}
