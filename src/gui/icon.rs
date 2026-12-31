//! Small line icons drawn in points so they stay sharp at any display scale.
use eframe::egui::{
    Color32, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2, epaint::CubicBezierShape, vec2,
};

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Search,
    Sparkles,
    #[cfg(target_os = "macos")]
    Moon,
    User,
    Exit,
    External,
    Gift,
    Broadcast,
    Eye,
    Clock,
    Refresh,
    Download,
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
        match self {
            Self::Search => {
                p.circle_stroke(at(-1.8, -1.8), 7. * scale, stroke);
                line(&[(3., 3.), (9., 9.)]);
            }
            Self::Sparkles => {
                curve([(-2., -9.), (-1., -1.), (0., 0.), (7., 1.)]);
                curve([(7., 1.), (0., 2.), (-1., 3.), (-2., 10.)]);
                curve([(-2., 10.), (-3., 3.), (-4., 2.), (-11., 1.)]);
                curve([(-11., 1.), (-4., 0.), (-3., -1.), (-2., -9.)]);
                line(&[(7., -11.), (7., -4.)]);
                line(&[(3.5, -7.5), (10.5, -7.5)]);
            }
            #[cfg(target_os = "macos")]
            Self::Moon => {
                curve([(9., 3.), (1., 6.), (-5., 0.), (-2., -9.)]);
                curve([(-2., -9.), (-13., -6.), (-11., 9.), (0., 9.)]);
                curve([(0., 9.), (4., 9.), (7., 7.), (9., 3.)]);
            }
            Self::User => {
                p.circle_stroke(at(0., -4.), 4. * scale, stroke);
                curve([(-8., 9.), (-8., 1.), (8., 1.), (8., 9.)]);
            }
            Self::Exit => {
                line(&[(-1., -9.), (-9., -9.), (-9., 9.), (-1., 9.)]);
                line(&[(-3., 0.), (10., 0.)]);
                line(&[(5., -5.), (10., 0.), (5., 5.)]);
            }
            Self::External => {
                line(&[(-7., 7.), (7., -7.)]);
                line(&[(-5., -7.), (7., -7.), (7., 5.)]);
            }
            Self::Gift => {
                for s in [-1., 1.] {
                    curve([(0., -4.), (s * 3., -16.), (s * 14., -4.), (s * 4., -4.)]);
                }
                let lid = Rect::from_min_max(at(-10., -4.), at(10., 0.));
                p.rect_stroke(lid, 1, stroke, StrokeKind::Middle);
                line(&[(-8., 0.), (-8., 9.), (8., 9.), (8., 0.)]);
                line(&[(0., -4.), (0., 9.)]);
            }
            Self::Broadcast => {
                p.circle_filled(center, 2. * scale, color);
                for start in [-0.84, std::f32::consts::PI - 0.84] {
                    arc(6., start, 1.68);
                    arc(10., start, 1.68);
                }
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
                arc(8.5, 0.2, 5.42);
                line(&[(0., -5.2), (6.7, -5.2), (6.7, -11.9)]);
            }
            Self::Download => {
                line(&[(0., -10.), (0., 4.)]);
                line(&[(-5., -1.), (0., 4.), (5., -1.)]);
                line(&[(-8., 5.), (-8., 9.), (8., 9.), (8., 5.)]);
            }
        }
    }
}
