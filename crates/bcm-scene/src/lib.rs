// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The folder of the program icon in three dimensions, with files that circle it and fly into
//! it. Setup and the About window show it. Everything is computed here and drawn as flat
//! shapes, from the farthest to the nearest, so no engine and no film is needed.

use std::cell::Cell;
use std::f32::consts::TAU;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Background, Bounds, BoxShadow, Corners, Hsla, MouseMoveEvent, PathBuilder,
    Pixels, Point, Window, canvas, div, linear_color_stop, linear_gradient, point, prelude::*, px,
    rgb, size,
};

/// How far the eye is from the middle. The folder is about 2.5 wide.
const EYE: f32 = 9.;
/// How much of the space is seen above and below the middle.
const VIEW: f32 = 2.55;
const TILES: usize = 5;
/// How long a file flies, as a part of the whole progress.
const FLIGHT: f32 = 0.3;
const OPEN: f32 = 0.62;
const CLOSED: f32 = 0.03;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

const fn at(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

impl Vec3 {
    fn plus(self, other: Self) -> Self {
        at(self.x + other.x, self.y + other.y, self.z + other.z)
    }

    fn mix(self, other: Self, part: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        at(
            mix(self.x, other.x),
            mix(self.y, other.y),
            mix(self.z, other.z),
        )
    }

    /// Around the axis from left to right. A positive angle turns the top away.
    fn pitched(self, angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        at(
            self.x,
            self.y * cos + self.z * sin,
            self.z * cos - self.y * sin,
        )
    }

    /// Around the axis from bottom to top.
    fn turned(self, angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        at(
            self.x * cos + self.z * sin,
            self.y,
            self.z * cos - self.x * sin,
        )
    }

    /// Around the axis to the eye.
    fn rolled(self, angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        at(
            self.x * cos - self.y * sin,
            self.x * sin + self.y * cos,
            self.z,
        )
    }
}

/// Where a thing is and how it is turned, inside the scene that is turned itself.
#[derive(Clone, Copy)]
struct Pose {
    roll: f32,
    pitch: f32,
    turn: f32,
    size: f32,
    place: Vec3,
    /// Turn and pitch of the whole scene.
    scene: (f32, f32),
}

impl Pose {
    fn apply(&self, point: Vec3) -> Vec3 {
        let point = at(
            point.x * self.size,
            point.y * self.size,
            point.z * self.size,
        );
        let point = point
            .rolled(self.roll)
            .pitched(self.pitch)
            .turned(self.turn);
        let point = point.plus(self.place);
        point.turned(self.scene.0).pitched(self.scene.1)
    }

    /// How much its front looks at the eye: 1 is fully, below 0 its back is seen.
    fn facing(&self) -> f32 {
        let (front, back) = (self.apply(at(0., 0., 1.)), self.apply(at(0., 0., 0.)));
        (front.z - back.z) / self.size
    }
}

/// Where the eye sees a point.
#[derive(Clone, Copy)]
struct Eye {
    middle: Point<Pixels>,
    scale: f32,
}

impl Eye {
    fn of(bounds: Bounds<Pixels>) -> Self {
        let shorter = bounds.size.width.min(bounds.size.height);
        Self {
            middle: bounds.center(),
            scale: f32::from(shorter) / 2. / VIEW,
        }
    }

    fn see(&self, point: Vec3) -> Point<Pixels> {
        let nearer = EYE / (EYE - point.z).max(0.5);
        gpui::point(
            self.middle.x + px(point.x * nearer * self.scale),
            self.middle.y - px(point.y * nearer * self.scale),
        )
    }
}

type Outline = Vec<(f32, f32)>;

/// Cuts the corners of a shape round.
fn round(corners: &[(f32, f32)], radius: f32) -> Outline {
    const STEPS: usize = 6;
    let mut outline = Vec::new();
    let count = corners.len();
    for (index, &corner) in corners.iter().enumerate() {
        let toward = |other: (f32, f32)| {
            let (x, y) = (other.0 - corner.0, other.1 - corner.1);
            let length = x.hypot(y).max(1e-6);
            let part = radius.min(length / 2.) / length;
            (corner.0 + x * part, corner.1 + y * part)
        };
        let from = toward(corners[(index + count - 1) % count]);
        let to = toward(corners[(index + 1) % count]);
        for step in 0..=STEPS {
            let part = step as f32 / STEPS as f32;
            let (a, b, c) = (
                (1. - part) * (1. - part),
                2. * part * (1. - part),
                part * part,
            );
            outline.push((
                a * from.0 + b * corner.0 + c * to.0,
                a * from.1 + b * corner.1 + c * to.1,
            ));
        }
    }
    outline
}

fn plate(left: f32, bottom: f32, right: f32, top: f32, radius: f32) -> Outline {
    let corners = [(left, bottom), (right, bottom), (right, top), (left, top)];
    round(&corners, radius)
}

fn disc(x: f32, y: f32, wide: f32, high: f32) -> Outline {
    let angles = (0..24).map(|step| step as f32 / 24. * TAU);
    angles
        .map(|angle| (x + wide * angle.cos(), y + high * angle.sin()))
        .collect()
}

/// A bent bar, such as "<".
fn hook(tip: f32, back: f32, width: f32) -> Outline {
    let thick = width * (back - tip).signum();
    round(
        &[
            (tip, 0.),
            (back, 0.24),
            (back + thick, 0.24),
            (tip + thick, 0.),
            (back + thick, -0.24),
            (back, -0.24),
        ],
        0.02,
    )
}

fn hex(color: u32) -> Hsla {
    rgb(color).into()
}

fn lit(color: Hsla, light: f32) -> Hsla {
    Hsla {
        l: (color.l * light).clamp(0., 1.),
        ..color
    }
}

fn fade(top: Hsla, bottom: Hsla) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(top, 0.),
        linear_color_stop(bottom, 1.),
    )
}

/// A flat shape with a thickness, and signs on its front.
struct Slab {
    outline: Outline,
    /// Behind and in front of its own middle.
    depth: (f32, f32),
    top: Hsla,
    bottom: Hsla,
    signs: Vec<(Outline, Hsla)>,
}

struct Painter<'a> {
    eye: Eye,
    window: &'a mut Window,
}

impl Painter<'_> {
    fn fill(&mut self, points: &[Point<Pixels>], color: impl Into<Background>) {
        let mut path = PathBuilder::fill();
        path.add_polygon(points, true);
        // A shape that is seen exactly from its side has no area.
        if let Ok(path) = path.build() {
            self.window.paint_path(path, color);
        }
    }

    fn shape(
        &mut self,
        outline: &Outline,
        depth: f32,
        pose: &impl Fn(Vec3) -> Vec3,
    ) -> Vec<Point<Pixels>> {
        let points = outline.iter();
        points
            .map(|(x, y)| self.eye.see(pose(at(*x, *y, depth))))
            .collect()
    }

    /// Many thin layers give a smooth edge, which single side faces would not.
    fn slab(&mut self, slab: &Slab, facing: f32, pose: impl Fn(Vec3) -> Vec3) {
        let (back, front) = slab.depth;
        let thick = (front - back) * self.eye.scale * (1. - facing * facing).max(0.).sqrt();
        let layers = (thick / 1.1).ceil().clamp(2., 26.) as usize;
        let light = 0.86 + 0.14 * facing.abs();
        let edge = lit(slab.bottom, 0.76 * light);
        let shine = lit(slab.top, 1.16);
        for layer in 0..layers {
            let part = layer as f32 / (layers - 1) as f32;
            // The nearest one last, also when the back is seen.
            let depth = match facing >= 0. {
                true => back + (front - back) * part,
                false => front + (back - front) * part,
            };
            let points = self.shape(&slab.outline, depth, &pose);
            if layer + 1 == layers {
                let (top, bottom) = (lit(slab.top, light), lit(slab.bottom, light));
                self.fill(&points, fade(top, bottom));
            } else if layer + 2 == layers {
                self.fill(&points, shine);
            } else {
                self.fill(&points, edge);
            }
        }
        if facing > 0. {
            for (sign, color) in &slab.signs {
                let points = self.shape(sign, front, &pose);
                self.fill(&points, *color);
            }
        }
    }

    /// A soft spot of color.
    fn glow(&mut self, middle: Point<Pixels>, wide: f32, high: f32, blur: f32, color: Hsla) {
        let (wide, high) = (px(wide * self.eye.scale), px(high * self.eye.scale));
        let bounds = Bounds::new(
            point(middle.x - wide / 2., middle.y - high / 2.),
            size(wide, high),
        );
        let shadow = BoxShadow {
            color,
            offset: point(px(0.), px(0.)),
            blur_radius: px(blur * self.eye.scale),
            spread_radius: px(0.),
            inset: false,
        };
        let round = Corners::all(wide.min(high) / 2.);
        self.window.paint_drop_shadows(bounds, round, &[shadow]);
    }
}

fn tile(index: usize) -> Slab {
    let white = hex(0xff_ffff);
    let (top, bottom, signs): (u32, u32, Vec<(Outline, Hsla)>) = match index {
        // A picture.
        0 => (
            0x7b_e6ff,
            0x1b_9fe0,
            vec![
                (disc(0.17, 0.2, 0.08, 0.08), hex(0xff_f3b0)),
                (
                    round(
                        &[
                            (-0.34, -0.26),
                            (0.34, -0.26),
                            (0.14, 0.02),
                            (0.02, -0.12),
                            (-0.12, 0.14),
                        ],
                        0.04,
                    ),
                    white,
                ),
            ],
        ),
        // Music.
        1 => (
            0xff_a9c0,
            0xf0_4a78,
            vec![
                (disc(-0.13, -0.2, 0.12, 0.09), white),
                (plate(-0.055, -0.2, -0.005, 0.27, 0.01), white),
                (
                    round(
                        &[(-0.055, 0.29), (0.22, 0.2), (0.22, 0.05), (-0.055, 0.14)],
                        0.03,
                    ),
                    white,
                ),
            ],
        ),
        // A film.
        2 => (
            0xd3_a4ff,
            0x8b_4ae0,
            vec![(
                round(&[(-0.15, -0.24), (0.26, 0.), (-0.15, 0.24)], 0.06),
                white,
            )],
        ),
        // A text.
        3 => (
            0xff_e066,
            0xff_a81c,
            [(0.22, 0.24), (0.06, 0.24), (-0.1, 0.24), (-0.26, 0.04)]
                .map(|(y, right): (f32, f32)| {
                    (plate(-0.24, y - 0.035, right, y + 0.035, 0.03), white)
                })
                .to_vec(),
        ),
        // Code.
        _ => (
            0x6b_ecbd,
            0x12_a97c,
            vec![
                (hook(-0.32, -0.12, 0.07), white),
                (hook(0.32, 0.12, 0.07), white),
            ],
        ),
    };
    Slab {
        outline: plate(-0.5, -0.5, 0.5, 0.5, 0.17),
        depth: (-0.07, 0.07),
        top: hex(top),
        bottom: hex(bottom),
        signs,
    }
}

fn smooth(part: f32) -> f32 {
    let part = part.clamp(0., 1.);
    part * part * (3. - 2. * part)
}

/// One moment of the scene.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moment {
    /// Seconds. The same time always gives the same picture.
    pub time: f32,
    /// How many of the files are in the folder, from zero to one.
    pub gathered: f32,
    /// The folder closes and turns once, from zero to one.
    pub closed: f32,
    /// Where the mouse is, from -1 to 1 in both directions.
    pub look: (f32, f32),
    pub dark: bool,
}

/// A file on its way: where it is, how large, and whether the front of the folder hides it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Flight {
    place: Vec3,
    size: f32,
    inside: bool,
}

impl Moment {
    fn flight(&self, index: usize) -> Flight {
        let angle = self.time * 0.32 + index as f32 / TILES as f32 * TAU;
        let bob = (self.time * 0.9 + index as f32 * 1.7).sin() * 0.12;
        let height = [0.55, -0.35, 0.85, -0.1, 0.2][index % 5];
        let circle = at(angle.sin() * 1.86, height + bob, angle.cos() * 1.45);
        // One after the other, so that the last one lands exactly at the end.
        let begin = index as f32 / (TILES - 1) as f32 * (1. - FLIGHT);
        let way = ((self.gathered - begin) / FLIGHT).clamp(0., 1.);
        let beside = (index as f32 - (TILES - 1) as f32 / 2.) * 0.16;
        let above = at(beside, 1.95, 0.);
        let inside = at(beside, -0.15, 0.);
        if way < 0.55 {
            Flight {
                place: circle.mix(above, smooth(way / 0.55)),
                size: 0.92,
                inside: false,
            }
        } else {
            let fall = smooth((way - 0.55) / 0.45);
            Flight {
                place: above.mix(inside, fall),
                size: 0.92 - 0.27 * fall,
                inside: true,
            }
        }
    }

    fn turn(&self) -> f32 {
        let sway = (self.time * 0.45).sin() * 0.16 - 0.34;
        sway + self.look.0 * 0.28 + smooth(self.closed) * TAU
    }

    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let eye = Eye::of(bounds);
        let mut painter = Painter { eye, window };
        let scene = (self.turn(), 0.2 + self.look.1 * 0.12);
        let float = (self.time * 1.1).sin() * 0.05;
        let still = Pose {
            roll: 0.,
            pitch: 0.,
            turn: 0.,
            size: 1.,
            place: at(0., float - 0.1, 0.),
            scene,
        };
        // The light behind the folder, and the shadow below it.
        let behind = eye.see(at(0., 0.35, 0.));
        let light = if self.dark {
            hex(0x3b_82f6)
        } else {
            hex(0xff_ffff)
        };
        let strength = if self.dark { 0.34 } else { 0.9 };
        painter.glow(behind, 2.6, 2.6, 1.3, light.opacity(strength));
        let floor = eye.see(at(0., -1.6, 0.));
        let shadow = if self.dark {
            hex(0x01_0514)
        } else {
            hex(0x1e_3a8a)
        };
        let dense = if self.dark { 0.75 } else { 0.32 };
        painter.glow(floor, 2.7 - float, 0.16, 0.42, shadow.opacity(dense));

        let mut tiles: Vec<(usize, Flight, f32)> = (0..TILES)
            .map(|index| {
                let flight = self.flight(index);
                let seen = flight.place.turned(scene.0).pitched(scene.1);
                (index, flight, seen.z)
            })
            .collect();
        tiles.sort_by(|a, b| a.2.total_cmp(&b.2));
        let show = |painter: &mut Painter, (index, flight, _): &(usize, Flight, f32)| {
            let phase = self.time * 0.7 + *index as f32 * 2.1;
            let calm = if flight.inside { 0.25 } else { 1. };
            let pose = Pose {
                roll: phase.sin() * 0.12 * calm,
                pitch: (phase * 0.8).cos() * 0.16 * calm,
                // Against the scene, so that a file always shows what it is.
                turn: (phase * 0.9).sin() * 0.42 * calm - scene.0 * 0.85,
                size: flight.size,
                place: flight.place,
                scene,
            };
            painter.slab(&tile(*index), pose.facing(), |point| pose.apply(point));
        };
        for tile in tiles
            .iter()
            .filter(|(_, flight, z)| !flight.inside && *z < 0.)
        {
            show(&mut painter, tile);
        }
        let facing = still.facing();
        let from_behind = facing < 0.;
        let steps: [usize; 4] = if from_behind {
            [3, 2, 1, 0]
        } else {
            [0, 1, 2, 3]
        };
        for step in steps {
            match step {
                0 => self.paint_back(&mut painter, &still),
                1 => self.paint_paper(&mut painter, &still),
                2 => {
                    for tile in tiles.iter().filter(|(_, flight, _)| flight.inside) {
                        // In a closed folder nothing can be seen, whatever its turn is.
                        if self.closed < 0.15 {
                            show(&mut painter, tile);
                        }
                    }
                }
                _ => self.paint_front(&mut painter, &still),
            }
        }
        for tile in tiles
            .iter()
            .filter(|(_, flight, z)| !flight.inside && *z >= 0.)
        {
            show(&mut painter, tile);
        }
    }

    fn paint_back(&self, painter: &mut Painter, pose: &Pose) {
        let corners = [
            (-1.25, -0.9),
            (1.25, -0.9),
            (1.25, 0.72),
            (0.02, 0.72),
            (-0.22, 1.),
            (-1.25, 1.),
        ];
        let slab = Slab {
            outline: round(&corners, 0.17),
            depth: (-0.3, -0.16),
            top: hex(0x4f_46e5),
            bottom: hex(0x1e_3a8a),
            signs: Vec::new(),
        };
        painter.slab(&slab, pose.facing(), |point| pose.apply(point));
    }

    fn paint_paper(&self, painter: &mut Painter, pose: &Pose) {
        for (depth, left, top, color) in [
            (-0.1, -1.06, 0.84, 0xd9_e4fb),
            (-0.03, -1.12, 0.74, 0xff_ffff),
        ] {
            let slab = Slab {
                outline: plate(left, -0.8, left + 2.18, top, 0.1),
                depth: (depth, depth + 0.02),
                top: hex(color),
                bottom: hex(0xc4_d3f5),
                signs: Vec::new(),
            };
            painter.slab(&slab, pose.facing(), |point| pose.apply(point));
        }
    }

    fn paint_front(&self, painter: &mut Painter, pose: &Pose) {
        // It hangs at its lower edge and leans to the eye.
        const HINGE: f32 = -0.9;
        let shut = smooth(self.closed * 2.5);
        let angle = OPEN + (CLOSED - OPEN) * shut;
        let bolt = [
            (0.1, 0.42),
            (-0.3, -0.08),
            (-0.03, -0.08),
            (-0.12, -0.52),
            (0.3, 0.04),
            (0.02, 0.04),
        ];
        let bolt = bolt.map(|(x, y)| (x, y - 0.2));
        let slab = Slab {
            outline: plate(-1.29, HINGE, 1.29, 0.5, 0.19),
            depth: (0., 0.14),
            top: hex(0x38_bdf8),
            bottom: hex(0x4f_56ee),
            signs: vec![(round(&bolt, 0.035), hex(0xff_ffff))],
        };
        let lean = |point: Vec3| {
            let hanging = at(point.x, point.y - HINGE, point.z).pitched(-angle);
            pose.apply(at(hanging.x, hanging.y + HINGE, hanging.z + 0.06))
        };
        let (near, far) = (lean(at(0., 0., 1.)), lean(at(0., 0., 0.)));
        painter.slab(&slab, near.z - far.z, lean);
    }
}

/// Keeps the time and the mouse, and draws the scene as often as it changes.
pub struct Stage {
    since: Instant,
    last: Cell<Instant>,
    look: Cell<(f32, f32)>,
    /// Where the mouse is. The scene follows it slowly.
    mouse: Rc<Cell<(f32, f32)>>,
}

impl Stage {
    pub fn start() -> Self {
        let now = Instant::now();
        Self {
            since: now,
            last: Cell::new(now),
            look: Cell::default(),
            mouse: Rc::default(),
        }
    }

    fn follow(&self) {
        let now = Instant::now();
        let passed = (now - self.last.replace(now)).as_secs_f32();
        let part = 1. - (-passed * 5.).exp();
        let ((x, y), (to_x, to_y)) = (self.look.get(), self.mouse.get());
        self.look
            .set((x + (to_x - x) * part, y + (to_y - y) * part));
    }

    /// Fills the space that it gets. It stands still if Windows shows no animations.
    pub fn render(
        &self,
        gathered: f32,
        closed: f32,
        dark: bool,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let moves = !cx.reduce_motion();
        let mut moment = Moment {
            // A good moment, with all files beside the folder.
            time: 2.4,
            gathered,
            closed,
            look: (0., 0.),
            dark,
        };
        if moves {
            self.follow();
            moment.time += self.since.elapsed().as_secs_f32();
            moment.look = self.look.get();
            // Nobody looks at a window in the background.
            if window.is_window_active() {
                window.request_animation_frame();
            }
        }
        let mouse = self.mouse.clone();
        let picture = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                moment.paint(bounds, window);
                window.on_mouse_event(move |event: &MouseMoveEvent, _, _, _| {
                    let half = |length: Pixels| (length / 2.).max(px(1.));
                    let away = event.position - bounds.center();
                    let x = away.x / half(bounds.size.width);
                    let y = away.y / half(bounds.size.height);
                    mouse.set((x.clamp(-1.5, 1.5), y.clamp(-1.5, 1.5)));
                });
            },
        );
        let (top, bottom) = match dark {
            true => (0x0a_1433, 0x1a_2f6b),
            false => (0xc3_dcff, 0xef_f6ff),
        };
        div()
            .size_full()
            .overflow_hidden()
            .bg(fade(hex(top), hex(bottom)))
            .child(picture.size_full())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_lands_in_the_folder_one_after_the_other() {
        let at = |gathered| Moment {
            time: 7.3,
            gathered,
            ..Default::default()
        };
        let landed = |gathered| {
            let flights = (0..TILES).map(|index| at(gathered).flight(index));
            flights
                .filter(|flight| flight.inside && flight.place.y < 0.)
                .count()
        };
        assert_eq!(landed(0.), 0);
        assert_eq!(landed(1.), TILES);
        let steps: Vec<usize> = (0..=100).map(|step| landed(step as f32 / 100.)).collect();
        assert!(steps.is_sorted());
        assert!((1..TILES).all(|count| steps.contains(&count)), "{steps:?}");
    }

    #[test]
    fn nothing_jumps() {
        for step in 0..1000 {
            let moment = |step: usize| Moment {
                time: step as f32 / 120.,
                gathered: step as f32 / 1000.,
                ..Default::default()
            };
            for index in 0..TILES {
                let (a, b) = (moment(step).flight(index), moment(step + 1).flight(index));
                let away = at(
                    a.place.x - b.place.x,
                    a.place.y - b.place.y,
                    a.place.z - b.place.z,
                );
                assert!(away.x.hypot(away.y).hypot(away.z) < 0.1, "{step} {index}");
                assert!((a.size - b.size).abs() < 0.01);
            }
        }
    }

    #[test]
    fn turning_keeps_the_size_and_a_whole_turn_is_none() {
        let point = at(0.3, -1.2, 0.8);
        let length = |v: Vec3| v.x.hypot(v.y).hypot(v.z);
        for turned in [point.pitched(0.7), point.turned(0.7), point.rolled(0.7)] {
            assert!((length(turned) - length(point)).abs() < 1e-5);
        }
        let around = point.turned(TAU);
        assert!((around.x - point.x).abs() < 1e-5 && (around.z - point.z).abs() < 1e-5);
        let open = Moment::default();
        let done = Moment { closed: 1., ..open };
        assert!((done.turn() - open.turn() - TAU).abs() < 1e-5);
    }

    #[test]
    fn what_is_nearer_is_larger() {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(400.)));
        let eye = Eye::of(bounds);
        assert_eq!(eye.see(at(0., 0., 0.)), bounds.center());
        let width = |z: f32| eye.see(at(1., 0., z)).x - eye.see(at(0., 0., z)).x;
        assert!(width(1.) > width(0.) && width(0.) > width(-1.));
        // Up is up.
        assert!(eye.see(at(0., 1., 0.)).y < bounds.center().y);
    }
}
