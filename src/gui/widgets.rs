//! Controls shared by the sidebar and the pages.
use std::sync::Arc;

use eframe::egui::{
    Align, Align2, Color32, CursorIcon, FontId, Frame, Galley, Image, Layout, Margin, Mesh, Pos2,
    Rect, Response, Sense, Shadow, Stroke, StrokeKind, TextureHandle, Ui, UiBuilder, Vec2,
    WidgetInfo, WidgetType,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use super::{
    BG, BORDER, CORAL, GREEN, Icon, LILAC, LINE, MUTED, PANEL, RAISED, VIOLET, WHITE, heading_font,
};

pub(super) fn from_left() -> Layout {
    Layout::left_to_right(Align::Center)
}

pub(super) fn from_right() -> Layout {
    Layout::right_to_left(Align::Center)
}

/// Fill a place that is already allocated. Unlike a scope, this leaves the layout
/// of the page alone, so whatever follows doesn't move up.
pub(super) fn inside<R>(
    ui: &mut Ui,
    place: Rect,
    layout: Layout,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    add(&mut ui.new_child(UiBuilder::new().max_rect(place).layout(layout)))
}

/// How much attention a button asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Primary,
    Quiet,
    Danger,
    Good,
}

impl Tone {
    fn colors(self) -> (Color32, Color32) {
        match self {
            Self::Primary => (VIOLET, Color32::WHITE),
            Self::Quiet => (RAISED, WHITE),
            Self::Danger => (BG.lerp_to_gamma(CORAL, 0.16), CORAL),
            Self::Good => (GREEN, BG),
        }
    }
}

/// A button at least as wide as `size`, wider when the label needs it.
pub(super) fn button(
    ui: &mut Ui,
    tone: Tone,
    icon: Option<Icon>,
    label: &str,
    size: Vec2,
) -> Response {
    let (fill, color) = tone.colors();
    let small = size.y < 32.;
    let font = heading_font(if small { 13. } else { 14. });
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let glyph = if small { 13. } else { 15. };
    let lead = if icon.is_some() { glyph + 7. } else { 0. };
    let content = lead + galley.size().x;
    let padding = if small { 11. } else { 16. };
    let size = vec2(size.x.max(content + 2. * padding), size.y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    let tint = if response.is_pointer_button_down_on() {
        0.2
    } else if response.hovered() {
        0.1
    } else {
        0.
    };
    let radius = if small { 8 } else { 10 };
    let p = ui.painter();
    p.rect_filled(rect, radius, fill.lerp_to_gamma(color, tint));
    if response.has_focus() {
        p.rect_stroke(
            rect.expand(2.),
            radius + 2,
            Stroke::new(1.5_f32, LILAC),
            StrokeKind::Middle,
        );
    }
    let left = rect.center().x - content / 2.;
    if let Some(icon) = icon {
        let center = Pos2::new(left + glyph / 2., rect.center().y);
        icon.paint(p, center, glyph, color);
    }
    let origin = Pos2::new(left + lead, rect.center().y - galley.size().y / 2.);
    p.galley(origin, galley, color);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A borderless square button. The hint also names it for screen readers.
pub(super) fn icon_button(ui: &mut Ui, icon: Icon, hint: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), hint));
    let active = response.hovered() || response.has_focus();
    if active {
        ui.painter().rect_filled(rect, 8, BORDER);
    }
    icon.paint(
        ui.painter(),
        rect.center(),
        17.,
        if active { WHITE } else { MUTED },
    );
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hint)
}

/// A setting that fits into a row of buttons.
pub(super) fn chip(ui: &mut Ui, value: &mut bool, icon: Icon, label: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::proportional(13.),
        Color32::PLACEHOLDER,
    );
    let size = vec2(galley.size().x + 41., 32.);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *value, label));
    let t = ui.ctx().animate_bool_with_time(response.id, *value, 0.14);
    let hover = response.hovered() || response.has_focus();
    let idle = if hover { RAISED } else { PANEL };
    let color = if hover { WHITE } else { MUTED }.lerp_to_gamma(LILAC, t);
    let p = ui.painter();
    p.rect(
        rect,
        10,
        idle.lerp_to_gamma(PANEL.lerp_to_gamma(VIOLET, 0.24), t),
        Stroke::new(
            1.0_f32,
            BORDER.lerp_to_gamma(BORDER.lerp_to_gamma(VIOLET, 0.6), t),
        ),
        StrokeKind::Inside,
    );
    icon.paint(p, rect.left_center() + vec2(18., 0.), 15., color);
    let origin = rect.left_center() + vec2(30., -galley.size().y / 2.);
    p.galley(origin, galley, color);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub(super) fn switch(ui: &mut Ui, value: &mut bool, label: &str) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(36., 22.), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *value, label));
    let t = ui.ctx().animate_bool_with_time(response.id, *value, 0.14);
    let p = ui.painter();
    p.rect_filled(rect, 11, BORDER.lerp_to_gamma(VIOLET, t));
    if response.has_focus() {
        p.rect_stroke(
            rect.expand(2.),
            13,
            Stroke::new(1.5_f32, LILAC),
            StrokeKind::Middle,
        );
    }
    p.circle_filled(rect.left_center() + vec2(11. + 14. * t, 0.), 8., WHITE);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A flat surface with a hairline edge.
pub(super) fn card(margin: impl Into<Margin>) -> Frame {
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, LINE))
        .corner_radius(16)
        .inner_margin(margin)
}

/// The surface of menus and other lists that float above the page.
pub(super) fn floating(margin: i8) -> Frame {
    Frame::new()
        .fill(RAISED)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(13)
        .inner_margin(margin)
        .shadow(Shadow {
            offset: [0, 8],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(110),
        })
}

/// One line of text, shortened with an ellipsis to fit the width.
pub(super) fn line(ui: &Ui, value: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(value.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width.max(1.));
    ui.painter().layout_job(job)
}

pub(super) fn progress(ui: &Ui, rect: Rect, fraction: f32, color: Color32) {
    let p = ui.painter();
    let radius = rect.height() / 2.;
    p.rect_filled(rect, radius, BORDER);
    if fraction > 0. {
        // Never narrower than its own round ends.
        let width = (rect.width() * fraction.min(1.)).max(rect.height());
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(width, rect.height())),
            radius,
            color,
        );
    }
}

/// Soft light behind artwork.
pub(super) fn glow(ui: &Ui, center: Pos2, radius: f32, color: Color32) {
    const SIDES: u32 = 40;
    const RINGS: u32 = 6;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color);
    for ring in 1..=RINGS {
        let t = ring as f32 / RINGS as f32;
        let fade = (1. - t * t) * (1. - t * t);
        for side in 0..SIDES {
            let angle = std::f32::consts::TAU * side as f32 / SIDES as f32;
            mesh.colored_vertex(
                center + Vec2::angled(angle) * radius * t,
                color.gamma_multiply(fade),
            );
        }
    }
    let at = |ring: u32, side: u32| 1 + ring * SIDES + side % SIDES;
    for side in 0..SIDES {
        mesh.add_triangle(0, at(0, side), at(0, side + 1));
        for ring in 1..RINGS {
            mesh.add_triangle(at(ring - 1, side), at(ring, side), at(ring, side + 1));
            mesh.add_triangle(
                at(ring - 1, side),
                at(ring, side + 1),
                at(ring - 1, side + 1),
            );
        }
    }
    // On a low window it reaches above the scrolled page, which would cut it off.
    let mut painter = ui.painter().clone();
    let top = ui.ctx().content_rect().top();
    painter.set_clip_rect(painter.clip_rect().with_min_y(top));
    painter.add(mesh);
}

/// Box art, or the first letter of the game until the art is there.
pub(super) fn cover(ui: &Ui, rect: Rect, art: Option<&TextureHandle>, name: &str, radius: u8) {
    if let Some(texture) = art {
        Image::from_texture(texture)
            .corner_radius(radius)
            .paint_at(ui, rect);
        return;
    }
    const TINTS: [Color32; 5] = [
        LILAC,
        GREEN,
        CORAL,
        Color32::from_rgb(242, 190, 112),
        Color32::from_rgb(126, 190, 255),
    ];
    let hash = name.bytes().fold(0_usize, |sum, byte| {
        sum.wrapping_mul(31) + usize::from(byte)
    });
    let tint = TINTS[hash % TINTS.len()];
    let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    let p = ui.painter();
    p.rect_filled(rect, radius, PANEL.lerp_to_gamma(tint, 0.26));
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        letter,
        heading_font(rect.height() * 0.46),
        tint,
    );
}
