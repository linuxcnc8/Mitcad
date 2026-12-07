// SPDX-License-Identifier: MIT
//! The stock at any place of a program, forwards and backwards
//! (docs/cam.md "Simulation playback").
//!
//! [`Keyframes`] is the engine for any stock and any program: the program
//! cut once to its end, the stock kept as **keyframes** every `interval`
//! moves within a memory budget (twice as far apart, every other one
//! dropped, when it is full); a seek takes the nearest keyframe at or
//! before the place, or where the last seek ended when that is nearer, and
//! cuts forward. What a program is and how its moves cut its stock is a
//! [`Cuts`]: the milling programs' height map here ([`Playback`]), the
//! turned section in `turning::playback`; a mill-turn's stock is another
//! one, the engine the same.
//!
//! The milling moves are cut exactly as [`crate::stock::simulate`] cuts
//! them (the same start of each operation, the same
//! [`HeightMap::cut_move`]), so a seek gives the stock a straight run to
//! that place gives, to the bit.

use crate::program::Program;
use crate::stock::{Cutter, HeightMap, RAPID_TOLERANCE, RapidCut, rapid_cut_message, rapid_legs};
use crate::toolpath::{Move, arc_sweep};

pub type P3 = [f64; 3];

/// A program's moves and how they cut its stock, for [`Keyframes`].
pub trait Cuts {
    /// The stock as cut.
    type Stock: Clone;
    /// A keyframe: the stock kept, without loss.
    type Frame;
    /// The moves of the program, in order.
    fn moves(&self) -> usize;
    /// Cuts the move `index` into `stock`, all of it.
    fn cut(&self, stock: &mut Self::Stock, index: usize);
    /// Cuts the first `fraction` (0 to 1) of the move `index`.
    fn cut_part(&self, stock: &mut Self::Stock, index: usize, fraction: f64);
    /// Where the tool's controlled point is `fraction` of the way through
    /// the move `index` (work coordinates).
    fn tip(&self, index: usize, fraction: f64) -> P3;
    fn freeze(&self, stock: &Self::Stock) -> Self::Frame;
    fn thaw(&self, frame: &Self::Frame, stock: &mut Self::Stock);
    fn frame_bytes(frame: &Self::Frame) -> usize;
}

/// The first keyframes' spacing (moves) and the memory they may take.
pub const FIRST_INTERVAL: usize = 32;
pub const DEFAULT_BUDGET: usize = 256 * 1024 * 1024;

/// Why a playback was not built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

/// The stock of a program at any place: the engine (the module's
/// documentation).
#[derive(Clone, Debug)]
pub struct Keyframes<C: Cuts> {
    pub cuts: C,
    initial: C::Stock,
    /// (moves cut before it, the stock then)
    frames: Vec<(usize, C::Frame)>,
    interval: usize,
    budget: usize,
    /// The stock after `cursor_done` moves.
    cursor: C::Stock,
    cursor_done: usize,
    /// The stock at the end.
    pub end: C::Stock,
}

impl<C: Cuts> Keyframes<C> {
    /// Cuts the program out of `stock` to its end with `cut_counted` (which
    /// cuts the move as [`Cuts::cut`] does and notes what it finds),
    /// keeping keyframes within `budget` bytes; `progress(done, total)`
    /// after each move says whether to go on (false: stopped, nothing
    /// kept).
    pub fn build(
        cuts: C,
        stock: C::Stock,
        budget: usize,
        mut cut_counted: impl FnMut(&C, &mut C::Stock, usize),
        mut progress: impl FnMut(usize, usize) -> bool,
    ) -> Result<Self, Stopped> {
        let total = cuts.moves();
        let mut map = stock.clone();
        let mut keys = Keyframes {
            cuts,
            cursor: stock.clone(),
            end: stock.clone(),
            initial: stock,
            frames: Vec::new(),
            interval: FIRST_INTERVAL,
            budget,
            cursor_done: 0,
        };
        for index in 0..total {
            cut_counted(&keys.cuts, &mut map, index);
            let done = index + 1;
            if done % keys.interval == 0 && done < total {
                let frame = keys.cuts.freeze(&map);
                keys.keep(done, frame);
            }
            if !progress(done, total) {
                return Err(Stopped);
            }
        }
        keys.end = map;
        Ok(keys)
    }

    fn keep(&mut self, done: usize, frame: C::Frame) {
        self.frames.push((done, frame));
        while self.keyframe_bytes() > self.budget && self.interval < usize::MAX / 2 {
            self.interval *= 2;
            let interval = self.interval;
            self.frames.retain(|(d, _)| d % interval == 0);
        }
    }

    pub fn moves(&self) -> usize {
        self.cuts.moves()
    }

    /// The keyframes kept and how far apart (moves).
    pub fn keyframes(&self) -> (usize, usize) {
        (self.frames.len(), self.interval)
    }

    /// The bytes the keyframes take.
    pub fn keyframe_bytes(&self) -> usize {
        self.frames.iter().map(|(_, f)| C::frame_bytes(f)).sum()
    }

    pub fn initial(&self) -> &C::Stock {
        &self.initial
    }

    /// The stock after `done` moves (all, when more).
    pub fn seek(&mut self, done: usize) -> &C::Stock {
        let done = done.min(self.moves());
        if done < self.cursor_done || done - self.cursor_done > self.interval {
            // The nearest start at or before the place: a keyframe, the
            // stock before the cut, or the cursor when it is nearer.
            let frame = self.frames.iter().rev().find(|(d, _)| *d <= done);
            let best = frame.map_or(0, |(d, _)| *d);
            if !(self.cursor_done <= done && self.cursor_done >= best) {
                match frame {
                    Some((_, f)) => self.cuts.thaw(f, &mut self.cursor),
                    None => self.cursor = self.initial.clone(),
                }
                self.cursor_done = best;
            }
        }
        while self.cursor_done < done {
            self.cuts.cut(&mut self.cursor, self.cursor_done);
            self.cursor_done += 1;
        }
        &self.cursor
    }

    /// The stock with `done` moves cut and the next one cut over
    /// `fraction` of its way (0 to 1), and where the tool's controlled
    /// point is then (after the last move: where it ended).
    pub fn seek_partial(&mut self, done: usize, fraction: f64) -> (C::Stock, P3) {
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut stock = self.seek(done).clone();
        let total = self.moves();
        if done >= total {
            let tip = if total > 0 {
                self.cuts.tip(total - 1, 1.0)
            } else {
                [0.0; 3]
            };
            return (stock, tip);
        }
        if fraction > 0.0 {
            self.cuts.cut_part(&mut stock, done, fraction);
        }
        (stock, self.cuts.tip(done, fraction))
    }
}

// --- Milling: the height map. ---

/// A milling move of the program, with where it starts.
#[derive(Clone, Debug)]
struct Step {
    operation: usize,
    move_index: usize,
    cutter: usize,
    from: P3,
    m: Move,
}

/// A milling program's moves on the height map.
#[derive(Clone, Debug)]
pub struct MillCuts {
    steps: Vec<Step>,
    cutters: Vec<Cutter>,
}

/// The heights of a keyframe, without loss: runs of equal values.
#[derive(Clone, Debug)]
pub struct MillFrame {
    runs: Vec<(f64, u32)>,
}

impl Cuts for MillCuts {
    type Stock = HeightMap;
    type Frame = MillFrame;

    fn moves(&self) -> usize {
        self.steps.len()
    }

    fn cut(&self, stock: &mut HeightMap, index: usize) {
        let step = &self.steps[index];
        stock.cut_move(&self.cutters[step.cutter], step.from, &step.m);
    }

    fn cut_part(&self, stock: &mut HeightMap, index: usize, fraction: f64) {
        let step = &self.steps[index];
        if let Some(part) = partial_move(step.from, &step.m, fraction) {
            stock.cut_move(&self.cutters[step.cutter], step.from, &part);
        }
    }

    fn tip(&self, index: usize, fraction: f64) -> P3 {
        let step = &self.steps[index];
        partial_move(step.from, &step.m, fraction.clamp(0.0, 1.0)).map_or(step.from, |m| m.to())
    }

    fn freeze(&self, map: &HeightMap) -> MillFrame {
        let mut runs: Vec<(f64, u32)> = Vec::new();
        for &z in &map.z {
            match runs.last_mut() {
                Some((v, n)) if v.to_bits() == z.to_bits() && *n < u32::MAX => *n += 1,
                _ => runs.push((z, 1)),
            }
        }
        MillFrame { runs }
    }

    fn thaw(&self, frame: &MillFrame, map: &mut HeightMap) {
        let mut k = 0;
        for &(v, n) in &frame.runs {
            let n = n as usize;
            map.z[k..k + n].fill(v);
            k += n;
        }
    }

    fn frame_bytes(frame: &MillFrame) -> usize {
        frame.runs.len() * std::mem::size_of::<(f64, u32)>()
    }
}

impl MillCuts {
    /// The program's moves, each from where the tool is: as
    /// `stock::simulate`, an operation starts above its first point at the
    /// safe height after a tool change, else where the last one ended.
    pub fn of(program: &Program) -> MillCuts {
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
        MillCuts { steps, cutters }
    }
}

/// The program cut out of `stock` to its end, without keyframes (the
/// stock some operations leave, Simulate's selection from `earlier`);
/// `progress(done, total)` after each move says whether to go on.
pub fn cut_program(
    program: &Program,
    stock: &mut HeightMap,
    progress: impl FnMut(usize, usize) -> bool,
) -> Result<(), Stopped> {
    cut_all(&MillCuts::of(program), stock, progress)
}

/// Every move of `cuts` cut out of `stock`, in order.
pub fn cut_all<C: Cuts>(
    cuts: &C,
    stock: &mut C::Stock,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> Result<(), Stopped> {
    let total = cuts.moves();
    for index in 0..total {
        cuts.cut(stock, index);
        if !progress(index + 1, total) {
            return Err(Stopped);
        }
    }
    Ok(())
}

/// A milling program's stock at any place.
#[derive(Clone, Debug)]
pub struct Playback {
    keys: Keyframes<MillCuts>,
    /// The program's rapids into the stock and the volume it takes off.
    pub rapid_cuts: Vec<RapidCut>,
    pub removed: f64,
    /// The stock at the end.
    pub end: HeightMap,
}

impl Playback {
    /// Cuts the program out of `stock` to its end, keeping keyframes
    /// within `budget` bytes; `progress(done, total)` after each move says
    /// whether to go on (false: stopped, nothing kept).
    pub fn build(
        program: &Program,
        stock: HeightMap,
        budget: usize,
        progress: impl FnMut(usize, usize) -> bool,
    ) -> Result<Playback, Stopped> {
        let cuts = MillCuts::of(program);
        let mut rapid_cuts = Vec::new();
        let mut removed = 0.0;
        let keys = Keyframes::build(
            cuts,
            stock,
            budget,
            |cuts, map, index| {
                let step = &cuts.steps[index];
                let removals = map.cut_move(&cuts.cutters[step.cutter], step.from, &step.m);
                let rapid = matches!(step.m, Move::Rapid { .. });
                let to = step.m.to();
                let legs = if rapid {
                    rapid_legs(step.from, to)
                } else {
                    vec![(step.from, to)]
                };
                for (leg, removal) in removals.iter().enumerate() {
                    removed += removal.volume;
                    if rapid && removal.cut(RAPID_TOLERANCE) {
                        let (a, b) = legs.get(leg).copied().unwrap_or((step.from, to));
                        let s = removal.first.unwrap_or(0.0);
                        rapid_cuts.push(RapidCut {
                            message: String::new(),
                            operation: step.operation,
                            move_index: step.move_index,
                            leg,
                            depth: removal.depth,
                            at: std::array::from_fn(|k| a[k] + (b[k] - a[k]) * s),
                        });
                    }
                }
            },
            progress,
        )?;
        let end = keys.end.clone();
        Ok(Playback {
            keys,
            rapid_cuts,
            removed,
            end,
        })
    }

    /// The moves of the program.
    pub fn moves(&self) -> usize {
        self.keys.moves()
    }

    /// The keyframes kept and how far apart (moves).
    pub fn keyframes(&self) -> (usize, usize) {
        self.keys.keyframes()
    }

    /// The bytes the keyframes take.
    pub fn keyframe_bytes(&self) -> usize {
        self.keys.keyframe_bytes()
    }

    pub fn initial(&self) -> &HeightMap {
        self.keys.initial()
    }

    /// The operation and move index of the move `index` of the program.
    pub fn place(&self, index: usize) -> Option<(usize, usize)> {
        self.keys
            .cuts
            .steps
            .get(index)
            .map(|s| (s.operation, s.move_index))
    }

    /// The index in the program of an operation's move.
    pub fn index_of(&self, operation: usize, move_index: usize) -> Option<usize> {
        self.keys
            .cuts
            .steps
            .iter()
            .position(|s| s.operation == operation && s.move_index == move_index)
    }

    /// Names the rapid cuts' operations (`names` by operation index).
    pub fn name_rapid_cuts(&mut self, names: &[String]) {
        for cut in &mut self.rapid_cuts {
            cut.message = rapid_cut_message(names.get(cut.operation).map_or("", String::as_str));
        }
    }

    /// The stock after `done` moves (all, when more).
    pub fn seek(&mut self, done: usize) -> &HeightMap {
        self.keys.seek(done)
    }

    /// The stock with `done` moves cut and the next one cut over
    /// `fraction` of its way (0 to 1), and where the tool's tip is then.
    pub fn seek_partial(&mut self, done: usize, fraction: f64) -> (HeightMap, P3) {
        self.keys.seek_partial(done, fraction)
    }

    /// Where the tip is `fraction` of the way through the move `index`.
    pub fn tip(&self, index: usize, fraction: f64) -> Option<P3> {
        (index < self.moves()).then(|| self.keys.cuts.tip(index, fraction))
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
