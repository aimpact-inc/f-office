//! The light of the flat faces of a 3-D column figure: the front, top and right side of a box
//! column, the floor, the side wall and the back wall, and the flat parts of the round and
//! pointed columns: a cylinder's top, a cut cone's top and a pyramid's faces and cut top.
//!
//! A face keeps a share of each channel of its fill, [`AMBIENT`] and [`DIFFUSE`] times the
//! cosine of the angle between the face's direction and the light, in [`STEPS`] steps: the step
//! is the whole part of the share of the steps for a full channel, at most all of them, and
//! comes back as the nearest level, a half rounded down. A face that the light meets adds a
//! white part where the light that it mirrors nears the viewer, [`HIGHLIGHT`] times the cosine
//! of the angle between the mirrored light and the viewer to the power [`SHININESS`], rounded
//! down to whole levels, at most 255 with the step. Seen from the front at a tilt and a turn of
//! 0 to 90 degrees, only a front and the back wall take a white part.
//!
//! A round column's flat parts take the light in the column's own space, where its depth is as
//! long as its width: the depth of the direction toward the light is divided by the column's
//! depth as a share of its width, and so is the depth of the direction toward the viewer.

use super::{UP, Vector, dot, unit};
use crate::samples::CornerLight;

/// The share of each channel of a fill that a face keeps without light.
const AMBIENT: f64 = 0.4;

/// The share of each channel of a fill that the light adds where it meets the face head on.
const DIFFUSE: f64 = 0.75;

/// The direction toward the light before it is made of length one: to the right, up and toward
/// the viewer.
const TOWARD_LIGHT: Vector = [0.4, 0.6, -1.0];

/// The white part where the light that a face mirrors meets the viewer head on, in levels of 0
/// to 255.
const HIGHLIGHT: f64 = 57.33;

/// The power of the cosine by which the white part falls off away from its middle.
const SHININESS: i32 = 8;

/// The steps in which a lit face keeps each channel, from none to a full channel.
const STEPS: u16 = 128;

/// The direction of a box column's front and of the back wall's face, toward the viewer.
pub(super) const FRONT: Vector = [0.0, 0.0, -1.0];

/// The direction of a box column's top and of the floor.
pub(super) const TOP: Vector = UP;

/// The direction of a box column's right side and of the side wall's face.
pub(super) const SIDE: Vector = [1.0, 0.0, 0.0];

/// The light of the flat faces of a figure: the directions toward the light and toward the
/// viewer.
#[derive(Clone, Copy)]
pub(super) struct FlatLight {
    toward_light: Vector,
    toward_viewer: Vector,
}

impl FlatLight {
    /// The light of a figure seen at the sines `view` of its turn and its tilt: the viewer
    /// looks along the direction in which the projection moves a point of depth, made of length
    /// one.
    pub(super) fn of((sin_turn, sin_tilt): (f64, f64)) -> Self {
        Self {
            toward_light: unit(TOWARD_LIGHT),
            toward_viewer: unit([sin_turn, sin_tilt, -1.0]),
        }
    }

    /// The light of the flat parts of a round column whose depth is `ratio` of its width, in
    /// its own space, seen at the sines `view` of its turn and its tilt: the depth of the
    /// direction toward the light is divided by `ratio` and the direction made of length one
    /// again; the direction toward the viewer is the direction of the projection with its depth
    /// divided by `ratio`, over the length of the direction of the projection.
    pub(super) fn own(ratio: f64, (sin_turn, sin_tilt): (f64, f64)) -> Self {
        let length = (sin_turn * sin_turn + sin_tilt * sin_tilt + 1.0).sqrt();
        Self {
            toward_light: unit([TOWARD_LIGHT[0], TOWARD_LIGHT[1], TOWARD_LIGHT[2] / ratio]),
            toward_viewer: [
                sin_turn / length,
                sin_tilt / length,
                -1.0 / (ratio * length),
            ],
        }
    }

    /// The color of a face of the fill `fill` whose direction is `normal`.
    pub(super) fn face(&self, normal: Vector, fill: [u8; 3]) -> [u8; 3] {
        let (share, white) = self.parts(normal);
        fill.map(|channel| stepped(channel, share).saturating_add(white))
    }

    /// The light of a corner of a flat part of the fill `fill` whose direction is `normal`:
    /// each channel's level in steps as the colored part, and the white part in whole levels.
    pub(super) fn corner(&self, normal: Vector, fill: [u8; 3]) -> CornerLight {
        let (share, white) = self.parts(normal);
        CornerLight {
            colored: fill.map(|channel| f64::from(stepped(channel, share))),
            white: f64::from(white),
        }
    }

    /// The share of each channel that a face whose direction is `normal` keeps, and its white
    /// part in whole levels.
    fn parts(&self, normal: Vector) -> (f64, u8) {
        let lit = dot(normal, self.toward_light);
        let share = AMBIENT + DIFFUSE * lit.max(0.0);
        let white = if lit > 0.0 {
            let light = self.toward_light;
            let mirror = [
                2.0 * lit * normal[0] - light[0],
                2.0 * lit * normal[1] - light[1],
                2.0 * lit * normal[2] - light[2],
            ];
            let facing = dot(mirror, self.toward_viewer).max(0.0);
            whole_levels(HIGHLIGHT * facing.powi(SHININESS))
        } else {
            0
        };
        (share, white)
    }
}

/// The level of `channel` at the share `share` in [`STEPS`] steps.
fn stepped(channel: u8, share: f64) -> u8 {
    let steps = f64::from(STEPS);
    let step = whole_steps((f64::from(channel) * share * steps / 255.0).min(steps));
    let level = (u32::from(step) * 255 + u32::from(STEPS / 2) - 1) / u32::from(STEPS);
    u8::try_from(level).unwrap_or(u8::MAX)
}

/// The whole part of the steps `steps`, which lie from 0 to [`STEPS`].
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the steps are clamped to 0 to 128 before the cast"
)]
fn whole_steps(steps: f64) -> u16 {
    steps.max(0.0).floor() as u16
}

/// The whole part of the levels `levels`, at most 255.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the levels are clamped to 0 to 255 before the cast"
)]
fn whole_levels(levels: f64) -> u8 {
    levels.clamp(0.0, 255.0).floor() as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DEGREE, trig};

    /// The light of a figure seen at `tilt` and `turn` degrees.
    fn seen(tilt: i64, turn: i64) -> FlatLight {
        let (sin_turn, _) = trig::sin_cos(turn * DEGREE);
        let (sin_tilt, _) = trig::sin_cos(tilt * DEGREE);
        FlatLight::of((sin_turn, sin_tilt))
    }

    #[test]
    fn keeps_every_channel_in_the_same_quantization_step_for_face_shares() {
        // The front, top, and side shares place every 8-bit channel on the same quantized step
        // as their nominal face shares.
        let light = seen(15, 20);
        for (normal, nominal) in [(FRONT, 1.008_330), (TOP, 0.764_998), (SIDE, 0.643_332)] {
            let share = AMBIENT + DIFFUSE * dot(normal, light.toward_light);
            for channel in 0..=u8::MAX {
                assert_eq!(
                    stepped(channel, share),
                    stepped(channel, nominal),
                    "{normal:?} {channel}"
                );
            }
        }
    }

    #[test]
    fn steps_the_faces_of_a_box_column_and_rounds_a_half_step_down() {
        // 4472C4 has the front 4472C5, the top 345695 and the side 2A487E in a view without a
        // white part; the step 64 of a channel of 128 is 127.5 levels, a half that rounds down.
        let light = seen(15, 20);
        let fill = [0x44, 0x72, 0xC4];
        assert_eq!(light.face(FRONT, fill), [0x44, 0x72, 0xC5]);
        assert_eq!(light.face(TOP, fill), [0x34, 0x56, 0x95]);
        assert_eq!(light.face(SIDE, fill), [0x2A, 0x48, 0x7E]);
        assert_eq!(light.face(FRONT, [0x80, 0, 0]), [0x7F, 0, 0]);
        assert_eq!(light.face(FRONT, [0xFF; 3]), [0xFF; 3]);
        assert_eq!(light.face(FRONT, [0xFD, 0x59, 0xB2]), [0xFF, 0x5A, 0xB3]);
    }

    #[test]
    fn adds_the_white_part_to_a_front_near_the_straight_view() {
        // Front colors of AE0000 near the straight-on view: the white highlight appears in the
        // green and blue channels.
        for ((tilt, turn), front) in [
            ((0, 0), [0xB9, 0x0A, 0x0A]),
            ((0, 5), [0xB6, 0x07, 0x07]),
            ((0, 10), [0xB4, 0x05, 0x05]),
            ((5, 0), [0xB5, 0x06, 0x06]),
            ((2, 2), [0xB7, 0x08, 0x08]),
            ((8, 3), [0xB3, 0x04, 0x04]),
            ((10, 5), [0xB1, 0x02, 0x02]),
            ((20, 0), [0xB0, 0x01, 0x01]),
        ] {
            assert_eq!(
                seen(tilt, turn).face(FRONT, [0xAE, 0, 0]),
                front,
                "{tilt} {turn}"
            );
        }
        // Front white-highlight levels of 800000 across view angles, falling to 0 in the default
        // (15, 20) view.
        for ((tilt, turn), white) in [
            ((0, 0), 10),
            ((5, 5), 4),
            ((0, 20), 2),
            ((15, 0), 2),
            ((5, 20), 1),
            ((15, 5), 1),
            ((15, 20), 0),
        ] {
            assert_eq!(
                seen(tilt, turn).face(FRONT, [0x80, 0, 0])[1],
                white,
                "{tilt} {turn}"
            );
        }
    }

    #[test]
    fn lights_a_round_columns_top_in_its_own_space() {
        // The top of a cylinder of 800000 in the view of a tilt of 15 and a turn of 20 degrees:
        // 480000 at the depth 40, 620000 at the depth 100 as a box column's top, and 720000 at
        // the depth 175, where a box column's top stays 620000.
        let (sin_turn, _) = trig::sin_cos(20 * DEGREE);
        let (sin_tilt, _) = trig::sin_cos(15 * DEGREE);
        let view = (sin_turn, sin_tilt);
        let fill = [0x80, 0, 0];
        assert_eq!(FlatLight::own(0.4, view).face(TOP, fill), [0x48, 0, 0]);
        assert_eq!(FlatLight::own(1.0, view).face(TOP, fill), [0x62, 0, 0]);
        assert_eq!(FlatLight::own(1.75, view).face(TOP, fill), [0x72, 0, 0]);
        assert_eq!(FlatLight::of(view).face(TOP, fill), [0x62, 0, 0]);
    }

    #[test]
    fn gives_a_corner_the_color_of_its_face() {
        let light = seen(0, 0);
        let fill = [0xAE, 0, 0];
        let corner = light.corner(FRONT, fill);
        let color = corner.colored.map(|part| part + corner.white);
        assert_eq!(color, light.face(FRONT, fill).map(f64::from));
    }

    #[test]
    fn gives_no_white_part_to_a_top_or_a_side() {
        for tilt in (0..=90).step_by(5) {
            for turn in (0..=90).step_by(5) {
                let light = seen(tilt, turn);
                assert_eq!(light.face(TOP, [0x80, 0, 0])[1], 0, "{tilt} {turn}");
                assert_eq!(light.face(SIDE, [0x80, 0, 0])[1], 0, "{tilt} {turn}");
            }
        }
    }
}
