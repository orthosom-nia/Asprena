use std::cell::RefCell;

use asprena_gui::{self as gui, Shape};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Pin,
    Lock,
    Unlock,
    Close,
    Settings,
    Keyboard,
    WristMenu,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    Plus,
    Minus,
    Check,
    Warning,
    Info,
    Battery,
    Play,
    Pause,
    Next,
    Prev,
    Recenter,
    Folder,
    Refresh,
    Volume,
    Search,
    Eye,
    EyeOff,
    Grid,
    Monitor,
    Window,
    Trash,
    Copy,
    Link,
    Sparkle,
    Camera,
    Mouse,
    Gamepad,
    Bell,
    Clock,
    Plug,
    User,
    Wifi,
    Gpu,
    Cpu,
}

impl Icon {
    pub const ALL: [Self; 44] = [
        Self::Pin, Self::Lock, Self::Unlock, Self::Close, Self::Settings, Self::Keyboard, Self::WristMenu,
        Self::ChevronLeft, Self::ChevronRight, Self::ChevronDown, Self::Plus, Self::Minus, Self::Check,
        Self::Warning, Self::Info, Self::Battery, Self::Play, Self::Pause, Self::Next, Self::Prev,
        Self::Recenter, Self::Folder, Self::Refresh, Self::Volume, Self::Search, Self::Eye, Self::EyeOff,
        Self::Grid, Self::Monitor, Self::Window, Self::Trash, Self::Copy, Self::Link, Self::Sparkle,
        Self::Camera, Self::Mouse, Self::Gamepad, Self::Bell, Self::Clock, Self::Plug, Self::User, Self::Wifi,
        Self::Gpu, Self::Cpu,
    ];
}

/// Gives away shapes.
struct Pen<'a>(RefCell<&'a mut dyn FnMut(Shape)>);

impl Pen<'_> {
    fn add(&self, shape: Shape) {
        (self.0.borrow_mut())(shape);
    }
    fn line_segment(&self, [a, b]: [gui::Xy; 2], stroke: gui::Stroke) {
        self.add(Shape::segment(a, b, stroke));
    }
    fn circle_filled(&self, center: gui::Xy, radius: f32, color: gui::Color) {
        self.add(Shape::circle_filled(center, radius, color));
    }
    fn circle_stroke(&self, center: gui::Xy, radius: f32, stroke: gui::Stroke) {
        self.add(Shape::circle_stroke(center, radius, stroke));
    }
    fn rect_filled(&self, rect: gui::Rect, radius: f32, color: gui::Color) {
        self.add(Shape::rect_filled(rect, gui::Corners::all(radius), color));
    }
    fn rect_stroke(&self, rect: gui::Rect, radius: f32, stroke: gui::Stroke) {
        self.add(Shape::rect_stroke(rect, gui::Corners::all(radius), stroke));
    }
}

/// Calls `put` with each shape of it.
pub fn draw(rect: gui::Rect, icon: Icon, color: gui::Color, width: f32, put: &mut dyn FnMut(Shape)) {
    use gui::{xy, Rect, Stroke, Xy};
    let painter = Pen(RefCell::new(put));
    let c = rect.middle();
    let s = rect.width().min(rect.height()) * 0.5;
    let p = |x: f32, y: f32| xy(c.x + x * s, c.y + y * s);
    let stroke = Stroke::new(width, color);
    let line =
        |a: (f32, f32), b: (f32, f32)| painter.line_segment([p(a.0, a.1), p(b.0, b.1)], stroke);
    let circle = |x: f32, y: f32, r: f32, fill: bool| {
        if fill {
            painter.circle_filled(p(x, y), r * s, color);
        } else {
            painter.circle_stroke(p(x, y), r * s, stroke);
        }
    };
    let poly = |pts: &[(f32, f32)]| {
        let v: Vec<Xy> = pts.iter().map(|(x, y)| p(*x, *y)).collect();
        painter.add(Shape::closed_line(v, stroke));
    };
    match icon {
        Icon::Pin => {
            line((-0.35, -0.7), (0.35, -0.7));
            line((-0.2, -0.7), (-0.15, -0.1));
            line((0.2, -0.7), (0.15, -0.1));
            line((-0.45, -0.1), (0.45, -0.1));
            line((0.0, -0.1), (0.0, 0.75));
        }
        Icon::Lock | Icon::Unlock => {
            // A body with a shackle in it; open, the shackle is raised and one end is free.
            let open = icon == Icon::Unlock;
            let (r, top, foot) = (0.42, if open { -0.52 } else { -0.32 }, 0.0);
            let mut shackle = vec![p(-r, foot)];
            shackle.extend((0..=8).map(|i| {
                let a = std::f32::consts::PI * i as f32 / 8.0;
                p(-r * a.cos(), top - r * a.sin())
            }));
            shackle.push(p(r, if open { top + 0.12 } else { foot }));
            painter.add(Shape::line(shackle, Stroke::new(width * 1.25, color)));
            painter.rect_filled(Rect::centred(p(0.0, 0.42), xy(s * 1.44, s * 1.0)), s * 0.16, color);
        }
        Icon::Close => {
            line((-0.5, -0.5), (0.5, 0.5));
            line((0.5, -0.5), (-0.5, 0.5));
        }
        Icon::Settings => {
            circle(0.0, 0.0, 0.28, false);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                line(
                    (a.cos() * 0.55, a.sin() * 0.55),
                    (a.cos() * 0.82, a.sin() * 0.82),
                );
            }
        }
        Icon::Keyboard => {
            painter.rect_stroke(
                Rect::centred(c, xy(s * 1.7, s * 1.15)),
                2.0,
                stroke,
            );
            for i in 0..4 {
                let x = -0.55 + i as f32 * 0.36;
                line((x, -0.18), (x, -0.18));
                line((x, 0.12), (x + 0.1, 0.12));
            }
        }
        Icon::WristMenu => {
            painter.rect_stroke(
                Rect::centred(p(0.0, 0.0), xy(s * 1.0, s * 1.0)),
                s * 0.2,
                stroke,
            );
            line((-0.2, -0.55), (-0.2, -0.85));
            line((0.2, -0.55), (0.2, -0.85));
            line((-0.2, 0.55), (-0.2, 0.85));
            line((0.2, 0.55), (0.2, 0.85));
            line((0.0, 0.0), (0.0, -0.3));
            line((0.0, 0.0), (0.22, 0.12));
        }
        Icon::ChevronLeft => {
            line((0.25, -0.45), (-0.25, 0.0));
            line((-0.25, 0.0), (0.25, 0.45));
        }
        Icon::ChevronRight => {
            line((-0.25, -0.45), (0.25, 0.0));
            line((0.25, 0.0), (-0.25, 0.45));
        }
        Icon::ChevronDown => {
            line((-0.45, -0.22), (0.0, 0.25));
            line((0.0, 0.25), (0.45, -0.22));
        }
        Icon::Plus => {
            line((-0.5, 0.0), (0.5, 0.0));
            line((0.0, -0.5), (0.0, 0.5));
        }
        Icon::Minus => {
            line((-0.5, 0.0), (0.5, 0.0));
        }
        Icon::Check => {
            line((-0.5, 0.0), (-0.12, 0.42));
            line((-0.12, 0.42), (0.55, -0.4));
        }
        Icon::Warning => {
            poly(&[(0.0, -0.72), (0.72, 0.55), (-0.72, 0.55)]);
            line((0.0, -0.28), (0.0, 0.15));
            circle(0.0, 0.38, 0.05, true);
        }
        Icon::Info => {
            circle(0.0, 0.0, 0.75, false);
            circle(0.0, -0.38, 0.07, true);
            line((0.0, -0.12), (0.0, 0.42));
        }
        Icon::Battery => {
            painter.rect_stroke(
                Rect::centred(c, xy(s * 1.5, s * 0.8)),
                2.0,
                stroke,
            );
            painter.rect_filled(
                Rect::centred(p(0.42, 0.0), xy(s * 0.12, s * 0.36)),
                1.0,
                color,
            );
            painter.rect_filled(
                Rect::centred(p(-0.45, 0.0), xy(s * 0.55, s * 0.5)),
                1.0,
                color,
            );
        }
        Icon::Play => {
            poly(&[(-0.45, -0.6), (0.6, 0.0), (-0.45, 0.6)]);
        }
        Icon::Pause => {
            line((-0.3, -0.55), (-0.3, 0.55));
            line((0.3, -0.55), (0.3, 0.55));
        }
        Icon::Next => {
            poly(&[(-0.6, -0.55), (0.05, 0.0), (-0.6, 0.55)]);
            poly(&[(0.1, -0.55), (0.75, 0.0), (0.1, 0.55)]);
        }
        Icon::Prev => {
            poly(&[(0.6, -0.55), (-0.05, 0.0), (0.6, 0.55)]);
            poly(&[(-0.1, -0.55), (-0.75, 0.0), (-0.1, 0.55)]);
        }
        Icon::Recenter => {
            circle(0.0, 0.0, 0.55, false);
            circle(0.0, 0.0, 0.08, true);
            line((0.0, -0.85), (0.0, -0.62));
            line((0.0, 0.62), (0.0, 0.85));
            line((-0.85, 0.0), (-0.62, 0.0));
            line((0.62, 0.0), (0.85, 0.0));
        }
        Icon::Folder => {
            poly(&[
                (-0.7, -0.5),
                (-0.2, -0.5),
                (-0.05, -0.3),
                (0.7, -0.3),
                (0.7, 0.6),
                (-0.7, 0.6),
            ]);
        }
        Icon::Refresh => {
            let pts: Vec<Xy> = (0..=18)
                .map(|i| {
                    let a = i as f32 / 18.0 * std::f32::consts::TAU * 0.8 - 0.4;
                    p(a.cos() * 0.6, a.sin() * 0.6)
                })
                .collect();
            painter.add(Shape::line(pts, stroke));
            poly(&[(0.35, -0.55), (0.7, -0.35), (0.45, 0.0)]);
        }
        Icon::Volume => {
            poly(&[
                (-0.55, -0.2),
                (-0.25, -0.2),
                (0.1, -0.55),
                (0.1, 0.55),
                (-0.25, 0.2),
                (-0.55, 0.2),
            ]);
            painter.add(Shape::line(
                [p(0.3, -0.35), p(0.55, 0.0), p(0.3, 0.35)],
                stroke,
            ));
        }
        Icon::Search => {
            circle(-0.15, -0.15, 0.42, false);
            line((0.18, 0.18), (0.65, 0.65));
        }
        Icon::Eye => {
            painter.add(Shape::line(
                [
                    p(-0.7, 0.0),
                    p(-0.25, -0.35),
                    p(0.25, -0.35),
                    p(0.7, 0.0),
                    p(0.25, 0.35),
                    p(-0.25, 0.35),
                    p(-0.7, 0.0),
                ],
                stroke,
            ));
            circle(0.0, 0.0, 0.18, true);
        }
        Icon::EyeOff => {
            painter.add(Shape::line(
                [
                    p(-0.7, 0.0),
                    p(-0.25, -0.35),
                    p(0.25, -0.35),
                    p(0.7, 0.0),
                    p(0.25, 0.35),
                    p(-0.25, 0.35),
                    p(-0.7, 0.0),
                ],
                stroke,
            ));
            line((-0.6, -0.6), (0.6, 0.6));
        }
        Icon::Grid => {
            for x in [-0.55, 0.05] {
                for y in [-0.55, 0.05] {
                    painter.rect_filled(
                        Rect::new(p(x, y), Xy::both(s * 0.45)),
                        2.0,
                        color,
                    );
                }
            }
        }
        Icon::Monitor => {
            painter.rect_stroke(
                Rect::centred(p(0.0, -0.1), xy(s * 1.5, s * 1.0)),
                2.0,
                stroke,
            );
            line((-0.25, 0.55), (0.25, 0.55));
            line((0.0, 0.4), (0.0, 0.55));
        }
        Icon::Window => {
            painter.rect_stroke(
                Rect::centred(c, xy(s * 1.4, s * 1.2)),
                2.0,
                stroke,
            );
            line((-0.7, -0.35), (0.7, -0.35));
            circle(-0.55, -0.5, 0.05, true);
            circle(-0.38, -0.5, 0.05, true);
        }
        Icon::Trash => {
            line((-0.5, -0.5), (0.5, -0.5));
            line((-0.35, -0.5), (-0.3, 0.65));
            line((0.35, -0.5), (0.3, 0.65));
            line((-0.3, 0.65), (0.3, 0.65));
            line((-0.2, -0.75), (0.2, -0.75));
            line((-0.2, -0.75), (-0.2, -0.5));
            line((0.2, -0.75), (0.2, -0.5));
        }
        Icon::Copy => {
            painter.rect_stroke(
                Rect::centred(p(-0.15, -0.15), Xy::both(s * 0.85)),
                2.0,
                stroke,
            );
            painter.rect_stroke(
                Rect::centred(p(0.2, 0.2), Xy::both(s * 0.85)),
                2.0,
                stroke,
            );
        }
        Icon::Link => {
            line((-0.5, -0.15), (-0.15, -0.5));
            line((0.5, 0.15), (0.15, 0.5));
            line((-0.15, -0.5), (0.5, 0.15));
            line((-0.5, -0.15), (0.15, 0.5));
        }
        Icon::Sparkle => {
            line((0.0, -0.8), (0.0, 0.8));
            line((-0.8, 0.0), (0.8, 0.0));
            line((-0.5, -0.5), (0.5, 0.5));
            line((0.5, -0.5), (-0.5, 0.5));
        }
        Icon::Camera => {
            painter.rect_stroke(
                Rect::centred(c, xy(s * 1.5, s * 1.0)),
                2.0,
                stroke,
            );
            circle(0.0, 0.0, 0.25, false);
            line((-0.35, -0.5), (-0.15, -0.75));
            line((0.15, -0.75), (0.35, -0.5));
        }
        Icon::Mouse => {
            painter.rect_stroke(
                Rect::centred(c, xy(s * 0.8, s * 1.4)),
                5.0,
                stroke,
            );
            line((0.0, -0.7), (0.0, -0.1));
        }
        Icon::Gamepad => {
            painter.rect_stroke(
                Rect::centred(p(0.0, 0.1), xy(s * 1.6, s * 0.85)),
                s * 0.3,
                stroke,
            );
            line((-0.45, 0.1), (-0.15, 0.1));
            line((-0.3, -0.05), (-0.3, 0.25));
            circle(0.35, 0.0, 0.07, true);
            circle(0.55, 0.15, 0.07, true);
        }
        Icon::Bell => {
            painter.add(Shape::line(
                [
                    p(-0.55, 0.4),
                    p(-0.4, 0.2),
                    p(-0.4, -0.2),
                    p(0.0, -0.62),
                    p(0.4, -0.2),
                    p(0.4, 0.2),
                    p(0.55, 0.4),
                    p(-0.55, 0.4),
                ],
                stroke,
            ));
            circle(0.0, 0.62, 0.12, true);
        }
        Icon::Clock => {
            circle(0.0, 0.0, 0.75, false);
            line((0.0, 0.0), (0.0, -0.45));
            line((0.0, 0.0), (0.3, 0.15));
        }
        Icon::Plug => {
            line((-0.35, -0.7), (-0.35, -0.2));
            line((0.35, -0.7), (0.35, -0.2));
            painter.rect_stroke(
                Rect::centred(p(0.0, 0.05), xy(s * 0.8, s * 0.6)),
                2.0,
                stroke,
            );
            line((0.0, 0.35), (0.0, 0.75));
        }
        Icon::User => {
            circle(0.0, -0.35, 0.3, false);
            painter.add(Shape::line(
                [
                    p(-0.6, 0.7),
                    p(-0.6, 0.4),
                    p(-0.3, 0.1),
                    p(0.3, 0.1),
                    p(0.6, 0.4),
                    p(0.6, 0.7),
                ],
                stroke,
            ));
        }
        Icon::Wifi => {
            for r in [0.35, 0.62, 0.88] {
                let pts: Vec<Xy> = (0..=12)
                    .map(|i| {
                        let a = -2.4 + i as f32 / 12.0 * 1.8;
                        p(a.cos() * r, a.sin() * r)
                    })
                    .collect();
                painter.add(Shape::line(pts, stroke));
            }
            circle(0.0, 0.55, 0.07, true);
        }
        Icon::Gpu => {
            painter.rect_stroke(Rect::centred(c, Xy::both(s * 1.2)), 2.0, stroke);
            circle(0.0, 0.0, 0.25, false);
            for i in -1..=1 {
                line((i as f32 * 0.45, -0.6), (i as f32 * 0.45, -0.85));
                line((i as f32 * 0.45, 0.6), (i as f32 * 0.45, 0.85));
            }
        }
        Icon::Cpu => {
            painter.rect_stroke(Rect::centred(c, Xy::both(s * 1.1)), 2.0, stroke);
            painter.rect_stroke(
                Rect::centred(c, Xy::both(s * 0.55)),
                1.0,
                stroke,
            );
            for i in -1..=1 {
                line((i as f32 * 0.35, -0.55), (i as f32 * 0.35, -0.8));
                line((i as f32 * 0.35, 0.55), (i as f32 * 0.35, 0.8));
                line((-0.55, i as f32 * 0.35), (-0.8, i as f32 * 0.35));
                line((0.55, i as f32 * 0.35), (0.8, i as f32 * 0.35));
            }
        }
    }
}

/// The app icon, as in tools/icon/asprena.svg, whose 240 units of ground fill `rect`.
pub fn app(rect: gui::Rect) -> Vec<Shape> {
    use gui::{xy, Color, Corners, Stroke};
    const TOP: Color = Color::rgb(255, 92, 116);
    const BODY: Color = Color::rgb(232, 58, 90);
    const RIGHT: Color = Color::rgb(239, 228, 214);
    let k = rect.width() / 240.0;
    let p = |x: f32, y: f32| xy(rect.left + (x - 17.0) * k, rect.top + (y - 16.0) * k);
    let piece = |points: [(f32, f32); 4], fill| Shape::Path {
        points: points.map(|(x, y)| p(x, y)).into(),
        closed: true,
        fill,
        stroke: Stroke::NONE,
    };
    // The long piece: around (213, 181), a little wider towards the foot.
    let long: Vec<_> = (0..=12)
        .map(|i| {
            let t = i as f32 / 12.0;
            let (a, r) = ((152.0 + 34.0 * t).to_radians(), 148.3 + 1.7 * t);
            p(213.0 + r * a.cos(), 181.0 - r * a.sin())
        })
        .collect();
    let (from, to) = (p(167.0, 74.0), p(211.0, 196.0));
    vec![
        Shape::rect_filled(rect, Corners::all(56.0 * k), Color::rgb(35, 30, 39)),
        Shape::line(long, Stroke::new(34.0 * k, BODY)),
        Shape::circle_filled(p(63.8, 196.7), 18.0 * k, BODY),
        piece([(76.6, 90.7), (98.8, 66.8), (115.1, 83.1), (99.3, 105.7)], TOP),
        piece([(111.0, 57.3), (127.8, 47.3), (137.0, 61.7), (124.1, 73.2)], TOP),
        Shape::segment(from, to, Stroke::new(31.0 * k, RIGHT)),
        Shape::circle_filled(from, 15.5 * k, RIGHT),
        Shape::circle_filled(to, 15.5 * k, RIGHT),
    ]
}
