// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Where a window at the tray icon opens: on the monitor of the icon,
//! beside the taskbar, scaled for that monitor. Windows without an icon
//! open at the bottom right of the primary monitor, where the windows of
//! the icon usually appear.

use gpui_kit::{Bounds, DisplayId, Pixels, Size, point, px, size};
use netmorph_ui::{ScreenRect, place_near};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, MonitorFromRect,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

/// Distance to the edges of the work area in logical pixels.
const MARGIN: f32 = 8.;

/// Display and bounds of a window, in the logical pixels GPUI expects.
#[derive(Debug, Clone, Copy)]
pub struct Placement {
    /// Monitor of the icon.
    pub display: DisplayId,
    /// Bounds on it.
    pub bounds: Bounds<Pixels>,
}

/// Places a window of `wanted` logical size at the tray icon `anchor`, or at
/// the mouse pointer when the position of the icon is unknown, e.g. in the
/// overflow area of the taskbar. The height is at most `max_height` of the
/// work area.
pub fn near_tray(
    anchor: Option<ScreenRect>,
    wanted: Size<Pixels>,
    max_height: f32,
) -> Option<Placement> {
    let anchor = anchor.or_else(cursor)?;
    let rect = RECT {
        left: anchor.left,
        top: anchor.top,
        right: anchor.right,
        bottom: anchor.bottom,
    };
    // SAFETY: `rect` is a valid rectangle; the nearest monitor is returned.
    let monitor = unsafe { MonitorFromRect(&raw const rect, MONITOR_DEFAULTTONEAREST) };
    place_on(monitor, |_| anchor, wanted, max_height)
}

/// Places a window of `wanted` logical size at the bottom right of the work
/// area of the primary monitor.
pub fn bottom_right(wanted: Size<Pixels>, max_height: f32) -> Option<Placement> {
    // SAFETY: No preconditions; the primary monitor is returned for a point
    // outside of every monitor.
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let corner = |work: ScreenRect| ScreenRect {
        left: work.right - 1,
        top: work.bottom - 1,
        right: work.right,
        bottom: work.bottom,
    };
    place_on(monitor, corner, wanted, max_height)
}

/// Places a window on `monitor` at the rectangle `anchor` gives for its
/// work area.
fn place_on(
    monitor: HMONITOR,
    anchor: impl FnOnce(ScreenRect) -> ScreenRect,
    wanted: Size<Pixels>,
    max_height: f32,
) -> Option<Placement> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `monitor` is a valid monitor handle and `info` has its size set.
    if !unsafe { GetMonitorInfoW(monitor, &raw mut info) }.as_bool() {
        return None;
    }
    let (mut dpi_x, mut dpi_y) = (96, 96);
    // SAFETY: `monitor` is valid, both outputs are writable.
    if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) }
        .is_err()
    {
        dpi_x = 96;
    }
    let scale = dpi_x as f32 / 96.;
    let work = ScreenRect {
        left: info.rcWork.left,
        top: info.rcWork.top,
        right: info.rcWork.right,
        bottom: info.rcWork.bottom,
    };
    let width = (f32::from(wanted.width) * scale).round() as i32;
    let max = ((work.bottom - work.top) as f32 * max_height) as i32;
    let height = ((f32::from(wanted.height) * scale).round() as i32).min(max);
    let margin = (MARGIN * scale).round() as i32;
    let (x, y) = place_near(anchor(work), width, height, work, margin);
    Some(Placement {
        display: DisplayId::new(monitor.0 as u64),
        // GPUI multiplies logical pixels with the scale of the display.
        bounds: Bounds {
            origin: point(px(x as f32 / scale), px(y as f32 / scale)),
            size: size(px(width as f32 / scale), px(height as f32 / scale)),
        },
    })
}

fn cursor() -> Option<ScreenRect> {
    let mut point = POINT::default();
    // SAFETY: `point` is writable.
    unsafe { GetCursorPos(&raw mut point) }.ok()?;
    Some(ScreenRect {
        left: point.x,
        top: point.y,
        right: point.x + 1,
        bottom: point.y + 1,
    })
}
