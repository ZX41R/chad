//! Where the panel goes on the screen.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { left: x, top: y, right: x + w, bottom: y + h }
    }

    pub fn w(&self) -> i32 {
        self.right - self.left
    }

    pub fn h(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn has(&self, x: i32, y: i32) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }
}

/// Under the caret if that is known, over it when there is no room below, otherwise
/// in the middle of the window. Always inside `work`, the screen without the taskbar.
pub fn place(caret: Option<Rect>, window: Rect, work: Rect, (w, h): (i32, i32), gap: i32) -> (i32, i32) {
    let (x, y) = match caret {
        None => ((window.left + window.right - w) / 2, (window.top + window.bottom - h) / 2),
        Some(c) if c.bottom + gap + h <= work.bottom => (c.left, c.bottom + gap),
        Some(c) if c.top - gap - h >= work.top => (c.left, c.top - gap - h),
        Some(c) if work.bottom - c.bottom >= c.top - work.top => (c.left, work.bottom - h),
        Some(c) => (c.left, work.top),
    };
    (x.min(work.right - w).max(work.left), y.min(work.bottom - h).max(work.top))
}

/// Next to a window that would cover the panel, like Start. On the left, so that what
/// may still end up under it is the far end of the lines.
pub fn beside(window: Rect, work: Rect, (_, h): (i32, i32)) -> (i32, i32) {
    (work.left, (window.bottom - h).clamp(work.top, (work.bottom - h).max(work.top)))
}

/// Some programs report a caret that cannot be one.
pub fn believable(caret: Rect, window: Rect) -> bool {
    (1..=200).contains(&(caret.bottom - caret.top))
        && caret.left >= window.left
        && caret.right <= window.right
        && caret.top >= window.top
        && caret.bottom <= window.bottom
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect { left: 0, top: 0, right: 1920, bottom: 1032 };
    const SIZE: (i32, i32) = (576, 577);

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect { left, top, right, bottom }
    }

    #[test]
    fn goes_under_the_caret() {
        assert_eq!(place(Some(rect(300, 200, 301, 220)), WORK, WORK, SIZE, 8), (300, 228));
    }

    #[test]
    fn goes_over_the_caret_near_the_bottom() {
        assert_eq!(place(Some(rect(300, 900, 301, 920)), WORK, WORK, SIZE, 8), (300, 900 - 8 - 577));
    }

    #[test]
    fn stays_on_the_screen_at_the_right_edge() {
        assert_eq!(place(Some(rect(1900, 200, 1901, 220)), WORK, WORK, SIZE, 8).0, 1920 - 576);
    }

    #[test]
    fn a_caret_in_the_middle_of_a_short_screen_still_gets_a_whole_panel() {
        let short = rect(0, 0, 1366, 728);
        let (_, y) = place(Some(rect(300, 360, 301, 380)), short, short, SIZE, 8);
        assert!(y >= 0 && y + 577 <= 728);
    }

    #[test]
    fn without_a_caret_it_is_centered_on_the_window() {
        assert_eq!(place(None, rect(100, 100, 1100, 900), WORK, SIZE, 8), (312, 211));
    }

    #[test]
    fn a_window_hanging_off_the_screen_does_not_drag_the_panel_along() {
        let (x, y) = place(None, rect(-3000, -3000, -2000, -2000), WORK, SIZE, 8);
        assert_eq!((x, y), (0, 0));
        let second = rect(-1920, 0, 0, 1032);
        let (x, _) = place(Some(rect(-1000, 50, -999, 70)), second, second, SIZE, 8);
        assert_eq!(x, -1000);
    }

    /// Start with its search box on a 1920 screen.
    #[test]
    fn next_to_start_it_hugs_the_left_edge() {
        assert_eq!(beside(rect(531, 142, 1389, 1032), WORK, SIZE), (0, 1032 - 577));
        let second = rect(-1920, 0, 0, 1032);
        assert_eq!(beside(rect(-1389, 142, -531, 400), second, SIZE), (-1920, 0));
    }

    #[test]
    fn a_caret_outside_its_window_or_without_a_height_is_not_believed() {
        let window = rect(100, 100, 900, 700);
        assert!(believable(rect(200, 200, 201, 218), window));
        assert!(believable(rect(200, 200, 200, 218), window));
        for bad in [rect(0, 0, 0, 0), rect(200, 200, 201, 200), rect(20, 200, 21, 218), rect(200, 690, 201, 1400), rect(200, 100, 201, 650)] {
            assert!(!believable(bad, window), "{bad:?}");
        }
    }
}
