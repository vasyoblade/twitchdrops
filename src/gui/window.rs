//! A window without a title bar. macOS keeps its native buttons above our content,
//! Windows gets drawn ones, and other systems keep their own frame.
#[cfg(any(target_os = "macos", windows))]
use eframe::CreationContext;
use eframe::egui::{
    Color32, Context, CursorIcon, Id, PointerButton, Rect, ResizeDirection, Sense, Stroke,
    StrokeKind, Ui, Vec2, ViewportBuilder, ViewportCommand, WidgetInfo, WidgetType, vec2,
};
#[cfg(any(target_os = "macos", windows))]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{MUTED, RAISED, WHITE};

/// A new window has this size unless the screen has less room for it.
const SIZE: Vec2 = vec2(960., 730.);
/// Enough for the page with the sign-in code, and all that the taskbar leaves
/// of a 1920×1080 screen at 200 %.
pub(super) const MIN_SIZE: Vec2 = vec2(780., 492.);

// Windows has no frame to put its buttons in, so they are part of the page.
const DRAWN: bool = cfg!(windows);
const CAPTION: Vec2 = vec2(46., 40.);
const GRIP: f32 = 6.;
// The right edge and the centre of the native buttons, counted from the top left corner.
const BUTTONS: Vec2 = vec2(72., 20.);

fn buttons_id() -> Id {
    Id::new("window-buttons")
}

pub(super) fn viewport(builder: ViewportBuilder) -> ViewportBuilder {
    let builder = builder.with_inner_size(SIZE).with_min_inner_size(MIN_SIZE);
    if cfg!(target_os = "macos") {
        builder
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
    } else {
        builder.with_decorations(!DRAWN)
    }
}

/// The strip along the top edge that stands in for a title bar.
#[derive(Clone, Copy)]
pub(super) struct Strip {
    pub height: f32,
    /// Vertical centre shared with the native window buttons.
    pub center: f32,
    /// Free from here on, to the right of the native buttons.
    pub leading: f32,
    /// Taken by the drawn buttons at the right edge.
    pub trailing: f32,
}

impl Strip {
    pub fn new(ctx: &Context) -> Self {
        // Native buttons keep their size when the page is zoomed with the keyboard.
        let zoom = ctx.zoom_factor();
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let native = ctx.data(|d| d.get_temp(buttons_id())).unwrap_or(BUTTONS);
        let center = (native.y / zoom).max(native.y);
        Self {
            height: center + 24.,
            center,
            leading: if cfg!(target_os = "macos") && !fullscreen {
                native.x / zoom + 8.
            } else {
                10.
            },
            trailing: if DRAWN { CAPTION.x * 3. } else { 0. },
        }
    }
}

fn maximized(ctx: &Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// Move the window by an empty part of the strip. Add buttons after this call.
pub(super) fn drag(ui: &Ui, rect: Rect) {
    if !cfg!(any(target_os = "macos", windows)) {
        return;
    }
    let bar = ui.interact(rect, ui.id().with("window-drag"), Sense::click_and_drag());
    if bar.double_clicked() {
        let maximized = maximized(ui.ctx());
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    } else if bar.drag_started_by(PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// Minimize, maximize and close for a window without a system frame.
pub(super) fn captions(ui: &Ui, area: Rect) {
    if !DRAWN {
        return;
    }
    let maximized = maximized(ui.ctx());
    let buttons = [
        ("Закрыть", ViewportCommand::Close),
        (
            if maximized {
                "Восстановить"
            } else {
                "Развернуть"
            },
            ViewportCommand::Maximized(!maximized),
        ),
        ("Свернуть", ViewportCommand::Minimized(true)),
    ];
    for (i, (label, command)) in buttons.into_iter().enumerate() {
        let corner = area.right_top() - vec2(CAPTION.x * (i + 1) as f32, 0.);
        let rect = Rect::from_min_size(corner, CAPTION);
        let button = ui.interact(rect, ui.id().with(("caption", i)), Sense::click());
        button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
        let p = ui.painter();
        let mut color = MUTED;
        if button.hovered() {
            let fill = if i == 0 {
                Color32::from_rgb(196, 43, 28)
            } else {
                RAISED
            };
            p.rect_filled(rect, 0, fill);
            color = WHITE;
        }
        let stroke = Stroke::new(1.0_f32, color);
        let c = rect.center();
        match i {
            0 => {
                for y in [-5., 5.] {
                    p.line_segment([c + vec2(-5., y), c + vec2(5., -y)], stroke);
                }
            }
            1 if maximized => {
                let front = Rect::from_center_size(c + vec2(-1., 1.), Vec2::splat(8.));
                p.rect_stroke(front, 1, stroke, StrokeKind::Middle);
                p.line(
                    vec![c + vec2(-3., -5.), c + vec2(5., -5.), c + vec2(5., 3.)],
                    stroke,
                );
            }
            1 => {
                let frame = Rect::from_center_size(c, Vec2::splat(10.));
                p.rect_stroke(frame, 1, stroke, StrokeKind::Middle);
            }
            _ => {
                p.line_segment([c - vec2(5., 0.), c + vec2(5., 0.)], stroke);
            }
        }
        if button.clicked() {
            ui.ctx().send_viewport_cmd(command);
        }
    }
}

/// Resize by the edges, which the system frame would otherwise handle.
/// Call last, so the edges win over whatever lies beneath them.
pub(super) fn borders(ui: &Ui, area: Rect) {
    let fullscreen = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
    if !DRAWN || fullscreen || maximized(ui.ctx()) {
        return;
    }
    let Some(pointer) = ui.input(|i| i.pointer.latest_pos()) else {
        return;
    };
    let Some(direction) = edge(area, pointer) else {
        return;
    };
    let grip = ui.interact(
        Rect::from_center_size(pointer, Vec2::splat(1.)),
        ui.id().with("window-resize"),
        Sense::drag(),
    );
    if !grip.contains_pointer() {
        return;
    }
    ui.ctx().set_cursor_icon(match direction {
        ResizeDirection::North | ResizeDirection::South => CursorIcon::ResizeVertical,
        ResizeDirection::East | ResizeDirection::West => CursorIcon::ResizeHorizontal,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::ResizeNwSe,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::ResizeNeSw,
    });
    if ui.input(|i| i.pointer.primary_pressed()) {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

fn edge(area: Rect, at: eframe::egui::Pos2) -> Option<ResizeDirection> {
    if !area.contains(at) {
        return None;
    }
    let west = at.x < area.left() + GRIP;
    let east = at.x > area.right() - GRIP;
    let north = at.y < area.top() + GRIP;
    let south = at.y > area.bottom() - GRIP;
    Some(match (north, south, west, east) {
        (true, _, true, _) => ResizeDirection::NorthWest,
        (true, _, _, true) => ResizeDirection::NorthEast,
        (_, true, true, _) => ResizeDirection::SouthWest,
        (_, true, _, true) => ResizeDirection::SouthEast,
        (true, ..) => ResizeDirection::North,
        (_, true, ..) => ResizeDirection::South,
        (_, _, true, _) => ResizeDirection::West,
        (.., true) => ResizeDirection::East,
        _ => return None,
    })
}

/// The size of a new window when the taskbar or the Dock leaves this much space.
#[cfg(any(target_os = "macos", windows))]
fn fit(free: Vec2) -> Vec2 {
    const MARGIN: f32 = 16.;
    SIZE.min(free - Vec2::splat(2. * MARGIN)).max(MIN_SIZE)
}

#[cfg(target_os = "macos")]
pub(super) fn native(
    cc: &CreationContext<'_>,
) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    let RawWindowHandle::AppKit(handle) = cc.window_handle().ok()?.as_raw() else {
        return None;
    };
    // SAFETY: eframe owns this view and creates the app on the main thread.
    let view = unsafe { handle.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
    view.window()
}

#[cfg(windows)]
pub(super) fn native(cc: &CreationContext<'_>) -> Option<*mut std::ffi::c_void> {
    let RawWindowHandle::Win32(handle) = cc.window_handle().ok()?.as_raw() else {
        return None;
    };
    Some(handle.hwnd.get() as *mut _)
}

/// Fit the new window into its screen. It is still hidden at this point.
#[cfg(target_os = "macos")]
pub(super) fn place(cc: &CreationContext<'_>) {
    let Some(window) = native(cc) else {
        return;
    };
    let Some(screen) = window.screen() else {
        return;
    };
    let mut size = screen.visibleFrame().size;
    let fitted = fit(vec2(size.width as f32, size.height as f32));
    (size.width, size.height) = (fitted.x.into(), fitted.y.into());
    window.setContentSize(size);
    window.center();
}

/// Fit the new window into its screen. It is still hidden at this point.
/// Windows would place it without regard to its size and the taskbar.
#[cfg(windows)]
pub(super) fn place(cc: &CreationContext<'_>) {
    use std::{ffi::c_void, ptr};

    #[repr(C)]
    #[derive(Default)]
    struct MonitorInfo {
        size: u32,
        screen: [i32; 4],
        free: [i32; 4],
        flags: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MonitorFromWindow(window: *mut c_void, fallback: u32) -> *mut c_void;
        fn GetMonitorInfoW(monitor: *mut c_void, info: *mut MonitorInfo) -> i32;
        fn SetWindowPos(
            window: *mut c_void,
            after: *mut c_void,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            flags: u32,
        ) -> i32;
    }
    const NEAREST: u32 = 2;
    const SAME_ORDER: u32 = 4;
    const INACTIVE: u32 = 16;

    let Some(window) = native(cc) else {
        return;
    };
    let mut info = MonitorInfo {
        size: size_of::<MonitorInfo>() as u32,
        ..Default::default()
    };
    // SAFETY: the window belongs to this thread, and the structure has the
    // layout and the size that Windows expects.
    if unsafe { GetMonitorInfoW(MonitorFromWindow(window, NEAREST), &mut info) } == 0 {
        return;
    }
    let [left, top, right, bottom] = info.free;
    let free = vec2((right - left) as f32, (bottom - top) as f32);
    let scale = cc.egui_ctx.pixels_per_point();
    let size = fit(free / scale) * scale;
    // The top left corner stays visible even if the smallest size does not fit.
    let gap = ((free - size) / 2.).max(Vec2::ZERO);
    // SAFETY: as above. This only moves and resizes the window.
    unsafe {
        SetWindowPos(
            window,
            ptr::null_mut(),
            left + gap.x as i32,
            top + gap.y as i32,
            size.x as i32,
            size.y as i32,
            SAME_ORDER | INACTIVE,
        );
    }
}

/// An empty compact toolbar. It makes AppKit itself lay out the window buttons
/// in a taller strip, so they stay in place while resizing.
#[cfg(target_os = "macos")]
pub(super) struct Toolbar {
    window: objc2::rc::Retained<objc2_app_kit::NSWindow>,
    shown: bool,
}

#[cfg(target_os = "macos")]
impl Toolbar {
    pub fn attach(cc: &CreationContext<'_>) -> Option<Self> {
        use objc2_app_kit::{NSTitlebarSeparatorStyle, NSWindowButton, NSWindowToolbarStyle};
        let window = native(cc)?;
        let toolbar = objc2::available!(macos = 11.0).then(|| {
            window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
            window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
            let mut toolbar = Self {
                window: window.clone(),
                shown: false,
            };
            toolbar.sync(false);
            toolbar
        });
        // Their place depends on the system and on the SDK of the build.
        window.layoutIfNeeded();
        if let Some(zoom) = window.standardWindowButton(NSWindowButton::ZoomButton) {
            let button = zoom.convertRect_toView(zoom.bounds(), None);
            let place = vec2(
                (button.origin.x + button.size.width) as f32,
                (window.frame().size.height - button.origin.y - button.size.height / 2.) as f32,
            );
            cc.egui_ctx.data_mut(|d| d.insert_temp(buttons_id(), place));
        }
        toolbar
    }

    // In full screen AppKit would keep even an empty toolbar above the page.
    pub fn sync(&mut self, fullscreen: bool) {
        use objc2_app_kit::NSToolbar;
        if self.shown != fullscreen {
            return;
        }
        let Some(main) = objc2::MainThreadMarker::new() else {
            return;
        };
        self.shown = !fullscreen;
        let toolbar = self.shown.then(|| NSToolbar::new(main));
        self.window.setToolbar(toolbar.as_deref());
    }
}

/// Restore the shadow and rounded corners that a frameless window loses.
#[cfg(windows)]
pub(super) fn shadow(cc: &CreationContext<'_>) {
    use std::ffi::c_void;

    #[repr(C)]
    struct Margins([i32; 4]);
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmExtendFrameIntoClientArea(window: *mut c_void, margins: *const Margins) -> i32;
        fn DwmSetWindowAttribute(
            window: *mut c_void,
            attribute: u32,
            value: *const c_void,
            size: u32,
        ) -> i32;
    }
    const WINDOW_CORNER_PREFERENCE: u32 = 33;
    static ROUND: u32 = 2;

    let Some(window) = native(cc) else {
        return;
    };
    // SAFETY: the window outlives both calls and they only read the pointed-to
    // values. Windows 10 rejects the corner preference, which is harmless.
    unsafe {
        DwmExtendFrameIntoClientArea(window, &Margins([1; 4]));
        DwmSetWindowAttribute(
            window,
            WINDOW_CORNER_PREFERENCE,
            (&raw const ROUND).cast(),
            size_of::<u32>() as u32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Pos2, pos2};

    #[test]
    #[cfg(any(target_os = "macos", windows))]
    fn a_new_window_fits_next_to_the_taskbar() {
        // The space above a taskbar 48 points high, depending on the scale of the screen.
        for (screen, scale, expected) in [
            (vec2(1920., 1080.), 1., SIZE),
            (vec2(1366., 768.), 1., vec2(960., 688.)),
            (vec2(1920., 1080.), 1.5, vec2(960., 640.)),
            (vec2(1920., 1080.), 2., vec2(928., 492.)),
        ] {
            let free = screen / scale - vec2(0., 48.);
            let size = fit(free);
            assert_eq!(size, expected, "{screen:?} at {scale}");
            assert!(size.x <= free.x && size.y <= free.y);
        }
    }

    #[test]
    fn edges_resize_in_the_direction_of_the_pointer() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
        for (at, expected) in [
            (pos2(1., 1.), Some(ResizeDirection::NorthWest)),
            (pos2(799., 1.), Some(ResizeDirection::NorthEast)),
            (pos2(1., 599.), Some(ResizeDirection::SouthWest)),
            (pos2(799., 599.), Some(ResizeDirection::SouthEast)),
            (pos2(400., 1.), Some(ResizeDirection::North)),
            (pos2(400., 599.), Some(ResizeDirection::South)),
            (pos2(1., 300.), Some(ResizeDirection::West)),
            (pos2(799., 300.), Some(ResizeDirection::East)),
            (pos2(400., 300.), None),
            (pos2(-5., 300.), None),
        ] {
            assert_eq!(edge(area, at), expected, "{at:?}");
        }
    }
}
