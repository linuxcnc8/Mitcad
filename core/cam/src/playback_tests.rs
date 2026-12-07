// SPDX-License-Identifier: MIT
//! The playback: a seek anywhere, forwards or back, gives the stock of a
//! straight run to that place; the keyframes stay within their budget;
//! the move in flight; a build that is stopped.

use super::*;
use crate::machine::Bounds;
use crate::program::{Coolant, ProgramOp, SpindleDirection};
use crate::stock::{Place, simulate};
use crate::tool::Tool;
use crate::toolpath::Toolpath;

/// Rows across a 40 x 30 box (top 0) at Z -1 with a 6 mm flat end mill,
/// a circle at -2, a rapid down into the stock at the end; then a 3 mm
/// tool's 30 rows at -3.
fn program() -> Program {
    let mut p = Program::new("Part", 10.0);
    let mut moves = vec![Move::Rapid {
        to: [-5.0, 0.0, 2.0],
    }];
    for row in 0..10 {
        let y = row as f64 * 3.0;
        let (x0, x1) = if row % 2 == 0 {
            (-5.0, 45.0)
        } else {
            (45.0, -5.0)
        };
        if row == 0 {
            moves.push(Move::Line {
                to: [x0, y, -1.0],
                feed: 300.0,
            });
        } else {
            moves.push(Move::Line {
                to: [x0, y, -1.0],
                feed: 800.0,
            });
        }
        moves.push(Move::Line {
            to: [x1, y, -1.0],
            feed: 800.0,
        });
    }
    moves.push(Move::Rapid {
        to: [30.0, 15.0, 2.0],
    });
    moves.push(Move::Line {
        to: [30.0, 15.0, -2.0],
        feed: 300.0,
    });
    moves.push(Move::Arc {
        to: [30.0, 15.0, -2.0],
        center: [20.0, 15.0],
        ccw: true,
        feed: 600.0,
    });
    moves.push(Move::Rapid {
        to: [30.0, 15.0, 2.0],
    });
    // A rapid sinking into the stock: across at 2, then down to -1.5.
    moves.push(Move::Rapid {
        to: [10.0, 10.0, -1.5],
    });
    moves.push(Move::Rapid {
        to: [10.0, 10.0, 2.0],
    });
    p.operations.push(op(1, 6.0, moves));
    let mut moves = vec![Move::Rapid {
        to: [0.0, 5.0, 2.0],
    }];
    for row in 0..30 {
        let y = 5.0 + row as f64 * 0.8;
        moves.push(Move::Line {
            to: [0.0, y, -3.0],
            feed: 200.0,
        });
        moves.push(Move::Line {
            to: [40.0, y, -3.0],
            feed: 500.0,
        });
        moves.push(Move::Rapid { to: [40.0, y, 2.0] });
        moves.push(Move::Rapid {
            to: [0.0, y + 0.8, 2.0],
        });
    }
    p.operations.push(op(2, 3.0, moves));
    p
}

fn op(tool: u32, d: f64, moves: Vec<Move>) -> ProgramOp {
    ProgramOp {
        name: format!("Op {tool}"),
        tool: Tool::flat_end_mill(tool, d),
        spindle_rpm: 10000.0,
        spindle: SpindleDirection::Cw,
        coolant: Coolant::Off,
        toolpath: Toolpath {
            moves,
            ..Default::default()
        },
    }
}

fn stock() -> HeightMap {
    HeightMap::of_box(
        &Bounds {
            min: [-2.0, -2.0, -10.0],
            max: [42.0, 32.0, 0.0],
        },
        0.25,
        100_000,
    )
}

/// The stock of a straight run with `done` moves cut.
fn straight(program: &Program, done: usize) -> HeightMap {
    if done == 0 {
        return stock();
    }
    // The place of the move `done - 1`.
    let mut k = 0;
    let mut until = None;
    'ops: for (oi, op) in program.operations.iter().enumerate() {
        for mi in 0..op.toolpath.moves.len() {
            k += 1;
            if k == done {
                until = Some(Place {
                    operation: oi,
                    move_index: mi,
                });
                break 'ops;
            }
        }
    }
    simulate(program, stock(), until, |_, _| {}).stock
}

#[test]
fn a_seek_anywhere_gives_the_straight_runs_stock() {
    let p = program();
    let mut playback = Playback::build(&p, stock(), DEFAULT_BUDGET, |_, _| true).unwrap();
    let total = playback.moves();
    assert_eq!(
        total,
        p.operations
            .iter()
            .map(|o| o.toolpath.moves.len())
            .sum::<usize>()
    );
    // Forwards, far back, near back, to the end, to the start, one by one.
    let order = [
        0,
        5,
        6,
        40,
        3,
        2,
        total,
        17,
        0,
        33,
        34,
        35,
        1,
        total - 1,
        12,
    ];
    for &done in &order {
        let want = straight(&p, done);
        let got = playback.seek(done);
        assert!(got.z == want.z, "the stock after {done} moves differs");
    }
    // The end and what the whole run cut and found.
    let whole = simulate(&p, stock(), None, |_, _| {});
    assert!(playback.end.z == whole.stock.z);
    assert!((playback.removed - whole.removed).abs() < 1e-6);
    assert_eq!(playback.rapid_cuts.len(), whole.rapid_cuts.len());
    assert!(
        !playback.rapid_cuts.is_empty(),
        "the sinking rapid cuts the stock"
    );
    playback.name_rapid_cuts(&["Op 1".into(), "Op 2".into()]);
    assert_eq!(playback.rapid_cuts[0].message, whole.rapid_cuts[0].message);
    assert_eq!(
        playback.rapid_cuts[0].move_index,
        whole.rapid_cuts[0].move_index
    );
}

#[test]
fn the_keyframes_stay_within_their_budget_and_seeks_stay_exact() {
    let p = program();
    let full = Playback::build(&p, stock(), DEFAULT_BUDGET, |_, _| true).unwrap();
    let one = full.keyframe_bytes() / full.keyframes().0.max(1);
    // Room for about two keyframes: thinned out, twice as far apart.
    let budget = one * 2 + one / 2;
    let mut small = Playback::build(&p, stock(), budget, |_, _| true).unwrap();
    assert!(small.keyframe_bytes() <= budget);
    assert!(
        small.keyframes().1 > FIRST_INTERVAL,
        "{:?}",
        small.keyframes()
    );
    for done in [small.moves(), 50, 7, 31, 32, 33, 64, 2] {
        let done = done.min(small.moves());
        assert!(
            small.seek(done).z == straight(&p, done).z,
            "after {done} moves"
        );
    }
    // No room at all: none kept, still exact.
    let mut none = Playback::build(&p, stock(), 0, |_, _| true).unwrap();
    assert_eq!(none.keyframes().0, 0);
    assert!(none.seek(40).z == straight(&p, 40).z);
    assert!(none.seek(3).z == straight(&p, 3).z);
}

#[test]
fn the_move_in_flight_is_cut_to_its_share() {
    let p = program();
    let mut playback = Playback::build(&p, stock(), DEFAULT_BUDGET, |_, _| true).unwrap();
    // Move 2: the first row, (-5, 0, -1) to (45, 0, -1).
    let (none, tip0) = playback.seek_partial(2, 0.0);
    assert!(none.z == straight(&p, 2).z);
    assert_eq!(tip0, [-5.0, 0.0, -1.0]);
    let (all, tip1) = playback.seek_partial(2, 1.0);
    assert!(all.z == straight(&p, 3).z);
    assert_eq!(tip1, [45.0, 0.0, -1.0]);
    let (half, tip) = playback.seek_partial(2, 0.5);
    assert_eq!(tip, [20.0, 0.0, -1.0]);
    // Cut to X 20 (and the tool's radius), not beyond.
    let row = |map: &HeightMap, x: f64| map.height_at(x, 0.0).unwrap();
    assert!((row(&half, 10.0) - -1.0).abs() < 1e-9);
    assert!((row(&half, 30.0) - 0.0).abs() < 1e-9);
    // Half a circle of the full turn about (20, 15) from (30, 15): at (10, 15).
    // The first rapid, 20 row moves, the rapid over, the plunge: the arc.
    let circle = 1 + 20 + 2;
    let tip = playback.tip(circle, 0.5).unwrap();
    assert!(
        (tip[0] - 10.0).abs() < 1e-9 && (tip[1] - 15.0).abs() < 1e-9,
        "{tip:?}"
    );
    // A rapid rising along its legs: up first.
    let rise = circle + 1;
    let tip = playback.tip(rise, 0.5).unwrap();
    assert!(
        (tip[0] - 30.0).abs() < 1e-9 && (tip[2] - 0.0).abs() < 1e-9,
        "{tip:?}"
    );
}

#[test]
fn a_stopped_build_keeps_nothing() {
    let p = program();
    let stopped = Playback::build(&p, stock(), DEFAULT_BUDGET, |done, _| done < 10);
    assert!(stopped.is_err());
}

#[test]
fn a_selection_from_the_stock_the_earlier_operations_leave_ends_as_the_whole_program() {
    // Simulate of Pocket 2 alone from `earlier`: Pocket 1 cut quietly
    // first, then the selection played; the end is the whole program's.
    let whole = program();
    let mut earlier = whole.clone();
    earlier.operations.truncate(1);
    let mut selection = whole.clone();
    selection.operations.remove(0);
    let mut map = stock();
    cut_program(&earlier, &mut map, |_, _| true).unwrap();
    assert_eq!(
        map.z,
        straight(&earlier, usize::MAX).z,
        "cut without keyframes = a straight run"
    );
    let played = Playback::build(&selection, map, DEFAULT_BUDGET, |_, _| true).unwrap();
    let all = Playback::build(&whole, stock(), DEFAULT_BUDGET, |_, _| true).unwrap();
    assert_eq!(played.moves(), selection.operations[0].toolpath.moves.len());
    assert!(
        played
            .end
            .z
            .iter()
            .zip(&all.end.z)
            .all(|(a, b)| a.to_bits() == b.to_bits())
    );
    // From the raw stock instead: Pocket 1's rows are not there.
    let raw = Playback::build(&selection, stock(), DEFAULT_BUDGET, |_, _| true).unwrap();
    assert!(raw.end.z.iter().zip(&all.end.z).any(|(a, b)| a != b));
    // Stopped: nothing is kept.
    let mut map = stock();
    assert!(cut_program(&whole, &mut map, |done, _| done < 3).is_err());
}

/// A ball's and a V-bit's ramps over a stock big enough to cut on threads
/// (simulation S4d): the threads' stock is a straight run's of the
/// player's cut, to the bit, at every place, with keyframes thinned out
/// and their shared tiles dropped; and Simulate's to well within a
/// micrometre, with the same volume and rapid cuts.
#[test]
fn threads_tiles_and_closed_cut_give_the_straight_stock() {
    use crate::tool::ToolShape;
    let shaped = |number: u32, d: f64, shape: ToolShape| ProgramOp {
        tool: Tool {
            shape,
            ..Tool::flat_end_mill(number, d)
        },
        ..op(number, d, Vec::new())
    };
    let mut p = Program::new("Part", 10.0);
    // Zigzag ramps down and up with a 6 mm ball, rows 0.7 mm apart.
    let mut ball = shaped(1, 6.0, ToolShape::BallEndMill);
    let mut moves = vec![Move::Rapid {
        to: [0.0, 0.0, 2.0],
    }];
    for row in 0..40 {
        let y = row as f64 * 0.7;
        for k in 0..=40 {
            let x = if row % 2 == 0 {
                k as f64
            } else {
                40.0 - k as f64
            };
            let z = -1.0 - 1.5 * ((x / 6.0).sin() * (y / 5.0).cos()).abs();
            moves.push(Move::Line {
                to: [x, y, z],
                feed: 800.0,
            });
        }
    }
    moves.push(Move::Rapid {
        to: [40.0, 27.3, 2.0],
    });
    // A rapid sinking into the stock.
    moves.push(Move::Rapid {
        to: [20.0, 10.0, -3.0],
    });
    moves.push(Move::Rapid {
        to: [20.0, 10.0, 2.0],
    });
    ball.toolpath.moves = moves;
    p.operations.push(ball);
    // V-bit letters: zigzag down to -0.8 and back up.
    let mut vbit = shaped(
        2,
        4.0,
        ToolShape::VBit {
            angle: 90.0,
            tip_diameter: 0.0,
        },
    );
    let mut moves = vec![Move::Rapid {
        to: [3.0, 3.0, 2.0],
    }];
    for k in 0..60 {
        let x = 3.0 + k as f64 * 0.55;
        let y = if k % 2 == 0 { 3.0 } else { 24.0 };
        let z = if k % 3 == 0 { -0.2 } else { -3.8 };
        moves.push(Move::Line {
            to: [x, y, z],
            feed: 400.0,
        });
    }
    vbit.toolpath.moves = moves;
    p.operations.push(vbit);

    let big = || {
        HeightMap::of_box(
            &Bounds {
                min: [-4.0, -4.0, -10.0],
                max: [44.0, 32.0, 0.0],
            },
            0.1,
            1_000_000,
        )
    };
    assert!(big().grid.nodes() >= PARALLEL_NODES);
    let full = Playback::build(&p, big(), DEFAULT_BUDGET, |_, _| true).unwrap();
    let total = full.moves();
    // A straight run of the player's cut, one thread.
    let cuts = MillCuts::of(&p);
    let straight_closed = |done: usize| {
        let mut map = big();
        for index in 0..done {
            cuts.cut(&mut map, index);
        }
        map
    };
    let end = straight_closed(total);
    assert!(
        full.end.z == end.z,
        "the threads' end differs from one thread's"
    );

    // Room for a few keyframes: thinned out, tiles shared and dropped.
    let one = full.keyframe_bytes() / full.keyframes().0.max(1);
    let mut small = Playback::build(&p, big(), one * 6, |_, _| true).unwrap();
    assert!(
        small.keyframes().1 > FIRST_INTERVAL,
        "{:?}",
        small.keyframes()
    );
    assert!(small.keyframe_bytes() <= one * 6);
    for done in [total, 3, 900, 1700, 450, 451, 64, 1000, total - 1, 0] {
        let done = done.min(total);
        assert!(
            small.seek(done).z == straight_closed(done).z,
            "after {done} moves"
        );
    }

    // Simulate's search: the same to well within a micrometre.
    let whole = simulate(&p, big(), None, |_, _| {});
    let worst = full
        .end
        .z
        .iter()
        .zip(&whole.stock.z)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    assert!(
        worst < 1e-9,
        "the player's cut differs from Simulate's by {worst} mm"
    );
    assert!(full.end.z != whole.stock.z || worst == 0.0);
    assert!((full.removed - whole.removed).abs() < 1e-6 * whole.removed.max(1.0));
    assert_eq!(full.rapid_cuts.len(), whole.rapid_cuts.len());
    assert!(
        !full.rapid_cuts.is_empty(),
        "the sinking rapid cuts the stock"
    );
    assert_eq!(
        full.rapid_cuts[0].move_index,
        whole.rapid_cuts[0].move_index
    );
}
