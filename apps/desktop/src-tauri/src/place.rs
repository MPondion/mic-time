//! Where the panel goes. Physical pixels throughout.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Area {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }

    pub fn centre(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }
}

/// Puts a panel of `size` next to the tray icon, inside `work` (the screen
/// without the taskbar) and `gap` away from its edges. A panel too tall for
/// that gets shorter, and scrolls.
pub fn panel(tray: Area, work: Area, size: (i32, i32), gap: i32) -> Area {
    let fit = |want: i32, start: i32, room: i32, len: i32| {
        // `max` last: a screen smaller than the panel shows its start.
        want.min(start + room - gap - len).max(start + gap)
    };
    let width = size.0.min(work.width - 2 * gap).max(1);
    let height = size.1.min(work.height - 2 * gap).max(1);
    // Above the icon. Where the taskbar is elsewhere, fitting it in moves it
    // beside or below.
    Area {
        x: fit(tray.centre().0 - width / 2, work.x, work.width, width),
        y: fit(tray.y - gap - height, work.y, work.height, height),
        width,
        height,
    }
}

/// Gives a window the person may have moved a new height. Its bottom edge
/// stays, as when it stands by the tray, unless that would leave the screen.
pub fn resize(now: Area, work: Area, size: (i32, i32)) -> Area {
    let width = size.0.min(work.width).max(1);
    let height = size.1.min(work.height).max(1);
    let fit = |want: i32, start: i32, room: i32, len: i32| want.min(start + room - len).max(start);
    Area {
        x: fit(now.x, work.x, work.width, width),
        y: fit(now.y + now.height - height, work.y, work.height, height),
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAP: i32 = 12;

    fn area(x: i32, y: i32, width: i32, height: i32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    fn inside(p: Area, w: Area) -> bool {
        p.x >= w.x + GAP
            && p.y >= w.y + GAP
            && p.x + p.width <= w.x + w.width - GAP
            && p.y + p.height <= w.y + w.height - GAP
    }

    #[test]
    fn it_sits_by_the_icon_wherever_the_taskbar_is() {
        let size = (380, 700);
        let cases = [
            // taskbar, work area, tray icon
            ("bottom", area(0, 0, 1920, 1032), area(1700, 1044, 24, 24)),
            ("top", area(0, 48, 1920, 1032), area(1700, 12, 24, 24)),
            ("left", area(62, 0, 1858, 1080), area(20, 1000, 24, 24)),
            ("right", area(0, 0, 1858, 1080), area(1880, 1000, 24, 24)),
            // A second screen, left of and above the main one.
            (
                "second",
                area(-2560, -400, 2560, 1392),
                area(-200, 1004, 24, 24),
            ),
        ];
        for (name, work, tray) in cases {
            let p = panel(tray, work, size, GAP);
            assert!(inside(p, work), "{name}: {p:?}");
            assert_eq!((p.width, p.height), size, "{name}");
        }
        let p = panel(cases[0].2, cases[0].1, size, GAP);
        assert_eq!((p.x, p.y), (1712 - 190, 1032 - 12 - 700));
        let p = panel(cases[1].2, cases[1].1, size, GAP);
        assert_eq!(p.y, 48 + 12);
    }

    #[test]
    fn it_is_above_an_icon_in_the_overflow_menu() {
        let p = panel(
            area(1500, 900, 24, 24),
            area(0, 0, 1920, 1032),
            (380, 300),
            GAP,
        );
        assert_eq!((p.x, p.y), (1512 - 190, 900 - 12 - 300));
    }

    #[test]
    fn a_moved_window_keeps_its_place_and_stays_on_the_screen() {
        let work = area(0, 0, 1920, 1032);
        let r = |now, h| resize(now, work, (380, h));
        assert_eq!(r(area(300, 200, 380, 400), 500), area(300, 100, 380, 500));
        assert_eq!(r(area(300, 200, 380, 400), 300), area(300, 300, 380, 300));
        assert_eq!(r(area(300, 10, 380, 400), 700), area(300, 0, 380, 700));
        assert_eq!(r(area(1800, 900, 380, 400), 400), area(1540, 632, 380, 400));
        assert_eq!(r(area(0, 0, 380, 400), 2_000).height, 1032);
    }

    #[test]
    fn a_tall_panel_is_cut_to_the_screen() {
        let work = area(0, 0, 1366, 728);
        let p = panel(area(1200, 735, 24, 24), work, (380, 1500), GAP);
        assert!(inside(p, work), "{p:?}");
        assert_eq!(p.height, 728 - 24);
    }
}
