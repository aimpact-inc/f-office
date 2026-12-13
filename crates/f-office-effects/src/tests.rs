use super::*;

/// A pie of four slices in a picture of 1140 × 640 pixels, seen at a tilt of 30 degrees with
/// an angle of view of 15 degrees.
fn picture() -> Picture {
    let colors = [
        [68, 114, 196],
        [237, 125, 49],
        [165, 165, 165],
        [255, 192, 0],
    ];
    let swings = [210, 82, 36, 32].map(|degrees| degrees * DEGREE);
    let mut start = -90 * DEGREE;
    let slices = swings
        .iter()
        .zip(colors)
        .map(|(&swing, color)| {
            let slice = Slice {
                start: Angle(start),
                swing: Angle(swing),
                color,
                explosion: 0,
                outline: None,
                gradient: None,
            };
            start += swing;
            slice
        })
        .collect();
    Picture {
        width: 1140,
        height: 640,
        scene: Scene::Pie(Pie {
            tilt: Angle(30 * DEGREE),
            angle_of_view: Angle(15 * DEGREE),
            thickness: Share::ratio(24, 100).unwrap(),
            margin: Share::ratio(139, 10_000).unwrap(),
            slices,
        }),
    }
}

/// The alpha of each pixel of `pixels`, row by row.
fn alphas(pixels: &[u8]) -> Vec<u8> {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|[_, _, _, alpha]| *alpha)
        .collect()
}

#[test]
fn reads_the_bytes_that_it_writes() {
    let mut picture = picture();
    if let Scene::Pie(pie) = &mut picture.scene
        && let Some(first) = pie.slices.first_mut()
    {
        first.explosion = 25;
    }
    assert_eq!(bytes::read(&picture.encode()), Some(picture));
}

#[test]
fn pulls_out_3d_pie_slices_and_shifts_slice_top_points() {
    let mut exploded = picture();
    if let Scene::Pie(pie) = &mut exploded.scene {
        for slice in &mut pie.slices {
            slice.explosion = 25;
        }
    }
    let half = Share::ratio(1, 2).unwrap();
    let plain = picture().top_point(Angle(0), half).unwrap();
    let shifted = exploded.slice_top_point(Angle(0), half, 25).unwrap();
    let unpulled = exploded.slice_top_point(Angle(0), half, 0).unwrap();
    // At 25% explosion, the pulled slice's midpoint sits at (0.5 + 0.25) / 1.25 = 0.60 of the
    // outer radius, further right than the unexploded 0.50 and the unpulled 0.40.
    assert!(shifted.across.hundred_thousandths() > plain.across.hundred_thousandths());
    assert!(plain.across.hundred_thousandths() > unpulled.across.hundred_thousandths());
    let Rgba { pixels, .. } = draw(&exploded.encode(), u64::MAX).unwrap();
    assert!(alphas(&pixels).contains(&255));
}

#[test]
fn refuses_bytes_that_are_not_a_picture() {
    let mut data = picture().encode();
    assert_eq!(bytes::read(&data[..data.len() - 1]), None);
    data.push(0);
    assert_eq!(bytes::read(&data), None);
    assert_eq!(draw(b"FEFP0", u64::MAX), Err(DrawError::Unreadable));
    let mut unknown_scene = picture().encode();
    if let Some(kind) = unknown_scene.get_mut(13) {
        *kind = 0;
    }
    assert_eq!(bytes::read(&unknown_scene), None);
}

#[test]
fn refuses_a_picture_above_the_limit() {
    let data = picture().encode();
    assert_eq!(draw(&data, 1140 * 640 * 4 - 1), Err(DrawError::Limit));
    assert!(draw(&data, 1140 * 640 * 4).is_ok());
}

#[test]
fn takes_shares_rounded_down_and_refuses_shares_of_nothing() {
    assert_eq!(Share::ratio(1, 3), Some(Share(33_333)));
    assert_eq!(Share::ratio(1, 0), None);
    assert_eq!(Share::ratio(-1, 2), None);
    assert_eq!(Share::ratio(i64::MAX, 1), None);
}

#[test]
fn places_points_of_the_top_face_in_perspective() {
    let picture = picture();
    let half = Share::ratio(1, 2).unwrap();
    let at = |degrees: i64| {
        let point = picture.top_point(Angle(degrees * DEGREE), half).unwrap();
        (
            point.across.hundred_thousandths(),
            point.down.hundred_thousandths(),
        )
    };
    // The shares of the camera's projection, worked out apart from this crate.
    for (degrees, (across, down)) in [
        (0, (72_890, 33_051)),
        (90, (50_000, 53_790)),
        (180, (27_110, 33_051)),
        (300, (60_592, 17_975)),
    ] {
        let (x, y) = at(degrees);
        assert!(
            x.abs_diff(across) <= 2 && y.abs_diff(down) <= 2,
            "{degrees}: {x} {y}"
        );
    }
    let center = picture
        .top_point(Angle(0), Share::ratio(0, 1).unwrap())
        .unwrap();
    assert_eq!(center.across.hundred_thousandths(), 50_000);
    let empty = Picture {
        width: 0,
        ..picture
    };
    assert_eq!(empty.top_point(Angle(0), half), None);
}

#[test]
fn places_outer_rim_on_bottom_in_front_and_top_in_back() {
    let picture = picture();
    let full = Share::ratio(1, 1).unwrap();
    let front_top = picture.top_point(Angle(90 * DEGREE), full).unwrap();
    let front_rim = picture.slice_rim_point(Angle(90 * DEGREE), 0).unwrap();
    assert_eq!(front_rim.across, front_top.across);
    assert!(front_rim.down.hundred_thousandths() > front_top.down.hundred_thousandths());
    let back_top = picture.top_point(Angle(270 * DEGREE), full).unwrap();
    let back_rim = picture.slice_rim_point(Angle(270 * DEGREE), 0).unwrap();
    assert_eq!(back_rim, back_top);
}

#[test]
fn draws_orthographic_3d_pie_and_projects_top_points_symmetrically() {
    let mut ortho = picture();
    if let Scene::Pie(pie) = &mut ortho.scene {
        pie.angle_of_view = Angle(0);
    }
    let rendered = draw(&ortho.encode(), 1140 * 640 * 4).expect("orthographic pie renders");
    assert_eq!(rendered.pixels.len(), 1140 * 640 * 4);
    assert!(
        rendered
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] == 255)
    );
    let half = Share::ratio(1, 2).unwrap();
    let right = ortho.top_point(Angle(0), half).unwrap();
    let left = ortho.top_point(Angle(180 * DEGREE), half).unwrap();
    assert_eq!(right.down, left.down);
    assert!(
        (right.across.hundred_thousandths() + left.across.hundred_thousandths()).abs_diff(100_000)
            <= 2
    );
}

#[test]
fn refuses_a_picture_without_pixels() {
    let mut picture = picture();
    picture.width = 0;
    assert_eq!(draw(&picture.encode(), u64::MAX), Err(DrawError::Unfit));
}

#[test]
fn computes_sines_and_cosines_as_the_platform_within_a_tiny_error() {
    for degrees in -720..=720 {
        let (sin, cos) = trig::sin_cos(degrees * DEGREE / 4);
        let radians = f64::from(i32::try_from(degrees).unwrap()).to_radians() / 4.0;
        assert!((sin - radians.sin()).abs() < 1e-15, "{degrees}");
        assert!((cos - radians.cos()).abs() < 1e-15, "{degrees}");
    }
}

#[test]
fn draws_the_pie_inside_the_picture_less_its_margin() {
    let Rgba {
        width,
        height,
        pixels,
    } = draw(&picture().encode(), u64::MAX).unwrap();
    assert_eq!((width, height), (1140, 640));
    let alpha = alphas(&pixels);
    let rows: Vec<usize> = (0..640)
        .filter(|&row| alpha[row * 1140..(row + 1) * 1140].iter().any(|&a| a > 0))
        .collect();
    let columns: Vec<usize> = (0..1140)
        .filter(|&column| (0..640).any(|row| alpha[row * 1140 + column] > 0))
        .collect();
    let height_shown = rows.last().unwrap() - rows.first().unwrap() + 1;
    assert!((619..=624).contains(&height_shown), "{height_shown}");
    assert!(columns.len() < 1100, "{}", columns.len());
}

#[test]
fn gives_edge_pixels_one_of_nine_alphas_and_the_top_its_lit_color() {
    let pixels = draw(&picture().encode(), u64::MAX).unwrap().pixels;
    let alpha = alphas(&pixels);
    assert!(alpha.iter().all(|a| samples_alpha().contains(a)));
    assert!(alpha.contains(&127) && alpha.contains(&0) && alpha.contains(&255));
    let middle = (200 * 1140 + 700) * 4;
    // The light gives the top of 68, 114, 196 a little less than its color.
    assert_eq!(&pixels[middle..middle + 4], &[67, 112, 193, 255]);
}

fn samples_alpha() -> [u8; 9] {
    [0, 32, 64, 96, 127, 159, 191, 223, 255]
}

#[test]
fn lights_the_wall_more_on_the_left_than_on_the_right() {
    let pixels = draw(&picture().encode(), u64::MAX).unwrap().pixels;
    // The pixel of each column two rows above the figure's lower edge.
    let wall = |column: usize| {
        let bottom = (0..640)
            .rev()
            .find(|row| pixels[(row * 1140 + column) * 4 + 3] == 255)
            .unwrap();
        let at = ((bottom - 2) * 1140 + column) * 4;
        pixels[at..at + 4].to_vec()
    };
    assert_eq!(wall(570), [37, 62, 107, 255]);
    // From the middle to the right, the wall keeps its color without light alone.
    assert_eq!(wall(1000), [26, 44, 76, 255]);
}

/// The place of `x` and `y` pixels, in 1,024ths, from the picture's top left corner.
fn place(x: f64, y: f64) -> Place {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the test's places are small"
    )]
    let units = |pixels: f64| PixelLength((pixels * 1024.0).round() as i64);
    Place {
        x: units(x),
        y: units(y),
    }
}

/// A rectangle's contour from `left` and `top` to `right` and `bottom`, in pixels.
fn rectangle(left: f64, top: f64, right: f64, bottom: f64) -> Vec<Segment> {
    vec![
        Segment::MoveTo(place(left, top)),
        Segment::LineTo(place(right, top)),
        Segment::LineTo(place(right, bottom)),
        Segment::LineTo(place(left, bottom)),
        Segment::Close,
    ]
}

/// The shadow of a rectangle of 60 × 20 pixels in a picture of 100 × 60, at 43% of black,
/// blurred by a standard deviation of `sigma` pixels.
fn shadow(left: f64, sigma: f64) -> Picture {
    #[expect(clippy::cast_possible_truncation, reason = "the test's blur is small")]
    let blur = PixelLength((sigma * 1024.0).round() as i64);
    Picture {
        width: 100,
        height: 60,
        scene: Scene::Shadow(Shadow {
            outlines: vec![Outline {
                segments: rectangle(left, 20.0, left + 60.0, 40.0),
                rule: FillRule::NonZero,
                stroke: PixelLength::ZERO,
            }],
            mask: None,
            blur,
            dilate: PixelLength::ZERO,
            color: [0, 0, 0],
            opacity: Share::ratio(43, 100).unwrap(),
        }),
    }
}

#[test]
fn draws_a_quadratic_curve_as_its_cubic_curve() {
    // The controls of the cubic curve lie two thirds of the way from the ends to the
    // quadratic curve's control.
    let quarter = |curve: Segment| {
        let mut picture = shadow(20.0, 1.0);
        if let Scene::Shadow(shadow) = &mut picture.scene {
            shadow.outlines = vec![Outline {
                segments: vec![Segment::MoveTo(place(20.0, 10.0)), curve, Segment::Close],
                rule: FillRule::NonZero,
                stroke: PixelLength::ZERO,
            }];
        }
        draw(&picture.encode(), u64::MAX).unwrap().pixels
    };
    let quadratic = quarter(Segment::QuadTo(place(80.0, 10.0), place(80.0, 49.0)));
    let cubic = quarter(Segment::CubicTo(
        place(60.0, 10.0),
        place(80.0, 23.0),
        place(80.0, 49.0),
    ));
    assert_eq!(quadratic, cubic);
    assert!(alphas(&quadratic).iter().any(|&alpha| alpha > 0));
}

#[test]
fn reads_the_bytes_of_a_shadow_that_it_writes() {
    let mut picture = shadow(20.0, 2.0);
    if let Scene::Shadow(shadow) = &mut picture.scene {
        shadow.outlines.push(Outline {
            segments: vec![
                Segment::MoveTo(place(1.0, 2.0)),
                Segment::CubicTo(place(3.0, 4.0), place(5.0, 6.0), place(7.0, 8.0)),
                Segment::QuadTo(place(9.0, 10.0), place(11.0, 12.0)),
                Segment::Close,
            ],
            rule: FillRule::EvenOdd,
            stroke: PixelLength::ratio(3, 2).unwrap(),
        });
    }
    let data = picture.encode();
    assert_eq!(bytes::read(&data), Some(picture));
    assert_eq!(bytes::read(&data[..data.len() - 1]), None);
}

#[test]
fn covers_a_sharp_shadow_by_the_samples_of_each_pixel() {
    let Rgba { pixels, .. } = draw(&shadow(20.5, 0.0).encode(), u64::MAX).unwrap();
    let alpha = alphas(&pixels);
    let at = |column: usize, row: usize| alpha[row * 100 + column];
    // 255 times 43% is 109.65; the left edge halves the samples of column 20.
    assert_eq!(at(50, 30), 110);
    assert_eq!(at(20, 30), 55);
    assert_eq!(at(19, 30), 0);
    assert_eq!(at(50, 19), 0);
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|[r, g, b, _]| [r, g, b] == [&0, &0, &0])
    );
}

#[test]
fn blurs_a_shadow_by_a_gaussian_that_halves_the_cover_at_its_edge() {
    let alpha = alphas(&draw(&shadow(20.0, 2.0).encode(), u64::MAX).unwrap().pixels);
    let at = |column: usize, row: usize| i32::from(alpha[row * 100 + column]);
    assert_eq!(at(50, 30), 110);
    // At the middles of the columns either side of the left edge, half a pixel away, a
    // Gaussian of 2 pixels covers 0.599 and 0.401 of 110.
    assert!((at(20, 30) - 66).abs() <= 1, "{}", at(20, 30));
    assert!((at(19, 30) - 44).abs() <= 1, "{}", at(19, 30));
    // Three standard deviations out, the blur reaches no further.
    assert_eq!(at(13, 30), 0);
    assert_eq!(at(50, 13), 0);
    // The blur is the same on each side.
    assert_eq!(at(20, 30), at(79, 30));
    assert_eq!(at(50, 20), at(50, 39));
}

#[test]
fn casts_a_shadow_from_every_outline_by_its_rule() {
    let mut picture = shadow(20.0, 0.0);
    if let Scene::Shadow(shadow) = &mut picture.scene {
        // A ring around the rectangle and the rectangle inside it: the rule leaves the ring's
        // hole uncovered, and the rectangle covers it.
        let mut ring = rectangle(10.0, 10.0, 90.0, 50.0);
        ring.extend(rectangle(15.0, 15.0, 85.0, 45.0));
        shadow.outlines.push(Outline {
            segments: ring,
            rule: FillRule::EvenOdd,
            stroke: PixelLength::ZERO,
        });
    }
    let alpha = alphas(&draw(&picture.encode(), u64::MAX).unwrap().pixels);
    let at = |column: usize, row: usize| alpha[row * 100 + column];
    assert_eq!(at(12, 30), 110);
    assert_eq!(at(17, 30), 0);
    assert_eq!(at(50, 30), 110);
    assert_eq!(at(5, 30), 0);
}

#[test]
fn gives_no_top_point_in_a_shadow() {
    let half = Share::ratio(1, 2).unwrap();
    assert_eq!(shadow(20.0, 2.0).top_point(Angle(0), half), None);
}

#[test]
fn refuses_a_shadow_whose_blur_is_too_wide() {
    let picture = shadow(20.0, 5_000.0);
    assert_eq!(draw(&picture.encode(), u64::MAX), Err(DrawError::Unfit));
    let picture = shadow(20.0, -1.0);
    assert_eq!(draw(&picture.encode(), u64::MAX), Err(DrawError::Unfit));
}

#[test]
fn expands_a_stroked_outline_by_half_the_stroke_width_with_round_corners() {
    let mut picture = shadow(20.0, 0.0);
    if let Scene::Shadow(shadow) = &mut picture.scene {
        shadow.opacity = Share::ratio(1, 1).unwrap();
        // A 4-pixel stroke expands the 20..80 by 20..40 rectangle by 2 pixels on each side.
        shadow.outlines[0].stroke = PixelLength::ratio(4, 1).unwrap();
    }
    let alpha = alphas(&draw(&picture.encode(), u64::MAX).unwrap().pixels);
    let at = |column: usize, row: usize| alpha[row * 100 + column];
    // Inside the expanded band along the left edge (columns 18 and 19) is fully covered, and
    // column 17 lies outside.
    assert_eq!(at(19, 30), 255);
    assert_eq!(at(18, 30), 255);
    assert_eq!(at(17, 30), 0);
    // At the top-left corner (20, 20), pixel (18, 18) has center (18.5, 18.5), distance sqrt(4.5)
    // = 2.12 px > 2 px, so a round join leaves its corner samples uncovered (less than full).
    assert!(at(18, 18) < 255);
    assert!(at(18, 18) > 0);
}

#[test]
fn refuses_a_shadow_outline_whose_stroke_is_unfit() {
    let mut negative = shadow(20.0, 0.0);
    if let Scene::Shadow(shadow) = &mut negative.scene {
        shadow.outlines[0].stroke = PixelLength::ratio(-1, 1).unwrap();
    }
    assert_eq!(draw(&negative.encode(), u64::MAX), Err(DrawError::Unfit));
    let mut huge = shadow(20.0, 0.0);
    if let Scene::Shadow(shadow) = &mut huge.scene {
        shadow.outlines[0].stroke = PixelLength::ratio(5_000, 1).unwrap();
    }
    assert_eq!(draw(&huge.encode(), u64::MAX), Err(DrawError::Unfit));
}

#[test]
fn reads_and_draws_picture_mask_shadows_with_outlines_opacity_and_rotation() {
    let full = Share::ratio(1, 1).unwrap();
    let half = Share::ratio(1, 2).unwrap();
    let zero = Share::ratio(0, 1).unwrap();
    let mut ring = rectangle(10.0, 10.0, 90.0, 50.0);
    ring.extend(rectangle(15.0, 15.0, 85.0, 45.0));
    let mask = PictureMask {
        source: MaskSource::Image {
            format: MaskFormat::Png,
            data: vec![1, 2, 3, 4],
        },
        opacity: half,
        origin: place(20.0, 20.0),
        across: place(80.0, 20.0),
        down: place(20.0, 40.0),
        clip: [zero, zero, full, full],
    };
    let picture = Picture {
        width: 100,
        height: 60,
        scene: Scene::Shadow(Shadow {
            outlines: vec![Outline {
                segments: ring,
                rule: FillRule::EvenOdd,
                stroke: PixelLength::ZERO,
            }],
            mask: Some(mask),
            blur: PixelLength::ZERO,
            dilate: PixelLength::ZERO,
            color: [0, 0, 0],
            opacity: Share::ratio(43, 100).unwrap(),
        }),
    };
    let encoded = picture.encode();
    assert_eq!(bytes::read(&encoded), Some(picture));
    assert_eq!(draw(&encoded, u64::MAX), Err(DrawError::Unfit));
    // Two columns in the source mask: left half clear (0), right half opaque (255).
    let Rgba { pixels, .. } = draw_with(&encoded, u64::MAX, |format, data, _| {
        assert_eq!(format, MaskFormat::Png);
        assert_eq!(data, &[1, 2, 3, 4]);
        Ok(AlphaChannel {
            width: 2,
            height: 1,
            alphas: vec![0, 255],
        })
    })
    .unwrap();
    let alpha = alphas(&pixels);
    let at = |column: usize, row: usize| alpha[row * 100 + column];
    // Border ring has full cover (110), clear gap is 0, clear left half is 0, opaque right half
    // scaled by 50% picture opacity is 55.
    assert_eq!(
        [at(12, 30), at(17, 30), at(25, 30), at(75, 30)],
        [110, 0, 0, 55]
    );
}

#[test]
fn draws_opaque_picture_mask_without_image_decoder() {
    let full = Share::ratio(1, 1).unwrap();
    let half = Share::ratio(1, 2).unwrap();
    let zero = Share::ratio(0, 1).unwrap();
    let picture = Picture {
        width: 40,
        height: 40,
        scene: Scene::Shadow(Shadow {
            outlines: Vec::new(),
            mask: Some(PictureMask {
                source: MaskSource::Opaque,
                opacity: half,
                // Rotated 90° CW: origin (30, 10), across (30, 30), down (10, 10).
                origin: place(30.0, 10.0),
                across: place(30.0, 30.0),
                down: place(10.0, 10.0),
                clip: [zero, zero, half, full],
            }),
            blur: PixelLength::ZERO,
            dilate: PixelLength::ZERO,
            color: [0, 0, 0],
            opacity: full,
        }),
    };
    let Rgba { pixels, .. } = draw(&picture.encode(), u64::MAX).unwrap();
    let alpha = alphas(&pixels);
    let at = |column: usize, row: usize| alpha[row * 40 + column];
    // u runs down from y=10..30 and is clipped to [0, 0.5) => y=10..20 is 128, y=20..30 is 0.
    assert_eq!([at(20, 15), at(20, 25), at(5, 15)], [128, 0, 0]);
}

#[test]
fn round_trips_and_feathers_soft_edge_picture() {
    let picture = Picture {
        width: 40,
        height: 40,
        scene: Scene::SoftEdge(SoftEdge {
            format: MaskFormat::Png,
            data: vec![7, 8, 9],
            crop: [0, 0, 0, 0],
            border: Some(SoftEdgeBorder {
                width: PixelLength::ratio(2, 1).unwrap(),
                color: [204, 0, 0],
            }),
            clip: None,
            erode: PixelLength::ratio(6, 1).unwrap(),
            blur: PixelLength::ratio(2, 1).unwrap(),
        }),
    };
    let encoded = picture.encode();
    assert_eq!(bytes::read(&encoded), Some(picture));
    assert_eq!(draw(&encoded, u64::MAX), Err(DrawError::Unfit));
    let Rgba { pixels, .. } = draw_with_rgba(&encoded, u64::MAX, |format, data, _| {
        assert_eq!(format, MaskFormat::Png);
        assert_eq!(data, &[7, 8, 9]);
        Ok(Rgba {
            width: 4,
            height: 4,
            pixels: [32, 64, 128, 255].repeat(16),
        })
    })
    .unwrap();
    let alpha = alphas(&pixels);
    let at = |column: usize, row: usize| alpha[row * 40 + column];
    // Outer edge is feathered near 0, transition midpoint near 6 px is ~128, center is 255.
    assert!(at(0, 20) < 10, "edge={}", at(0, 20));
    assert!((100..=160).contains(&at(6, 20)), "mid={}", at(6, 20));
    assert_eq!(at(20, 20), 255);
    // Border pixel keeps border RGB; interior keeps source RGB.
    assert_eq!(
        &pixels[(20 * 40 + 1) * 4..(20 * 40 + 1) * 4 + 3],
        [204, 0, 0]
    );
    assert_eq!(
        &pixels[(20 * 40 + 20) * 4..(20 * 40 + 20) * 4 + 3],
        [32, 64, 128]
    );
}

#[test]
fn draws_dilated_shadow() {
    let picture = Picture {
        width: 40,
        height: 40,
        scene: Scene::Shadow(Shadow {
            outlines: vec![Outline {
                segments: rectangle(15.0, 15.0, 25.0, 25.0),
                rule: FillRule::NonZero,
                stroke: PixelLength::ZERO,
            }],
            mask: None,
            blur: PixelLength::ZERO,
            dilate: PixelLength::ratio(5, 1).unwrap(),
            color: [255, 0, 0],
            opacity: Share::ratio(1, 1).unwrap(),
        }),
    };
    let encoded = picture.encode();
    assert_eq!(bytes::read(&encoded), Some(picture));
    let Rgba { pixels, .. } = draw(&encoded, u64::MAX).unwrap();
    let alpha = alphas(&pixels);
    let at = |column: usize, row: usize| alpha[row * 40 + column];
    // Straight edge dilates 5 px outward (x=10..=29); diagonal corner rounds at radius 5
    // (distance from (15,15) to (10,10) is sqrt(50) > 5, so (10,10) is clear while (12,12) is lit).
    assert_eq!(at(10, 20), 255);
    assert_eq!(at(9, 20), 0);
    assert_eq!(at(12, 12), 255);
    assert_eq!(at(10, 10), 0);
}

#[test]
fn gradient_scene_round_trips_and_draws_all_kinds() {
    use crate::{Gradient, GradientKind, GradientStop};

    let px = |v: i64| PixelLength::ratio(v, 1).unwrap();
    let pt = |x: i64, y: i64| Place { x: px(x), y: px(y) };
    let rect_outline = Outline {
        segments: vec![
            Segment::MoveTo(pt(0, 0)),
            Segment::LineTo(pt(20, 0)),
            Segment::LineTo(pt(20, 20)),
            Segment::LineTo(pt(0, 20)),
            Segment::Close,
        ],
        rule: FillRule::NonZero,
        stroke: PixelLength::ZERO,
    };
    let stops = vec![
        GradientStop {
            place: 0,
            rgba: [255, 0, 0, 255],
        },
        GradientStop {
            place: 1_000_000,
            rgba: [0, 0, 255, 0],
        },
    ];
    let render = |kind: GradientKind| -> Vec<u8> {
        let picture = Picture {
            width: 20,
            height: 20,
            scene: Scene::Gradient(Gradient {
                outline: rect_outline.clone(),
                kind,
                stops: stops.clone(),
            }),
        };
        let encoded = picture.encode();
        assert_eq!(bytes::read(&encoded), Some(picture));
        let Rgba { pixels, .. } = draw(&encoded, u64::MAX).unwrap();
        assert_eq!(pixels.len(), 20 * 20 * 4);
        pixels
    };
    let center_idx = (10 * 20 + 10) * 4;
    let linear = render(GradientKind::Linear {
        start: pt(0, 10),
        end: pt(20, 10),
    });
    assert!((115..=140).contains(&linear[center_idx]));
    assert!((115..=140).contains(&linear[center_idx + 3]));

    for kind in [
        GradientKind::Radial {
            center: pt(10, 10),
            rx: px(10),
            ry: px(10),
        },
        GradientKind::Rect {
            center: pt(10, 10),
            left: px(0),
            top: px(0),
            right: px(20),
            bottom: px(20),
        },
        GradientKind::Shape { center: pt(10, 10) },
    ] {
        let pixels = render(kind);
        assert!(pixels[center_idx] > 230 && pixels[center_idx + 3] > 230);
        assert!(pixels[2] > 220 && pixels[3] < 40);
    }
}

/// A length of `pixels` whole pixels.
const fn whole(pixels: i64) -> PixelLength {
    PixelLength(pixels * SUBPIXELS)
}

/// A column chart with a front of 400 × 200 pixels, a floor 100 deep and two columns, seen at
/// a tilt of 30 degrees and a turn of 30 degrees, with a margin of 5 and a room of 10 pixels.
fn column_chart() -> ColumnChart {
    let mut chart = ColumnChart::new(
        (Angle(30 * DEGREE), Angle(30 * DEGREE)),
        (whole(400), whole(200)),
        whole(100),
        (whole(5), whole(10)),
    );
    chart.gridlines = [0, 100, 200]
        .map(|up| WallLine::new(whole(up), whole(4), [217, 217, 217]))
        .to_vec();
    chart.columns = vec![
        Column::new(
            (whole(50), whole(150)),
            whole(150),
            (whole(25), whole(75)),
            [[68, 114, 196], [52, 86, 149], [42, 72, 126]],
        ),
        Column::new(
            (whole(250), whole(350)),
            whole(50),
            (whole(25), whole(75)),
            [[237, 125, 49], [181, 94, 36], [151, 80, 30]],
        ),
    ];
    chart
}

#[test]
fn reads_the_bytes_of_a_column_chart_that_it_writes() {
    let picture = Picture {
        width: 500,
        height: 300,
        scene: Scene::Columns(column_chart()),
    };
    assert_eq!(bytes::read(&picture.encode()), Some(picture));
}

#[test]
fn reads_the_bytes_of_the_shape_of_each_column_that_it_writes() {
    let mut chart = column_chart();
    chart.columns[0] = chart.columns[0].with_shape(ColumnShape::Cone { apex: whole(200) });
    chart.columns[1] = chart.columns[1].with_shape(ColumnShape::Pyramid { apex: whole(50) });
    chart
        .columns
        .push(chart.columns[1].with_shape(ColumnShape::Cylinder));
    let picture = Picture {
        width: 500,
        height: 300,
        scene: Scene::Columns(chart),
    };
    assert_eq!(bytes::read(&picture.encode()), Some(picture));
}

#[test]
fn fits_the_box_of_the_figure_to_the_front_in_one_direction() {
    let chart = column_chart();
    // The figure needs 400 + 110 sin 30 + 10 = 465 across and 200 + 65 = 265 down: its box
    // fills the front down, and takes 200/265 of 465 across.
    let (across, down) = chart.box_shares().unwrap();
    assert_eq!(down.hundred_thousandths(), 100_000);
    assert_eq!(across.hundred_thousandths(), 87_736);
    let mut flat = chart;
    flat.turn = Angle(0);
    flat.tilt = Angle(0);
    flat.margin = PixelLength::ZERO;
    let shares = flat.box_shares().unwrap();
    assert_eq!(
        (
            shares.0.hundred_thousandths(),
            shares.1.hundred_thousandths()
        ),
        (100_000, 100_000)
    );
}

/// Where the point of the front of `picture`'s figure `across` and `up` half pixels from its
/// left bottom corner lands: the picture's column and row, each rounded down.
fn front_place(picture: &Picture, (across, up): (i64, i64)) -> (usize, usize) {
    let half = |n: i64| PixelLength::ratio(n, 2).unwrap();
    let point = picture.front_point(half(across), half(up)).unwrap();
    let place = |share: Share, side: u32| {
        usize::try_from(u64::from(share.hundred_thousandths()) * u64::from(side) / 100_000).unwrap()
    };
    (
        place(point.across, picture.width),
        place(point.down, picture.height),
    )
}

/// The red, green, blue and alpha of the pixel at `(column, row)` of a drawing `width` pixels
/// wide.
fn pixel_at(pixels: &[u8], width: u32, (column, row): (usize, usize)) -> Vec<u8> {
    let at = (row * usize::try_from(width).unwrap() + column) * 4;
    pixels[at..at + 4].to_vec()
}

#[test]
fn draws_the_columns_faces_over_the_gridlines_in_their_tones() {
    // The box of 351 × 200 pixels and one more: the figure fills the picture across at a scale
    // of 352/465 and down at 201/265, and a point at depth d behind the front lands d/2 right
    // and d/2 up of its place on the front (the turn and the tilt are 30 degrees).
    let picture = Picture {
        width: 352,
        height: 201,
        scene: Scene::Columns(column_chart()),
    };
    let Rgba { width, pixels, .. } = draw(&picture.encode(), u64::MAX).unwrap();
    // The front's left bottom corner, 5 pixels of the figure from the picture's edges: 3.79
    // across and 197.21 down.
    assert_eq!(front_place(&picture, (0, 0)), (3, 197));
    let pixel = |half_pixels| pixel_at(&pixels, width, front_place(&picture, half_pixels));
    // The middle of the first column's front, (100, 75), 25 deep: its color, opaque.
    assert_eq!(pixel((225, 175)), [68, 114, 196, 255]);
    // Above the first column's front, on its top face: (100, 150) at depth 50.
    assert_eq!(pixel((250, 350)), [52, 86, 149, 255]);
    // Right of the first column's front, on its side: (150, 75) at depth 50.
    assert_eq!(pixel((350, 200)), [42, 72, 126, 255]);
    // The back wall's top gridline, right of the columns, (380, 200) at the floor's depth 100:
    // gray; 5 rows above it nothing.
    let (column, row) = front_place(&picture, (860, 500));
    assert_eq!(
        pixel_at(&pixels, width, (column, row)),
        [217, 217, 217, 255]
    );
    assert_eq!(pixel_at(&pixels, width, (column, row - 5)), [0, 0, 0, 0]);
    assert!(alphas(&pixels).iter().all(|a| samples_alpha().contains(a)));
}

#[test]
fn gives_no_front_point_in_a_pie() {
    assert_eq!(
        picture().front_point(PixelLength::ZERO, PixelLength::ZERO),
        None
    );
}

#[test]
fn draws_a_stencil_in_its_color_where_its_pixels_are_inked() {
    let inked = [
        true, false, false, true, true, false, true, true, false, false, false, true,
    ];
    let picture = Picture {
        width: 4,
        height: 3,
        scene: Scene::Stencil(Stencil::new([31, 78, 121], inked.to_vec())),
    };
    let bytes = picture.encode();
    assert_eq!(bytes::read(&bytes), Some(picture));
    let drawn = draw(&bytes, u64::MAX).unwrap();
    let alphas: Vec<bool> = drawn
        .pixels
        .chunks(4)
        .map(|pixel| pixel[3] == 255)
        .collect();
    assert_eq!(alphas, inked);
    assert!(
        drawn
            .pixels
            .chunks(4)
            .all(|pixel| pixel[..3] == [31, 78, 121])
    );
}

#[test]
fn refuses_a_stencil_whose_bits_are_short_of_its_pixels() {
    let picture = Picture {
        width: 4,
        height: 3,
        scene: Scene::Stencil(Stencil::new([0, 0, 0], vec![true; 12])),
    };
    let mut bytes = picture.encode();
    bytes.pop();
    assert_eq!(bytes::read(&bytes), None);
}

#[test]
fn draws_given_pixels_as_they_are_and_refuses_too_few() {
    let rgba = vec![
        [1, 2, 3, 255],
        [4, 5, 6, 0],
        [7, 8, 9, 128],
        [10, 11, 12, 13],
    ];
    let picture = Picture {
        width: 2,
        height: 2,
        scene: Scene::Pixels(Pixels::new(rgba.clone())),
    };
    let bytes = picture.encode();
    assert_eq!(bytes::read(&bytes), Some(picture));
    let drawn = draw(&bytes, u64::MAX).unwrap();
    assert_eq!(drawn.pixels, rgba.concat());
    let mut short = bytes;
    short.pop();
    assert_eq!(bytes::read(&short), None);
    let unfit = Picture {
        width: 3,
        height: 2,
        scene: Scene::Pixels(Pixels::new(rgba)),
    };
    assert_eq!(draw(&unfit.encode(), u64::MAX), Err(DrawError::Unreadable));
}

#[test]
fn draws_stacked_columns_with_zero_cap_walls_and_box_shares_in() {
    let px = |v: i64| PixelLength::ratio(v, 1).unwrap();
    let deg = |d: i64| Angle::from_sixty_thousandths(d * 60_000);
    let mut chart = ColumnChart::new(
        (deg(15), deg(20)),
        (px(400), px(200)),
        px(100),
        (px(6), px(13)),
    );
    chart.walls = [
        WallSurface::new(Some([146, 146, 146]), Some((px(2), [128, 128, 128]))),
        WallSurface::new(Some([123, 123, 123]), Some((px(2), [128, 128, 128]))),
        WallSurface::new(Some([192, 192, 192]), Some((px(2), [128, 128, 128]))),
    ];
    chart.columns = vec![
        Column::new(
            (px(80), px(160)),
            px(80),
            (px(25), px(75)),
            [[68, 114, 196], [52, 87, 149], [44, 73, 125]],
        ),
        Column::new(
            (px(80), px(160)),
            px(60),
            (px(25), px(75)),
            [[237, 125, 49], [181, 95, 37], [152, 80, 31]],
        )
        .with_bottom(px(80)),
        // Zero-height segment paints its flat top cap over the lower segment.
        Column::new(
            (px(220), px(300)),
            px(100),
            (px(25), px(75)),
            [[68, 114, 196], [52, 87, 149], [44, 73, 125]],
        ),
        Column::new(
            (px(220), px(300)),
            PixelLength::ZERO,
            (px(25), px(75)),
            [[237, 125, 49], [181, 95, 37], [152, 80, 31]],
        )
        .with_bottom(px(100)),
    ];
    let (w_share, h_share) = chart.box_shares_in((px(400), px(400))).unwrap();
    assert_eq!(w_share.hundred_thousandths(), 100_000);
    assert!(h_share.hundred_thousandths() < 100_000);

    let picture = Picture {
        width: 400,
        height: 240,
        scene: Scene::Columns(chart),
    };
    let bytes = picture.encode();
    assert_eq!(bytes::read(&bytes), Some(picture.clone()));
    let drawn = draw(&bytes, u64::MAX).unwrap();
    let sample = |x: i64, y: i64| {
        pixel_at(
            &drawn.pixels,
            drawn.width,
            front_place(&picture, (x * 2, y * 2)),
        )
    };
    // Back wall fill right of columns (x=360, y=150) has back wall color [192, 192, 192].
    assert_eq!(sample(360, 150), [192, 192, 192, 255]);
    // Lower stacked segment front (x=120, y=40) has blue, upper segment front (x=120, y=120) has orange.
    assert_eq!(sample(120, 40), [68, 114, 196, 255]);
    assert_eq!(sample(120, 120), [237, 125, 49, 255]);
    // Zero-height segment's flat top cap paints orange top tone [181, 95, 37] over the blue column.
    assert_eq!(sample(270, 110), [181, 95, 37, 255]);
}

fn rect_outline(x0: i64, y0: i64, x1: i64, y1: i64) -> Outline {
    Outline {
        segments: vec![
            Segment::MoveTo(Place {
                x: PixelLength(x0 * SUBPIXELS),
                y: PixelLength(y0 * SUBPIXELS),
            }),
            Segment::LineTo(Place {
                x: PixelLength(x1 * SUBPIXELS),
                y: PixelLength(y0 * SUBPIXELS),
            }),
            Segment::LineTo(Place {
                x: PixelLength(x1 * SUBPIXELS),
                y: PixelLength(y1 * SUBPIXELS),
            }),
            Segment::LineTo(Place {
                x: PixelLength(x0 * SUBPIXELS),
                y: PixelLength(y1 * SUBPIXELS),
            }),
            Segment::Close,
        ],
        rule: FillRule::NonZero,
        stroke: PixelLength::ZERO,
    }
}

#[test]
fn inner_shadow_round_trips_and_draws_sharp_band() {
    let sharp = Picture {
        width: 24,
        height: 24,
        scene: Scene::InnerShadow(InnerShadow::new(
            vec![rect_outline(4, 4, 20, 20)],
            Place {
                x: PixelLength(4 * SUBPIXELS),
                y: PixelLength(4 * SUBPIXELS),
            },
            PixelLength::ZERO,
            [10, 20, 30],
            Share::ratio(50_000, 100_000).unwrap(),
        )),
    };
    let bytes = sharp.encode();
    assert_eq!(bytes::read(&bytes), Some(sharp));
    let rgba = draw(&bytes, u64::MAX).unwrap();
    let alpha_at = |x: u32, y: u32| rgba.pixels[((y * rgba.width + x) * 4 + 3) as usize];
    assert_eq!(alpha_at(1, 1), 0);
    assert_eq!(alpha_at(22, 22), 0);
    assert_eq!(alpha_at(6, 6), 0);
    assert_eq!(alpha_at(18, 10), 128);
    assert_eq!(alpha_at(10, 18), 128);
}

#[test]
fn inner_shadow_blurs_interior_and_enforces_byte_limit() {
    let blurred = Picture {
        width: 24,
        height: 24,
        scene: Scene::InnerShadow(InnerShadow::new(
            vec![rect_outline(4, 4, 20, 20)],
            Place {
                x: PixelLength::ZERO,
                y: PixelLength(3 * SUBPIXELS),
            },
            PixelLength(2 * SUBPIXELS),
            [0, 0, 0],
            Share::ratio(100_000, 100_000).unwrap(),
        )),
    };
    let blur_rgba = draw(&blurred.encode(), u64::MAX).unwrap();
    let blur_a = |x: u32, y: u32| blur_rgba.pixels[((y * blur_rgba.width + x) * 4 + 3) as usize];
    assert_eq!(blur_a(12, 2), 0);
    assert_eq!(blur_a(12, 22), 0);
    assert!(blur_a(12, 19) > blur_a(12, 16));
    assert!(blur_a(12, 16) > blur_a(12, 10));

    let huge_blur = Picture {
        width: 4,
        height: 4,
        scene: Scene::InnerShadow(InnerShadow::new(
            vec![rect_outline(0, 0, 4, 4)],
            Place {
                x: PixelLength::ZERO,
                y: PixelLength::ZERO,
            },
            PixelLength(500 * SUBPIXELS),
            [0, 0, 0],
            Share::ratio(100_000, 100_000).unwrap(),
        )),
    };
    assert_eq!(draw(&huge_blur.encode(), 4_096), Err(DrawError::Limit));
}

#[test]
fn encodes_and_draws_3d_pie_slice_outlines() {
    let mut outlined = picture();
    let Scene::Pie(pie) = &mut outlined.scene else {
        panic!("expected Pie");
    };
    pie.slices[0].outline = Some((PixelLength(2 * SUBPIXELS), [255, 0, 0]));
    pie.slices[2].outline = Some((PixelLength(2 * SUBPIXELS), [255, 255, 255]));
    pie.slices[2].explosion = 20;

    let bytes = outlined.encode();
    let decoded = bytes::read(&bytes).expect("outlined pie should round-trip");
    assert_eq!(decoded, outlined);

    let rgba = draw(&bytes, u64::MAX).expect("outlined pie should draw");
    let count_rgb = |target: [u8; 3]| {
        rgba.pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] == 255 && px[..3] == target)
            .count()
    };
    assert!(count_rgb([255, 0, 0]) > 500, "red outline pixels missing");
    assert!(
        count_rgb([255, 255, 255]) > 200,
        "white outline pixels missing"
    );
}

#[test]
fn encodes_and_draws_3d_pie_slice_linear_gradients() {
    let mut graded = picture();
    let Scene::Pie(pie) = &mut graded.scene else {
        panic!("expected Pie");
    };
    pie.slices[0].gradient = Some(SliceGradient::new(
        [0, -100_000],
        [0, 100_000],
        vec![
            GradientStop {
                place: 0,
                rgba: [20, 40, 180, 255],
            },
            GradientStop {
                place: 1_000_000,
                rgba: [220, 230, 250, 255],
            },
        ],
    ));

    let bytes = graded.encode();
    let decoded = bytes::read(&bytes).expect("gradient 3-D pie should round-trip");
    assert_eq!(decoded, graded);

    let rgba = draw(&bytes, u64::MAX).expect("gradient 3-D pie should draw");
    let px = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * rgba.width + x) * 4) as usize;
        rgba.pixels[i..i + 4].try_into().unwrap()
    };
    let top_p = graded
        .slice_top_point(Angle(-70 * DEGREE), Share::ratio(8, 10).unwrap(), 0)
        .unwrap();
    let low_p = graded
        .slice_top_point(Angle(70 * DEGREE), Share::ratio(8, 10).unwrap(), 0)
        .unwrap();
    let at = |pt: PicturePoint| {
        px(
            u32::try_from(u64::from(pt.across.0) * u64::from(rgba.width) / u64::from(WHOLE))
                .unwrap(),
            u32::try_from(u64::from(pt.down.0) * u64::from(rgba.height) / u64::from(WHOLE))
                .unwrap(),
        )
    };
    let top_rgb = at(top_p);
    let low_rgb = at(low_p);
    assert_eq!(top_rgb[3], 255);
    assert_eq!(low_rgb[3], 255);
    assert!(
        low_rgb[0] > top_rgb[0] + 80 && low_rgb[1] > top_rgb[1] + 80,
        "vertical gradient should brighten from top ({top_rgb:?}) to bottom ({low_rgb:?})"
    );
}

#[test]
fn round_trips_and_draws_vertical_3d_bar_gridlines() {
    let px = |v: i64| PixelLength::ratio(v, 1).unwrap();
    let deg = |d: i64| Angle::from_sixty_thousandths(d * 60_000);
    let mut chart = ColumnChart::new(
        (deg(15), deg(20)),
        (px(300), px(180)),
        px(60),
        (px(6), px(13)),
    );
    chart.vertical_gridlines = vec![
        WallLine::new(px(100), px(3), [180, 180, 180]),
        WallLine::new(px(200), px(3), [180, 180, 180]),
    ];
    let pic = Picture {
        width: 340,
        height: 220,
        scene: Scene::Columns(chart),
    };
    let encoded = pic.encode();
    assert_eq!(bytes::read(&encoded), Some(pic));
    let rgba = draw(&encoded, u64::MAX).expect("vertical gridlines should draw");
    assert!(
        rgba.pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] > 0 && p[0] == 180),
        "vertical wall gridline pixels should be painted"
    );
}
