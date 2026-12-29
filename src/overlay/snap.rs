//! PowerPoint / Figma-inspired magnetic alignment & smart guide overlay for Edit Mode and HUD Editor.
//!
//! Pure geometry/snapping math and pixel rasterization live here with zero Win32 side effects so every
//! alignment rule, hysteresis transition, multi-monitor coordinate, and dirty-rect cleanup is covered
//! by deterministic unit tests. The Win32 layered guide window (`GuideOverlay`) is created lazily on
//! the overlay thread ONLY during an active `WM_ENTERSIZEMOVE..WM_EXITSIZEMOVE` drag and immediately
//! hides & releases its GDI DIB on mouse release — guaranteeing 0 Hz CPU / 0 B RAM when idle.

use std::cell::RefCell;

use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LBUTTON, VK_MENU, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetSystemMetrics, GetWindowRect,
    IsWindowVisible, RegisterClassW, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, UpdateLayeredWindowIndirect, HTTRANSPARENT, HWND_TOPMOST, SM_SWAPBUTTON,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOREDRAW, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, UPDATELAYEREDWINDOWINFO, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use super::dcomp::DirtyRect;
use super::draw::{draw_text, fill_round_rect, fonts, measure_text, stroke_round_rect, TextAlign};
use super::gpu::reapply_exclude_capture_if_active;
use super::OverlayId;
use crate::config::UiLang;

/// Standard HUD safe margin inset from monitor edges (matches default map/streak padding).
pub(crate) const SAFE_MARGIN_PX: i32 = 16;
const MIN_GAP_PX: i32 = 4;
const MAX_GAP_PX: i32 = 260;

/// Screen-space integer rectangle (`x, y` top-left, `w, h` dimensions in physical pixels).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SnapRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl SnapRect {
    #[inline]
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    #[inline]
    pub fn from_win_rect(rc: RECT) -> Self {
        Self {
            x: rc.left,
            y: rc.top,
            w: (rc.right - rc.left).max(0),
            h: (rc.bottom - rc.top).max(0),
        }
    }

    #[inline]
    pub const fn is_valid(self) -> bool {
        self.w > 0 && self.h > 0
    }

    #[inline]
    pub const fn left(self) -> i32 {
        self.x
    }

    #[inline]
    pub const fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }

    #[inline]
    pub const fn top(self) -> i32 {
        self.y
    }

    #[inline]
    pub const fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }

    #[inline]
    pub const fn center_x(self) -> i32 {
        self.x + self.w / 2
    }

    #[inline]
    pub const fn center_y(self) -> i32 {
        self.y + self.h / 2
    }

    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        self.is_valid()
            && other.is_valid()
            && self.left() < other.right()
            && other.left() < self.right()
            && self.top() < other.bottom()
            && other.top() < self.bottom()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GuideAxis {
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum GuideKind {
    ScreenCenter = 0,
    WidgetCenter = 1,
    WidgetEdge = 2,
    EqualSpacing = 3,
    ScreenMargin = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CenterSnapAxis {
    X,
    Y,
    Both,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnapGuideLine {
    pub axis: GuideAxis,
    pub coord: i32,
    pub span_start: i32,
    pub span_end: i32,
    pub kind: GuideKind,
    pub anchors: Vec<i32>,
    pub badge_px: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SpacingGuide {
    pub axis: GuideAxis,
    pub fixed_coord: i32,
    pub start: i32,
    pub end: i32,
    pub gap_px: i32,
    pub equal_group: bool,
    pub band_min: i32,
    pub band_max: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnapGuideScene {
    pub monitor: SnapRect,
    pub dragged: SnapRect,
    pub lines: Vec<SnapGuideLine>,
    pub spacings: Vec<SpacingGuide>,
    pub center_crosshair: Option<(i32, i32)>,
    pub center_badge: Option<(i32, i32, CenterSnapAxis)>,
}

impl SnapGuideScene {
    pub fn empty(monitor: SnapRect, dragged: SnapRect) -> Self {
        Self {
            monitor,
            dragged,
            lines: Vec::new(),
            spacings: Vec::new(),
            center_crosshair: None,
            center_badge: None,
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.spacings.is_empty() && self.center_crosshair.is_none()
    }
}

/// Magnetic hysteresis memory persisted across consecutive `WM_MOVING` messages in a single drag.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SnapMemory {
    pub locked_x: Option<i32>,
    pub locked_y: Option<i32>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SnapInputs<'a> {
    pub dragged_raw: SnapRect,
    pub monitor: SnapRect,
    pub work_area: SnapRect,
    pub game_viewport: Option<SnapRect>,
    pub others: &'a [SnapRect],
    pub threshold_px: i32,
    pub alt_bypass: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnapOutcome {
    pub snapped: SnapRect,
    pub scene: SnapGuideScene,
}

#[derive(Debug, Clone, Copy)]
struct AxisCandidate {
    pos: i32,
    priority: u8,
}

#[inline]
fn center_aligned_origin(target_start: i32, target_len: i32, dragged_len: i32) -> i32 {
    target_start + (target_len - dragged_len).div_euclid(2)
}

fn push_candidate(out: &mut Vec<AxisCandidate>, pos: i32, priority: u8) {
    if let Some(existing) = out.iter_mut().find(|c| c.pos == pos) {
        if priority < existing.priority {
            existing.priority = priority;
        }
    } else {
        out.push(AxisCandidate { pos, priority });
    }
}

fn resolve_axis(
    raw: i32,
    candidates: &[AxisCandidate],
    locked: &mut Option<i32>,
    enter_px: i32,
    exit_px: i32,
) -> (i32, bool) {
    let best_in_enter = candidates
        .iter()
        .filter_map(|c| {
            let d = (raw - c.pos).abs();
            (d <= enter_px).then_some((d, c.priority, c.pos))
        })
        .min();

    if let Some(prev) = *locked {
        if let Some(prev_cand) = candidates.iter().find(|c| c.pos == prev) {
            let prev_dist = (raw - prev).abs();
            if prev_dist <= exit_px {
                let switch_to_better = best_in_enter.is_some_and(|(d, prio, pos)| {
                    pos != prev && (d + 2 < prev_dist || (d < prev_dist && prio < prev_cand.priority))
                });
                if !switch_to_better {
                    return (prev, true);
                }
            }
        }
    }

    if let Some((_, _, pos)) = best_in_enter {
        *locked = Some(pos);
        (pos, true)
    } else {
        *locked = None;
        (raw, false)
    }
}

fn collect_x_candidates(
    dragged: SnapRect,
    monitor: SnapRect,
    work_area: SnapRect,
    game_vp: Option<SnapRect>,
    others: &[SnapRect],
) -> Vec<AxisCandidate> {
    let mut out = Vec::with_capacity(32);

    // 0. Screen & game viewport center
    push_candidate(
        &mut out,
        center_aligned_origin(monitor.x, monitor.w, dragged.w),
        GuideKind::ScreenCenter as u8,
    );
    if let Some(vp) = game_vp.filter(|v| v.is_valid() && *v != monitor) {
        push_candidate(
            &mut out,
            center_aligned_origin(vp.x, vp.w, dragged.w),
            GuideKind::ScreenCenter as u8,
        );
    }

    // 1 & 2. Other visible overlays (centers + edges + flush touches)
    for &o in others {
        push_candidate(
            &mut out,
            center_aligned_origin(o.x, o.w, dragged.w),
            GuideKind::WidgetCenter as u8,
        );
        push_candidate(&mut out, o.left(), GuideKind::WidgetEdge as u8);
        push_candidate(&mut out, o.right() - dragged.w, GuideKind::WidgetEdge as u8);
        push_candidate(&mut out, o.right(), GuideKind::WidgetEdge as u8);
        push_candidate(&mut out, o.left() - dragged.w, GuideKind::WidgetEdge as u8);
    }

    // 3. Equal-spacing candidates among widgets in the same horizontal band
    let mut row: Vec<SnapRect> = others
        .iter()
        .copied()
        .filter(|o| o.top() < dragged.bottom() && dragged.top() < o.bottom())
        .collect();
    row.sort_by_key(|r| (r.left(), r.right()));
    for i in 0..row.len() {
        for j in (i + 1)..row.len() {
            let a = row[i];
            let b = row[j];
            if b.left() <= a.right() {
                continue;
            }
            // Skip non-adjacent pairs if another widget sits strictly between a and b.
            let any_between = row
                .iter()
                .enumerate()
                .any(|(k, m)| k != i && k != j && m.left() >= a.right() && m.right() <= b.left());
            if any_between {
                continue;
            }
            let span = b.left() - a.right();
            // Centered between A and B (both halves must stay within MAX_GAP_PX, even for odd spans)
            if span >= dragged.w + MIN_GAP_PX * 2 && span - dragged.w <= MAX_GAP_PX * 2 {
                let gap = (span - dragged.w) / 2;
                push_candidate(&mut out, a.right() + gap, GuideKind::EqualSpacing as u8);
            }
            // Repeating gap G = b.left - a.right to the left of A or right of B (only if target slot is clear)
            if (MIN_GAP_PX..=MAX_GAP_PX).contains(&span) {
                let right_pos = b.right() + span;
                if !row.iter().any(|m| m.left() < right_pos + dragged.w && m.right() > b.right()) {
                    push_candidate(&mut out, right_pos, GuideKind::EqualSpacing as u8);
                }
                let left_pos = a.left() - span - dragged.w;
                if !row.iter().any(|m| m.right() > left_pos && m.left() < a.left()) {
                    push_candidate(&mut out, left_pos, GuideKind::EqualSpacing as u8);
                }
            }
        }
    }

    // 4. Monitor outer edges, safe HUD margin (16px), taskbar work-area edges, and game viewport edges
    push_candidate(&mut out, monitor.left(), GuideKind::ScreenMargin as u8);
    push_candidate(&mut out, monitor.right() - dragged.w, GuideKind::ScreenMargin as u8);
    if monitor.w >= dragged.w + SAFE_MARGIN_PX * 2 {
        push_candidate(&mut out, monitor.left() + SAFE_MARGIN_PX, GuideKind::ScreenMargin as u8);
        push_candidate(
            &mut out,
            monitor.right() - SAFE_MARGIN_PX - dragged.w,
            GuideKind::ScreenMargin as u8,
        );
    }
    if work_area.is_valid() {
        if work_area.left() > monitor.left() + 2 {
            push_candidate(&mut out, work_area.left(), GuideKind::ScreenMargin as u8);
        }
        if work_area.right() < monitor.right() - 2 {
            push_candidate(&mut out, work_area.right() - dragged.w, GuideKind::ScreenMargin as u8);
        }
    }
    if let Some(vp) = game_vp.filter(|v| v.is_valid() && *v != monitor) {
        push_candidate(&mut out, vp.left(), GuideKind::ScreenMargin as u8);
        push_candidate(&mut out, vp.right() - dragged.w, GuideKind::ScreenMargin as u8);
    }

    out
}

fn collect_y_candidates(
    dragged: SnapRect,
    monitor: SnapRect,
    work_area: SnapRect,
    game_vp: Option<SnapRect>,
    others: &[SnapRect],
) -> Vec<AxisCandidate> {
    let mut out = Vec::with_capacity(32);

    // 0. Screen & game viewport vertical center
    push_candidate(
        &mut out,
        center_aligned_origin(monitor.y, monitor.h, dragged.h),
        GuideKind::ScreenCenter as u8,
    );
    if let Some(vp) = game_vp.filter(|v| v.is_valid() && *v != monitor) {
        push_candidate(
            &mut out,
            center_aligned_origin(vp.y, vp.h, dragged.h),
            GuideKind::ScreenCenter as u8,
        );
    }

    // 1 & 2. Other visible overlays
    for &o in others {
        push_candidate(
            &mut out,
            center_aligned_origin(o.y, o.h, dragged.h),
            GuideKind::WidgetCenter as u8,
        );
        push_candidate(&mut out, o.top(), GuideKind::WidgetEdge as u8);
        push_candidate(&mut out, o.bottom() - dragged.h, GuideKind::WidgetEdge as u8);
        push_candidate(&mut out, o.bottom(), GuideKind::WidgetEdge as u8);
        push_candidate(&mut out, o.top() - dragged.h, GuideKind::WidgetEdge as u8);
    }

    // 3. Equal-spacing candidates among widgets in the same vertical column
    let mut col: Vec<SnapRect> = others
        .iter()
        .copied()
        .filter(|o| o.left() < dragged.right() && dragged.left() < o.right())
        .collect();
    col.sort_by_key(|r| (r.top(), r.bottom()));
    for i in 0..col.len() {
        for j in (i + 1)..col.len() {
            let a = col[i];
            let b = col[j];
            if b.top() <= a.bottom() {
                continue;
            }
            let any_between = col
                .iter()
                .enumerate()
                .any(|(k, m)| k != i && k != j && m.top() >= a.bottom() && m.bottom() <= b.top());
            if any_between {
                continue;
            }
            let span = b.top() - a.bottom();
            if span >= dragged.h + MIN_GAP_PX * 2 && span - dragged.h <= MAX_GAP_PX * 2 {
                let gap = (span - dragged.h) / 2;
                push_candidate(&mut out, a.bottom() + gap, GuideKind::EqualSpacing as u8);
            }
            if (MIN_GAP_PX..=MAX_GAP_PX).contains(&span) {
                let bot_pos = b.bottom() + span;
                if !col.iter().any(|m| m.top() < bot_pos + dragged.h && m.bottom() > b.bottom()) {
                    push_candidate(&mut out, bot_pos, GuideKind::EqualSpacing as u8);
                }
                let top_pos = a.top() - span - dragged.h;
                if !col.iter().any(|m| m.bottom() > top_pos && m.top() < a.top()) {
                    push_candidate(&mut out, top_pos, GuideKind::EqualSpacing as u8);
                }
            }
        }
    }

    // 4. Monitor outer edges, safe HUD margin (16px), taskbar work-area edges, and game viewport edges
    push_candidate(&mut out, monitor.top(), GuideKind::ScreenMargin as u8);
    push_candidate(&mut out, monitor.bottom() - dragged.h, GuideKind::ScreenMargin as u8);
    if monitor.h >= dragged.h + SAFE_MARGIN_PX * 2 {
        push_candidate(&mut out, monitor.top() + SAFE_MARGIN_PX, GuideKind::ScreenMargin as u8);
        push_candidate(
            &mut out,
            monitor.bottom() - SAFE_MARGIN_PX - dragged.h,
            GuideKind::ScreenMargin as u8,
        );
    }
    if work_area.is_valid() {
        if work_area.top() > monitor.top() + 2 {
            push_candidate(&mut out, work_area.top(), GuideKind::ScreenMargin as u8);
        }
        if work_area.bottom() < monitor.bottom() - 2 {
            push_candidate(&mut out, work_area.bottom() - dragged.h, GuideKind::ScreenMargin as u8);
        }
    }
    if let Some(vp) = game_vp.filter(|v| v.is_valid() && *v != monitor) {
        push_candidate(&mut out, vp.top(), GuideKind::ScreenMargin as u8);
        push_candidate(&mut out, vp.bottom() - dragged.h, GuideKind::ScreenMargin as u8);
    }

    out
}

fn upsert_guide_line(
    lines: &mut Vec<SnapGuideLine>,
    axis: GuideAxis,
    coord: i32,
    span_start: i32,
    span_end: i32,
    kind: GuideKind,
    anchors: &[i32],
    badge_px: Option<i32>,
) {
    if let Some(existing) = lines.iter_mut().find(|l| l.axis == axis && l.coord == coord) {
        existing.span_start = existing.span_start.min(span_start);
        existing.span_end = existing.span_end.max(span_end);
        if kind < existing.kind {
            existing.kind = kind;
        }
        for &a in anchors {
            if !existing.anchors.contains(&a) {
                existing.anchors.push(a);
            }
        }
        if existing.badge_px.is_none() {
            existing.badge_px = badge_px;
        }
    } else {
        let mut dedup_anchors = Vec::with_capacity(anchors.len());
        for &a in anchors {
            if !dedup_anchors.contains(&a) {
                dedup_anchors.push(a);
            }
        }
        lines.push(SnapGuideLine {
            axis,
            coord,
            span_start,
            span_end,
            kind,
            anchors: dedup_anchors,
            badge_px,
        });
    }
}

fn shared_overlap_mid(a0: i32, a1: i32, b0: i32, b1: i32) -> i32 {
    let lo = a0.max(b0);
    let hi = a1.min(b1);
    if hi > lo {
        (lo + hi) / 2
    } else {
        ((a0 + a1) / 2 + (b0 + b1) / 2) / 2
    }
}

fn overlap_len(a0: i32, a1: i32, b0: i32, b1: i32) -> i32 {
    (a1.min(b1) - a0.max(b0)).max(0)
}

fn nearest_disjoint_left(row: &[SnapRect], target: SnapRect) -> Option<SnapRect> {
    let max_right = row
        .iter()
        .filter(|w| w.right() <= target.left())
        .map(|w| w.right())
        .max()?;
    row.iter()
        .copied()
        .filter(|w| w.right() == max_right)
        .max_by_key(|w| overlap_len(w.top(), w.bottom(), target.top(), target.bottom()))
}

fn nearest_disjoint_right(row: &[SnapRect], target: SnapRect) -> Option<SnapRect> {
    let min_left = row
        .iter()
        .filter(|w| w.left() >= target.right())
        .map(|w| w.left())
        .min()?;
    row.iter()
        .copied()
        .filter(|w| w.left() == min_left)
        .max_by_key(|w| overlap_len(w.top(), w.bottom(), target.top(), target.bottom()))
}

fn nearest_disjoint_above(col: &[SnapRect], target: SnapRect) -> Option<SnapRect> {
    let max_bottom = col
        .iter()
        .filter(|w| w.bottom() <= target.top())
        .map(|w| w.bottom())
        .max()?;
    col.iter()
        .copied()
        .filter(|w| w.bottom() == max_bottom)
        .max_by_key(|w| overlap_len(w.left(), w.right(), target.left(), target.right()))
}

fn nearest_disjoint_below(col: &[SnapRect], target: SnapRect) -> Option<SnapRect> {
    let min_top = col
        .iter()
        .filter(|w| w.top() >= target.bottom())
        .map(|w| w.top())
        .min()?;
    col.iter()
        .copied()
        .filter(|w| w.top() == min_top)
        .max_by_key(|w| overlap_len(w.left(), w.right(), target.left(), target.right()))
}

fn collect_equal_spacings_horizontal(
    snapped: SnapRect,
    others: &[SnapRect],
    out: &mut Vec<SpacingGuide>,
) -> bool {
    let row: Vec<SnapRect> = others
        .iter()
        .copied()
        .filter(|o| o.top() < snapped.bottom() && snapped.top() < o.bottom())
        .collect();
    if row.len() < 2 {
        return false;
    }

    let push_pair = |out: &mut Vec<SpacingGuide>, w1: SnapRect, w2: SnapRect, w3: SnapRect, g1: i32, g2: i32| {
        let band_min = w1.top().min(w2.top()).min(w3.top());
        let band_max = w1.bottom().max(w2.bottom()).max(w3.bottom());
        out.push(SpacingGuide {
            axis: GuideAxis::Horizontal,
            fixed_coord: shared_overlap_mid(w1.top(), w1.bottom(), w2.top(), w2.bottom()),
            start: w1.right(),
            end: w2.left(),
            gap_px: g1,
            equal_group: true,
            band_min,
            band_max,
        });
        out.push(SpacingGuide {
            axis: GuideAxis::Horizontal,
            fixed_coord: shared_overlap_mid(w2.top(), w2.bottom(), w3.top(), w3.bottom()),
            start: w2.right(),
            end: w3.left(),
            gap_px: g2,
            equal_group: true,
            band_min,
            band_max,
        });
    };

    let left_w = nearest_disjoint_left(&row, snapped);
    let right_w = nearest_disjoint_right(&row, snapped);

    // Case 1: dragged sits centered between immediate left & right neighbors
    if let (Some(lw), Some(rw)) = (left_w, right_w) {
        let g1 = snapped.left() - lw.right();
        let g2 = rw.left() - snapped.right();
        if (MIN_GAP_PX..=MAX_GAP_PX).contains(&g1)
            && (MIN_GAP_PX..=MAX_GAP_PX).contains(&g2)
            && (g1 - g2).abs() <= 1
        {
            push_pair(out, lw, snapped, rw, g1, g2);
            return true;
        }
    }
    // Case 2: dragged continues equal spacing to the right of `a -> b -> dragged`
    if let Some(b) = left_w {
        let g2 = snapped.left() - b.right();
        if (MIN_GAP_PX..=MAX_GAP_PX).contains(&g2) {
            if let Some(a) = nearest_disjoint_left(&row, b) {
                let g1 = b.left() - a.right();
                if (MIN_GAP_PX..=MAX_GAP_PX).contains(&g1) && (g1 - g2).abs() <= 1 {
                    push_pair(out, a, b, snapped, g1, g2);
                    return true;
                }
            }
        }
    }
    // Case 3: dragged continues equal spacing to the left of `dragged -> b -> c`
    if let Some(b) = right_w {
        let g1 = b.left() - snapped.right();
        if (MIN_GAP_PX..=MAX_GAP_PX).contains(&g1) {
            if let Some(c) = nearest_disjoint_right(&row, b) {
                let g2 = c.left() - b.right();
                if (MIN_GAP_PX..=MAX_GAP_PX).contains(&g2) && (g1 - g2).abs() <= 1 {
                    push_pair(out, snapped, b, c, g1, g2);
                    return true;
                }
            }
        }
    }
    false
}

fn collect_equal_spacings_vertical(
    snapped: SnapRect,
    others: &[SnapRect],
    out: &mut Vec<SpacingGuide>,
) -> bool {
    let col: Vec<SnapRect> = others
        .iter()
        .copied()
        .filter(|o| o.left() < snapped.right() && snapped.left() < o.right())
        .collect();
    if col.len() < 2 {
        return false;
    }

    let push_pair = |out: &mut Vec<SpacingGuide>, w1: SnapRect, w2: SnapRect, w3: SnapRect, g1: i32, g2: i32| {
        let band_min = w1.left().min(w2.left()).min(w3.left());
        let band_max = w1.right().max(w2.right()).max(w3.right());
        out.push(SpacingGuide {
            axis: GuideAxis::Vertical,
            fixed_coord: shared_overlap_mid(w1.left(), w1.right(), w2.left(), w2.right()),
            start: w1.bottom(),
            end: w2.top(),
            gap_px: g1,
            equal_group: true,
            band_min,
            band_max,
        });
        out.push(SpacingGuide {
            axis: GuideAxis::Vertical,
            fixed_coord: shared_overlap_mid(w2.left(), w2.right(), w3.left(), w3.right()),
            start: w2.bottom(),
            end: w3.top(),
            gap_px: g2,
            equal_group: true,
            band_min,
            band_max,
        });
    };

    let top_w = nearest_disjoint_above(&col, snapped);
    let bot_w = nearest_disjoint_below(&col, snapped);

    if let (Some(tw), Some(bw)) = (top_w, bot_w) {
        let g1 = snapped.top() - tw.bottom();
        let g2 = bw.top() - snapped.bottom();
        if (MIN_GAP_PX..=MAX_GAP_PX).contains(&g1)
            && (MIN_GAP_PX..=MAX_GAP_PX).contains(&g2)
            && (g1 - g2).abs() <= 1
        {
            push_pair(out, tw, snapped, bw, g1, g2);
            return true;
        }
    }
    if let Some(b) = top_w {
        let g2 = snapped.top() - b.bottom();
        if (MIN_GAP_PX..=MAX_GAP_PX).contains(&g2) {
            if let Some(a) = nearest_disjoint_above(&col, b) {
                let g1 = b.top() - a.bottom();
                if (MIN_GAP_PX..=MAX_GAP_PX).contains(&g1) && (g1 - g2).abs() <= 1 {
                    push_pair(out, a, b, snapped, g1, g2);
                    return true;
                }
            }
        }
    }
    if let Some(b) = bot_w {
        let g1 = b.top() - snapped.bottom();
        if (MIN_GAP_PX..=MAX_GAP_PX).contains(&g1) {
            if let Some(c) = nearest_disjoint_below(&col, b) {
                let g2 = c.top() - b.bottom();
                if (MIN_GAP_PX..=MAX_GAP_PX).contains(&g2) && (g1 - g2).abs() <= 1 {
                    push_pair(out, snapped, b, c, g1, g2);
                    return true;
                }
            }
        }
    }
    false
}

/// Core pure snapping & smart guide engine.
/// Computes the magnetically snapped rectangle for `inputs.dragged_raw` and builds all visual
/// alignment guides, center indicators, and equal-spacing/distance badges.
pub(crate) fn compute_snap(inputs: SnapInputs<'_>, memory: &mut SnapMemory) -> SnapOutcome {
    let raw = inputs.dragged_raw;
    let monitor = inputs.monitor;
    if !raw.is_valid() || !monitor.is_valid() || inputs.alt_bypass {
        *memory = SnapMemory::default();
        return SnapOutcome {
            snapped: raw,
            scene: SnapGuideScene::empty(monitor, raw),
        };
    }

    let enter_px = inputs.threshold_px.clamp(4, 24);
    let exit_px = enter_px + 3;
    let work_area = if inputs.work_area.is_valid() {
        inputs.work_area
    } else {
        monitor
    };
    let game_vp = inputs.game_viewport.filter(|v| v.is_valid() && v.intersects(monitor));
    let local_others: Vec<SnapRect> = inputs
        .others
        .iter()
        .copied()
        .filter(|o| o.is_valid() && o.intersects(monitor))
        .collect();

    let orig_locked_x = memory.locked_x;
    let orig_locked_y = memory.locked_y;

    let x_cands = collect_x_candidates(raw, monitor, work_area, game_vp, &local_others);
    let (mut snapped_x, mut hit_x) = resolve_axis(raw.x, &x_cands, &mut memory.locked_x, enter_px, exit_px);
    let after_x = SnapRect::new(snapped_x, raw.y, raw.w, raw.h);

    let y_cands = collect_y_candidates(after_x, monitor, work_area, game_vp, &local_others);
    let (mut snapped_y, mut hit_y) = resolve_axis(raw.y, &y_cands, &mut memory.locked_y, enter_px, exit_px);

    // Re-validate X at the resolved Y so equal-spacing band membership always matches the final
    // position (eliminating ghost X snaps when Y snaps out of a row band, and vice versa).
    if snapped_y != raw.y {
        let mut retry_lx = orig_locked_x;
        let x_cands2 = collect_x_candidates(
            SnapRect::new(raw.x, snapped_y, raw.w, raw.h),
            monitor,
            work_area,
            game_vp,
            &local_others,
        );
        let (sx2, hx2) = resolve_axis(raw.x, &x_cands2, &mut retry_lx, enter_px, exit_px);
        if sx2 != snapped_x {
            snapped_x = sx2;
            hit_x = hx2;
            memory.locked_x = retry_lx;
            let mut retry_ly = orig_locked_y;
            let y_cands2 = collect_y_candidates(
                SnapRect::new(snapped_x, raw.y, raw.w, raw.h),
                monitor,
                work_area,
                game_vp,
                &local_others,
            );
            let (sy2, hy2) = resolve_axis(raw.y, &y_cands2, &mut retry_ly, enter_px, exit_px);
            snapped_y = sy2;
            hit_y = hy2;
            memory.locked_y = retry_ly;
        }
    }
    let snapped = SnapRect::new(snapped_x, snapped_y, raw.w, raw.h);

    let mut scene = SnapGuideScene::empty(monitor, snapped);
    if !hit_x && !hit_y {
        return SnapOutcome { snapped, scene };
    }

    let mut mon_cx = false;
    let mut mon_cy = false;
    let mut vp_cx = false;
    let mut vp_cy = false;
    let distinct_vp = game_vp.filter(|v| *v != monitor);

    // 1. Screen / Game Viewport Center guides (keep monitor vs game viewport center distinct!)
    if snapped.x == center_aligned_origin(monitor.x, monitor.w, snapped.w) {
        mon_cx = true;
        upsert_guide_line(
            &mut scene.lines,
            GuideAxis::Vertical,
            monitor.center_x(),
            monitor.top(),
            monitor.bottom(),
            GuideKind::ScreenCenter,
            &[snapped.top(), snapped.bottom()],
            None,
        );
    } else if let Some(vp) = distinct_vp {
        if snapped.x == center_aligned_origin(vp.x, vp.w, snapped.w) {
            vp_cx = true;
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Vertical,
                vp.center_x(),
                vp.top(),
                vp.bottom(),
                GuideKind::ScreenCenter,
                &[snapped.top(), snapped.bottom()],
                None,
            );
        }
    }

    if snapped.y == center_aligned_origin(monitor.y, monitor.h, snapped.h) {
        mon_cy = true;
        upsert_guide_line(
            &mut scene.lines,
            GuideAxis::Horizontal,
            monitor.center_y(),
            monitor.left(),
            monitor.right(),
            GuideKind::ScreenCenter,
            &[snapped.left(), snapped.right()],
            None,
        );
    } else if let Some(vp) = distinct_vp {
        if snapped.y == center_aligned_origin(vp.y, vp.h, snapped.h) {
            vp_cy = true;
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Horizontal,
                vp.center_y(),
                vp.left(),
                vp.right(),
                GuideKind::ScreenCenter,
                &[snapped.left(), snapped.right()],
                None,
            );
        }
    }

    let same_center_both = if mon_cx && mon_cy {
        scene.center_crosshair = Some((monitor.center_x(), monitor.center_y()));
        true
    } else if vp_cx && vp_cy {
        if let Some(vp) = distinct_vp {
            scene.center_crosshair = Some((vp.center_x(), vp.center_y()));
            true
        } else {
            false
        }
    } else {
        false
    };
    let any_cx = mon_cx || vp_cx;
    let any_cy = mon_cy || vp_cy;
    if same_center_both || any_cx || any_cy {
        let axis = if same_center_both {
            CenterSnapAxis::Both
        } else if mon_cx {
            CenterSnapAxis::X
        } else if mon_cy {
            CenterSnapAxis::Y
        } else if vp_cx {
            CenterSnapAxis::X
        } else {
            CenterSnapAxis::Y
        };
        let bx = snapped.center_x();
        let by = if snapped.bottom() + 28 <= monitor.bottom() {
            snapped.bottom() + 16
        } else {
            (snapped.top() - 16).max(monitor.top() + 14)
        };
        scene.center_badge = Some((bx, by, axis));
    }

    // 2. Widget-to-Widget vertical & horizontal alignment guides (merged across all aligned widgets!)
    let mut aligned_x_widgets: Vec<SnapRect> = Vec::new();
    let mut aligned_y_widgets: Vec<SnapRect> = Vec::new();
    const OVERSHOOT: i32 = 8;

    for &o in &local_others {
        let v_span_start = (snapped.top().min(o.top()) - OVERSHOOT).max(monitor.top());
        let v_span_end = (snapped.bottom().max(o.bottom()) + OVERSHOOT).min(monitor.bottom());
        let v_anchors = [snapped.top(), snapped.bottom(), o.top(), o.bottom()];

        let mut matched_v = false;
        if snapped.x == center_aligned_origin(o.x, o.w, snapped.w) {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Vertical,
                o.center_x(),
                v_span_start,
                v_span_end,
                GuideKind::WidgetCenter,
                &v_anchors,
                None,
            );
            matched_v = true;
        }
        if snapped.left() == o.left() {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Vertical,
                o.left(),
                v_span_start,
                v_span_end,
                GuideKind::WidgetEdge,
                &v_anchors,
                None,
            );
            matched_v = true;
        }
        if snapped.right() == o.right() {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Vertical,
                o.right(),
                v_span_start,
                v_span_end,
                GuideKind::WidgetEdge,
                &v_anchors,
                None,
            );
            matched_v = true;
        }
        if snapped.left() == o.right() {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Vertical,
                o.right(),
                v_span_start,
                v_span_end,
                GuideKind::WidgetEdge,
                &v_anchors,
                None,
            );
            matched_v = true;
        }
        if snapped.right() == o.left() {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Vertical,
                o.left(),
                v_span_start,
                v_span_end,
                GuideKind::WidgetEdge,
                &v_anchors,
                None,
            );
            matched_v = true;
        }
        if matched_v {
            aligned_x_widgets.push(o);
        }

        let h_span_start = (snapped.left().min(o.left()) - OVERSHOOT).max(monitor.left());
        let h_span_end = (snapped.right().max(o.right()) + OVERSHOOT).min(monitor.right());
        let h_anchors = [snapped.left(), snapped.right(), o.left(), o.right()];

        let mut matched_h = false;
        if snapped.y == center_aligned_origin(o.y, o.h, snapped.h) {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Horizontal,
                o.center_y(),
                h_span_start,
                h_span_end,
                GuideKind::WidgetCenter,
                &h_anchors,
                None,
            );
            matched_h = true;
        }
        if snapped.top() == o.top() {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Horizontal,
                o.top(),
                h_span_start,
                h_span_end,
                GuideKind::WidgetEdge,
                &h_anchors,
                None,
            );
            matched_h = true;
        }
        if snapped.bottom() == o.bottom() {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Horizontal,
                o.bottom(),
                h_span_start,
                h_span_end,
                GuideKind::WidgetEdge,
                &h_anchors,
                None,
            );
            matched_h = true;
        }
        if snapped.top() == o.bottom() {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Horizontal,
                o.bottom(),
                h_span_start,
                h_span_end,
                GuideKind::WidgetEdge,
                &h_anchors,
                None,
            );
            matched_h = true;
        }
        if snapped.bottom() == o.top() {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Horizontal,
                o.top(),
                h_span_start,
                h_span_end,
                GuideKind::WidgetEdge,
                &h_anchors,
                None,
            );
            matched_h = true;
        }
        if matched_h {
            aligned_y_widgets.push(o);
        }
    }

    // 3. Equal-spacing distribution indicators (horizontal & vertical)
    let has_eq_h = collect_equal_spacings_horizontal(snapped, &local_others, &mut scene.spacings);
    let has_eq_v = collect_equal_spacings_vertical(snapped, &local_others, &mut scene.spacings);

    // 4. Live distance badge to nearest aligned neighbor (only when actually overlapping on cross-axis!)
    if !has_eq_h && !aligned_y_widgets.is_empty() {
        let best_h = aligned_y_widgets
            .iter()
            .filter_map(|&o| {
                if o.top() >= snapped.bottom() || snapped.top() >= o.bottom() {
                    return None;
                }
                let (start, end) = if o.right() < snapped.left() {
                    (o.right(), snapped.left())
                } else if snapped.right() < o.left() {
                    (snapped.right(), o.left())
                } else {
                    return None;
                };
                let gap = end - start;
                (MIN_GAP_PX..=MAX_GAP_PX).contains(&gap).then_some((gap, start, end, o))
            })
            .min_by_key(|(gap, ..)| *gap);
        if let Some((gap, start, end, o)) = best_h {
            scene.spacings.push(SpacingGuide {
                axis: GuideAxis::Horizontal,
                fixed_coord: shared_overlap_mid(o.top(), o.bottom(), snapped.top(), snapped.bottom()),
                start,
                end,
                gap_px: gap,
                equal_group: false,
                band_min: o.top().min(snapped.top()),
                band_max: o.bottom().max(snapped.bottom()),
            });
        }
    }
    if !has_eq_v && !aligned_x_widgets.is_empty() {
        let best_v = aligned_x_widgets
            .iter()
            .filter_map(|&o| {
                if o.left() >= snapped.right() || snapped.left() >= o.right() {
                    return None;
                }
                let (start, end) = if o.bottom() < snapped.top() {
                    (o.bottom(), snapped.top())
                } else if snapped.bottom() < o.top() {
                    (snapped.bottom(), o.top())
                } else {
                    return None;
                };
                let gap = end - start;
                (MIN_GAP_PX..=MAX_GAP_PX).contains(&gap).then_some((gap, start, end, o))
            })
            .min_by_key(|(gap, ..)| *gap);
        if let Some((gap, start, end, o)) = best_v {
            scene.spacings.push(SpacingGuide {
                axis: GuideAxis::Vertical,
                fixed_coord: shared_overlap_mid(o.left(), o.right(), snapped.left(), snapped.right()),
                start,
                end,
                gap_px: gap,
                equal_group: false,
                band_min: o.left().min(snapped.left()),
                band_max: o.right().max(snapped.right()),
            });
        }
    }

    // 5. Screen edges, 16px safe margins, taskbar work-area edges, and game viewport edges
    let has_line_at = |lines: &[SnapGuideLine], axis: GuideAxis, coord: i32| {
        lines.iter().any(|l| l.axis == axis && l.coord == coord)
    };
    let margin_v_span = (monitor.top(), monitor.bottom());
    let margin_h_span = (monitor.left(), monitor.right());

    let x_margins: [(i32, i32, Option<i32>); 4] = [
        (monitor.left(), monitor.left(), None),
        (monitor.right() - snapped.w, monitor.right(), None),
        (monitor.left() + SAFE_MARGIN_PX, monitor.left() + SAFE_MARGIN_PX, Some(SAFE_MARGIN_PX)),
        (
            monitor.right() - SAFE_MARGIN_PX - snapped.w,
            monitor.right() - SAFE_MARGIN_PX,
            Some(SAFE_MARGIN_PX),
        ),
    ];
    for (target_x, line_x, badge) in x_margins {
        if snapped.x == target_x && !has_line_at(&scene.lines, GuideAxis::Vertical, line_x) {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Vertical,
                line_x,
                margin_v_span.0,
                margin_v_span.1,
                GuideKind::ScreenMargin,
                &[snapped.top(), snapped.bottom()],
                badge,
            );
        }
    }
    if work_area.left() > monitor.left() + 2
        && snapped.x == work_area.left()
        && !has_line_at(&scene.lines, GuideAxis::Vertical, work_area.left())
    {
        upsert_guide_line(
            &mut scene.lines,
            GuideAxis::Vertical,
            work_area.left(),
            margin_v_span.0,
            margin_v_span.1,
            GuideKind::ScreenMargin,
            &[snapped.top(), snapped.bottom()],
            None,
        );
    }
    if work_area.right() < monitor.right() - 2
        && snapped.right() == work_area.right()
        && !has_line_at(&scene.lines, GuideAxis::Vertical, work_area.right())
    {
        upsert_guide_line(
            &mut scene.lines,
            GuideAxis::Vertical,
            work_area.right(),
            margin_v_span.0,
            margin_v_span.1,
            GuideKind::ScreenMargin,
            &[snapped.top(), snapped.bottom()],
            None,
        );
    }

    let y_margins: [(i32, i32, Option<i32>); 4] = [
        (monitor.top(), monitor.top(), None),
        (monitor.bottom() - snapped.h, monitor.bottom(), None),
        (monitor.top() + SAFE_MARGIN_PX, monitor.top() + SAFE_MARGIN_PX, Some(SAFE_MARGIN_PX)),
        (
            monitor.bottom() - SAFE_MARGIN_PX - snapped.h,
            monitor.bottom() - SAFE_MARGIN_PX,
            Some(SAFE_MARGIN_PX),
        ),
    ];
    for (target_y, line_y, badge) in y_margins {
        if snapped.y == target_y && !has_line_at(&scene.lines, GuideAxis::Horizontal, line_y) {
            upsert_guide_line(
                &mut scene.lines,
                GuideAxis::Horizontal,
                line_y,
                margin_h_span.0,
                margin_h_span.1,
                GuideKind::ScreenMargin,
                &[snapped.left(), snapped.right()],
                badge,
            );
        }
    }
    if work_area.top() > monitor.top() + 2
        && snapped.y == work_area.top()
        && !has_line_at(&scene.lines, GuideAxis::Horizontal, work_area.top())
    {
        upsert_guide_line(
            &mut scene.lines,
            GuideAxis::Horizontal,
            work_area.top(),
            margin_h_span.0,
            margin_h_span.1,
            GuideKind::ScreenMargin,
            &[snapped.left(), snapped.right()],
            None,
        );
    }
    if work_area.bottom() < monitor.bottom() - 2
        && snapped.bottom() == work_area.bottom()
        && !has_line_at(&scene.lines, GuideAxis::Horizontal, work_area.bottom())
    {
        upsert_guide_line(
            &mut scene.lines,
            GuideAxis::Horizontal,
            work_area.bottom(),
            margin_h_span.0,
            margin_h_span.1,
            GuideKind::ScreenMargin,
            &[snapped.left(), snapped.right()],
            None,
        );
    }

    if let Some(vp) = game_vp.filter(|v| *v != monitor) {
        for &(target_x, line_x) in &[(vp.left(), vp.left()), (vp.right() - snapped.w, vp.right())] {
            if snapped.x == target_x && !has_line_at(&scene.lines, GuideAxis::Vertical, line_x) {
                upsert_guide_line(
                    &mut scene.lines,
                    GuideAxis::Vertical,
                    line_x,
                    vp.top(),
                    vp.bottom(),
                    GuideKind::ScreenMargin,
                    &[snapped.top(), snapped.bottom()],
                    None,
                );
            }
        }
        for &(target_y, line_y) in &[(vp.top(), vp.top()), (vp.bottom() - snapped.h, vp.bottom())] {
            if snapped.y == target_y && !has_line_at(&scene.lines, GuideAxis::Horizontal, line_y) {
                upsert_guide_line(
                    &mut scene.lines,
                    GuideAxis::Horizontal,
                    line_y,
                    vp.left(),
                    vp.right(),
                    GuideKind::ScreenMargin,
                    &[snapped.left(), snapped.right()],
                    None,
                );
            }
        }
    }

    SnapOutcome { snapped, scene }
}

// ================================================================================================
// High-contrast incremental premultiplied-BGRA guide rasterizer (pure, unit-testable, <0.1 ms)
// ================================================================================================

const COL_SCREEN_CENTER: [u8; 4] = [56, 189, 248, 242]; // luminous sky cyan (#38BDF8)
const COL_WIDGET_GUIDE: [u8; 4] = [251, 113, 133, 244]; // crisp Figma coral-rose (#FB7185)
const COL_EQUAL_SPACING: [u8; 4] = [251, 146, 60, 244]; // warm amber-orange (#FB923C)
const COL_SCREEN_MARGIN: [u8; 4] = [129, 140, 248, 218]; // refined indigo (#818CF8)
const COL_HALO: [u8; 4] = [8, 12, 20, 152]; // dark contrast backing for light & dark scenes

#[inline(always)]
fn div255(v: u32) -> u32 {
    ((v + 128) + ((v + 128) >> 8)) >> 8
}

#[inline(always)]
fn blend_px_bgra(buf: &mut [u32], w: i32, h: i32, x: i32, y: i32, rgba: [u8; 4]) {
    if x < 0 || y < 0 || x >= w || y >= h || rgba[3] == 0 {
        return;
    }
    let idx = (y * w + x) as usize;
    let sa = u32::from(rgba[3]);
    let sr = div255(u32::from(rgba[0]) * sa);
    let sg = div255(u32::from(rgba[1]) * sa);
    let sb = div255(u32::from(rgba[2]) * sa);
    let prev = buf[idx];
    if prev == 0 {
        buf[idx] = sb | (sg << 8) | (sr << 16) | (sa << 24);
        return;
    }
    let inv = 255 - sa;
    let db = prev & 0xFF;
    let dg = (prev >> 8) & 0xFF;
    let dr = (prev >> 16) & 0xFF;
    let da = prev >> 24;
    let oa = (sa + div255(da * inv)).min(255);
    let ob = (sb + div255(db * inv)).min(oa);
    let og = (sg + div255(dg * inv)).min(oa);
    let or = (sr + div255(dr * inv)).min(oa);
    buf[idx] = ob | (og << 8) | (or << 16) | (oa << 24);
}

fn blit_pixmap_over_bgra(
    buf: &mut [u32],
    w: i32,
    h: i32,
    dst_x: i32,
    dst_y: i32,
    pm: &Pixmap,
    dirty: &mut Vec<DirtyRect>,
) {
    let pw = pm.width() as i32;
    let ph = pm.height() as i32;
    let x0 = dst_x.max(0);
    let y0 = dst_y.max(0);
    let x1 = (dst_x + pw).min(w);
    let y1 = (dst_y + ph).min(h);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let src = pm.data();
    for py in y0..y1 {
        let sy = (py - dst_y) as usize;
        let row_dst = (py * w) as usize;
        for px in x0..x1 {
            let sx = (px - dst_x) as usize;
            let si = (sy * pw as usize + sx) * 4;
            let sa = u32::from(src[si + 3]);
            if sa == 0 {
                continue;
            }
            let sr = u32::from(src[si]);
            let sg = u32::from(src[si + 1]);
            let sb = u32::from(src[si + 2]);
            let di = row_dst + px as usize;
            let prev = buf[di];
            if sa == 255 || prev == 0 {
                buf[di] = sb | (sg << 8) | (sr << 16) | (sa << 24);
            } else {
                let inv = 255 - sa;
                let db = prev & 0xFF;
                let dg = (prev >> 8) & 0xFF;
                let dr = (prev >> 16) & 0xFF;
                let da = prev >> 24;
                let oa = (sa + div255(da * inv)).min(255);
                let ob = (sb + div255(db * inv)).min(oa);
                let og = (sg + div255(dg * inv)).min(oa);
                let or = (sr + div255(dr * inv)).min(oa);
                buf[di] = ob | (og << 8) | (or << 16) | (oa << 24);
            }
        }
    }
    dirty.push(DirtyRect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_guide_stroke(
    buf: &mut [u32],
    w: i32,
    h: i32,
    axis: GuideAxis,
    coord: i32,
    start: i32,
    end: i32,
    color: [u8; 4],
    dashed: Option<(i32, i32)>,
    dirty: &mut Vec<DirtyRect>,
) {
    if w <= 2 || h <= 2 {
        return;
    }
    match axis {
        GuideAxis::Vertical => {
            let cx = coord.clamp(1, w - 2);
            let y0 = start.clamp(0, h);
            let y1 = end.clamp(0, h);
            if y1 <= y0 {
                return;
            }
            for y in y0..y1 {
                if let Some((on, off)) = dashed {
                    let period = (on + off).max(1);
                    if (y - y0).rem_euclid(period) >= on {
                        continue;
                    }
                }
                blend_px_bgra(buf, w, h, cx - 1, y, COL_HALO);
                blend_px_bgra(buf, w, h, cx + 1, y, COL_HALO);
                blend_px_bgra(buf, w, h, cx, y, color);
            }
            dirty.push(DirtyRect {
                x: (cx - 1).max(0),
                y: y0,
                w: 3.min(w - (cx - 1).max(0)),
                h: y1 - y0,
            });
        }
        GuideAxis::Horizontal => {
            let cy = coord.clamp(1, h - 2);
            let x0 = start.clamp(0, w);
            let x1 = end.clamp(0, w);
            if x1 <= x0 {
                return;
            }
            for x in x0..x1 {
                if let Some((on, off)) = dashed {
                    let period = (on + off).max(1);
                    if (x - x0).rem_euclid(period) >= on {
                        continue;
                    }
                }
                blend_px_bgra(buf, w, h, x, cy - 1, COL_HALO);
                blend_px_bgra(buf, w, h, x, cy + 1, COL_HALO);
                blend_px_bgra(buf, w, h, x, cy, color);
            }
            dirty.push(DirtyRect {
                x: x0,
                y: (cy - 1).max(0),
                w: x1 - x0,
                h: 3.min(h - (cy - 1).max(0)),
            });
        }
    }
}

fn draw_anchor_tick(
    buf: &mut [u32],
    w: i32,
    h: i32,
    x: i32,
    y: i32,
    perp_axis: GuideAxis,
    color: [u8; 4],
    half_len: i32,
    dirty: &mut Vec<DirtyRect>,
) {
    match perp_axis {
        GuideAxis::Horizontal => {
            draw_guide_stroke(
                buf,
                w,
                h,
                GuideAxis::Horizontal,
                y,
                x - half_len,
                x + half_len + 1,
                color,
                None,
                dirty,
            );
        }
        GuideAxis::Vertical => {
            draw_guide_stroke(
                buf,
                w,
                h,
                GuideAxis::Vertical,
                x,
                y - half_len,
                y + half_len + 1,
                color,
                None,
                dirty,
            );
        }
    }
}

fn draw_center_diamond(buf: &mut [u32], w: i32, h: i32, cx: i32, cy: i32, dirty: &mut Vec<DirtyRect>) {
    const SZ: u32 = 20;
    let Some(mut pm) = Pixmap::new(SZ, SZ) else {
        return;
    };
    let mid = SZ as f32 * 0.5;
    let mut pb = PathBuilder::new();
    pb.move_to(mid, 3.0);
    pb.line_to(SZ as f32 - 3.0, mid);
    pb.line_to(mid, SZ as f32 - 3.0);
    pb.line_to(3.0, mid);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut fill = Paint::default();
        fill.set_color(Color::from_rgba8(12, 18, 28, 228));
        fill.anti_alias = true;
        pm.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);

        let mut stroke = Paint::default();
        stroke.set_color(Color::from_rgba8(
            COL_SCREEN_CENTER[0],
            COL_SCREEN_CENTER[1],
            COL_SCREEN_CENTER[2],
            255,
        ));
        stroke.anti_alias = true;
        pm.stroke_path(
            &path,
            &stroke,
            &Stroke {
                width: 1.6,
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    }
    if let Some(dot) = PathBuilder::from_circle(mid, mid, 2.2) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(224, 242, 254, 255));
        p.anti_alias = true;
        pm.fill_path(&dot, &p, FillRule::Winding, Transform::identity(), None);
    }
    blit_pixmap_over_bgra(buf, w, h, cx - (SZ as i32) / 2, cy - (SZ as i32) / 2, &pm, dirty);
}

fn pill_dimensions(label: &str, w: i32) -> (i32, i32) {
    let fb = fonts();
    let tw = measure_text(&fb.ui_bold, label, 11.0);
    let pw = (tw.ceil() as i32 + 14).clamp(32, (w - 8).max(32));
    (pw + 2, 22)
}

fn badge_rect_for_center(cx: i32, cy: i32, bw: i32, bh: i32, w: i32, h: i32) -> DirtyRect {
    let dst_x = (cx - bw / 2).clamp(4, (w - bw - 4).max(4));
    let dst_y = (cy - bh / 2).clamp(4, (h - bh - 4).max(4));
    DirtyRect {
        x: dst_x,
        y: dst_y,
        w: bw,
        h: bh,
    }
}

fn rect_overlaps_any(cand: DirtyRect, placed: &[DirtyRect], pad: i32) -> bool {
    placed.iter().any(|p| {
        cand.x - pad < p.right()
            && p.x - pad < cand.right()
            && cand.y - pad < p.bottom()
            && p.y - pad < cand.bottom()
    })
}

fn choose_badge_rect(
    candidates: &[(i32, i32)],
    bw: i32,
    bh: i32,
    w: i32,
    h: i32,
    placed: &[DirtyRect],
) -> DirtyRect {
    for &(cx, cy) in candidates {
        let r = badge_rect_for_center(cx, cy, bw, bh, w, h);
        if !rect_overlaps_any(r, placed, 3) {
            return r;
        }
    }
    let (bx, by) = candidates.first().copied().unwrap_or((w / 2, h / 2));
    let step_x = bw + 6;
    let nudges = [
        (0, -(bh + 4)),
        (0, bh + 4),
        (step_x, 0),
        (-step_x, 0),
        (0, -(bh + 4) * 2),
        (0, (bh + 4) * 2),
    ];
    for (dx, dy) in nudges {
        let r = badge_rect_for_center(bx + dx, by + dy, bw, bh, w, h);
        if !rect_overlaps_any(r, placed, 3) {
            return r;
        }
    }
    badge_rect_for_center(bx, by, bw, bh, w, h)
}

#[allow(clippy::too_many_arguments)]
fn draw_pill_badge_at(
    buf: &mut [u32],
    w: i32,
    h: i32,
    rect: DirtyRect,
    label: &str,
    rim_rgba: [u8; 4],
    text_rgba: [u8; 4],
    placed: &mut Vec<DirtyRect>,
    dirty: &mut Vec<DirtyRect>,
) {
    if label.is_empty() || w < 24 || h < 20 {
        return;
    }
    let pw = (rect.w - 2).max(16);
    let ph = (rect.h - 2).max(14);
    let Some(mut pm) = Pixmap::new(rect.w as u32, rect.h as u32) else {
        return;
    };
    let fb = fonts();
    let font_px = 11.0_f32;
    let r = (ph as f32) * 0.5;
    fill_round_rect(&mut pm, 1.0, 1.0, pw as f32, ph as f32, r, [12, 16, 24, 236]);
    stroke_round_rect(&mut pm, 1.0, 1.0, pw as f32, ph as f32, r, 1.15, rim_rgba);
    draw_text(
        &mut pm,
        &fb.ui_bold,
        label,
        1.0,
        1.0 + (ph as f32 - font_px) * 0.5 - 1.0,
        pw as f32,
        font_px,
        text_rgba,
        TextAlign::Center,
        false,
    );
    placed.push(rect);
    blit_pixmap_over_bgra(buf, w, h, rect.x, rect.y, &pm, dirty);
}

/// Zeroes strictly the previously drawn dirty strips in `buf` (avoiding full-4K buffer clears).
pub(crate) fn clear_dirty_rects(buf: &mut [u32], w: i32, h: i32, rects: &[DirtyRect]) {
    if w <= 0 || h <= 0 {
        return;
    }
    for r in rects {
        let Some(c) = r.clamp_to_canvas(w, h) else {
            continue;
        };
        let span = c.w as usize;
        for y in c.y..c.bottom() {
            let row_start = (y * w + c.x) as usize;
            buf[row_start..row_start + span].fill(0);
        }
    }
}

/// Rasterizes `scene` into monitor-local premultiplied BGRA `buf` (`w × h`), appending every
/// modified bounding rectangle into `dirty_out` so callers can erase & present only touched pixels.
pub(crate) fn rasterize_scene_into_bgra(
    scene: &SnapGuideScene,
    lang: UiLang,
    buf: &mut [u32],
    w: i32,
    h: i32,
    dirty_out: &mut Vec<DirtyRect>,
) {
    let mut placed_badges = Vec::with_capacity(8);
    rasterize_scene_with_badges(scene, lang, buf, w, h, dirty_out, &mut placed_badges);
}

fn rasterize_scene_with_badges(
    scene: &SnapGuideScene,
    lang: UiLang,
    buf: &mut [u32],
    w: i32,
    h: i32,
    dirty_out: &mut Vec<DirtyRect>,
    placed_badges: &mut Vec<DirtyRect>,
) {
    if scene.is_empty() || w <= 2 || h <= 2 {
        return;
    }
    let ox = scene.monitor.x;
    let oy = scene.monitor.y;
    let drag_l = scene.dragged.left() - ox;
    let drag_r = scene.dragged.right() - ox;
    let drag_t = scene.dragged.top() - oy;
    let drag_b = scene.dragged.bottom() - oy;
    let drag_cx = scene.dragged.center_x() - ox;
    let drag_cy = scene.dragged.center_y() - oy;

    let mut deferred_margin_pills: Vec<(i32, [(i32, i32); 2])> = Vec::new();

    // 1. Guide lines, anchor ticks, and safe-margin edge connectors
    for line in &scene.lines {
        let (color, dashed) = match line.kind {
            GuideKind::ScreenCenter => (COL_SCREEN_CENTER, Some((6, 4))),
            GuideKind::WidgetCenter => (COL_WIDGET_GUIDE, Some((5, 3))),
            GuideKind::WidgetEdge => (COL_WIDGET_GUIDE, None),
            GuideKind::EqualSpacing => (COL_EQUAL_SPACING, None),
            GuideKind::ScreenMargin => (COL_SCREEN_MARGIN, Some((4, 4))),
        };
        match line.axis {
            GuideAxis::Vertical => {
                let lx = line.coord - ox;
                let y0 = line.span_start - oy;
                let y1 = line.span_end - oy;
                draw_guide_stroke(buf, w, h, GuideAxis::Vertical, lx, y0, y1, color, dashed, dirty_out);
                if matches!(line.kind, GuideKind::WidgetCenter | GuideKind::WidgetEdge) {
                    for &ay in &line.anchors {
                        draw_anchor_tick(
                            buf,
                            w,
                            h,
                            lx.clamp(1, w - 2),
                            ay - oy,
                            GuideAxis::Horizontal,
                            color,
                            3,
                            dirty_out,
                        );
                    }
                }
                if let Some(mpx) = line.badge_px {
                    // Draw a crisp horizontal measurement bracket between the monitor border and the 16px margin line.
                    let (bx0, bx1) = if lx < w / 2 { (1, lx) } else { (lx, w - 2) };
                    if bx1 > bx0 {
                        draw_guide_stroke(
                            buf,
                            w,
                            h,
                            GuideAxis::Horizontal,
                            drag_cy,
                            bx0,
                            bx1 + 1,
                            COL_SCREEN_MARGIN,
                            None,
                            dirty_out,
                        );
                        draw_anchor_tick(buf, w, h, bx0, drag_cy, GuideAxis::Vertical, COL_SCREEN_MARGIN, 4, dirty_out);
                        draw_anchor_tick(buf, w, h, bx1, drag_cy, GuideAxis::Vertical, COL_SCREEN_MARGIN, 4, dirty_out);
                    }
                    let pill_x = if lx < w / 2 { lx + 28 } else { lx - 28 };
                    let pref_y = if drag_b + 28 <= h { drag_b + 16 } else { (drag_t - 16).max(16) };
                    let alt_y = if pref_y > drag_cy { (drag_t - 16).max(16) } else { (drag_b + 16).min(h - 16) };
                    deferred_margin_pills.push((mpx, [(pill_x, pref_y), (pill_x, alt_y)]));
                }
            }
            GuideAxis::Horizontal => {
                let ly = line.coord - oy;
                let x0 = line.span_start - ox;
                let x1 = line.span_end - ox;
                draw_guide_stroke(buf, w, h, GuideAxis::Horizontal, ly, x0, x1, color, dashed, dirty_out);
                if matches!(line.kind, GuideKind::WidgetCenter | GuideKind::WidgetEdge) {
                    for &ax in &line.anchors {
                        draw_anchor_tick(
                            buf,
                            w,
                            h,
                            ax - ox,
                            ly.clamp(1, h - 2),
                            GuideAxis::Vertical,
                            color,
                            3,
                            dirty_out,
                        );
                    }
                }
                if let Some(mpx) = line.badge_px {
                    // Draw a crisp vertical measurement bracket between the monitor border and the 16px margin line.
                    let (by0, by1) = if ly < h / 2 { (1, ly) } else { (ly, h - 2) };
                    if by1 > by0 {
                        draw_guide_stroke(
                            buf,
                            w,
                            h,
                            GuideAxis::Vertical,
                            drag_cx,
                            by0,
                            by1 + 1,
                            COL_SCREEN_MARGIN,
                            None,
                            dirty_out,
                        );
                        draw_anchor_tick(buf, w, h, drag_cx, by0, GuideAxis::Horizontal, COL_SCREEN_MARGIN, 4, dirty_out);
                        draw_anchor_tick(buf, w, h, drag_cx, by1, GuideAxis::Horizontal, COL_SCREEN_MARGIN, 4, dirty_out);
                    }
                    let pref_x = if drag_r + 38 <= w { drag_r + 28 } else { (drag_l - 28).max(28) };
                    let alt_x = if pref_x > drag_cx { (drag_l - 28).max(28) } else { (drag_r + 28).min(w - 28) };
                    let pill_y = if ly < h / 2 { ly + 16 } else { ly - 16 };
                    deferred_margin_pills.push((mpx, [(pref_x, pill_y), (alt_x, pill_y)]));
                }
            }
        }
    }

    // 2. Screen center intersection diamond pip & high-priority status badge (placed before spacing pills!)
    if let Some((cx, cy)) = scene.center_crosshair {
        draw_center_diamond(buf, w, h, cx - ox, cy - oy, dirty_out);
    }
    if let Some((bx, by, axis)) = scene.center_badge {
        let label = match axis {
            CenterSnapAxis::Both => lang.t("Центр", "Center"),
            CenterSnapAxis::X => lang.t("Центр X", "Center X"),
            CenterSnapAxis::Y => lang.t("Центр Y", "Center Y"),
        };
        let (bw, bh) = pill_dimensions(label, w);
        let pref = (bx - ox, by - oy);
        let alt_y = if pref.1 > drag_cy {
            (drag_t - 16).max(16)
        } else {
            (drag_b + 16).min(h - 16)
        };
        let rect = choose_badge_rect(
            &[pref, (drag_cx, alt_y), (drag_r + bw / 2 + 8, drag_cy), (drag_l - bw / 2 - 8, drag_cy)],
            bw,
            bh,
            w,
            h,
            placed_badges,
        );
        draw_pill_badge_at(
            buf,
            w,
            h,
            rect,
            label,
            COL_SCREEN_CENTER,
            [224, 242, 254, 255],
            placed_badges,
            dirty_out,
        );
    }

    // 3. Spacing connectors & collision-free pixel-distance pill badges
    for sp in &scene.spacings {
        let color = if sp.equal_group { COL_EQUAL_SPACING } else { COL_WIDGET_GUIDE };
        let text_col = if sp.equal_group {
            [255, 237, 213, 255]
        } else {
            [255, 228, 230, 255]
        };
        let label = format!("{} px", sp.gap_px);
        let (bw, bh) = pill_dimensions(&label, w);
        match sp.axis {
            GuideAxis::Horizontal => {
                let ly = sp.fixed_coord - oy;
                let x0 = sp.start - ox;
                let x1 = sp.end - ox;
                draw_guide_stroke(buf, w, h, GuideAxis::Horizontal, ly, x0, x1, color, None, dirty_out);
                draw_anchor_tick(buf, w, h, x0, ly, GuideAxis::Vertical, color, 5, dirty_out);
                draw_anchor_tick(buf, w, h, x1, ly, GuideAxis::Vertical, color, 5, dirty_out);
                let mid_x = (x0 + x1) / 2;
                let band_top = sp.band_min - oy;
                let band_bot = sp.band_max - oy;
                let wide_enough = (x1 - x0) >= bw + 8;
                let cands: &[(i32, i32)] = if wide_enough {
                    &[(mid_x, ly), (mid_x, band_top - 16), (mid_x, band_bot + 16)]
                } else if band_top >= 28 {
                    &[(mid_x, band_top - 16), (mid_x, band_bot + 16)]
                } else {
                    &[(mid_x, band_bot + 16), (mid_x, band_top - 16)]
                };
                let rect = choose_badge_rect(cands, bw, bh, w, h, placed_badges);
                // For narrow gaps where the pill floats cleanly outside the card band, draw a
                // crisp vertical leader inside the empty gap connecting the bar to the pill edge.
                if !wide_enough {
                    if rect.bottom() < ly {
                        draw_guide_stroke(
                            buf,
                            w,
                            h,
                            GuideAxis::Vertical,
                            mid_x,
                            rect.bottom(),
                            ly,
                            color,
                            Some((2, 2)),
                            dirty_out,
                        );
                    } else if rect.y > ly {
                        draw_guide_stroke(
                            buf,
                            w,
                            h,
                            GuideAxis::Vertical,
                            mid_x,
                            ly + 1,
                            rect.y,
                            color,
                            Some((2, 2)),
                            dirty_out,
                        );
                    }
                }
                draw_pill_badge_at(buf, w, h, rect, &label, color, text_col, placed_badges, dirty_out);
            }
            GuideAxis::Vertical => {
                let lx = sp.fixed_coord - ox;
                let y0 = sp.start - oy;
                let y1 = sp.end - oy;
                draw_guide_stroke(buf, w, h, GuideAxis::Vertical, lx, y0, y1, color, None, dirty_out);
                draw_anchor_tick(buf, w, h, lx, y0, GuideAxis::Horizontal, color, 5, dirty_out);
                draw_anchor_tick(buf, w, h, lx, y1, GuideAxis::Horizontal, color, 5, dirty_out);
                let mid_y = (y0 + y1) / 2;
                let band_left = sp.band_min - ox;
                let band_right = sp.band_max - ox;
                let tall_enough = (y1 - y0) >= bh + 10;
                let right_cx = band_right + bw / 2 + 10;
                let left_cx = band_left - bw / 2 - 10;
                let cands: &[(i32, i32)] = if tall_enough {
                    &[(lx, mid_y), (right_cx, mid_y), (left_cx, mid_y)]
                } else if right_cx + bw / 2 <= w - 4 {
                    &[(right_cx, mid_y), (left_cx, mid_y)]
                } else {
                    &[(left_cx, mid_y), (right_cx, mid_y)]
                };
                let rect = choose_badge_rect(cands, bw, bh, w, h, placed_badges);
                if !tall_enough {
                    if rect.x > lx {
                        draw_guide_stroke(
                            buf,
                            w,
                            h,
                            GuideAxis::Horizontal,
                            mid_y,
                            lx + 1,
                            rect.x,
                            color,
                            Some((2, 2)),
                            dirty_out,
                        );
                    } else if rect.right() < lx {
                        draw_guide_stroke(
                            buf,
                            w,
                            h,
                            GuideAxis::Horizontal,
                            mid_y,
                            rect.right(),
                            lx,
                            color,
                            Some((2, 2)),
                            dirty_out,
                        );
                    }
                }
                draw_pill_badge_at(buf, w, h, rect, &label, color, text_col, placed_badges, dirty_out);
            }
        }
    }

    // 4. Safe-margin pills (placed last so they cleanly avoid center & spacing badges)
    for (mpx, cands) in deferred_margin_pills {
        let text = format!("{mpx} px");
        let (bw, bh) = pill_dimensions(&text, w);
        let rect = choose_badge_rect(&cands, bw, bh, w, h, placed_badges);
        draw_pill_badge_at(
            buf,
            w,
            h,
            rect,
            &text,
            COL_SCREEN_MARGIN,
            [224, 231, 255, 255],
            placed_badges,
            dirty_out,
        );
    }
}

// ================================================================================================
// Thread-local Win32 Drag Session & Click-Through Layered Guide Window (runs on overlay thread)
// ================================================================================================

#[derive(Debug, Clone, Copy)]
pub(crate) struct SnapContext {
    pub lang: UiLang,
    pub game_viewport: Option<SnapRect>,
    pub exclude_from_capture: bool,
}

impl Default for SnapContext {
    fn default() -> Self {
        Self {
            lang: UiLang::Ru,
            game_viewport: None,
            exclude_from_capture: false,
        }
    }
}

struct DragSession {
    hwnd: isize,
    /// Captured on the first `WM_MOVING` as `(proposed.x - cursor.x, proposed.y - cursor.y)` so
    /// Windows' initial drag-start threshold never introduces a jump or permanent cursor offset.
    grab_offset: Option<(i32, i32)>,
    others: Vec<SnapRect>,
    memory: SnapMemory,
    ctx: SnapContext,
}

/// Derives the unsnapped raw window origin for a `WM_MOVING` event from the live cursor position
/// and the exact grab offset locked on the first `WM_MOVING` frame.
fn resolve_drag_raw_rect(
    grab_offset: &mut Option<(i32, i32)>,
    proposed: SnapRect,
    cursor: Option<(i32, i32)>,
    primary_btn_down: bool,
) -> SnapRect {
    if primary_btn_down {
        if let Some((cx, cy)) = cursor {
            let (ox, oy) = *grab_offset.get_or_insert((proposed.x - cx, proposed.y - cy));
            return SnapRect::new(cx + ox, cy + oy, proposed.w, proposed.h);
        }
    }
    proposed
}

struct GuideWindow {
    hwnd: HWND,
    visible: bool,
    exclude_capture: bool,
    monitor: SnapRect,
    dib: Option<crate::win_gdi::CachedDib>,
    prev_scene: Option<SnapGuideScene>,
    prev_dirty: Vec<DirtyRect>,
}

struct ThreadSnapState {
    slots: Vec<(OverlayId, isize, bool)>, // (id, hwnd, draggable)
    ctx: SnapContext,
    drag: Option<DragSession>,
    guide: Option<GuideWindow>,
}

impl ThreadSnapState {
    fn new() -> Self {
        Self {
            slots: Vec::with_capacity(10),
            ctx: SnapContext::default(),
            drag: None,
            guide: None,
        }
    }
}

thread_local! {
    static SNAP_STATE: RefCell<ThreadSnapState> = RefCell::new(ThreadSnapState::new());
}

unsafe extern "system" fn guide_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn ensure_guide_window(slot: &mut Option<GuideWindow>) -> Option<&mut GuideWindow> {
    if slot.is_some() {
        return slot.as_mut();
    }
    let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
    let class_name: Vec<u16> = "DBDOverlaySuiteSnapGuideClass\0".encode_utf16().collect();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(guide_wnd_proc),
        hInstance: hinst,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    let _ = RegisterClassW(&wc);
    let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let hwnd = CreateWindowExW(
        ex,
        PCWSTR(class_name.as_ptr()),
        PCWSTR(class_name.as_ptr()),
        WS_POPUP,
        0,
        0,
        64,
        64,
        None,
        None,
        hinst,
        None,
    )
    .ok()?;
    *slot = Some(GuideWindow {
        hwnd,
        visible: false,
        exclude_capture: false,
        monitor: SnapRect::new(0, 0, 0, 0),
        dib: None,
        prev_scene: None,
        prev_dirty: Vec::new(),
    });
    slot.as_mut()
}

impl GuideWindow {
    unsafe fn sync_exclude(&mut self, exclude: bool) {
        if self.exclude_capture == exclude {
            return;
        }
        let aff = if exclude { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        let ok = if exclude && !super::supports_exclude_from_capture_os() {
            false
        } else {
            SetWindowDisplayAffinity(self.hwnd, aff).is_ok()
        };
        if ok {
            self.exclude_capture = exclude;
        }
    }

    unsafe fn hide_and_release(&mut self) {
        if self.visible {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            self.visible = false;
        }
        self.dib = None;
        self.prev_scene = None;
        self.prev_dirty.clear();
    }

    unsafe fn present_scene(&mut self, scene: &SnapGuideScene, lang: UiLang, exclude: bool) {
        self.sync_exclude(exclude);
        if scene.is_empty() {
            if !self.visible {
                self.prev_scene = None;
                return;
            }
            if self.prev_dirty.is_empty() {
                self.prev_scene = Some(scene.clone());
                return;
            }
            if self.monitor != scene.monitor {
                self.hide_and_release();
                return;
            }
        }
        if self.visible && self.prev_scene.as_ref() == Some(scene) {
            return;
        }

        let mon = scene.monitor;
        if !mon.is_valid() {
            self.hide_and_release();
            return;
        }

        let Some(screen) = crate::win_gdi::ScreenDc::acquire() else {
            return;
        };
        let resized_or_new = self.monitor != mon
            || self
                .dib
                .as_ref()
                .is_none_or(|d| d.width() != mon.w || d.height() != mon.h);
        if resized_or_new {
            self.dib = crate::win_gdi::CachedDib::create(&screen, mon.w, mon.h);
            self.monitor = mon;
            self.prev_dirty.clear();
        }
        let Some(dib) = self.dib.as_mut() else {
            return;
        };

        let was_empty = self.prev_dirty.is_empty();
        let mut dirty_union: Option<DirtyRect> = None;
        if !resized_or_new && !was_empty {
            clear_dirty_rects(dib.pixels_u32_mut(), mon.w, mon.h, &self.prev_dirty);
            for &r in &self.prev_dirty {
                dirty_union = Some(match dirty_union {
                    Some(u) => u.union(r),
                    None => r,
                });
            }
        }
        self.prev_dirty.clear();

        if !scene.is_empty() {
            rasterize_scene_into_bgra(
                scene,
                lang,
                dib.pixels_u32_mut(),
                mon.w,
                mon.h,
                &mut self.prev_dirty,
            );
            for &r in &self.prev_dirty {
                dirty_union = Some(match dirty_union {
                    Some(u) => u.union(r),
                    None => r,
                });
            }
        }

        let pt_dst = POINT { x: mon.x, y: mon.y };
        let sz = SIZE { cx: mon.w, cy: mon.h };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        let use_partial = self.visible && !resized_or_new;
        let updated_ok = if use_partial {
            if let Some(dirty) = dirty_union.and_then(|d| d.clamp_to_canvas(mon.w, mon.h)) {
                let rc_dirty = RECT {
                    left: dirty.x,
                    top: dirty.y,
                    right: dirty.right(),
                    bottom: dirty.bottom(),
                };
                let info = UPDATELAYEREDWINDOWINFO {
                    cbSize: std::mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                    hdcDst: screen.raw(),
                    pptDst: &pt_dst,
                    psize: &sz,
                    hdcSrc: dib.dc(),
                    pptSrc: &pt_src,
                    crKey: COLORREF(0),
                    pblend: &blend,
                    dwFlags: ULW_ALPHA,
                    prcDirty: &rc_dirty,
                };
                UpdateLayeredWindowIndirect(self.hwnd, &info).as_bool()
            } else {
                true
            }
        } else {
            false
        };

        if !updated_ok {
            let _ = UpdateLayeredWindow(
                self.hwnd,
                screen.raw(),
                Some(&pt_dst),
                Some(&sz),
                dib.dc(),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }

        if !self.visible {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOREDRAW,
            );
            reapply_exclude_capture_if_active(self.hwnd, &mut self.exclude_capture);
            self.visible = true;
        } else if resized_or_new || (was_empty && !scene.is_empty()) {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
            );
        }

        self.prev_scene = Some(scene.clone());
    }
}

/// Registers or updates a legacy overlay WinSlot HWND on the overlay thread so live dragging
/// can query all other visible draggable overlay bounds in O(N) via `GetWindowRect`.
pub(super) fn register_slot_hwnd(id: OverlayId, hwnd: HWND, draggable: bool) {
    let raw = hwnd.0 as isize;
    SNAP_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        if let Some(entry) = st.slots.iter_mut().find(|(oid, _, _)| *oid == id) {
            entry.1 = raw;
            entry.2 = draggable;
        } else {
            st.slots.push((id, raw, draggable));
        }
    });
}

pub(super) fn update_snap_context(ctx: SnapContext) {
    SNAP_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.ctx = ctx;
        if let Some(ref mut drag) = st.drag {
            drag.ctx = ctx;
        }
    });
}

pub(super) unsafe fn hide_guides_if_idle() {
    SNAP_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.drag = None;
        if let Some(ref mut guide) = st.guide {
            guide.hide_and_release();
        }
    });
}

pub(super) unsafe fn destroy_guides_on_shutdown() {
    SNAP_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.drag = None;
        st.slots.clear();
        if let Some(mut guide) = st.guide.take() {
            guide.hide_and_release();
            let _ = DestroyWindow(guide.hwnd);
        }
    });
}

fn is_draggable_overlay(id: OverlayId) -> bool {
    !matches!(id, OverlayId::Crosshair | OverlayId::BloodwebPreview | OverlayId::DiagTest)
}

unsafe fn collect_other_visible_overlays(
    slots: &[(OverlayId, isize, bool)],
    my_raw: isize,
) -> Vec<SnapRect> {
    let mut others = Vec::with_capacity(slots.len());
    for &(id, raw, draggable) in slots {
        if raw == 0 || raw == my_raw || !draggable || !is_draggable_overlay(id) {
            continue;
        }
        let other_hwnd = HWND(raw as *mut _);
        if IsWindowVisible(other_hwnd).as_bool() {
            let mut orc = RECT::default();
            if GetWindowRect(other_hwnd, &mut orc).is_ok() {
                let sr = SnapRect::from_win_rect(orc);
                if sr.is_valid() {
                    others.push(sr);
                }
            }
        }
    }
    others
}

pub(super) unsafe fn on_enter_size_move(hwnd: HWND) {
    let my_raw = hwnd.0 as isize;
    SNAP_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        let others = collect_other_visible_overlays(&st.slots, my_raw);
        let ctx = st.ctx;
        st.drag = Some(DragSession {
            hwnd: my_raw,
            grab_offset: None,
            others,
            memory: SnapMemory::default(),
            ctx,
        });
    });
}

pub(super) unsafe fn on_moving(hwnd: HWND, rect: &mut RECT) {
    let my_raw = hwnd.0 as isize;
    let proposed_w = (rect.right - rect.left).max(1);
    let proposed_h = (rect.bottom - rect.top).max(1);

    let alt_down = (GetAsyncKeyState(i32::from(VK_MENU.0)) as u16 & 0x8000) != 0;
    let primary_vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
        VK_RBUTTON
    } else {
        VK_LBUTTON
    };
    let primary_btn_down = (GetAsyncKeyState(i32::from(primary_vk.0)) as u16 & 0x8000) != 0;
    let mut cursor = POINT::default();
    let cursor_opt = GetCursorPos(&mut cursor).ok().map(|()| (cursor.x, cursor.y));

    SNAP_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        // Lazy init in case WM_MOVING arrived without an earlier WM_ENTERSIZEMOVE.
        if st.drag.as_ref().is_none_or(|d| d.hwnd != my_raw) {
            let others = collect_other_visible_overlays(&st.slots, my_raw);
            let ctx = st.ctx;
            st.drag = Some(DragSession {
                hwnd: my_raw,
                grab_offset: None,
                others,
                memory: SnapMemory::default(),
                ctx,
            });
        }

        let (outcome, lang, exclude) = {
            let Some(drag) = st.drag.as_mut() else {
                return;
            };
            let proposed = SnapRect::new(rect.left, rect.top, proposed_w, proposed_h);
            let raw_rect = resolve_drag_raw_rect(
                &mut drag.grab_offset,
                proposed,
                cursor_opt,
                primary_btn_down,
            );

            let probe = POINT {
                x: raw_rect.center_x(),
                y: raw_rect.center_y(),
            };
            let mon = MonitorFromPoint(probe, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if mon.is_invalid() || !GetMonitorInfoW(mon, &mut mi).as_bool() {
                return;
            }
            let mut dpi_x = 0u32;
            let mut dpi_y = 0u32;
            let dpi = if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
                && dpi_x >= 96
            {
                dpi_x
            } else {
                GetDpiForWindow(hwnd)
            };
            let dpi_scale = if dpi >= 96 { dpi as f32 / 96.0 } else { 1.0 };
            let threshold_px = (8.0 * dpi_scale).round().clamp(7.0, 14.0) as i32;

            let monitor_rect = SnapRect::from_win_rect(mi.rcMonitor);
            let work_rect = SnapRect::from_win_rect(mi.rcWork);
            let outcome = compute_snap(
                SnapInputs {
                    dragged_raw: raw_rect,
                    monitor: monitor_rect,
                    work_area: work_rect,
                    game_viewport: drag.ctx.game_viewport,
                    others: &drag.others,
                    threshold_px,
                    alt_bypass: alt_down,
                },
                &mut drag.memory,
            );
            (outcome, drag.ctx.lang, drag.ctx.exclude_from_capture)
        };

        rect.left = outcome.snapped.x;
        rect.top = outcome.snapped.y;
        rect.right = outcome.snapped.x + proposed_w;
        rect.bottom = outcome.snapped.y + proposed_h;

        if outcome.scene.is_empty() {
            if let Some(ref mut guide) = st.guide {
                guide.present_scene(&outcome.scene, lang, exclude);
            }
        } else if let Some(guide) = ensure_guide_window(&mut st.guide) {
            guide.present_scene(&outcome.scene, lang, exclude);
        }
    });
}

pub(super) unsafe fn on_exit_size_move(hwnd: HWND) {
    let my_raw = hwnd.0 as isize;
    SNAP_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        if st.drag.as_ref().is_some_and(|d| d.hwnd == my_raw) {
            st.drag = None;
        }
        if let Some(ref mut guide) = st.guide {
            guide.hide_and_release();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON_1080P: SnapRect = SnapRect::new(0, 0, 1920, 1080);
    const WORK_1080P: SnapRect = SnapRect::new(0, 0, 1920, 1040);

    #[test]
    fn snaps_to_monitor_center_both_axes_and_emits_crosshair_and_badge() {
        let mut mem = SnapMemory::default();
        // Exact center for 200x100 on 1920x1080 is (860, 490). Drag 5px off on both axes.
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(865, 486, 200, 100),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped, SnapRect::new(860, 490, 200, 100));
        assert_eq!(out.scene.center_crosshair, Some((960, 540)));
        assert!(matches!(out.scene.center_badge, Some((_, _, CenterSnapAxis::Both))));
        assert!(out
            .scene
            .lines
            .iter()
            .any(|l| l.axis == GuideAxis::Vertical && l.coord == 960 && l.kind == GuideKind::ScreenCenter));
        assert!(out
            .scene
            .lines
            .iter()
            .any(|l| l.axis == GuideAxis::Horizontal && l.coord == 540 && l.kind == GuideKind::ScreenCenter));
    }

    #[test]
    fn center_snapping_handles_odd_widths_and_negative_secondary_monitor_coords() {
        let left_mon = SnapRect::new(-1920, 0, 1920, 1080);
        let mut mem = SnapMemory::default();
        // -1920 + (1920 - 201).div_euclid(2) = -1920 + 859 = -1061
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(-1058, 200, 201, 99),
                monitor: left_mon,
                work_area: left_mon,
                game_viewport: None,
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped.x, -1061);
        assert_eq!(out.snapped.y, 200);
        assert!(out
            .scene
            .lines
            .iter()
            .any(|l| l.axis == GuideAxis::Vertical && l.coord == -960 && l.kind == GuideKind::ScreenCenter));
    }

    #[test]
    fn snaps_to_other_widget_edges_centers_and_merges_collinear_multi_widget_guides() {
        let mut mem = SnapMemory::default();
        let w1 = SnapRect::new(100, 200, 220, 80);
        let w2 = SnapRect::new(1100, 200, 180, 120);
        // Drag w3 near y=200 (aligns top with BOTH w1 & w2) and near x=100+220=320 (flush right of w1)
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(324, 205, 160, 90),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[w1, w2],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped, SnapRect::new(320, 200, 160, 90));
        // Collinear top guide at y=200 must merge into ONE horizontal line spanning w1..w2!
        let top_lines: Vec<_> = out
            .scene
            .lines
            .iter()
            .filter(|l| l.axis == GuideAxis::Horizontal && l.coord == 200)
            .collect();
        assert_eq!(top_lines.len(), 1);
        assert!(top_lines[0].span_start <= w1.left());
        assert!(top_lines[0].span_end >= w2.right());
        assert_eq!(top_lines[0].kind, GuideKind::WidgetEdge);
        // Flush vertical touch at x=320
        assert!(out
            .scene
            .lines
            .iter()
            .any(|l| l.axis == GuideAxis::Vertical && l.coord == 320 && l.kind == GuideKind::WidgetEdge));
    }

    #[test]
    fn equal_spacing_snaps_centered_between_two_widgets_and_continuing_row_gap() {
        // Case A: centered horizontally between A (100..200) and B (400..500) -> dragged w=100 -> gap=50, x=250
        let a = SnapRect::new(100, 300, 100, 80);
        let b = SnapRect::new(400, 300, 100, 80);
        let mut mem = SnapMemory::default();
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(254, 302, 100, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[a, b],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped, SnapRect::new(250, 300, 100, 80));
        let eq: Vec<_> = out.scene.spacings.iter().filter(|s| s.equal_group).collect();
        assert_eq!(eq.len(), 2);
        assert_eq!(eq[0].gap_px, 50);
        assert_eq!(eq[1].gap_px, 50);

        // Case B: vertical equal spacing continuing column gap (24px between A and B -> C snaps 24px below B)
        let col_a = SnapRect::new(200, 100, 180, 60);
        let col_b = SnapRect::new(200, 184, 180, 60); // gap = 24
        let mut mem_v = SnapMemory::default();
        let out_v = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(202, 272, 180, 60), // target y = 244 + 24 = 268
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[col_a, col_b],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem_v,
        );
        assert_eq!(out_v.snapped, SnapRect::new(200, 268, 180, 60));
        let eq_v: Vec<_> = out_v
            .scene
            .spacings
            .iter()
            .filter(|s| s.equal_group && s.axis == GuideAxis::Vertical)
            .collect();
        assert_eq!(eq_v.len(), 2);
        assert_eq!(eq_v[0].gap_px, 24);
        assert_eq!(eq_v[1].gap_px, 24);
    }

    #[test]
    fn live_distance_badge_appears_when_aligned_with_single_neighbor() {
        let neighbor = SnapRect::new(200, 200, 160, 80);
        let mut mem = SnapMemory::default();
        // Aligned top edge at y=200, placed 32px to the right of neighbor (x = 392)
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(392, 203, 140, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[neighbor],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped, SnapRect::new(392, 200, 140, 80));
        assert!(out
            .scene
            .spacings
            .iter()
            .any(|s| !s.equal_group && s.axis == GuideAxis::Horizontal && s.gap_px == 32));
    }

    #[test]
    fn snaps_to_safe_hud_margin_outer_edge_and_taskbar_work_area() {
        let mut mem = SnapMemory::default();
        // Near 16px top-left safe margin
        let out_margin = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(19, 13, 180, 70),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out_margin.snapped, SnapRect::new(16, 16, 180, 70));
        assert!(out_margin
            .scene
            .lines
            .iter()
            .any(|l| l.axis == GuideAxis::Vertical && l.coord == 16 && l.badge_px == Some(16)));

        // Near Windows taskbar top edge (work_area.bottom = 1040 -> y = 1040 - 70 = 970)
        let mut mem_tb = SnapMemory::default();
        let out_tb = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(400, 967, 180, 70),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem_tb,
        );
        assert_eq!(out_tb.snapped.bottom(), 1040);
    }

    #[test]
    fn snaps_to_windowed_game_viewport_center_and_edges() {
        let game_vp = SnapRect::new(160, 90, 1600, 900); // center = (960, 540), left=160
        let mut mem = SnapMemory::default();
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(164, 94, 200, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: Some(game_vp),
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped, SnapRect::new(160, 90, 200, 80));
    }

    #[test]
    fn hysteresis_holds_snap_within_exit_threshold_and_releases_cleanly_past_it() {
        let mut mem = SnapMemory::default();
        // Enter snap at 7px from center (target x = 860)
        let s1 = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(867, 200, 200, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(s1.snapped.x, 860);
        assert_eq!(mem.locked_x, Some(860));

        // Move to 10px away (past enter=8, still inside exit=11) -> stays cleanly locked!
        let s2 = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(870, 200, 200, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(s2.snapped.x, 860);

        // Move to 12px away (past exit=11) -> releases cleanly with zero drift!
        let s3 = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(872, 200, 200, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(s3.snapped.x, 872);
        assert!(s3.scene.is_empty());
        assert_eq!(mem.locked_x, None);
    }

    #[test]
    fn alt_bypass_disables_snapping_and_clears_hysteresis_and_guides() {
        let mut mem = SnapMemory {
            locked_x: Some(860),
            locked_y: Some(490),
        };
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(861, 491, 200, 100),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[],
                threshold_px: 8,
                alt_bypass: true,
            },
            &mut mem,
        );
        assert_eq!(out.snapped, SnapRect::new(861, 491, 200, 100));
        assert!(out.scene.is_empty());
        assert_eq!(mem, SnapMemory::default());
    }

    #[test]
    fn ignores_overlays_located_on_a_different_monitor() {
        let other_monitor_widget = SnapRect::new(2200, 200, 180, 80);
        let mut mem = SnapMemory::default();
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(300, 202, 180, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[other_monitor_widget],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        // Must NOT snap y=202 to y=200 of a widget sitting on Monitor 2!
        assert_eq!(out.snapped.y, 202);
        assert!(out.scene.is_empty());
    }

    #[test]
    fn rasterizer_paints_crisp_guides_and_dirty_clear_leaves_zero_ghost_pixels() {
        let mon = SnapRect::new(0, 0, 640, 360);
        let w1 = SnapRect::new(60, 130, 100, 100);
        let w2 = SnapRect::new(480, 130, 100, 100);
        let mut mem = SnapMemory::default();
        // Centered on screen (270, 130) AND equal-spaced between w1 (right=160) & w2 (left=480) -> gap=110!
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(272, 131, 100, 100),
                monitor: mon,
                work_area: mon,
                game_viewport: None,
                others: &[w1, w2],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped, SnapRect::new(270, 130, 100, 100));
        assert!(!out.scene.is_empty());

        let mut buf = vec![0u32; (mon.w * mon.h) as usize];
        let mut dirty = Vec::new();
        rasterize_scene_into_bgra(&out.scene, UiLang::Ru, &mut buf, mon.w, mon.h, &mut dirty);

        assert!(!dirty.is_empty());
        let painted_count = buf.iter().filter(|&&px| px != 0).count();
        assert!(painted_count > 500, "expected visible guides & badges, got {painted_count} px");

        // Verify clearing strictly the recorded `dirty` rects removes 100% of painted pixels (zero ghost trails!)
        clear_dirty_rects(&mut buf, mon.w, mon.h, &dirty);
        let leftover = buf.iter().filter(|&&px| px != 0).count();
        assert_eq!(leftover, 0, "dirty-rect erase left {leftover} stale ghost pixels behind");
    }

    #[test]
    fn equal_spacing_handles_odd_pixel_total_gap_cleanly() {
        // Span between a.right (200) and b.left (401) is 201; dragged w=100 -> gaps 50 and 51!
        let a = SnapRect::new(100, 300, 100, 80);
        let b = SnapRect::new(401, 300, 100, 80);
        let mut mem = SnapMemory::default();
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(252, 300, 100, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[a, b],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped.x, 250);
        let eq: Vec<_> = out.scene.spacings.iter().filter(|s| s.equal_group).collect();
        assert_eq!(eq.len(), 2);
        assert_eq!(eq[0].gap_px, 50);
        assert_eq!(eq[1].gap_px, 51);
    }

    #[test]
    fn guide_window_presents_updates_and_releases_dib_cleanly_on_hide() {
        let mon = SnapRect::new(0, 0, 320, 240);
        let mut mem = SnapMemory::default();
        let active = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(112, 72, 100, 100),
                monitor: mon,
                work_area: mon,
                game_viewport: None,
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert!(!active.scene.is_empty());
        let empty = SnapGuideScene::empty(mon, SnapRect::new(20, 20, 100, 100));

        unsafe {
            let mut slot: Option<GuideWindow> = None;
            let gw = ensure_guide_window(&mut slot).expect("create layered guide window");
            gw.present_scene(&active.scene, UiLang::Ru, true);
            assert!(gw.visible);
            assert!(gw.dib.is_some());
            assert!(!gw.prev_dirty.is_empty());

            // Transitioning to empty clears previous dirty strips without leaking state
            gw.present_scene(&empty, UiLang::Ru, true);
            assert!(gw.prev_dirty.is_empty());

            // Hiding on drag end must hide HWND and immediately free the GDI DIB (0 B idle!)
            gw.hide_and_release();
            assert!(!gw.visible);
            assert!(gw.dib.is_none());

            let hwnd = gw.hwnd;
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn no_ghost_x_equal_spacing_snap_when_y_leaves_row_band() {
        let a = SnapRect::new(100, 300, 100, 80);
        let b = SnapRect::new(400, 300, 100, 80);
        let mut mem = SnapMemory::default();
        // raw.y = 376 overlaps [300, 380) by 4px, while Y snaps to a.bottom() = 380 (outside band!)
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(253, 376, 100, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[a, b],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped.y, 380);
        assert_eq!(
            out.snapped.x, 253,
            "X must NOT ghost-snap to equal spacing once Y snaps outside the row band"
        );
        // Must also NOT emit a bogus horizontal distance badge for diagonally adjacent non-overlapping widgets!
        assert!(
            out.scene.spacings.is_empty(),
            "non-overlapping flush-edge neighbor must not emit a horizontal spacing badge: {:?}",
            out.scene.spacings
        );
    }

    #[test]
    fn stacked_widgets_in_row_and_column_still_emit_equal_spacing_guides() {
        let a = SnapRect::new(100, 300, 100, 40);
        let b1 = SnapRect::new(240, 300, 100, 35);
        let b2 = SnapRect::new(240, 345, 100, 35); // stacked below b1 at identical X
        let mut mem = SnapMemory::default();
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(382, 300, 100, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[a, b1, b2],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped.x, 380);
        let eq: Vec<_> = out
            .scene
            .spacings
            .iter()
            .filter(|s| s.equal_group && s.axis == GuideAxis::Horizontal)
            .collect();
        assert_eq!(eq.len(), 2);
        assert_eq!(eq[0].gap_px, 40);
        assert_eq!(eq[1].gap_px, 40);
    }

    #[test]
    fn odd_max_gap_boundary_keeps_snapping_and_guides_in_sync() {
        let a = SnapRect::new(0, 100, 100, 80);
        let b = SnapRect::new(721, 100, 100, 80); // span = 621, dragged.w = 100 -> gaps 260 & 261
        let mut mem = SnapMemory::default();
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(363, 100, 100, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: None,
                others: &[a, b],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped.x, 363);
        assert!(out.scene.spacings.iter().all(|s| !s.equal_group));
    }

    #[test]
    fn mixed_monitor_and_game_viewport_center_never_emits_false_crosshair() {
        let game_vp = SnapRect::new(0, 0, 800, 600); // center (400, 300)
        let mut mem = SnapMemory::default();
        // x=862 snaps to monitor center X (960); y=262 snaps to game_vp center Y (300)
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(862, 262, 200, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: Some(game_vp),
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped, SnapRect::new(860, 260, 200, 80));
        assert_eq!(out.scene.center_crosshair, None);
        assert!(!matches!(out.scene.center_badge, Some((_, _, CenterSnapAxis::Both))));

        // Snapping both axes to the SAME game viewport center DOES emit the real game-center crosshair!
        let mut mem_vp = SnapMemory::default();
        let out_vp = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(302, 262, 200, 80),
                monitor: MON_1080P,
                work_area: WORK_1080P,
                game_viewport: Some(game_vp),
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem_vp,
        );
        assert_eq!(out_vp.snapped, SnapRect::new(300, 260, 200, 80));
        assert_eq!(out_vp.scene.center_crosshair, Some((400, 300)));
        assert!(matches!(out_vp.scene.center_badge, Some((_, _, CenterSnapAxis::Both))));
    }

    #[test]
    fn drag_grab_offset_tracks_cursor_without_threshold_jump_or_snap_drift() {
        let mut grab_offset = None;
        // User clicked at (500, 300) on window at (400, 250) and moved 12px before first WM_MOVING:
        // Windows passes exact cursor-anchored rect (412, 250) with cursor (512, 300).
        let raw1 = resolve_drag_raw_rect(
            &mut grab_offset,
            SnapRect::new(412, 250, 200, 80),
            Some((512, 300)),
            true,
        );
        assert_eq!(raw1, SnapRect::new(412, 250, 200, 80));
        assert_eq!(grab_offset, Some((-100, -50)));

        // Even if the previous WM_MOVING magnetically snapped the window to (400, 250) and Windows
        // feeds back a shifted proposed rect, cursor + grab_offset yields exact unsnapped (420, 256)!
        let raw2 = resolve_drag_raw_rect(
            &mut grab_offset,
            SnapRect::new(408, 256, 200, 80),
            Some((520, 306)),
            true,
        );
        assert_eq!(raw2, SnapRect::new(420, 256, 200, 80));

        // Keyboard / non-mouse move (primary_btn_down = false) passes proposed rect straight through.
        let raw_kb = resolve_drag_raw_rect(
            &mut grab_offset,
            SnapRect::new(421, 256, 200, 80),
            Some((520, 306)),
            false,
        );
        assert_eq!(raw_kb, SnapRect::new(421, 256, 200, 80));
    }

    #[test]
    fn rasterizer_avoids_badge_collisions_and_leaves_zero_ghost_pixels_on_crowded_scene() {
        let mon = SnapRect::new(0, 0, 1280, 720);
        // Dragged centered at (530, 310, 220, 100), flanked by 30px narrow gaps AND a centered card 44px below!
        let w_left = SnapRect::new(280, 310, 220, 100);
        let w_right = SnapRect::new(780, 310, 220, 100);
        let w_below = SnapRect::new(530, 454, 220, 80); // 44px below dragged -> competes with Center badge!
        let mut mem = SnapMemory::default();
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(532, 311, 220, 100),
                monitor: mon,
                work_area: mon,
                game_viewport: None,
                others: &[w_left, w_right, w_below],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        assert_eq!(out.snapped, SnapRect::new(530, 310, 220, 100));

        let mut buf = vec![0u32; (mon.w * mon.h) as usize];
        let mut dirty = Vec::new();
        let mut placed = Vec::new();
        rasterize_scene_with_badges(&out.scene, UiLang::Ru, &mut buf, mon.w, mon.h, &mut dirty, &mut placed);

        // Expect 4 distinct non-overlapping pills: "Центр", left "30 px", right "30 px", bottom "44 px"!
        assert_eq!(placed.len(), 4, "expected 4 pills in crowded scene, got {placed:?}");
        for i in 0..placed.len() {
            for j in (i + 1)..placed.len() {
                let a = placed[i];
                let b = placed[j];
                let overlaps = a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom();
                assert!(!overlaps, "pill badges collided: {a:?} vs {b:?}");
            }
        }
        // Narrow 30px equal-spacing pills must float cleanly outside the card row (y < 310 or y >= 410)
        for &p in &placed[1..=2] {
            assert!(
                p.bottom() <= 310 || p.y >= 410,
                "narrow horizontal spacing pill {p:?} overlapped the card band [310..410]"
            );
        }

        // Dirty-rect cleanup must erase 100% of pixels including dashed narrow-gap leaders & margin brackets.
        clear_dirty_rects(&mut buf, mon.w, mon.h, &dirty);
        assert_eq!(buf.iter().filter(|&&px| px != 0).count(), 0);
    }

    #[test]
    fn update_layered_window_indirect_partial_dirty_rect_succeeds_on_win32() {
        let mon = SnapRect::new(0, 0, 320, 240);
        let mut mem = SnapMemory::default();
        let active = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(112, 72, 100, 100),
                monitor: mon,
                work_area: mon,
                game_viewport: None,
                others: &[],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        unsafe {
            let mut slot: Option<GuideWindow> = None;
            let gw = ensure_guide_window(&mut slot).expect("create layered guide window");
            gw.present_scene(&active.scene, UiLang::Ru, false);
            assert!(gw.visible);

            let screen = crate::win_gdi::ScreenDc::acquire().expect("screen dc");
            let dib = gw.dib.as_ref().expect("dib");
            let pt_dst = POINT { x: mon.x, y: mon.y };
            let sz = SIZE { cx: mon.w, cy: mon.h };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let rc_dirty = RECT { left: 10, top: 10, right: 60, bottom: 60 };
            let info = UPDATELAYEREDWINDOWINFO {
                cbSize: std::mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                hdcDst: screen.raw(),
                pptDst: &pt_dst,
                psize: &sz,
                hdcSrc: dib.dc(),
                pptSrc: &pt_src,
                crKey: COLORREF(0),
                pblend: &blend,
                dwFlags: ULW_ALPHA,
                prcDirty: &rc_dirty,
            };
            let ok = UpdateLayeredWindowIndirect(gw.hwnd, &info).as_bool();
            gw.hide_and_release();
            let _ = DestroyWindow(gw.hwnd);
            assert!(ok, "UpdateLayeredWindowIndirect partial dirty-rect update must succeed");
        }
    }

    #[test]
    #[ignore = "renders visual smart-guide previews when SNAP_PREVIEW_DIR is set"]
    fn render_snap_guide_previews() {
        let out_dir = std::path::PathBuf::from(
            std::env::var("SNAP_PREVIEW_DIR").expect("set SNAP_PREVIEW_DIR"),
        );
        std::fs::create_dir_all(&out_dir).unwrap();

        let mon = SnapRect::new(0, 0, 1280, 720);
        let save_composite = |name: &str, dark_bg: bool, dragged: SnapRect, others: &[SnapRect], scene: &SnapGuideScene, lang: UiLang| {
            let mut img = image::RgbaImage::new(mon.w as u32, mon.h as u32);
            for (x, y, px) in img.enumerate_pixels_mut() {
                if dark_bg {
                    let g = 18 + ((x / 64 + y / 64) % 2) * 4;
                    *px = image::Rgba([g as u8, (g + 4) as u8, (g + 10) as u8, 255]);
                } else {
                    let g = 232 + ((x / 64 + y / 64) % 2) * 8;
                    *px = image::Rgba([g as u8, (g + 2) as u8, (g + 4) as u8, 255]);
                }
            }
            // Paint mock overlay cards (dark glass cards with crisp border)
            let paint_card = |img: &mut image::RgbaImage, r: SnapRect, is_drag: bool| {
                for py in r.top().max(0)..r.bottom().min(mon.h) {
                    for px in r.left().max(0)..r.right().min(mon.w) {
                        let edge = px == r.left() || px + 1 == r.right() || py == r.top() || py + 1 == r.bottom();
                        let col = if edge {
                            if is_drag { [52, 211, 153, 255] } else { [90, 108, 134, 255] }
                        } else if is_drag {
                            [22, 30, 42, 255]
                        } else {
                            [18, 22, 30, 255]
                        };
                        img.put_pixel(px as u32, py as u32, image::Rgba(col));
                    }
                }
            };
            for &o in others {
                paint_card(&mut img, o, false);
            }
            paint_card(&mut img, dragged, true);

            let mut bgra = vec![0u32; (mon.w * mon.h) as usize];
            let mut dirty = Vec::new();
            rasterize_scene_into_bgra(scene, lang, &mut bgra, mon.w, mon.h, &mut dirty);
            for y in 0..mon.h {
                for x in 0..mon.w {
                    let v = bgra[(y * mon.w + x) as usize];
                    let sa = v >> 24;
                    if sa == 0 {
                        continue;
                    }
                    let sr = (v >> 16) & 0xFF;
                    let sg = (v >> 8) & 0xFF;
                    let sb = v & 0xFF;
                    let dst = img.get_pixel_mut(x as u32, y as u32);
                    let inv = 255 - sa;
                    dst[0] = (sr + div255(u32::from(dst[0]) * inv)).min(255) as u8;
                    dst[1] = (sg + div255(u32::from(dst[1]) * inv)).min(255) as u8;
                    dst[2] = (sb + div255(u32::from(dst[2]) * inv)).min(255) as u8;
                }
            }
            img.save(out_dir.join(name)).unwrap();
        };

        // Preview 1: Center + Equal Spacing + Top Align on Dark DBD-like background (RU)
        let w_left = SnapRect::new(280, 310, 220, 100);
        let w_right = SnapRect::new(780, 310, 220, 100);
        let w_top = SnapRect::new(530, 120, 220, 76);
        let mut mem = SnapMemory::default();
        let out = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(533, 312, 220, 100),
                monitor: mon,
                work_area: SnapRect::new(0, 0, 1280, 680),
                game_viewport: None,
                others: &[w_left, w_right, w_top],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem,
        );
        save_composite("snap_dark_center_equal_ru.png", true, out.snapped, &[w_left, w_right, w_top], &out.scene, UiLang::Ru);
        save_composite("snap_light_center_equal_en.png", false, out.snapped, &[w_left, w_right, w_top], &out.scene, UiLang::En);

        // Preview 2: Safe 16px margin + widget edge alignment + live distance pill on Dark background
        let w_peer = SnapRect::new(340, 16, 200, 90);
        let mut mem2 = SnapMemory::default();
        let out2 = compute_snap(
            SnapInputs {
                dragged_raw: SnapRect::new(19, 14, 240, 90),
                monitor: mon,
                work_area: mon,
                game_viewport: None,
                others: &[w_peer],
                threshold_px: 8,
                alt_bypass: false,
            },
            &mut mem2,
        );
        save_composite("snap_dark_margin_and_gap_ru.png", true, out2.snapped, &[w_peer], &out2.scene, UiLang::Ru);
    }
}
