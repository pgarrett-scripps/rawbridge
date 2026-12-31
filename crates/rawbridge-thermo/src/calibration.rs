//! Which scan's m/z calibration msconvert uses for a profile.
//!
//! Every scan event holds its scan's calibration coefficients, which differ a little from scan to
//! scan. msconvert keeps one copy of scan events it takes for equal, and equal allows coefficients to
//! differ by less than 0.01: such a scan gets the m/z of an earlier scan's coefficients, off by up to
//! about 2e-4 ppm on an Orbitrap and 2e-3 ppm on an LTQ FT. The scan's own coefficients are the correct ones.
//!
//! The rule was found by comparing outputs of msconvert 3.0.26121 (`--64`), bit for bit. Closeness
//! within a tolerance is not transitive, so which earlier scan is found depends on how msconvert
//! searches: neither the first nor the most recent match explains all scans, a sorted array does not
//! either, and a red-black tree that splits full nodes on the way down, searching and inserting in
//! one pass, does. Evidence: `docs/differences/reader-thermo.md` in the rawbridge repository.

use std::cmp::Ordering;

use crate::scan_event::ScanEvent;

/// Coefficients closer than this are equal to msconvert.
const TOLERANCE: f64 = 0.01;

/// For each scan event, in scan order, the position of the event whose
/// [`coefficients`](ScanEvent::coefficients) msconvert uses for its profile: its own, or an earlier
/// one's.
pub fn msconvert_calibration_events(events: &[ScanEvent]) -> Vec<u32> {
    let mut tree = Tree::default();
    (0..events.len() as u32)
        .map(|new| {
            tree.find_or_insert(new, |known| {
                compare(&events[new as usize], &events[known as usize])
            })
        })
        .collect()
}

fn compare(a: &ScanEvent, b: &ScanEvent) -> Ordering {
    (a.preamble.bytes.cmp(&b.preamble.bytes))
        .then_with(|| {
            list(&a.reactions, &b.reactions, |x, y| {
                number(x.precursor_mz, y.precursor_mz, 0.0)
                    .then_with(|| number(x.energy, y.energy, 0.0))
                    .then_with(|| number(x.unknown_double, y.unknown_double, 0.0))
                    .then(x.unknown_long1.cmp(&y.unknown_long1))
                    .then(x.unknown_long2.cmp(&y.unknown_long2))
            })
        })
        .then_with(|| {
            list(&a.fraction_collectors, &b.fraction_collectors, |x, y| {
                number(x.low_mz, y.low_mz, 0.0).then_with(|| number(x.high_mz, y.high_mz, 0.0))
            })
        })
        .then_with(|| {
            list(
                &a.source_fragmentations,
                &b.source_fragmentations,
                |x, y| number(*x, *y, 0.0),
            )
        })
        .then_with(|| {
            list(&a.coefficients, &b.coefficients, |x, y| {
                number(*x, *y, TOLERANCE)
            })
        })
}

fn list<T>(a: &[T], b: &[T], compare: impl Fn(&T, &T) -> Ordering) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| {
        (a.iter().zip(b))
            .map(|(x, y)| compare(x, y))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    })
}

/// A NaN equals nothing, itself included: the dependent scans of PRIDE PXD000129, whose first
/// coefficient is NaN, keep their own calibration.
fn number(a: f64, b: f64, tolerance: f64) -> Ordering {
    if a == b || (a - b).abs() < tolerance {
        Ordering::Equal
    } else if a < b {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

const NONE: u32 = u32::MAX;

struct Node {
    event: u32,
    /// Left, right.
    child: [u32; 2],
    red: bool,
}

/// A red-black tree with top-down insertion (Guibas and Sedgewick, 1978).
struct Tree {
    nodes: Vec<Node>,
    root: u32,
}

impl Default for Tree {
    fn default() -> Self {
        Tree {
            nodes: Vec::new(),
            root: NONE,
        }
    }
}

impl Tree {
    /// The first event on the way down that `compare` calls equal, or `event`, inserted.
    fn find_or_insert(&mut self, event: u32, compare: impl Fn(u32) -> Ordering) -> u32 {
        let (mut parent, mut grand, mut great) = (NONE, NONE, NONE);
        let (mut at, mut side) = (self.root, 0);
        while at != NONE {
            let order = compare(self.node(at).event);
            if order.is_eq() {
                self.blacken_root();
                return self.node(at).event;
            }
            let [left, right] = self.node(at).child;
            if self.is_red(left) && self.is_red(right) {
                self.node_mut(at).red = true;
                self.node_mut(left).red = false;
                self.node_mut(right).red = false;
                if self.is_red(parent) {
                    parent = self.balance(at, parent, grand, great);
                }
            }
            (great, grand, parent) = (grand, parent, at);
            side = usize::from(order.is_gt());
            at = self.node(at).child[side];
        }
        let new = self.nodes.len() as u32;
        self.nodes.push(Node {
            event,
            child: [NONE; 2],
            red: true,
        });
        if parent == NONE {
            self.root = new;
        } else {
            self.node_mut(parent).child[side] = new;
            if self.is_red(parent) {
                self.balance(new, parent, grand, great);
            }
        }
        self.blacken_root();
        event
    }

    /// Rotates the red `at` below its red `parent`; returns the parent `at` has for the rest of the
    /// way down.
    fn balance(&mut self, at: u32, parent: u32, grand: u32, great: u32) -> u32 {
        let parent_side = self.side(grand, parent);
        let side = self.side(parent, at);
        let (top, parent) = if parent_side == side {
            (self.rotate(grand, 1 - side), parent)
        } else {
            let inner = self.rotate(parent, 1 - side);
            self.node_mut(grand).child[parent_side] = inner;
            (self.rotate(grand, 1 - parent_side), great)
        };
        self.node_mut(grand).red = true;
        self.node_mut(top).red = false;
        if great == NONE {
            self.root = top;
        } else {
            let side = self.side(great, grand);
            self.node_mut(great).child[side] = top;
        }
        parent
    }

    /// Moves node `at` down to `side`; returns the child that took its place.
    fn rotate(&mut self, at: u32, side: usize) -> u32 {
        let up = self.node(at).child[1 - side];
        self.node_mut(at).child[1 - side] = self.node(up).child[side];
        self.node_mut(up).child[side] = at;
        up
    }

    fn side(&self, parent: u32, child: u32) -> usize {
        usize::from(self.node(parent).child[1] == child)
    }

    fn is_red(&self, at: u32) -> bool {
        at != NONE && self.node(at).red
    }

    fn blacken_root(&mut self) {
        let root = self.root;
        self.node_mut(root).red = false;
    }

    fn node(&self, at: u32) -> &Node {
        &self.nodes[at as usize]
    }

    fn node_mut(&mut self, at: u32) -> &mut Node {
        &mut self.nodes[at as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan_event::{Reaction, ScanEventPreamble};

    fn events(coefficients: &[[f64; 3]]) -> Vec<ScanEvent> {
        coefficients
            .iter()
            .map(|&[first, b, c]| ScanEvent {
                coefficients: vec![first, 0.0, 0.0, b, c],
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn coefficients_within_a_hundredth_are_an_earlier_scans() {
        let b = 67_829_470.0;
        let found = msconvert_calibration_events(&events(&[
            [0.0, b, 5.0],
            [0.0, b + 0.0099, 5.0],
            [0.0, b + 0.0101, 5.0],
            [0.0, b, 5.02],
            [0.0, b - 0.005, 5.009],
        ]));
        assert_eq!(found, [0, 0, 2, 3, 0]);
    }

    /// 24 scans of PRIDE PXD065497 20230214_SL_295.raw (preamble, precursor m/z, B, C) for which the
    /// order of the search decides. In the whole file, searching first and inserting afterwards gives
    /// the calibration of scan 17 to the last one and msconvert's m/z to 23,255 of 23,260 scans; this
    /// search gives it that of scan 21, and msconvert's m/z to every scan.
    #[test]
    fn close_coefficients_are_found_in_msconverts_order() {
        #[rustfmt::skip]
        let scans = [
            (1, 1_025.0, 211_774_036.261_609_6, 19_748_207.405_377_74),
            (2, 670.676_147_460_937_5, 211_774_252.300_518_3, 19_748_247.681_788_07),
            (2, 662.716_064_453_125, 211_774_252.511_671_5, 19_748_247.729_220_7),
            (1, 1_025.0, 211_774_036.388_423_2, 19_748_207.417_203_26),
            (1, 1_025.0, 211_774_036.456_265_2, 19_748_207.433_932_96),
            (1, 1_025.0, 211_774_036.420_950_8, 19_748_207.430_639_85),
            (1, 1_025.0, 211_774_049.515_634_4, 19_748_209.868_928_05),
            (1, 1_025.0, 211_774_036.273_025, 19_748_207.402_974_45),
            (2, 516.645_874_023_437_5, 211_774_242.216_427_1, 19_748_245.798_194_58),
            (1, 1_025.0, 211_774_034.843_259_6, 19_748_207.124_000_07),
            (1, 1_025.0, 211_774_026.504_136_7, 19_748_205.573_050_44),
            (1, 1_025.0, 211_774_036.326_268_6, 19_748_207.414_875_05),
            (1, 1_025.0, 211_774_030.103_333_9, 19_748_206.245_055_19),
            (1, 1_025.0, 211_774_036.446_078_8, 19_748_207.426_047_5),
            (1, 1_025.0, 211_774_036.284_250_6, 19_748_207.393_617_89),
            (1, 1_025.0, 211_774_032.547_498_7, 19_748_206.698_382_63),
            (1, 1_025.0, 211_774_036.407_609_3, 19_748_207.422_460_18),
            (1, 1_025.0, 211_774_036.337_520_6, 19_748_207.402_053_18),
            (1, 1_025.0, 211_774_036.343_055_4, 19_748_207.412_972_66),
            (1, 1_025.0, 211_774_036.440_158_8, 19_748_207.428_963_24),
            (1, 1_025.0, 211_774_036.301_492_2, 19_748_207.402_161_26),
            (1, 1_025.0, 211_774_036.326_609_4, 19_748_207.401_035_69),
            (1, 1_025.0, 211_774_036.306_416_7, 19_748_207.413_023_83),
            (1, 1_025.0, 211_774_036.328_6, 19_748_207.404_689_11),
        ];
        let events: Vec<ScanEvent> = scans
            .iter()
            .map(|&(order, precursor_mz, b, c)| ScanEvent {
                preamble: ScanEventPreamble {
                    bytes: [order].as_slice().into(),
                },
                reactions: vec![Reaction {
                    precursor_mz,
                    ..Default::default()
                }],
                coefficients: vec![0.0, 0.0, 0.0, b, c],
                ..Default::default()
            })
            .collect();
        let found = msconvert_calibration_events(&events);
        let mut expected: Vec<u32> = (0..24).collect();
        (expected[19], expected[23]) = (13, 21);
        assert_eq!(found, expected);
    }

    #[test]
    fn a_nan_coefficient_keeps_the_scans_own() {
        let scans = [[f64::NAN, 1.0, 2.0]; 3];
        assert_eq!(msconvert_calibration_events(&events(&scans)), [0, 1, 2]);
    }

    #[test]
    fn other_reactions_and_mass_ranges_keep_the_scans_own() {
        let mut scans = events(&[[0.0, 1.0, 2.0]; 4]);
        scans[1].reactions = vec![Default::default()];
        scans[2].source_fragmentations = vec![10.0];
        assert_eq!(msconvert_calibration_events(&scans), [0, 1, 2, 0]);
        assert!(msconvert_calibration_events(&[]).is_empty());
    }

    /// Many scans, so that every rotation happens: the tree stays sorted and balanced, and exact
    /// repeats are found.
    #[test]
    fn a_long_run_finds_every_repeat() {
        let mut x = 1u32;
        let values: Vec<[f64; 3]> = (0..4000)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                [0.0, f64::from(x >> 21), 0.0]
            })
            .collect();
        let found = msconvert_calibration_events(&events(&values));
        for (i, &at) in found.iter().enumerate() {
            let first = values.iter().position(|v| v == &values[i]).unwrap();
            assert_eq!(at as usize, first);
        }
        let mut tree = Tree::default();
        for i in 0..4096u32 {
            tree.find_or_insert(i, |known| i.cmp(&known));
        }
        let mut depth = 0;
        let mut row = vec![tree.root];
        while !row.is_empty() {
            depth += 1;
            row = (row.iter())
                .flat_map(|&n| tree.node(n).child)
                .filter(|&n| n != NONE)
                .collect();
        }
        assert!(depth <= 24, "{depth}");
    }
}
