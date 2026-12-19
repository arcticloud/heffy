//! Where the panel opens: next to the tray icon, on the taskbar's side of
//! the monitor the icon is on, inside the work area. Pure, physical pixels.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn center(&self) -> (i32, i32) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Bottom,
    Top,
    Left,
    Right,
}

/// Which side the taskbar is on: where the work area gives way to it. An
/// auto-hidden taskbar leaves the work area whole; then the side nearest the
/// tray icon (bottom when there is none).
pub fn taskbar_edge(monitor: Rect, work: Rect, anchor: Option<Rect>) -> Edge {
    let gaps = [
        (work.top - monitor.top, Edge::Top),
        (monitor.bottom - work.bottom, Edge::Bottom),
        (work.left - monitor.left, Edge::Left),
        (monitor.right - work.right, Edge::Right),
    ];
    let (gap, edge) = gaps.iter().copied().max_by_key(|g| g.0).unwrap_or((0, Edge::Bottom));
    if gap > 0 {
        return edge;
    }
    let Some(a) = anchor else { return Edge::Bottom };
    let (x, y) = a.center();
    let d = [
        (monitor.bottom - y, Edge::Bottom),
        (y - monitor.top, Edge::Top),
        (x - monitor.left, Edge::Left),
        (monitor.right - x, Edge::Right),
    ];
    d.iter()
        .copied()
        .min_by_key(|v| v.0)
        .map(|v| v.1)
        .unwrap_or(Edge::Bottom)
}

/// The panel's top-left and its (possibly shortened) height. `gap` is the
/// space to the taskbar and the screen edges (12 DIP in Windows 11 flyouts).
/// Without an anchor (the icon is in the overflow flyout, or the panel was
/// opened by its shortcut) it sits in the corner by the clock.
pub fn place_panel(w: i32, h: i32, anchor: Option<Rect>, monitor: Rect, work: Rect, gap: i32) -> (i32, i32, i32) {
    let edge = taskbar_edge(monitor, work, anchor);
    let h = h.min(work.height() - 2 * gap).max(1);
    let w = w.min(work.width() - 2 * gap).max(1);
    let clamp_x = |x: i32| x.clamp(work.left + gap, (work.right - gap - w).max(work.left + gap));
    let clamp_y = |y: i32| y.clamp(work.top + gap, (work.bottom - gap - h).max(work.top + gap));
    let (ax, ay) = match anchor {
        Some(a) if !a.is_empty() => a.center(),
        _ => match edge {
            Edge::Bottom => (work.right, work.bottom),
            Edge::Top => (work.right, work.top),
            Edge::Left => (work.left, work.bottom),
            Edge::Right => (work.right, work.bottom),
        },
    };
    let (x, y) = match edge {
        Edge::Bottom => (clamp_x(ax - w / 2), work.bottom - gap - h),
        Edge::Top => (clamp_x(ax - w / 2), work.top + gap),
        Edge::Left => (work.left + gap, clamp_y(ay - h / 2)),
        Edge::Right => (work.right - gap - w, clamp_y(ay - h / 2)),
    };
    (x, y, h)
}

/// DIP to physical pixels at `dpi` (96 = 100 %), rounded.
pub fn scale(dip: f64, dpi: u32) -> i32 {
    (dip * dpi as f64 / 96.0).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON: Rect = Rect::new(0, 0, 1920, 1080);

    #[test]
    fn bottom_taskbar_opens_above_the_icon_and_stays_on_screen() {
        let work = Rect::new(0, 0, 1920, 1032);
        let icon = Rect::new(1700, 1040, 1724, 1072);
        let (x, y, h) = place_panel(372, 600, Some(icon), MON, work, 12);
        assert_eq!(h, 600);
        assert_eq!(y, 1032 - 12 - 600, "12 px above the taskbar");
        assert_eq!(x, 1712 - 186, "centred on the icon");
        // An icon by the right edge: the panel is pushed back inside.
        let corner = Rect::new(1890, 1040, 1914, 1072);
        let (x, _, _) = place_panel(372, 600, Some(corner), MON, work, 12);
        assert_eq!(x, 1920 - 12 - 372);
    }

    #[test]
    fn top_left_and_right_taskbars() {
        let top = Rect::new(0, 48, 1920, 1080);
        let icon = Rect::new(1700, 8, 1724, 40);
        let (_, y, _) = place_panel(372, 500, Some(icon), MON, top, 12);
        assert_eq!(y, 60);
        let left = Rect::new(60, 0, 1920, 1080);
        let icon = Rect::new(10, 900, 50, 930);
        let (x, y, _) = place_panel(372, 500, Some(icon), MON, left, 12);
        assert_eq!(x, 72);
        assert_eq!(y, 1080 - 12 - 500, "clamped to the bottom");
        let right = Rect::new(0, 0, 1860, 1080);
        let icon = Rect::new(1870, 300, 1910, 330);
        let (x, y, _) = place_panel(372, 500, Some(icon), MON, right, 12);
        assert_eq!(x, 1860 - 12 - 372);
        assert_eq!(y, 315 - 250);
    }

    #[test]
    fn a_tall_panel_is_shortened_to_the_work_area() {
        let work = Rect::new(0, 0, 1920, 1032);
        let (_, y, h) = place_panel(372, 5000, None, MON, work, 12);
        assert_eq!(h, 1032 - 24);
        assert_eq!(y, 12);
    }

    #[test]
    fn no_anchor_means_the_corner_by_the_clock() {
        let work = Rect::new(0, 0, 1920, 1032);
        let (x, y, _) = place_panel(372, 400, None, MON, work, 12);
        assert_eq!((x, y), (1920 - 12 - 372, 1032 - 12 - 400));
    }

    #[test]
    fn second_monitor_with_negative_coordinates() {
        let mon = Rect::new(-2560, -200, 0, 1240);
        let work = Rect::new(-2560, -200, 0, 1192);
        let icon = Rect::new(-800, 1200, -776, 1232);
        let (x, y, _) = place_panel(558, 900, Some(icon), mon, work, 18);
        assert_eq!(y, 1192 - 18 - 900);
        assert_eq!(x, -788 - 279);
        let icon = Rect::new(-300, 1200, -276, 1232);
        let (x, _, _) = place_panel(558, 900, Some(icon), mon, work, 18);
        assert_eq!(x, -18 - 558, "kept inside the monitor");
    }

    #[test]
    fn auto_hidden_taskbar_uses_the_icon_side() {
        assert_eq!(
            taskbar_edge(MON, MON, Some(Rect::new(1800, 1050, 1820, 1078))),
            Edge::Bottom
        );
        assert_eq!(taskbar_edge(MON, MON, Some(Rect::new(1800, 2, 1820, 30))), Edge::Top);
        assert_eq!(taskbar_edge(MON, MON, None), Edge::Bottom);
    }

    #[test]
    fn dip_scaling() {
        assert_eq!(scale(372.0, 96), 372);
        assert_eq!(scale(372.0, 144), 558);
        assert_eq!(scale(12.0, 120), 15);
    }
}
