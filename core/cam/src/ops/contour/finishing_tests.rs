// SPDX-License-Identifier: MIT
//! Fusion's finishing options on a contour: Multiple Finishing Passes
//! (Number of Finishing Passes, Stepover), Finish Feedrate, Repeat
//! Finishing Pass and Finishing Overlap. Left at their defaults the
//! toolpath is the one MitCad made before them.

use super::*;
use crate::toolpath::Move;

fn op(side: Side) -> ContourOp {
    ContourOp {
        contours: vec![Contour::rectangle([0.0, 0.0], [40.0, 20.0])],
        side,
        direction: Direction::Climb,
        depths: Depths {
            top: 0.0,
            bottom: -6.0,
            step_down: 3.0,
        },
        heights: Heights {
            clearance: 10.0,
            retract: 2.0,
        },
        stock_to_leave: 0.0,
        cutting: Cutting {
            spindle_rpm: 18000.0,
            feed: 1000.0,
            plunge_feed: 300.0,
        },
        entry: Entry::Plunge,
        tabs: None,
        lead: None,
        finishing: None,
        finish_feed: None,
        repeat_finishing: false,
        finishing_overlap: 0.0,
        extension: 0.0,
        sides: Vec::new(),
        ramp: None,
        finishing_stepdowns: None,
        finish_at_final_depth: false,
        order_by_depth: false,
    }
}

fn tool() -> Tool {
    Tool::flat_end_mill(1, 6.0)
}

/// The cutting moves at `z` (lines and arcs that stay at it) with their
/// feed and the X extent of where they end.
fn cuts_at(p: &Toolpath, z: f64) -> Vec<(f64, [f64; 3])> {
    let mut at = [0.0, 0.0, 100.0];
    let mut out = Vec::new();
    for m in &p.moves {
        let to = m.to();
        let feed = match m {
            Move::Line { feed, .. } | Move::Arc { feed, .. } => Some(*feed),
            Move::Rapid { .. } => None,
        };
        if let Some(feed) = feed
            && (at[2] - z).abs() < 1e-9
            && (to[2] - z).abs() < 1e-9
        {
            out.push((feed, to));
        }
        at = to;
    }
    out
}

fn cut_length_at(p: &Toolpath, z: f64) -> f64 {
    let mut at = [0.0, 0.0, 100.0];
    let mut total = 0.0;
    for m in &p.moves {
        let to = m.to();
        if !matches!(m, Move::Rapid { .. }) && (at[2] - z).abs() < 1e-9 && (to[2] - z).abs() < 1e-9
        {
            total += crate::toolpath::move_length(at, m);
        }
        at = to;
    }
    total
}

#[test]
fn the_defaults_and_one_finishing_pass_leave_the_toolpath_as_it_was() {
    let before = contour(&op(Side::Outside), &tool()).unwrap();
    let mut one = op(Side::Outside);
    one.finishing = Some(FinishingPasses {
        passes: 1,
        stepover: 2.0,
    });
    assert_eq!(contour(&one, &tool()).unwrap(), before);
    // Kept out of the saved operation while unused.
    let saved = serde_json::to_value(op(Side::Outside)).unwrap();
    for key in [
        "finishing",
        "finish_feed",
        "repeat_finishing",
        "finishing_overlap",
    ] {
        assert!(saved.get(key).is_none(), "{key}: {saved}");
    }
}

#[test]
fn finishing_passes_step_in_to_the_wall_outermost_first() {
    let mut o = op(Side::Outside);
    o.finishing = Some(FinishingPasses {
        passes: 3,
        stepover: 2.0,
    });
    o.finish_feed = Some(400.0);
    let p = contour(&o, &tool()).unwrap();
    // The passes 7, 5 and 3 mm out from the rectangle (radius 3 + 2 + 2),
    // in that order: each pass's left-most X at the bottom.
    let bottom = cuts_at(&p, -6.0);
    let mut lefts: Vec<f64> = Vec::new();
    let mut feeds: Vec<f64> = Vec::new();
    let mut current = f64::INFINITY;
    let mut last_feed = 0.0;
    for (feed, to) in &bottom {
        if *feed != last_feed && last_feed != 0.0 {
            lefts.push(current);
            feeds.push(last_feed);
            current = f64::INFINITY;
        }
        current = current.min(to[0]);
        last_feed = *feed;
    }
    lefts.push(current);
    feeds.push(last_feed);
    // Two passes at the cutting feed, then the wall at the finish feed.
    assert_eq!(feeds, vec![1000.0, 400.0], "{bottom:?}");
    let (min, _) = p.bounds().unwrap();
    assert!((min[0] + 7.0).abs() < 1e-6, "{min:?}");
    assert!((lefts[1] + 3.0).abs() < 1e-6, "{lefts:?}");
    // Every pass goes down through all depths before the next one: the
    // tool goes up to the clearance between passes.
    let ups = p
        .moves
        .iter()
        .filter(|m| matches!(m, Move::Rapid { to } if to[2] == 10.0))
        .count();
    assert!(ups >= 3, "{ups}");
}

#[test]
fn inside_the_passes_start_in_the_middle_and_one_without_room_is_left_out() {
    let mut o = op(Side::Inside);
    o.finishing = Some(FinishingPasses {
        passes: 3,
        stepover: 2.0,
    });
    let p = contour(&o, &tool()).unwrap();
    let (min, max) = p.bounds().unwrap();
    // The wall pass 3 mm inside.
    assert!((min[0] - 3.0).abs() < 1e-6 && (max[0] - 37.0).abs() < 1e-6);
    // A 10 mm hole: the 6 mm tool's centre has 2 mm; passes 4 and 6 mm
    // further in do not fit and are left out, the wall pass is cut.
    let mut small = op(Side::Inside);
    small.contours = vec![Contour::rectangle([0.0, 0.0], [10.0, 10.0])];
    small.finishing = o.finishing;
    assert!(contour(&small, &tool()).is_ok());
}

#[test]
fn the_repeat_goes_round_the_wall_twice_and_the_overlap_runs_on_past_the_start() {
    let plain = contour(&op(Side::Outside), &tool()).unwrap();
    let one_lap = cut_length_at(&plain, -6.0);
    let mut o = op(Side::Outside);
    o.repeat_finishing = true;
    let p = contour(&o, &tool()).unwrap();
    assert!(
        (cut_length_at(&p, -6.0) - 2.0 * one_lap).abs() < 1e-6,
        "{} {}",
        cut_length_at(&p, -6.0),
        one_lap
    );
    let mut o = op(Side::Outside);
    o.finishing_overlap = 5.0;
    let p = contour(&o, &tool()).unwrap();
    assert!((cut_length_at(&p, -6.0) - (one_lap + 5.0)).abs() < 1e-6);
    // It ends off its start: up to the retract height and back over the
    // start before the next depth, never across the corner at depth.
    let back = p
        .moves
        .iter()
        .filter(|m| matches!(m, Move::Rapid { to } if to[2] == 2.0))
        .count();
    assert!(back >= 1, "{:?}", p.moves);
}

#[test]
fn the_overlap_stops_short_of_the_first_tab() {
    let mut o = op(Side::Outside);
    o.tabs = Some(Tabs {
        layout: TabLayout::Count { count: 4 },
        width: 4.0,
        height: 2.0,
    });
    o.finishing_overlap = 1000.0;
    let p = contour(&o, &tool()).unwrap();
    // Below the tabs' top the tool never cuts across a tab: every cut at
    // the bottom stays clear of the tab spans of the plain loop.
    let plain = Path::of(&contour_loops(&o, &tool()).unwrap()[0]);
    let spans = tab_spans(&plain, o.tabs.as_ref().unwrap(), 6.0).unwrap();
    let total = plain.length();
    let first = spans[0].0;
    // The cut at the bottom is the loop's length less the tabs, plus at
    // most the run up to the first tab.
    let tabbed: f64 = spans.iter().map(|(a, e)| e - a).sum();
    let bottom = cut_length_at(&p, -6.0);
    assert!(
        bottom <= total - tabbed + first + 1e-6,
        "{bottom} {total} {tabbed} {first}"
    );
}

#[test]
fn bad_values_and_combinations_are_refused_in_words() {
    let refused = |o: &ContourOp| contour(o, &tool()).unwrap_err().to_string();
    let mut o = op(Side::Outside);
    o.finish_feed = Some(0.0);
    assert!(refused(&o).contains("finish feedrate"));
    let mut o = op(Side::Outside);
    o.finishing_overlap = -1.0;
    assert!(refused(&o).contains("finishing overlap"));
    let mut o = op(Side::Outside);
    o.finishing = Some(FinishingPasses {
        passes: 2,
        stepover: 0.0,
    });
    assert!(refused(&o).contains("stepover"));
    o.finishing = Some(FinishingPasses {
        passes: 2,
        stepover: 1.0,
    });
    o.tabs = Some(Tabs {
        layout: TabLayout::Count { count: 2 },
        width: 4.0,
        height: 2.0,
    });
    assert!(refused(&o).contains("Holding tabs and multiple finishing passes"));
    let mut on = op(Side::On);
    on.finishing = o.finishing;
    assert!(refused(&on).contains("choose Outside or Inside"));
}

#[test]
fn with_the_ramp_down_the_contour_each_pass_ramps_and_the_last_repeats_at_the_bottom() {
    let ramp = ContourRamp {
        angle: 2.0,
        max_stepdown: None,
        feed: None,
    };
    let mut plain = op(Side::Outside);
    plain.ramp = Some(ramp);
    let plain = contour(&plain, &tool()).unwrap();
    let one_lap = cut_length_at(&plain, -6.0);
    let mut o = op(Side::Outside);
    o.ramp = Some(ramp);
    o.finishing = Some(FinishingPasses {
        passes: 2,
        stepover: 1.0,
    });
    o.repeat_finishing = true;
    o.finish_feed = Some(400.0);
    let p = contour(&o, &tool()).unwrap();
    // At the bottom: the first pass once round (1 mm out, its corner arcs
    // 2π longer), the last twice round at the finish feed.
    let bottom = cuts_at(&p, -6.0);
    assert!(bottom.iter().any(|c| c.0 == 1000.0), "{bottom:?}");
    assert!(bottom.iter().any(|c| c.0 == 400.0), "{bottom:?}");
    assert!(
        (cut_length_at(&p, -6.0) - (3.0 * one_lap + std::f64::consts::TAU)).abs() < 1e-6,
        "{} {}",
        cut_length_at(&p, -6.0),
        one_lap
    );
    // Each pass goes down from the top: two plunges to the top.
    let plunges = p
        .moves
        .iter()
        .filter(|m| matches!(m, Move::Line { to, feed } if to[2] == 0.0 && *feed == 300.0))
        .count();
    assert_eq!(plunges, 2, "{:?}", p.moves);
}

#[test]
fn an_open_outline_on_the_line_is_still_cut_back_and_forth() {
    let mut o = op(Side::On);
    o.contours = vec![Contour::open(vec![
        crate::geom::Vertex::line(0.0, 0.0),
        crate::geom::Vertex::line(40.0, 0.0),
    ])];
    let p = contour(&o, &tool()).unwrap();
    // Down, along, down, back: no rapid between its two depths.
    let first_cut = p
        .moves
        .iter()
        .position(|m| !matches!(m, Move::Rapid { .. }))
        .unwrap();
    let last_cut = p
        .moves
        .iter()
        .rposition(|m| !matches!(m, Move::Rapid { .. }))
        .unwrap();
    assert!(
        p.moves[first_cut..=last_cut]
            .iter()
            .all(|m| !matches!(m, Move::Rapid { .. })),
        "{:?}",
        p.moves
    );
}

#[test]
fn the_ramp_feedrate_runs_the_turns_going_down_and_the_bottom_lap_cuts_at_the_feed() {
    let mut o = op(Side::Outside);
    o.ramp = Some(ContourRamp {
        angle: 2.0,
        max_stepdown: None,
        feed: Some(250.0),
    });
    let p = contour(&o, &tool()).unwrap();
    let mut at = [0.0, 0.0, 100.0];
    let (mut down, mut flat) = (0, 0);
    for m in &p.moves {
        let to = m.to();
        let feed = match m {
            Move::Line { feed, .. } | Move::Arc { feed, .. } => *feed,
            Move::Rapid { .. } => {
                at = to;
                continue;
            }
        };
        if to[2] < at[2] - 1e-9 && at[2] <= 0.0 {
            assert_eq!(feed, 250.0, "{m:?}");
            down += 1;
        } else if (to[2] + 6.0).abs() < 1e-9 && (at[2] + 6.0).abs() < 1e-9 {
            assert_eq!(feed, 1000.0, "{m:?}");
            flat += 1;
        }
        at = to;
    }
    assert!(down > 0 && flat > 0, "{down} {flat}");
}

/// The depths the left side of the rectangle is cut at, in cutting order,
/// with how far out (X) each: (x, z) where the tool runs down its side.
fn left_side_order(p: &Toolpath) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut at = [0.0, 0.0, 100.0];
    for m in &p.moves {
        let to = m.to();
        if !matches!(m, Move::Rapid { .. })
            && (at[2] - to[2]).abs() < 1e-9
            && (at[0] - to[0]).abs() < 1e-9
            && to[0] < 0.0
            && out.last() != Some(&(to[0], to[2]))
        {
            out.push((to[0], to[2]));
        }
        at = to;
    }
    out
}

fn cut_depths(p: &Toolpath) -> Vec<f64> {
    let mut zs: Vec<f64> = left_side_order(p).iter().map(|c| c.1).collect();
    zs.sort_by(|a, b| b.total_cmp(a));
    zs.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    zs
}

#[test]
fn finishing_stepdowns_cut_the_last_depths_finer_and_the_rest_evenly() {
    let mut o = op(Side::Outside);
    o.finishing_stepdowns = Some(FinishingStepdowns {
        count: 2,
        stepdown: 0.5,
    });
    let p = contour(&o, &tool()).unwrap();
    // 6 deep at a 3 mm step down: 5 mm in two even steps, then 0.5 twice.
    let zs = cut_depths(&p);
    let want = [-2.5, -5.0, -5.5, -6.0];
    assert_eq!(zs.len(), want.len(), "{zs:?}");
    for (z, w) in zs.iter().zip(want) {
        assert!((z - w).abs() < 1e-9, "{zs:?}");
    }
    // As deep as the cut: all of it at the finishing stepdown.
    o.finishing_stepdowns = Some(FinishingStepdowns {
        count: 4,
        stepdown: 1.5,
    });
    let zs = cut_depths(&contour(&o, &tool()).unwrap());
    assert_eq!(zs.len(), 4, "{zs:?}");
    // None, or none of them: as before.
    o.finishing_stepdowns = Some(FinishingStepdowns {
        count: 0,
        stepdown: 0.5,
    });
    assert_eq!(
        contour(&o, &tool()).unwrap(),
        contour(&op(Side::Outside), &tool()).unwrap()
    );
}

#[test]
fn finish_only_at_final_depth_cuts_the_wall_once_at_the_bottom() {
    let mut o = op(Side::Outside);
    o.finishing = Some(FinishingPasses {
        passes: 2,
        stepover: 1.0,
    });
    o.finish_at_final_depth = true;
    let p = contour(&o, &tool()).unwrap();
    // The pass 1 mm out at both depths, then the wall (X -3) once, at the
    // bottom.
    let order = left_side_order(&p);
    assert_eq!(
        order,
        vec![(-4.0, -3.0), (-4.0, -6.0), (-3.0, -6.0)],
        "{order:?}"
    );
    // One pass only: nothing would cut the depths above.
    let mut o = op(Side::Outside);
    o.finish_at_final_depth = true;
    let e = contour(&o, &tool()).unwrap_err();
    assert!(e.to_string().contains("multiple finishing passes"), "{e}");
}

#[test]
fn order_by_depth_cuts_every_pass_at_a_depth_before_going_deeper() {
    let mut o = op(Side::Outside);
    o.finishing = Some(FinishingPasses {
        passes: 2,
        stepover: 1.0,
    });
    let by_step = left_side_order(&contour(&o, &tool()).unwrap());
    assert_eq!(
        by_step,
        vec![(-4.0, -3.0), (-4.0, -6.0), (-3.0, -3.0), (-3.0, -6.0)],
        "{by_step:?}"
    );
    o.order_by_depth = true;
    let by_depth = left_side_order(&contour(&o, &tool()).unwrap());
    assert_eq!(
        by_depth,
        vec![(-4.0, -3.0), (-3.0, -3.0), (-4.0, -6.0), (-3.0, -6.0)],
        "{by_depth:?}"
    );
    // With the final pass only at the bottom: it comes last, from the top.
    o.finish_at_final_depth = true;
    let p = contour(&o, &tool()).unwrap();
    assert_eq!(
        left_side_order(&p),
        vec![(-4.0, -3.0), (-4.0, -6.0), (-3.0, -6.0)]
    );
}

#[test]
fn bad_finishing_stepdowns_are_refused_in_words() {
    for (count, stepdown, words) in [
        (2, 0.0, "finishing stepdown must be more than zero"),
        (5, 1.5, "go deeper than the cut"),
        (101, 0.01, "0 to 100 finishing stepdowns"),
    ] {
        let mut o = op(Side::Outside);
        o.finishing_stepdowns = Some(FinishingStepdowns { count, stepdown });
        let e = contour(&o, &tool()).unwrap_err();
        assert!(e.to_string().contains(words), "{e}");
    }
}

#[test]
fn the_depth_settings_are_refused_with_the_ramp_down_the_contour() {
    for set in 0..3 {
        let mut o = op(Side::Outside);
        o.ramp = Some(ContourRamp {
            angle: 2.0,
            max_stepdown: None,
            feed: None,
        });
        o.finishing = Some(FinishingPasses {
            passes: 2,
            stepover: 1.0,
        });
        match set {
            0 => {
                o.finishing_stepdowns = Some(FinishingStepdowns {
                    count: 1,
                    stepdown: 0.5,
                })
            }
            1 => o.finish_at_final_depth = true,
            _ => o.order_by_depth = true,
        }
        let e = contour(&o, &tool()).unwrap_err();
        assert!(e.to_string().contains("passes at set depths"), "{e}");
    }
}
