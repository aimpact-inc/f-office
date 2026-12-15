//! The pointer's input: the raw events that a shell sends, and the input state that turns them
//! into a selection. The shell only says where a press landed (`HitKind`), because that test is
//! the platform's; the core decides what each event does, from the time that each event
//! carries, since it has no clock of its own.

use crate::{Reach, Unit, Viewer};

/// The longest time between two presses of quick clicks, in milliseconds, unless the shell
/// gives the system's own ([`Viewer::set_click_time`]).
pub const CLICK_TIME: f64 = 500.0;
/// The farthest that two presses of quick clicks lie apart, in CSS pixels.
const CLICK_DISTANCE: f64 = 4.0;
/// How far a press moves before it selects, in CSS pixels.
pub const DRAG_START: f64 = 4.0;
/// How long a touch stays still before it selects the word under it, in milliseconds.
pub const LONG_PRESS: f64 = 500.0;
/// How far a touch may move and still be a tap or a long press, in CSS pixels; a finger moves
/// more than a mouse while it rests.
pub const TOUCH_STILL: f64 = 10.0;

/// The kind of pointer of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerKind {
    /// A mouse or a touchpad.
    Mouse,
    /// A pen.
    Pen,
    /// A finger on a touch screen.
    Touch,
}

/// Where a press landed, as the shell finds it (**Hit kind**).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitKind {
    /// A drawn page.
    Page,
    /// The space of the scroll area around and between the pages.
    Gap,
    /// A scroll bar.
    ScrollBar,
    /// The handle of the selection's start, which the shell shows after a touch selects.
    StartHandle,
    /// The handle of the selection's end.
    EndHandle,
}

/// A press of a pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Down {
    /// The point of the viewport in CSS pixels.
    pub at: (f64, f64),
    /// Whether the main button pressed, which a touch and a pen's tip are.
    pub primary: bool,
    /// The kind of pointer.
    pub pointer: PointerKind,
    /// Whether Shift was held.
    pub shift: bool,
    /// Whether the command key was held: Ctrl, or Cmd on a Mac.
    pub command: bool,
    /// The time in milliseconds, on the shell's clock.
    pub time: f64,
    /// Where it landed.
    pub hit: HitKind,
}

/// A raw event of the pointer, as the shell sends it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerEvent {
    /// A press.
    Down(Down),
    /// The pointer's point during a press, which the shell sends at least once each animation
    /// frame of the press, so that a press held near an edge scrolls on.
    Move {
        /// The point of the viewport in CSS pixels.
        at: (f64, f64),
        /// The time in milliseconds, on the shell's clock.
        time: f64,
    },
    /// The end of a press.
    Up {
        /// The point of the viewport in CSS pixels.
        at: (f64, f64),
        /// The time in milliseconds, on the shell's clock.
        time: f64,
    },
    /// The platform took the pointer away: the press was cancelled or lost its capture.
    Cancel,
    /// The window lost the focus, as when the user switched to another window during a press.
    Blur,
}

/// What an event did: whether the selection or the scroll changed, and whether it ended a
/// press of the viewer, after which the shell asks for the selected text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Handled {
    /// Whether the selection or the scroll changed.
    pub changed: bool,
    /// Whether a press of the viewer ended.
    pub ended: bool,
}

/// The input state of the pointer (**Input state**).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Input {
    /// No press.
    #[default]
    Idle,
    /// A press that the browser handles: on the gap or a scroll bar, of another button, or of
    /// a touch, which scrolls.
    Browser,
    /// A press on a page that has not moved by [`DRAG_START`] yet: it selects nothing until it
    /// does, and its release is a click, which clears the selection.
    Pending {
        /// Where it began.
        at: (f64, f64),
    },
    /// A touch on a page that has not moved by [`TOUCH_STILL`]: held for [`LONG_PRESS`], it
    /// selects the word under it, and released sooner it is a tap, which clears the selection.
    /// A touch that moves farther is the browser's, which scrolls.
    Touching {
        /// Where it began.
        at: (f64, f64),
        /// When it began, in milliseconds.
        time: f64,
    },
    /// A press that selects, with the time of its last event.
    Selecting {
        /// The time of its last event in milliseconds.
        time: f64,
        /// What the press adds to the pointer's point: on a handle, the way from the pointer to
        /// the middle of its caret, so that the handle moves that point and not the one under
        /// the finger; else nothing.
        offset: (f64, f64),
    },
}

impl Input {
    /// A press that selects from `time`, with no offset.
    fn selecting(time: f64) -> Self {
        Self::Selecting {
            time,
            offset: (0.0, 0.0),
        }
    }
}

/// The last press of the viewer, which the next counts its quick clicks from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Click {
    time: f64,
    at: (f64, f64),
    count: u32,
}

impl Viewer {
    /// Takes a raw event of the pointer. A press of the main button of a mouse or a pen on a
    /// page is the viewer's: a double or a triple click, a click with the command key, which
    /// selects a sentence, or a press with Shift on a selection, selects at once; another press selects only once it moves by more than [`DRAG_START`],
    /// and its release without that move clears the selection. A touch on a page selects the
    /// word under it when held still for [`LONG_PRESS`], and clears the selection as a tap; a
    /// touch that moves is the browser's. A press on a handle of the selection, with any
    /// pointer, moves that end. Any other press is the browser's and changes nothing. A cancel
    /// and a blur end any press and keep the selection.
    pub fn pointer(&mut self, event: PointerEvent) -> Handled {
        let before = (self.selection, self.scroll);
        let ended = match event {
            PointerEvent::Down(down) => self.press(down),
            PointerEvent::Move { at, time } => {
                self.moved(at, time);
                false
            }
            PointerEvent::Up { at, time } => {
                self.moved(at, time);
                self.released()
            }
            PointerEvent::Cancel | PointerEvent::Blur => self.end_press(),
        };
        Handled {
            changed: (self.selection, self.scroll) != before,
            ended,
        }
    }

    /// Sets the longest time between two presses of quick clicks, the system's when the shell
    /// knows it.
    pub fn set_click_time(&mut self, milliseconds: f64) {
        self.click_time = milliseconds.max(0.0);
    }

    /// Takes a press, and returns whether it ended a press whose release did not come.
    fn press(&mut self, down: Down) -> bool {
        let ended = self.end_press();
        self.input = match down.hit {
            _ if !down.primary => Input::Browser,
            HitKind::StartHandle | HitKind::EndHandle => self.grab_end(down),
            HitKind::Page if down.pointer == PointerKind::Touch => Input::Touching {
                at: down.at,
                time: down.time,
            },
            HitKind::Page => self.click(down),
            HitKind::Gap | HitKind::ScrollBar => Input::Browser,
        };
        ended
    }

    /// The state of a press of a mouse or a pen on a page. In caret mode, a single press puts
    /// the caret under it at once, and selects from there only once it moves by more than
    /// [`DRAG_START`]: a press that stays still, also at an edge of the viewport, neither
    /// selects nor scrolls.
    fn click(&mut self, down: Down) -> Input {
        let clicks = self.count_clicks(down.at, down.time);
        let extend = down.shift && self.selection.is_some();
        let unit = Unit::of_press(clicks, down.command);
        if extend || unit != Unit::Grapheme {
            self.pointer_down(down.at, unit, extend);
            return Input::selecting(down.time);
        }
        if self.caret_mode {
            self.pointer_down(down.at, unit, false);
        }
        Input::Pending { at: down.at }
    }

    /// The state of a press on a handle: the selection's other end becomes the anchor, and the
    /// press selects from the middle of the handle's caret. A handle of no selection, or whose
    /// caret lies on no page near the viewport, is the browser's.
    fn grab_end(&mut self, down: Down) -> Input {
        let start = down.hit == HitKind::StartHandle;
        let (Some((anchor, focus)), Some(caret)) = (self.selection, self.end_point(start)) else {
            return Input::Browser;
        };
        let (first, last) = if focus.at < anchor.at {
            (focus, anchor)
        } else {
            (anchor, focus)
        };
        self.selection = Some(if start { (last, first) } else { (first, last) });
        self.pointer_down(caret, Unit::Grapheme, true);
        Input::Selecting {
            time: down.time,
            offset: (caret.0 - down.at.0, caret.1 - down.at.1),
        }
    }

    /// The number of quick clicks in one place that a press at `at` at `time` ends.
    fn count_clicks(&mut self, at: (f64, f64), time: f64) -> u32 {
        let count = match self.last_click {
            Some(last)
                if time - last.time <= self.click_time
                    && distance(at, last.at) <= CLICK_DISTANCE =>
            {
                last.count + 1
            }
            _ => 1,
        };
        self.last_click = Some(Click { time, at, count });
        count
    }

    /// Moves the pointer of a press to `at`: a pending press that moved far enough starts to
    /// select from where it began, a touch becomes a long press or the browser's, and a
    /// selecting press moves the focus and scrolls near an edge by the time since its last
    /// event.
    fn moved(&mut self, at: (f64, f64), time: f64) {
        match self.input {
            Input::Pending { at: start } if distance(at, start) > DRAG_START => {
                if self.press.is_none() {
                    self.pointer_down(start, Unit::Grapheme, false);
                }
                self.input = Input::selecting(time);
            }
            Input::Touching { at: start, .. } if distance(at, start) > TOUCH_STILL => {
                self.input = Input::Browser;
            }
            Input::Touching {
                at: start,
                time: began,
            } if time - began >= LONG_PRESS => {
                self.pointer_down(start, Unit::Word, false);
                self.input = Input::selecting(time);
            }
            _ => {}
        }
        if let Input::Selecting { time: last, offset } = self.input {
            self.pointer_move(at.0 + offset.0, at.1 + offset.1);
            self.drag_scroll(time - last);
            self.input = Input::Selecting { time, offset };
        }
    }

    /// Ends a press at its release, and returns whether it was the viewer's. A pending press
    /// is a click and a touch a tap: it clears the selection and makes the story under it the
    /// one of Ctrl+A. In caret mode, a click keeps the caret that its press put, even when the
    /// view scrolled under the pointer since.
    fn released(&mut self) -> bool {
        match std::mem::take(&mut self.input) {
            Input::Pending { .. } if self.press.take().is_some() => true,
            Input::Pending { at } | Input::Touching { at, .. } => {
                if let Some(place) = self.text_place(at, Reach::Part) {
                    self.pressed_story = place.story;
                    if self.caret_mode {
                        self.selection = Some((place, place));
                        self.goal_x = None;
                        return true;
                    }
                }
                if !self.caret_mode {
                    self.clear_selection();
                }
                true
            }
            Input::Selecting { .. } => {
                self.pointer_up();
                true
            }
            Input::Idle | Input::Browser => false,
        }
    }

    /// Ends any press without its release, keeping the selection, and returns whether it was
    /// the viewer's.
    fn end_press(&mut self) -> bool {
        self.pointer_up();
        matches!(
            std::mem::take(&mut self.input),
            Input::Pending { .. } | Input::Touching { .. } | Input::Selecting { .. }
        )
    }
}

/// The distance between two points.
fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}
