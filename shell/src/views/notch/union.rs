//! The bar and what opens from it are one black shape: where a menu goes along
//! the bar, and what of the bar is black for it. All of it is one line, the bar
//! from its start to its end, in logical px; the views say what is on it.

use super::frame::JOINT;
use super::ZONE;

/// A part of the bar: where it starts and where it ends.
pub type Part = (f32, f32);

/// The bar is black this far past both ends of a menu: the joint and the round
/// corner of an island, so that the curve is always on a straight edge.
pub const REACH: f32 = 40.0;
const _: () = assert!(REACH >= JOINT + ZONE / 2.0);
/// What is left up to the next island, or up to the end of the bar, is filled
/// if it is no more than this: it has no room for two joints and a gap.
pub const FILL: f32 = 45.0;
/// A menu is never closer to a corner of the screen.
pub const CORNER: f32 = 32.0;

/// How long a menu may be along a bar of `room`: what doesn't fit scrolls.
pub fn cap(long: f32, room: f32) -> f32 {
    long.min((room - 2.0 * CORNER).max(0.0))
}
/// Where one of that size starts to have its middle at `at`, away from the corners.
pub fn place(at: f32, long: f32, room: f32) -> f32 {
    let long = cap(long, room);
    (at - long / 2.0).clamp(CORNER.min(room), (room - CORNER - long).max(CORNER.min(room)))
}

/// What of the bar is black for a menu: all along it and `REACH` more, and
/// what is left on each side if it is little. It is not a chain: only the island
/// next to it counts, and the gap past that one stays.
pub fn black(islands: &[Part], menu: Part, room: f32) -> Part {
    let (a, b) = (menu.0 - REACH, menu.1 + REACH);
    let near = |i: &&Part| i.0 - b <= FILL && a - i.1 <= FILL;
    // Up to the island, or into it: `merged` has the rest of it.
    let from = islands.iter().filter(near).filter(|i| i.1 < a).map(|i| i.1).fold(a, f32::min);
    let to = islands.iter().filter(near).filter(|i| i.0 > b).map(|i| i.0).fold(b, f32::max);
    (if a <= FILL { 0.0 } else { from }, if room - b <= FILL { room } else { to })
}

/// The islands with what is `black` for the menus: which of the first are in
/// each part of the last. Two islands are one only through what is black.
pub fn merged(islands: &[Part], black: &[Part]) -> Vec<(Part, Vec<usize>)> {
    let own = islands.iter().enumerate().map(|(i, p)| (*p, Some(i)));
    let mut all: Vec<_> = own.chain(black.iter().map(|p| (*p, None))).filter(|(p, _)| p.1 > p.0).collect();
    all.sort_by(|a, b| a.0 .0.total_cmp(&b.0 .0));
    let mut out: Vec<(Part, Vec<usize>)> = Vec::new();
    // Up to where the last one is black for a menu.
    let mut reach = f32::NEG_INFINITY;
    for (part, of) in all {
        match out.last_mut() {
            Some((last, had)) if part.0 < last.1 || part.0 <= last.1 && (of.is_none() || part.0 <= reach) => {
                last.1 = last.1.max(part.1);
                had.extend(of);
            }
            _ => out.push((part, of.into_iter().collect())),
        }
        if of.is_none() {
            reach = reach.max(part.1);
        }
    }
    out
}

/// `merged`, only the parts.
pub fn parts(islands: &[Part], black: &[Part]) -> Vec<Part> {
    merged(islands, black).into_iter().map(|(p, _)| p).collect()
}

/// What comes out of the notch of the top bar is that notch, grown, and hangs
/// from the edge of the screen. On a side where little is left up to the island
/// (`ends`: where the one before it ends and the one after it starts) that is
/// filled, and it hangs from the bar there. How far.
pub fn fills(ends: [Option<f32>; 2], panel: Part) -> [Option<f32>; 2] {
    let [before, after] = ends;
    [before.filter(|end| panel.0 - end <= FILL), after.filter(|start| start - panel.1 <= FILL)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the critic wrote it down (`tramos`), in logical px: what `black` and
    /// `merged` make together has to be the same.
    fn spans(islands: &[Part], menus: &[Part], room: f32) -> Vec<Part> {
        let mut r = islands.to_vec();
        for (m0, m1) in menus {
            let (a, b) = (m0 - REACH, m1 + REACH);
            let (near, far): (Vec<Part>, Vec<Part>) = r.into_iter().partition(|i| i.0 - b <= FILL && a - i.1 <= FILL);
            let (a, b) = (near.iter().map(|i| i.0).fold(a, f32::min), near.iter().map(|i| i.1).fold(b, f32::max));
            r = far;
            r.push((if a <= FILL { 0.0 } else { a }, if room - b <= FILL { room } else { b }));
            r.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        r
    }
    fn ours(islands: &[Part], menus: &[Part], room: f32) -> Vec<Part> {
        let mut all: Vec<Part> = Vec::new();
        for m in menus {
            all.push(black(&parts(islands, &all), *m, room));
        }
        parts(islands, &all)
    }

    /// Drawn px (1.25 of a logical one), as the pictures of the design have them.
    fn drawn(v: &[(f32, f32)]) -> Vec<Part> {
        v.iter().map(|(a, b)| (a / 1.25, b / 1.25)).collect()
    }

    #[test]
    fn a_menu_is_on_its_icon_and_away_from_the_corners() {
        let sh = 1280.0;
        assert_eq!(place(640.0, 300.0, sh), 490.0);
        assert_eq!((place(20.0, 300.0, sh), place(1260.0, 300.0, sh)), (32.0, 948.0));
        // Taller than its side: as long as it may be, and its list scrolls.
        assert_eq!((place(700.0, 1360.0, sh), cap(1360.0, sh), cap(300.0, sh)), (32.0, 1216.0, 300.0));
        // A screen with room for nothing is no reason to stop.
        assert_eq!((place(10.0, 300.0, 40.0), cap(300.0, 40.0)), (32.0, 0.0));
    }

    /// The cases of the critic: few icons (the island below starts at 1246 of
    /// 1600), many, one in the corner, a full bar, and two at once.
    #[test]
    fn it_fills_what_the_critic_says() {
        let room = 1600.0 / 1.25;
        let few = drawn(&[(0.0, 300.0), (640.0, 960.0), (1246.0, 1600.0)]);
        let many = drawn(&[(0.0, 560.0), (660.0, 940.0), (1040.0, 1600.0)]);
        let full = drawn(&[(0.0, 700.0), (745.0, 855.0), (900.0, 1600.0)]);
        let cases: [(&[Part], &[(f32, f32)]); 9] = [
            (&few, &[(352.0, 1248.0)]),
            (&few, &[(1280.0, 1560.0)]),
            (&many, &[(352.0, 1248.0)]),
            (&many, &[(1100.0, 1420.0)]),
            (&many, &[(40.0, 620.0)]),
            (&full, &[(1250.0, 1560.0)]),
            (&full, &[(240.0, 700.0)]),
            (&many, &[(1100.0, 1420.0), (40.0, 508.0)]),
            (&few, &[(1200.0, 1300.0), (340.0, 700.0)]),
        ];
        for (islands, menus) in cases {
            let menus = drawn(menus);
            assert_eq!(ours(islands, &menus, room), spans(islands, &menus, room), "{islands:?} {menus:?}");
        }
        // The dashboard is over all of the bar with few icons and with many.
        assert_eq!(ours(&few, &drawn(&[(352.0, 1248.0)]), room), [(0.0, room)]);
        assert_eq!(ours(&many, &drawn(&[(352.0, 1248.0)]), room), [(0.0, room)]);
        // A short one only makes its own island longer, up to where it ends.
        let battery = ours(&few, &drawn(&[(1230.0, 1560.0)]), room);
        assert_eq!(battery, [few[0], few[1], (1180.0 / 1.25, room)]);
        // A full bar: the gap beside the workspaces, far from the battery's
        // menu, stays open.
        assert_eq!(ours(&full, &drawn(&[(1250.0, 1560.0)]), room), full);
    }

    /// The table of the design.
    #[test]
    fn it_does_what_the_specification_says() {
        let many = [(0.0, 430.0), (554.0, 725.0), (851.0, 1280.0)];
        let few = [(0.0, 290.0), (554.0, 725.0), (997.0, 1280.0)];
        let full = [(0.0, 346.0), (382.0, 553.0), (589.0, 1000.0)];
        let top = [(0.0, 466.0), (872.0, 1176.0), (1582.0, 2048.0)];
        type Case<'a> = (&'a str, f32, &'a [Part], &'a [Part], &'a [Part]);
        let cases: [Case; 15] = [
            ("many icons", 1280.0, &many, &[(282.0, 999.0)], &[(0.0, 1280.0)]),
            ("few icons", 1280.0, &few, &[(282.0, 999.0)], &[(0.0, 1280.0)]),
            ("in the corner", 1280.0, &few, &[(709.0, 1248.0)], &[(0.0, 290.0), (554.0, 1280.0)]),
            ("presets", 1280.0, &many, &[(181.0, 555.0)], &[(0.0, 725.0), (851.0, 1280.0)]),
            ("an island ends in the 40", 1280.0, &[(0.0, 300.0), (900.0, 1280.0)], &[(330.0, 600.0)], &[(0.0, 640.0), (900.0, 1280.0)]),
            ("nothing near", 1280.0, &[(0.0, 200.0), (1100.0, 1280.0)], &[(500.0, 700.0)], &[(0.0, 200.0), (460.0, 740.0), (1100.0, 1280.0)]),
            ("near the edge", 1280.0, &[(600.0, 1280.0)], &[(80.0, 400.0)], &[(0.0, 440.0), (600.0, 1280.0)]),
            ("at 45", 1280.0, &[(0.0, 200.0), (700.0, 1280.0)], &[(300.0, 615.0)], &[(0.0, 200.0), (260.0, 1280.0)]),
            ("at 46", 1280.0, &[(0.0, 200.0), (700.0, 1280.0)], &[(300.0, 614.0)], &[(0.0, 200.0), (260.0, 654.0), (700.0, 1280.0)]),
            ("full, battery", 1000.0, &full, &[(720.0, 968.0)], &full),
            ("full, presets", 1000.0, &full, &[(99.0, 473.0)], &[(0.0, 553.0), (589.0, 1000.0)]),
            ("full, both", 1000.0, &full, &[(99.0, 473.0), (720.0, 968.0)], &[(0.0, 553.0), (589.0, 1000.0)]),
            ("full, both, the other first", 1000.0, &full, &[(720.0, 968.0), (99.0, 473.0)], &[(0.0, 553.0), (589.0, 1000.0)]),
            ("top, presets", 2048.0, &top, &[(238.0, 569.0)], &[(0.0, 609.0), (872.0, 1176.0), (1582.0, 2048.0)]),
            ("top, power", 2048.0, &top, &[(1539.0, 2016.0)], &[(0.0, 466.0), (872.0, 1176.0), (1499.0, 2048.0)]),
        ];
        for (name, room, islands, menus, out) in cases {
            assert_eq!(ours(islands, menus, room), out, "{name}");
            assert_eq!(spans(islands, menus, room), out, "{name}, as it is written there");
        }
    }

    /// Whatever there is: the curve of each end is on a straight edge, and
    /// what is left open has room for two joints. What is far does not change.
    #[test]
    fn every_curve_lands_on_a_straight_edge() {
        let room = 1200.0;
        for step in 0..60 {
            let at = step as f32 * 20.0 + 10.0;
            for long in [120.0, 300.0, 717.0, 1136.0] {
                for (l, n, r) in [(200.0, 90.0, 260.0), (452.0, 180.0, 460.0), (60.0, 90.0, 700.0), (510.0, 108.0, 510.0)] {
                    let middle = l + (room - l - r) / 2.0;
                    let islands = [(0.0, l), (middle - n / 2.0, middle + n / 2.0), (room - r, room)];
                    let m0 = place(at, long, room);
                    let menu = (m0, m0 + cap(long, room));
                    let all = merged(&islands, &[black(&islands, menu, room)]);
                    let (own, _) = all.iter().find(|(p, _)| p.0 <= menu.0 && p.1 >= menu.1).unwrap_or_else(|| panic!("{menu:?} is on no part of {all:?}"));
                    let case = format!("{menu:?} on {islands:?}: {all:?}");
                    assert!(own.0 == 0.0 || menu.0 - own.0 >= REACH, "{case}");
                    assert!(own.1 == room || own.1 - menu.1 >= REACH, "{case}");
                    for (p, of) in &all {
                        if p != own {
                            assert_eq!((of.len(), *p), (1, islands[of[0]]), "{case}");
                            // (One that ends with an island leaves what that one did.)
                            let (ends, gap) = if p.1 <= own.0 { (own.0 == menu.0 - REACH, own.0 - p.1) } else { (own.1 == menu.1 + REACH, p.0 - own.1) };
                            assert!(!ends || gap > FILL, "{case}");
                        }
                    }
                }
            }
        }
    }

    /// Two islands next to each other stay two: only a menu joins them.
    #[test]
    fn nothing_open_is_the_islands() {
        let islands = [(0.0, 300.0), (300.0, 480.0), (520.0, 900.0)];
        let all = merged(&islands, &[]);
        assert_eq!(all, islands.iter().enumerate().map(|(i, p)| (*p, vec![i])).collect::<Vec<_>>());
        // A bar without one side.
        assert_eq!(merged(&[(0.0, 0.0), (400.0, 500.0)], &[]), [((400.0, 500.0), vec![1])]);
        assert_eq!(merged(&islands, &[(310.0, 470.0)]).len(), 3, "inside an island");
        let one = merged(&islands, &[(250.0, 330.0)]);
        assert_eq!(one[0], ((0.0, 480.0), vec![0, 1]));
    }

    #[test]
    fn each_side_of_what_comes_out_of_the_notch_is_seen_apart() {
        let panel = (460.0, 1588.0);
        assert_eq!(fills([Some(424.0), Some(1640.0)], panel), [Some(424.0), None]);
        assert_eq!(fills([Some(410.0), Some(1633.0)], panel), [None, Some(1633.0)]);
        assert_eq!(fills([None, None], panel), [None, None]);
    }
}
