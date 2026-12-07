// SPDX-License-Identifier: MIT
//! The stock at any place of a program, forwards and backwards
//! (docs/cam.md "Simulation playback"): the program cut once to its end,
//! the stock kept as **keyframes** every `interval` moves within a memory
//! budget (twice as far apart, every other one dropped, when it is full);
//! a seek takes the nearest keyframe at or before the place and cuts
//! forward from it, or cuts on from where the last seek ended. The move
//! in flight is cut to a share of its length on a copy.
//!
//! The moves are cut exactly as [`crate::stock::simulate`] cuts them (the
//! same start of each operation, the same [`HeightMap::cut_move`]), so a
//! seek gives the stock a straight run to that place gives, to the bit.

use crate::program::Program;
use crate::stock::{Cutter, HeightMap, RAPID_TOLERANCE, RapidCut, rapid_cut_message, rapid_legs};
use crate::toolpath::{Move, arc_sweep};

pub type P3 = [f64; 3];

/// A move of the program, with where it starts.
#[derive(Clone, Debug)]
struct Step {
    operation: usize,
    move_index: usize,
    cutter: usize,
    from: P3,
    m: Move,
}

/// The heights of a keyframe, without loss: runs of equal values.
#[derive(Clone, Debug)]
struct Frame {
    /// Moves cut before it.
    done: usize,
    runs: Vec<(f64, u32)>,
}

impl Frame {
    fn of(done: usize, map: &HeightMap) -> Frame {
        let mut runs: Vec<(f64, u32)> = Vec::new();
        for &z in &map.z {
            match runs.last_mut() {
                Some((v, n)) if v.to_bits() == z.to_bits() && *n < u32::MAX => *n += 1,
                _ => runs.push((z, 1)),
            }
        }
        Frame { done, runs }
    }

    fn bytes(&self) -> usize {
        self.runs.len() * std::mem::size_of::<(f64, u32)>()
    }

    fn restore(&self, map: &mut HeightMap) {
        let mut k = 0;
        for &(v, n) in &self.runs {
            let n = n as usize;
            map.z[k..k + n].fill(v);
            k += n;
        }
    }
}

/// The first keyframes' spacing (moves) and the memory they may take.
pub const FIRST_INTERVAL: usize = 32;
pub const DEFAULT_BUDGET: usize = 256 * 1024 * 1024;

/// A program's stock at any place.
#[derive(Clone, Debug)]
pub struct Playback {
    steps: Vec<Step>,
    cutters: Vec<Cutter>,
    initial: HeightMap,
    frames: Vec<Frame>,
    interval: usize,
    budget: usize,
    /// The stock after `cursor_done` moves.
    cursor: HeightMap,
    cursor_done: usize,
    /// The program's rapids into the stock and the volume it takes off.
    pub rapid_cuts: Vec<RapidCut>,
    pub removed: f64,
    /// The stock at the end.
    pub end: HeightMap,
}

/// Why a playback was not built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

impl Playback {
    /// Cuts the program out of `stock` to its end, keeping keyframes
    /// within `budget` bytes; `progress(done, total)` after each move says
    /// whether to go on (false: stopped, nothing kept).
    pub fn build(
        program: &Program,
        stock: HeightMap,
        budget: usize,
        mut progress: impl FnMut(usize, usize) -> bool,
    ) -> Result<Playback, Stopped> {
        let mut steps = Vec::new();
        let mut cutters = Vec::new();
        let mut previous: Option<(u32, P3)> = None;
        for (oi, op) in program.operations.iter().enumerate() {
            let Some(first) = op.toolpath.moves.first() else {
                continue;
            };
            cutters.push(Cutter::of(&op.tool));
            let cutter = cutters.len() - 1;
            let first_to = first.to();
            // As `stock::simulate`: above the first point at the safe
            // height after a change, else where the last operation ended.
            let mut at = match previous {
                Some((tool, end)) if tool == op.tool.number => end,
                _ => [first_to[0], first_to[1], first_to[2].max(program.safe_z)],
            };
            for (mi, m) in op.toolpath.moves.iter().enumerate() {
                steps.push(Step {
                    operation: oi,
                    move_index: mi,
                    cutter,
                    from: at,
                    m: *m,
                });
                at = m.to();
            }
            previous = Some((op.tool.number, at));
        }
        let total = steps.len();
        let (stock_grid, stock_bottom) = (stock.grid, stock.bottom);
        let mut playback = Playback {
            steps,
            cutters,
            cursor: stock.clone(),
            initial: stock,
            frames: Vec::new(),
            interval: FIRST_INTERVAL,
            budget,
            cursor_done: 0,
            rapid_cuts: Vec::new(),
            removed: 0.0,
            end: HeightMap {
                grid: stock_grid,
                bottom: stock_bottom,
                z: Vec::new(),
            },
        };
        let mut map = playback.initial.clone();
        for done in 0..total {
            playback.cut(&mut map, done, true);
            let done = done + 1;
            if done % playback.interval == 0 && done < total {
                playback.keep(Frame::of(done, &map));
            }
            if !progress(done, total) {
                return Err(Stopped);
            }
        }
        playback.end = map;
        Ok(playback)
    }

    /// The moves of the program.
    pub fn moves(&self) -> usize {
        self.steps.len()
    }

    /// The keyframes kept and how far apart (moves).
    pub fn keyframes(&self) -> (usize, usize) {
        (self.frames.len(), self.interval)
    }

    /// The bytes the keyframes take.
    pub fn keyframe_bytes(&self) -> usize {
        self.frames.iter().map(Frame::bytes).sum()
    }

    pub fn initial(&self) -> &HeightMap {
        &self.initial
    }

    /// The operation and move index of the move `index` of the program.
    pub fn place(&self, index: usize) -> Option<(usize, usize)> {
        self.steps.get(index).map(|s| (s.operation, s.move_index))
    }

    /// The index in the program of an operation's move.
    pub fn index_of(&self, operation: usize, move_index: usize) -> Option<usize> {
        self.steps
            .iter()
            .position(|s| s.operation == operation && s.move_index == move_index)
    }

    fn keep(&mut self, frame: Frame) {
        self.frames.push(frame);
        while self.keyframe_bytes() > self.budget && self.interval < usize::MAX / 2 {
            self.interval *= 2;
            let interval = self.interval;
            self.frames.retain(|f| f.done % interval == 0);
        }
    }

    /// Cuts the move `index` into `map`; while building, its rapid cuts and
    /// volume are counted.
    fn cut(&mut self, map: &mut HeightMap, index: usize, count: bool) {
        let step = &self.steps[index];
        let removals = map.cut_move(&self.cutters[step.cutter], step.from, &step.m);
        if !count {
            return;
        }
        let rapid = matches!(step.m, Move::Rapid { .. });
        let to = step.m.to();
        let legs = if rapid {
            rapid_legs(step.from, to)
        } else {
            vec![(step.from, to)]
        };
        let (operation, move_index) = (step.operation, step.move_index);
        for (leg, removal) in removals.iter().enumerate() {
            self.removed += removal.volume;
            if rapid && removal.cut(RAPID_TOLERANCE) {
                let (a, b) = legs.get(leg).copied().unwrap_or((step.from, to));
                let s = removal.first.unwrap_or(0.0);
                self.rapid_cuts.push(RapidCut {
                    message: String::new(),
                    operation,
                    move_index,
                    leg,
                    depth: removal.depth,
                    at: std::array::from_fn(|k| a[k] + (b[k] - a[k]) * s),
                });
            }
        }
    }

    /// Names the rapid cuts' operations (`names` by operation index).
    pub fn name_rapid_cuts(&mut self, names: &[String]) {
        for cut in &mut self.rapid_cuts {
            cut.message = rapid_cut_message(names.get(cut.operation).map_or("", String::as_str));
        }
    }

    /// The stock after `done` moves (all, when more).
    pub fn seek(&mut self, done: usize) -> &HeightMap {
        let done = done.min(self.steps.len());
        if done < self.cursor_done || done - self.cursor_done > self.interval {
            // The nearest start at or before the place: a keyframe, the
            // stock before the cut, or the cursor when it is nearer.
            let frame = self.frames.iter().rev().find(|f| f.done <= done);
            let best = frame.map_or(0, |f| f.done);
            if !(self.cursor_done <= done && self.cursor_done >= best) {
                match frame {
                    Some(f) => f.restore(&mut self.cursor),
                    None => self.cursor.z.copy_from_slice(&self.initial.z),
                }
                self.cursor_done = best;
            }
        }
        // Cut outside `self`: `cut` reads the steps.
        let empty = HeightMap {
            grid: self.initial.grid,
            bottom: self.initial.bottom,
            z: Vec::new(),
        };
        let mut cursor = std::mem::replace(&mut self.cursor, empty);
        while self.cursor_done < done {
            self.cut(&mut cursor, self.cursor_done, false);
            self.cursor_done += 1;
        }
        self.cursor = cursor;
        &self.cursor
    }

    /// The stock with `done` moves cut and the next one cut over
    /// `fraction` of its way (0 to 1), and where the tool's tip is then.
    pub fn seek_partial(&mut self, done: usize, fraction: f64) -> (HeightMap, P3) {
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut map = self.seek(done).clone();
        let Some(step) = self.steps.get(done) else {
            let tip = self.steps.last().map_or([0.0; 3], |s| s.m.to());
            return (map, tip);
        };
        let part = partial_move(step.from, &step.m, fraction);
        let tip = part.as_ref().map_or(step.from, Move::to);
        if let Some(part) = part {
            map.cut_move(&self.cutters[step.cutter], step.from, &part);
        }
        (map, tip)
    }

    /// Where the tip is `fraction` of the way through the move `index`.
    pub fn tip(&self, index: usize, fraction: f64) -> Option<P3> {
        let step = self.steps.get(index)?;
        Some(
            partial_move(step.from, &step.m, fraction.clamp(0.0, 1.0))
                .map_or(step.from, |m| m.to()),
        )
    }
}

/// The first `fraction` of the move from `from` (none for nothing of
/// it): a line or an arc to the point that far along it, a rapid along
/// its legs as the posts write them.
pub fn partial_move(from: P3, m: &Move, fraction: f64) -> Option<Move> {
    if fraction <= 0.0 {
        return None;
    }
    if fraction >= 1.0 {
        return Some(*m);
    }
    let lerp = |a: P3, b: P3, s: f64| -> P3 { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * s) };
    Some(match *m {
        Move::Line { to, feed } => Move::Line {
            to: lerp(from, to, fraction),
            feed,
        },
        Move::Rapid { to } => {
            let legs = rapid_legs(from, to);
            let lengths: Vec<f64> = legs
                .iter()
                .map(|(a, b)| crate::toolpath::dist3(*a, *b))
                .collect();
            let total: f64 = lengths.iter().sum();
            if total <= 0.0 {
                return Some(*m);
            }
            let mut want = total * fraction;
            let mut point = to;
            for ((a, b), len) in legs.iter().zip(&lengths) {
                if want <= *len {
                    point = lerp(*a, *b, if *len > 0.0 { want / len } else { 1.0 });
                    break;
                }
                want -= len;
            }
            Move::Rapid { to: point }
        }
        Move::Arc {
            to,
            center,
            ccw,
            feed,
        } => {
            let sweep = arc_sweep([from[0], from[1]], [to[0], to[1]], center, ccw);
            let a0 = (from[1] - center[1]).atan2(from[0] - center[0]);
            let r = (from[0] - center[0]).hypot(from[1] - center[1]);
            let a = a0 + sweep * fraction;
            Move::Arc {
                to: [
                    center[0] + r * a.cos(),
                    center[1] + r * a.sin(),
                    from[2] + (to[2] - from[2]) * fraction,
                ],
                center,
                ccw,
                feed,
            }
        }
    })
}

#[cfg(test)]
#[path = "playback_tests.rs"]
mod tests;
