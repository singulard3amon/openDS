//! Resolution-independent HUD layout. Every HUD size derives from one scale, the smaller of
//! width/640 and height/480, so the HUD fits any screen: 320x240 and 480x320 handhelds,
//! the R36S (640x480), square panels (720x720), 16:9 (1280x720 ... 3840x2160) and
//! portrait. The bitmap font uses whole-pixel scales so it stays crisp.
use crate::font;

/// Reference resolution the HUD was designed for (the R36S screen).
pub const REF_W: f32 = 640.0;
pub const REF_H: f32 = 480.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub w: f32,
    pub h: f32,
    /// Continuous scale for bars and margins (1.0 at 640x480).
    pub s: f32,
    /// Whole-pixel font scale (2 at 640x480, never below 1).
    pub px: f32,
    /// Character advance and line height in pixels.
    pub cw: f32,
    pub lh: f32,
}

impl Layout {
    pub fn new(w: u32, h: u32) -> Layout {
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        let s = (w / REF_W).min(h / REF_H);
        let px = (s * 2.0 + 1e-4).floor().max(1.0);
        Layout { w, h, s, px, cw: font::ADVANCE * px, lh: (font::HEIGHT + 3.0) * px }
    }

    /// Characters that fit in `frac` of the screen width (at least 8).
    pub fn cols(&self, frac: f32) -> usize {
        ((self.w * frac / self.cw) as usize).max(8)
    }

    /// Screen margin in pixels.
    pub fn margin(&self) -> f32 {
        (8.0 * self.s).max(2.0)
    }

    /// Left edge for a box of `width` that prefers `x` but stays on screen.
    pub fn keep_in(&self, x: f32, width: f32) -> f32 {
        x.min(self.w - width - self.margin()).max(self.margin())
    }

    /// Rows of a list starting at `top` that fit above the bottom margin (at least 1).
    pub fn rows_fitting(&self, top: f32) -> usize {
        (((self.h - self.margin() - top) / self.lh) as usize).max(1)
    }

    /// Visible slice of an `n`-row list with `sel` selected when only `rows` fit: keeps the
    /// selection in view, scrolling as little as possible.
    pub fn scroll(n: usize, sel: usize, rows: usize) -> std::ops::Range<usize> {
        if n <= rows {
            return 0..n;
        }
        let start = sel.saturating_sub(rows - 1).min(n - rows);
        let start = if sel < start { sel } else { start };
        start..start + rows
    }
}

/// Bottom of the HUD's HP and stamina bars at scale 1.
pub const BARS_BOTTOM: f32 = 36.0;

/// Geometry of a DS1-style menu: one gold-bordered window holding a title row, an optional
/// tab row, a list panel, a detail panel (beside the list on landscape screens, below it on
/// portrait ones) and a footer row for control hints. Rects are pixels (x0, y0, x1, y1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuFrame {
    pub window: [f32; 4],
    /// Top-left of the title text.
    pub title: [f32; 2],
    pub tabs: Option<[f32; 4]>,
    pub list: [f32; 4],
    pub detail: [f32; 4],
    /// Top-left of the footer text.
    pub footer: [f32; 2],
    /// Height of one list row.
    pub row_h: f32,
    /// Border width (whole pixels) and inner padding.
    pub border: f32,
    pub pad: f32,
}

impl MenuFrame {
    /// `tabs` reserves a tab row; `icon_rows` makes list rows tall enough for item icons.
    pub fn new(ui: &Layout, tabs: bool, icon_rows: bool) -> MenuFrame {
        // The window starts below the HUD's HP and stamina bars (16-33 at scale 1), which stay
        // visible: the world keeps running while a menu is open, as in DS1.
        Self::with_top(ui, (BARS_BOTTOM * ui.s).round().max(ui.margin()), tabs, icon_rows)
    }

    /// A window using the whole screen (no HUD bars: the title screen).
    pub fn full(ui: &Layout, tabs: bool, icon_rows: bool) -> MenuFrame {
        Self::with_top(ui, ui.margin(), tabs, icon_rows)
    }

    fn with_top(ui: &Layout, top: f32, tabs: bool, icon_rows: bool) -> MenuFrame {
        let (m, px) = (ui.margin(), ui.px);
        let border = ui.s.round().max(1.0);
        let pad = 3.0 * px;
        let window = [m, top, ui.w - m, ui.h - m];
        let (x0, x1) = (window[0] + border + pad, window[2] - border - pad);
        let title = [x0 + px, window[1] + border + pad + px];
        let mut y = title[1] + ui.lh;
        let tabs = tabs.then(|| {
            let r = [x0, y, x1, y + ui.lh + 2.0 * px];
            y = r[3] + pad;
            r
        });
        let footer = [x0 + px, window[3] - border - pad - crate::font::HEIGHT * px - px];
        let body = [x0, y, x1, footer[1] - pad];
        let (list, detail) = if ui.w >= ui.h {
            let split = (body[0] + (body[2] - body[0]) * 0.55).round();
            ([body[0], body[1], split - pad / 2.0, body[3]], [split + pad / 2.0, body[1], body[2], body[3]])
        } else {
            let split = (body[1] + (body[3] - body[1]) * 0.5).round();
            ([body[0], body[1], body[2], split - pad / 2.0], [body[0], split + pad / 2.0, body[2], body[3]])
        };
        let row_h = if icon_rows { (ui.lh * 1.6).round() } else { ui.lh };
        MenuFrame { window, title, tabs, list, detail, footer, row_h, border, pad }
    }

    /// List rows that fit (at least 1).
    pub fn rows(&self) -> usize {
        ((self.list[3] - self.list[1] - 2.0 * (self.border + 1.0)) / self.row_h).floor().max(1.0) as usize
    }

    /// Rect of visible list row `k`.
    pub fn row(&self, k: usize) -> [f32; 4] {
        let inset = self.border + 1.0;
        let y = self.list[1] + inset + k as f32 * self.row_h;
        [self.list[0] + inset, y, self.list[2] - inset, y + self.row_h]
    }

    /// Characters of `ui`'s font that fit across `r` inside the padding (at least 1).
    pub fn cols(&self, ui: &Layout, r: [f32; 4]) -> usize {
        ((r[2] - r[0] - 2.0 * (self.border + self.pad)) / ui.cw).floor().max(1.0) as usize
    }
}

/// Joins lines that continue a sentence (the next line starts in lower case): the game's
/// texts break lines for its own panel width, and a narrower panel would leave orphan words.
/// Other line breaks ("Weapon type: ..." / "Attack type: ...") and blank lines stay.
pub fn reflow(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for line in s.lines().map(str::trim) {
        if line.is_empty() {
            gap = !out.is_empty();
            continue;
        }
        if gap {
            out.push_str("\n\n");
        } else if line.starts_with(char::is_lowercase) && !out.is_empty() {
            out.push(' ');
        } else if !out.is_empty() {
            out.push('\n');
        }
        gap = false;
        out.push_str(line);
    }
    out
}

/// Clips `s` to `cols` characters, ending with ".." when shortened.
pub fn clip(s: &str, cols: usize) -> String {
    if s.chars().count() <= cols {
        return s.to_string();
    }
    let keep = cols.saturating_sub(2);
    s.chars().take(keep).chain("..".chars()).take(cols).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflow_joins_lines_and_keeps_paragraphs() {
        assert_eq!(reflow("one of\nthe smallest\n\nNext one.\n"), "one of the smallest\n\nNext one.");
        assert_eq!(reflow("Weapon type: Shield\nAttack type: Strike"), "Weapon type: Shield\nAttack type: Strike");
        assert_eq!(reflow("\n a \n\n\n b"), "a\n\nb");
    }

    const SCREENS: [(u32, u32); 9] = [(320, 240), (480, 320), (640, 480), (720, 720), (854, 480), (1280, 720), (1920, 1080), (480, 800), (3840, 2160)];

    #[test]
    fn font_scale_is_whole_and_text_fits_every_screen() {
        for (w, h) in SCREENS {
            let l = Layout::new(w, h);
            assert!(l.px >= 1.0 && l.px.fract() == 0.0, "{w}x{h}: px {}", l.px);
            // A 40-character menu line always fits in 90% of the width.
            assert!(40.0 * l.cw <= l.w * 0.9 + 1e-3, "{w}x{h}: {} px per char", l.cw);
            // At least 12 text rows fit on screen.
            assert!(l.h / l.lh >= 12.0, "{w}x{h}: {} rows", l.h / l.lh);
        }
        let r36s = Layout::new(640, 480);
        assert_eq!((r36s.s, r36s.px), (1.0, 2.0));
        assert_eq!(Layout::new(320, 240).px, 1.0);
        assert_eq!(Layout::new(1280, 720).px, 3.0);
        assert_eq!(Layout::new(720, 720).px, 2.0, "square: limited by the width");
        assert_eq!(Layout::new(0, 0).px, 1.0, "degenerate sizes do not divide by zero");
    }

    #[test]
    fn boxes_stay_on_screen() {
        for (w, h) in SCREENS {
            let l = Layout::new(w, h);
            for width in [10.0, l.w * 0.5, l.w * 2.0] {
                let x = l.keep_in(l.w * 0.8, width);
                assert!(x >= l.margin() - 1e-3, "{w}x{h}");
                if width < l.w - 2.0 * l.margin() {
                    assert!(x + width <= l.w - l.margin() + 1e-3, "{w}x{h} width {width}");
                }
            }
            assert!(l.rows_fitting(l.h * 0.2) >= 1);
        }
    }

    #[test]
    fn scrolling_keeps_the_selection_visible() {
        assert_eq!(Layout::scroll(5, 3, 10), 0..5);
        assert_eq!(Layout::scroll(30, 0, 10), 0..10);
        assert_eq!(Layout::scroll(30, 9, 10), 0..10);
        assert_eq!(Layout::scroll(30, 10, 10), 1..11);
        assert_eq!(Layout::scroll(30, 29, 10), 20..30);
        for sel in 0..30 {
            assert!(Layout::scroll(30, sel, 7).contains(&sel));
        }
        assert_eq!(Layout::scroll(3, 0, 1), 0..1);
    }

    #[test]
    fn menu_frames_fit_every_screen() {
        let inside = |r: [f32; 4], o: [f32; 4]| r[0] >= o[0] - 1e-3 && r[1] >= o[1] - 1e-3 && r[2] <= o[2] + 1e-3 && r[3] <= o[3] + 1e-3 && r[0] < r[2] && r[1] < r[3];
        for (w, h) in SCREENS {
            let l = Layout::new(w, h);
            for (tabs, icons) in [(true, true), (false, true), (false, false)] {
                let f = MenuFrame::new(&l, tabs, icons);
                let what = format!("{w}x{h} tabs {tabs} icons {icons}: {f:?}");
                assert!(inside(f.window, [0.0, BARS_BOTTOM * l.s - 0.5, l.w, l.h]), "{what}: covers the HP bar");
                for r in [f.list, f.detail].into_iter().chain(f.tabs) {
                    assert!(inside(r, f.window), "{what}");
                }
                // List and detail panels do not overlap, and sit below the title and tabs.
                assert!(f.list[2] <= f.detail[0] || f.list[3] <= f.detail[1], "{what}");
                assert!(f.list[1] >= f.title[1] + l.lh - 1e-3 && f.tabs.map_or(true, |t| f.list[1] >= t[3]), "{what}");
                assert!(f.footer[1] >= f.list[3].max(f.detail[3]) && f.footer[1] + crate::font::HEIGHT * l.px <= f.window[3], "{what}");
                // Enough rows and columns to be usable, and every row inside the list.
                assert!(f.rows() >= 4, "{what}: {} rows", f.rows());
                assert!(inside(f.row(f.rows() - 1), f.list), "{what}");
                assert!(f.cols(&l, f.list) >= 18 && f.cols(&l, f.detail) >= 14, "{what}: {} / {} cols", f.cols(&l, f.list), f.cols(&l, f.detail));
            }
            // The title's full-screen window: same panels, taller.
            let (full, f) = (MenuFrame::full(&l, false, false), MenuFrame::new(&l, false, false));
            assert!(inside(full.window, [0.0, 0.0, l.w, l.h]) && full.window[1] <= f.window[1], "{w}x{h}");
            assert!(inside(full.list, full.window) && inside(full.detail, full.window) && full.rows() >= f.rows(), "{w}x{h}");
        }
    }

    #[test]
    fn clipping_marks_shortened_text() {
        assert_eq!(clip("Longsword", 20), "Longsword");
        assert_eq!(clip("Grass Crest Shield", 10), "Grass Cr..");
        assert_eq!(clip("Grass Crest Shield", 10).chars().count(), 10);
        assert_eq!(clip("abc", 2), "..");
    }
}
