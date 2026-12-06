//! Rounded window corners, drawn by the app where the window manager does
//! not provide them.
//!
//! On Wayland a window without decorations (ZapWell's own title bar) has no
//! shadow or rounding of its own: the compositor draws neither, and the
//! window is a square. There the window is made transparent once, when it is
//! created, and the interface paints its outer surfaces rounded, leaving the
//! desktop visible in the twelve-point corner cutouts. X11 keeps the opaque
//! square window: a translucent surface there can leave trails behind (#593).
//! Windows uses DWM's own corner preference, and macOS shapes windows itself;
//! both keep [`rounded`] false and paint every surface square.
//!
//! Every surface that reaches a window edge paints its fill with
//! [`outer_corners`], which decides a corner from the rect alone. A new
//! full-window or edge-painting surface must do the same, or its square
//! corner shows over the transparent cutout. A surface that intentionally
//! stays square over an edge says why in a comment.

use std::sync::atomic::{AtomicBool, Ordering};

use egui::{Color32, CornerRadius, Rect};

/// The radius, in points, of the window's rounded corners.
pub const RADIUS: u8 = 12;

/// Whether this window was made transparent so its corners can be rounded.
/// Fixed for the window's life, and read by `Shell::clear_color`, which
/// eframe calls before the frame that could decide it.
static SHAPED: AtomicBool = AtomicBool::new(false);

/// Whether the frame being drawn rounds the window's corners.
static ROUNDED: AtomicBool = AtomicBool::new(false);

/// The `ctx.data` key the tests and the demo use to preview rounding without
/// changing the process-wide state.
#[cfg(any(test, feature = "demo"))]
fn preview_id() -> egui::Id {
    egui::Id::unique("window-shape-rounded-preview")
}

/// Whether the window being created should be transparent so the app can
/// round its corners. Only a Wayland session with ZapWell's own title bar
/// gets one; X11 keeps the opaque surface, and Windows and macOS shape their
/// windows themselves.
pub fn transparent_window() -> bool {
    #[cfg(target_os = "linux")]
    {
        let display = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty());
        let socket = std::env::var_os("WAYLAND_SOCKET").is_some_and(|value| !value.is_empty());
        let x11_backend = std::env::var("WINIT_UNIX_BACKEND")
            .is_ok_and(|value| value.eq_ignore_ascii_case("x11"));
        linux_shaped(fastframe_titlebar::enabled(), display, socket, x11_backend)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// The Linux rule behind [`transparent_window`], apart from the environment
/// so it can be tested.
#[cfg(target_os = "linux")]
pub fn linux_shaped(enabled: bool, display: bool, socket: bool, x11_backend: bool) -> bool {
    enabled && (display || socket) && !x11_backend
}

/// Records whether the window being created was made transparent for its
/// rounded corners. Called before `eframe::run_native`, since eframe asks
/// [`shaped_window`] for the clear colour before any frame logic runs.
pub fn set_window_shaped(shaped: bool) {
    SHAPED.store(shaped, Ordering::Relaxed);
    // A window starts square until the first update has seen its viewport.
    ROUNDED.store(false, Ordering::Relaxed);
}

/// Whether this window was created with room for the rounded corners. This
/// is the creation-time choice, not the frame's: the cutouts stay transparent
/// while a maximized or vibrant window paints square.
pub fn shaped_window() -> bool {
    SHAPED.load(Ordering::Relaxed)
}

/// Follows the window every frame: whether it is shaped, shows ZapWell's own
/// title bar, is neither maximized nor fullscreen, and is not the vibrant
/// Messages theme, whose glass blur is a rectangular callback and whose
/// header veil is square. On Windows the native DWM corners are switched
/// instead; macOS needs nothing.
pub fn update(ctx: &egui::Context, frame: &eframe::Frame, vibrant: bool) {
    #[cfg(target_os = "linux")]
    {
        update_linux(ctx, frame, vibrant);
    }
    #[cfg(target_os = "windows")]
    {
        // Windows keeps its own native corners; `vibrant` is only a reason
        // for the app-drawn ones to stay square.
        let _ = vibrant;
        update_windows(ctx, frame);
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (ctx, frame, vibrant);
        ROUNDED.store(false, Ordering::Relaxed);
    }
}

#[cfg(target_os = "linux")]
fn update_linux(ctx: &egui::Context, frame: &eframe::Frame, vibrant: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let shaped = SHAPED.load(Ordering::Relaxed);
    if !shaped {
        ROUNDED.store(false, Ordering::Relaxed);
        return;
    }
    // A transparent window is only safe, and its cutouts only work, on a
    // Wayland surface. If the session claimed Wayland but the window is not
    // one, stop drawing as if it were for the rest of this window's life.
    let wayland = frame
        .window_handle()
        .is_ok_and(|handle| matches!(handle.as_raw(), RawWindowHandle::Wayland(_)));
    if !wayland {
        SHAPED.store(false, Ordering::Relaxed);
        ROUNDED.store(false, Ordering::Relaxed);
        return;
    }
    let (fullscreen, maximized, covers_monitor) = ctx.input(|input| {
        let viewport = input.viewport();
        (
            viewport.fullscreen,
            viewport.maximized,
            fills_monitor(viewport.inner_rect, viewport.monitor_size),
        )
    });
    let rounded = rounding_allowed(
        shaped,
        fastframe_titlebar::visible(ctx),
        vibrant,
        fullscreen,
        maximized,
        covers_monitor,
    );
    ROUNDED.store(rounded, Ordering::Relaxed);
}

/// The rounding decision, apart from the window, so every reason to stay
/// square is tested. Unknown viewport values (`None`) stay square rather than
/// showing a cutout on a maximized window during a compositor's configure lag.
pub fn rounding_allowed(
    shaped: bool,
    titlebar_visible: bool,
    vibrant: bool,
    fullscreen: Option<bool>,
    maximized: Option<bool>,
    covers_monitor: bool,
) -> bool {
    shaped
        && titlebar_visible
        && !vibrant
        && fullscreen == Some(false)
        && maximized == Some(false)
        && !covers_monitor
}

/// Whether a window of `inner` size fills its monitor's width, which is what
/// a maximized window always reaches (a GNOME maximized window's height is
/// the work area, less than the monitor's). Only the width counts: a
/// full-height, half-width tiled window stays rounded.
pub fn fills_monitor(inner: Option<Rect>, monitor: Option<egui::Vec2>) -> bool {
    match (inner, monitor) {
        (Some(inner), Some(monitor)) if monitor.x > 0.0 => inner.width() >= monitor.x - 2.0,
        _ => false,
    }
}

/// Whether the current frame rounds the window's corners.
pub fn rounded(ctx: &egui::Context) -> bool {
    #[cfg(any(test, feature = "demo"))]
    if let Some(preview) = ctx.data(|data| data.get_temp::<bool>(preview_id())) {
        return preview;
    }
    #[cfg(not(any(test, feature = "demo")))]
    let _ = ctx;
    ROUNDED.load(Ordering::Relaxed)
}

/// Previews rounded corners in a headless layout test or the demo, without
/// changing the process-wide state other windows and tests share.
#[cfg(any(test, feature = "demo"))]
pub fn preview_rounded(ctx: &egui::Context, rounded: bool) {
    ctx.data_mut(|data| data.insert_temp(preview_id(), rounded));
}

/// The corners of `rect` that reach the window's own edges, rounded while the
/// frame is. A surface whose rect stops short of an edge keeps that corner
/// square, so panels, docks, overlays and headers all use this one helper.
pub fn outer_corners(ctx: &egui::Context, rect: Rect) -> CornerRadius {
    if !rounded(ctx) {
        return CornerRadius::ZERO;
    }
    const TOLERANCE: f32 = 0.5;
    let window = ctx.content_rect();
    let left = rect.left() <= window.left() + TOLERANCE;
    let right = rect.right() >= window.right() - TOLERANCE;
    let top = rect.top() <= window.top() + TOLERANCE;
    let bottom = rect.bottom() >= window.bottom() - TOLERANCE;
    CornerRadius {
        nw: if left && top { RADIUS } else { 0 },
        ne: if right && top { RADIUS } else { 0 },
        sw: if left && bottom { RADIUS } else { 0 },
        se: if right && bottom { RADIUS } else { 0 },
    }
}

/// Paints a modal's dim behind it with the window's rounded corners. egui's
/// `Modal` fills the content rect with a square rectangle; painting this into
/// the modal's own foreground layer first, then asking the modal for a
/// transparent backdrop, keeps the cutouts clear.
pub fn paint_modal_dim(ctx: &egui::Context, layer: egui::LayerId, color: Color32) {
    let window = ctx.content_rect();
    ctx.layer_painter(layer)
        .add(egui::epaint::RectShape::filled(
            window,
            outer_corners(ctx, window),
            color,
        ));
}

#[cfg(target_os = "windows")]
fn update_windows(ctx: &egui::Context, frame: &eframe::Frame) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    ROUNDED.store(false, Ordering::Relaxed);
    // A native decorated window keeps whatever DWM gives it. Only ZapWell's
    // own title bar needs the preference set.
    if !fastframe_titlebar::enabled() {
        return;
    }
    let (fullscreen, maximized) = ctx.input(|input| {
        let viewport = input.viewport();
        (viewport.fullscreen, viewport.maximized)
    });
    let native_rounded =
        fastframe_titlebar::visible(ctx) && fullscreen == Some(false) && maximized == Some(false);
    let Ok(handle) = frame.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    platform::set_window_corners(handle.hwnd.get() as isize, native_rounded);
}

#[cfg(target_os = "windows")]
mod platform {
    use std::sync::Mutex;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmSetWindowAttribute,
    };

    /// The window last given a preference and what it was, so DWM is asked
    /// only when the choice changes.
    static APPLIED: Mutex<Option<(isize, bool)>> = Mutex::new(None);

    pub fn set_window_corners(hwnd: isize, rounded: bool) {
        let mut applied = APPLIED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if applied.is_some_and(|(window, was_rounded)| window == hwnd && was_rounded == rounded) {
            return;
        }
        let hwnd = HWND(hwnd as *mut _);
        let preference = if rounded {
            DWMWCP_ROUND
        } else {
            DWMWCP_DONOTROUND
        };
        // SAFETY: a live window of this process, on its own thread; the
        // preference is a plain value of the size DWM expects.
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const preference).cast(),
                size_of_val(&preference) as u32,
            );
        }
        // Windows 10 and older refuse the attribute; asking every frame
        // would not change that.
        *applied = Some((hwnd.0 as isize, rounded));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    fn window_context(size: egui::Vec2) -> egui::Context {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |_| {},
        );
        // Headless tests must apply font-atlas updates themselves.
        output.textures_delta.clear();
        ctx
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_wayland_with_a_custom_titlebar_is_shaped() {
        assert!(linux_shaped(true, true, false, false));
        assert!(linux_shaped(true, false, true, false));
        assert!(
            !linux_shaped(false, true, false, false),
            "no custom title bar"
        );
        assert!(
            !linux_shaped(true, false, false, false),
            "no Wayland session"
        );
        assert!(
            !linux_shaped(true, true, false, true),
            "an explicit X11 backend wins over a leftover display variable"
        );
    }

    #[test]
    fn every_reason_to_stay_square_disables_rounding() {
        let allowed = |shaped, titlebar, vibrant, fullscreen, maximized, covers| {
            rounding_allowed(shaped, titlebar, vibrant, fullscreen, maximized, covers)
        };
        assert!(allowed(true, true, false, Some(false), Some(false), false));
        assert!(!allowed(
            false,
            true,
            false,
            Some(false),
            Some(false),
            false
        ));
        assert!(!allowed(
            true,
            false,
            false,
            Some(false),
            Some(false),
            false
        ));
        assert!(!allowed(true, true, true, Some(false), Some(false), false));
        assert!(!allowed(true, true, false, Some(true), Some(false), false));
        assert!(!allowed(true, true, false, Some(false), Some(true), false));
        assert!(!allowed(true, true, false, Some(false), Some(false), true));
        // Unknown viewport values stay square, not rounded.
        assert!(!allowed(true, true, false, None, Some(false), false));
        assert!(!allowed(true, true, false, Some(false), None, false));
    }

    /// A maximized window fills the monitor's width, not necessarily its
    /// height (GNOME's work area starts below the top bar). A half-width
    /// tiled window fills the height but not the width, and stays rounded.
    #[test]
    fn a_maximized_window_covers_the_monitor_by_width_only() {
        let monitor = vec2(1920.0, 1080.0);
        let inner = |width, height| Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, height)));
        assert!(fills_monitor(inner(1920.0, 1053.0), Some(monitor)));
        assert!(fills_monitor(inner(1919.0, 1053.0), Some(monitor)));
        // A tiled half of a wide screen is full height but half width.
        assert!(!fills_monitor(inner(960.0, 1080.0), Some(monitor)));
        // A window narrower than the monitor, and every unknown, is not full.
        assert!(!fills_monitor(inner(1800.0, 1080.0), Some(monitor)));
        assert!(!fills_monitor(None, Some(monitor)));
        assert!(!fills_monitor(inner(1920.0, 1080.0), None));
        assert!(!fills_monitor(inner(0.0, 1080.0), Some(vec2(0.0, 1080.0))));
    }

    #[test]
    fn a_corner_rounds_only_at_the_window_edge() {
        let ctx = window_context(vec2(800.0, 600.0));
        preview_rounded(&ctx, true);
        let window = ctx.content_rect();
        let full = outer_corners(&ctx, window);
        assert_eq!(
            full,
            CornerRadius {
                nw: RADIUS,
                ne: RADIUS,
                sw: RADIUS,
                se: RADIUS,
            }
        );
        // An interior pane keeps every corner square.
        assert_eq!(
            outer_corners(
                &ctx,
                Rect::from_min_max(pos2(60.0, 60.0), pos2(700.0, 500.0))
            ),
            CornerRadius::ZERO
        );
        // A surface that reaches only the top and right edges rounds only there.
        assert_eq!(
            outer_corners(
                &ctx,
                Rect::from_min_max(pos2(400.0, 0.0), pos2(800.0, 200.0))
            ),
            CornerRadius {
                nw: 0,
                ne: RADIUS,
                sw: 0,
                se: 0,
            }
        );
        // The edge tolerance is half a point.
        let nearly = Rect::from_min_max(pos2(window.left() + 0.4, 100.0), pos2(700.0, 500.0));
        assert_eq!(outer_corners(&ctx, nearly).nw, 0);
        assert_eq!(outer_corners(&ctx, nearly).sw, 0);
        let short = Rect::from_min_max(pos2(window.left() + 0.6, 100.0), pos2(700.0, 500.0));
        assert_eq!(outer_corners(&ctx, short), CornerRadius::ZERO);
        // Without preview (or the global state) nothing rounds.
        preview_rounded(&ctx, false);
        assert_eq!(outer_corners(&ctx, window), CornerRadius::ZERO);
    }

    #[test]
    fn the_creation_choice_is_remembered() {
        set_window_shaped(true);
        assert!(shaped_window());
        set_window_shaped(false);
        assert!(!shaped_window());
    }

    #[test]
    fn the_modal_dim_is_a_rounded_full_window_rect() {
        let ctx = egui::Context::default();
        let window = Rect::from_min_size(egui::Pos2::ZERO, vec2(640.0, 480.0));
        preview_rounded(&ctx, true);
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("test-modal"));
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(window),
                ..Default::default()
            },
            |_| paint_modal_dim(&ctx, layer, Color32::from_black_alpha(100)),
        );
        output.textures_delta.clear();
        let shape = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect) if rect.fill == Color32::from_black_alpha(100) => {
                    Some(rect.clone())
                }
                _ => None,
            })
            .expect("the dim was painted");
        assert_eq!(shape.rect, window);
        assert_eq!(shape.corner_radius.se, RADIUS);
        assert_eq!(shape.corner_radius.nw, RADIUS);
    }
}
