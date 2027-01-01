//! Small line icons drawn in points so they stay sharp at any display scale.
use std::f32::consts::{PI, TAU};

use eframe::egui::{
    Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, epaint::CubicBezierShape, vec2,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Icon {
    Plus,
    Search,
    Gamepad,
    Sidebar,
    Sliders,
    Calendar,
    Gift,
    External,
    Sparkles,
    #[cfg(any(target_os = "macos", windows))]
    Bell,
    #[cfg(any(target_os = "macos", windows))]
    Power,
    #[cfg(any(target_os = "macos", windows))]
    Tray,
    #[cfg(target_os = "macos")]
    Moon,
    User,
    Exit,
    Eye,
    Clock,
    Refresh,
    Download,
    Copy,
    Font,
    Alert,
    Check,
    Close,
    Play,
    Stop,
}

impl Icon {
    pub(super) fn paint(self, p: &Painter, center: Pos2, size: f32, color: Color32) {
        let scale = size / 24.;
        let at = |x, y| center + vec2(x, y) * scale;
        let stroke = Stroke::new((1.9 * scale).clamp(1.35, 2.2), color);
        let line = |points: &[(f32, f32)]| {
            p.line(points.iter().map(|&(x, y)| at(x, y)).collect(), stroke);
        };
        let arc = |radius: f32, from: f32, length: f32| {
            let points = (0..=24)
                .map(|i| center + Vec2::angled(from + length * i as f32 / 24.) * radius * scale)
                .collect();
            p.line(points, stroke);
        };
        let curve = |points: [(f32, f32); 4]| {
            p.add(CubicBezierShape::from_points_stroke(
                points.map(|(x, y)| at(x, y)),
                false,
                Color32::TRANSPARENT,
                stroke,
            ));
        };
        let outline = |min: (f32, f32), max: (f32, f32), radius: f32| {
            let rect = Rect::from_min_max(at(min.0, min.1), at(max.0, max.1));
            p.rect_stroke(rect, radius * scale, stroke, StrokeKind::Middle);
        };
        match self {
            #[cfg(any(target_os = "macos", windows))]
            Self::Tray => {
                outline((-9., -8.), (9., 8.), 2.);
                line(&[(-9., -3.), (9., -3.)]);
                line(&[(-4., 4.), (4., 4.)]);
            }
            #[cfg(any(target_os = "macos", windows))]
            Self::Power => {
                line(&[(0., -10.), (0., 0.)]);
                arc(8.5, -0.3 * PI, 1.6 * PI);
            }
            #[cfg(any(target_os = "macos", windows))]
            Self::Bell => {
                for s in [-1., 1.] {
                    curve([(0., -9.), (8. * s, -9.), (4. * s, 1.), (8. * s, 5.)]);
                }
                line(&[(-8., 5.), (8., 5.)]);
                curve([(-2.5, 8.), (-1.5, 10.3), (1.5, 10.3), (2.5, 8.)]);
            }
            Self::Plus => {
                line(&[(-9., 0.), (9., 0.)]);
                line(&[(0., -9.), (0., 9.)]);
            }
            Self::Search => {
                p.circle_stroke(at(-1.5, -1.5), 7.5 * scale, stroke);
                line(&[(4., 4.), (9.5, 9.5)]);
            }
            Self::Gamepad => {
                for s in [-1., 1.] {
                    curve([(0., -6.), (5. * s, -6.), (8. * s, -8.), (9. * s, -1.)]);
                    curve([(9. * s, -1.), (12. * s, 9.), (9. * s, 10.), (4. * s, 4.)]);
                }
                line(&[(-4., 4.), (4., 4.)]);
                line(&[(-6.5, -1.), (-2.5, -1.)]);
                line(&[(-4.5, -3.), (-4.5, 1.)]);
                p.circle_filled(at(3.5, 0.), scale, color);
                p.circle_filled(at(6., -2.), scale, color);
            }
            Self::Sidebar => {
                outline((-10.5, -8.5), (10.5, 8.5), 4.);
                line(&[(-5.5, -3.8), (-5.5, 3.8)]);
            }
            Self::Sliders => {
                line(&[(-1.5, -5.), (9.5, -5.)]);
                p.circle_stroke(at(-5., -5.), 3.5 * scale, stroke);
                line(&[(-9.5, 5.), (1.5, 5.)]);
                p.circle_stroke(at(5., 5.), 3.5 * scale, stroke);
            }
            Self::Calendar => {
                outline((-9., -7.5), (9., 9.5), 3.);
                line(&[(-9., -2.), (9., -2.)]);
                line(&[(-4.5, -10.5), (-4.5, -5.5)]);
                line(&[(4.5, -10.5), (4.5, -5.5)]);
            }
            Self::Gift => {
                for s in [-1., 1.] {
                    curve([(0., -4.), (s * 3., -16.), (s * 14., -4.), (s * 4., -4.)]);
                }
                outline((-10., -4.), (10., 0.), 1.5);
                line(&[(-8., 0.), (-8., 9.5), (8., 9.5), (8., 0.)]);
                line(&[(0., -4.), (0., 9.5)]);
            }
            Self::External => {
                line(&[(-6.5, 6.5), (6.5, -6.5)]);
                line(&[(-4.5, -6.5), (6.5, -6.5), (6.5, 4.5)]);
            }
            Self::Sparkles => {
                curve([(-2., -9.), (-1., -1.), (0., 0.), (7., 1.)]);
                curve([(7., 1.), (0., 2.), (-1., 3.), (-2., 10.)]);
                curve([(-2., 10.), (-3., 3.), (-4., 2.), (-11., 1.)]);
                curve([(-11., 1.), (-4., 0.), (-3., -1.), (-2., -9.)]);
                line(&[(7.5, -11.), (7.5, -5.)]);
                line(&[(4.5, -8.), (10.5, -8.)]);
            }
            #[cfg(target_os = "macos")]
            Self::Moon => {
                curve([(9., 3.), (1., 6.), (-5., 0.), (-2., -9.)]);
                curve([(-2., -9.), (-13., -6.), (-11., 9.), (0., 9.)]);
                curve([(0., 9.), (4., 9.), (7., 7.), (9., 3.)]);
            }
            Self::User => {
                p.circle_stroke(at(0., -4.5), 4.5 * scale, stroke);
                curve([(-8.5, 9.5), (-8.5, 2.), (8.5, 2.), (8.5, 9.5)]);
            }
            Self::Exit => {
                line(&[(-1., -9.), (-9., -9.), (-9., 9.), (-1., 9.)]);
                line(&[(-3., 0.), (10., 0.)]);
                line(&[(5., -5.), (10., 0.), (5., 5.)]);
            }
            Self::Eye => {
                for s in [-1., 1.] {
                    curve([(-10., 0.), (-5., s * 9.), (5., s * 9.), (10., 0.)]);
                }
                p.circle_stroke(center, 2.5 * scale, stroke);
            }
            Self::Clock => {
                p.circle_stroke(center, scale * 9., stroke);
                line(&[(0., -5.), (0., 0.), (4., 2.)]);
            }
            Self::Refresh => {
                arc(9., 0., 1.5 * PI);
                curve([(0., -9.), (2.5, -9.), (4.9, -8.), (6.7, -6.3)]);
                line(&[(6.7, -6.3), (9., -4.)]);
                line(&[(9., -9.), (9., -4.), (4., -4.)]);
            }
            Self::Download => {
                line(&[(0., -10.), (0., 4.)]);
                line(&[(-5., -1.), (0., 4.), (5., -1.)]);
                line(&[(-8., 5.), (-8., 9.), (8., 9.), (8., 5.)]);
            }
            Self::Copy => {
                outline((-4.5, -4.5), (9.5, 9.5), 3.);
                curve([(-7.5, 4.5), (-9.5, 4.5), (-9.5, 3.), (-9.5, 1.5)]);
                line(&[(-9.5, 1.5), (-9.5, -6.5)]);
                curve([(-9.5, -6.5), (-9.5, -8.5), (-8.5, -9.5), (-6.5, -9.5)]);
                line(&[(-6.5, -9.5), (1.5, -9.5)]);
                curve([(1.5, -9.5), (3.5, -9.5), (4.5, -9.), (4.5, -7.5)]);
            }
            Self::Font => {
                line(&[(-8., 9.), (0., -9.), (8., 9.)]);
                line(&[(-5.2, 3.), (5.2, 3.)]);
            }
            Self::Alert => {
                p.circle_stroke(center, scale * 9.5, stroke);
                line(&[(0., -5.), (0., 1.)]);
                p.circle_filled(at(0., 4.8), 1.3 * scale, color);
            }
            Self::Check => line(&[(-7.5, 0.5), (-2.5, 5.5), (8., -5.5)]),
            Self::Close => {
                line(&[(-6., -6.), (6., 6.)]);
                line(&[(-6., 6.), (6., -6.)]);
            }
            Self::Play => {
                p.add(Shape::convex_polygon(
                    vec![at(-6., -9.), at(9., 0.), at(-6., 9.)],
                    color,
                    Stroke::NONE,
                ));
            }
            Self::Stop => {
                p.rect_filled(
                    Rect::from_center_size(center, Vec2::splat(15. * scale)),
                    3. * scale,
                    color,
                );
            }
        }
    }
}

/// A disclosure arrow. Zero points right, a full turn is one.
pub(super) fn chevron(p: &Painter, center: Pos2, turn: f32, color: Color32) {
    let forward = Vec2::angled(TAU * turn);
    let side = forward.rot90();
    p.line(
        vec![
            center - forward * 2. - side * 4.,
            center + forward * 2.,
            center - forward * 2. + side * 4.,
        ],
        Stroke::new(1.5_f32, color),
    );
}
