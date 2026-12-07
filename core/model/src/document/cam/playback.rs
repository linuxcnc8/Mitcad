// SPDX-License-Identifier: MIT
//! The `cam_playback` query (docs/cam.md "Simulation playback"): the stock
//! of a setup's program at any place, forwards and backwards, for
//! Simulate's player: a milling setup's height map, a lathe setup's turned
//! section (two axes for now, `turning: true`). The model keeps one **session** per document (a side
//! cache): the program cut once to its end with keyframes
//! (`mitcad_cam::playback`), and the stock it last gave. A session stands
//! for the document's revision, the setup and the grid asked; anything
//! else makes a new one.
//!
//! - A new session's answer (`full: true`) has the grid, the stock before
//!   the cut (`initial`), the part, the material left at the end, the
//!   rapids into the stock, the operations' first moves and the heights at
//!   the place asked (`heights`).
//! - Within the session (`session` given) only the nodes changed since
//!   the stock it last gave (`runs`, as `cam_simulate`'s frames).
//!
//! A lathe setup's answers carry the section's nodes along Z (`section`)
//! once, and its radii (`inner`, `outer`) as runs the same way.
//!
//! Building it reports its progress to the document's job and stops when
//! the job is cancelled.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use super::super::{Document, ModelError, invalid};
use super::simulate::mesh_deviation;
use crate::cam::engine::playback::{DEFAULT_BUDGET, Playback};
use crate::cam::engine::stock::{self as sim, HeightMap, MAX_NODES, finest_step};
use crate::cam::engine::turning::{self as turn, playback::TurnPlayback, stock::TurnStock};
use crate::cam::simulate::{PlaybackAt, PlaybackQuery, REMAINING_TOLERANCE};
use crate::kernel::Kernel;

/// What a session stands for.
#[derive(Clone, Debug, PartialEq)]
struct SessionKey {
    revision: u64,
    setup: u32,
    resolution: Option<u64>,
    max_nodes: usize,
    tolerance: Option<u64>,
}

/// A session's program and the stock it last gave: a milling setup's or
/// a lathe setup's (a mill-turn's to come).
enum Playing {
    Mill {
        playback: Playback,
        shown: Option<HeightMap>,
    },
    Turn {
        playback: TurnPlayback,
        shown: Option<TurnStock>,
    },
}

impl Playing {
    fn moves(&self) -> usize {
        match self {
            Playing::Mill { playback, .. } => playback.moves(),
            Playing::Turn { playback, .. } => playback.moves(),
        }
    }

    /// The stock at the place: the changes since the stock last given
    /// (`continued`), else whole (`heights`, or a lathe's radii); and the
    /// tip.
    fn answer(&mut self, at: PlaybackAt, continued: bool, answer: &mut Value) -> [f64; 3] {
        match self {
            Playing::Mill { playback, shown } => {
                let (map, tip) = playback.seek_partial(at.done, at.fraction);
                match shown.as_ref().filter(|_| continued) {
                    Some(before) => answer["runs"] = json!(map.runs_since(before)),
                    None => answer["heights"] = json!(map.runs()),
                }
                *shown = Some(map);
                tip
            }
            Playing::Turn { playback, shown } => {
                let (stock, tip) = playback.seek_partial(at.done, at.fraction);
                match shown.as_ref().filter(|_| continued) {
                    Some(before) => {
                        answer["runs"] = json!({
                            "inner": sim::value_runs_since(&stock.inner, &before.inner),
                            "outer": sim::value_runs_since(&stock.outer, &before.outer),
                        });
                    }
                    None => {
                        answer["heights"] = json!({
                            "inner": sim::value_runs(&stock.inner),
                            "outer": sim::value_runs(&stock.outer),
                        });
                    }
                }
                *shown = Some(stock);
                tip
            }
        }
    }

    fn shown(&self) -> bool {
        match self {
            Playing::Mill { shown, .. } => shown.is_some(),
            Playing::Turn { shown, .. } => shown.is_some(),
        }
    }
}

struct Session {
    key: SessionKey,
    id: u64,
    playing: Playing,
    /// The new session's answer without its stock.
    header: Value,
}

#[derive(Default)]
struct CamPlaybacks(Mutex<Option<Session>>);

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

impl<K: Kernel> Document<K> {
    /// The `cam_playback` query (the module's documentation).
    pub fn cam_playback_json(&self, query: &PlaybackQuery) -> Result<Value, ModelError> {
        let index = self.cam_setup_index(&query.setup)?;
        let setup = &self.state.cam.setups[index];
        let lathe = self.cam_on_lathe(setup);
        let max_nodes = query.max_nodes.unwrap_or(MAX_NODES).max(4);
        let key = SessionKey {
            revision: self.revision(),
            setup: setup.id,
            resolution: query.resolution.map(f64::to_bits),
            max_nodes,
            tolerance: query.tolerance.map(f64::to_bits),
        };
        let cache = self.side_cache::<CamPlaybacks>();
        let mut slot = match cache.0.lock() {
            Ok(slot) => slot,
            Err(poisoned) => poisoned.into_inner(),
        };
        if slot.as_ref().is_none_or(|s| s.key != key) {
            *slot = None;
            *slot = Some(if lathe {
                self.cam_turn_playback_session(index, query, key)?
            } else {
                self.cam_playback_session(index, query, key, max_nodes)?
            });
        }
        let session = slot.as_mut().expect("a session was just made");
        let moves = session.playing.moves();
        let at = query.at.unwrap_or(PlaybackAt {
            done: moves,
            fraction: 0.0,
        });
        let continued = query.session == Some(session.id) && session.playing.shown();
        let mut answer = if continued {
            json!({"session": session.id, "full": false})
        } else {
            let mut answer = session.header.clone();
            answer["session"] = json!(session.id);
            answer["full"] = json!(true);
            answer
        };
        let tip = session.playing.answer(at, continued, &mut answer);
        answer["at"] = json!({"done": at.done.min(moves), "fraction": at.fraction.clamp(0.0, 1.0)});
        answer["tip"] = json!(tip);
        Ok(answer)
    }

    /// A new session: the setup's program cut to its end with keyframes.
    fn cam_playback_session(
        &self,
        index: usize,
        query: &PlaybackQuery,
        key: SessionKey,
        max_nodes: usize,
    ) -> Result<Session, ModelError> {
        let setup = &self.state.cam.setups[index];
        let run = self.compute_cam_setup(index, None);
        let program = Self::cam_program(setup, &run).map_err(invalid)?;
        let sf = run.frame.as_ref().map_err(|e| invalid(e.clone()))?;
        let ids: Vec<u32> = run
            .operations
            .iter()
            .filter(|c| matches!(c.result, Some(Ok(_))))
            .map(|c| c.id)
            .collect();
        let finest = query
            .resolution
            .filter(|r| r.is_finite() && *r > 0.0)
            .unwrap_or_else(|| finest_step(&program));
        let initial = self
            .cam_stock_map(setup, sf, finest, max_nodes)
            .map_err(invalid)?;
        let grid = initial.grid;
        let monitor = self.monitor().cloned();
        if let Some(m) = &monitor {
            m.evaluating(&format!("Simulating {}", setup.name));
        }
        let mut playback =
            Playback::build(&program, initial.clone(), DEFAULT_BUDGET, |done, total| {
                if done % 256 == 0
                    && let Some(m) = &monitor
                    && m.enter(done, total).is_err()
                {
                    return false;
                }
                true
            })
            .map_err(|_| ModelError::Cancelled)?;
        let names: Vec<String> = program.operations.iter().map(|o| o.name.clone()).collect();
        playback.name_rapid_cuts(&names);

        // The operations' first moves in the program.
        let mut operations = Vec::new();
        let mut first = 0usize;
        for (k, op) in program.operations.iter().enumerate() {
            let moves = op.toolpath.moves.len();
            operations
                .push(json!({"id": ids.get(k), "name": op.name, "first": first, "moves": moves}));
            first += moves;
        }
        let rapid_cuts: Vec<Value> = playback
            .rapid_cuts
            .iter()
            .map(|c| {
                json!({
                    "message": c.message,
                    "operation": ids.get(c.operation),
                    "move": c.move_index,
                    "index": playback.index_of(c.operation, c.move_index),
                    "leg": c.leg,
                    "depth": c.depth,
                    "at": c.at,
                })
            })
            .collect();
        let (keyframes, interval) = playback.keyframes();
        let mut header = json!({
            "setup": setup.id,
            "work": Self::cam_frame_json(&run.frame),
            "grid": {
                "origin": grid.origin,
                "step": grid.step,
                "nx": grid.nx,
                "ny": grid.ny,
                "bottom": initial.bottom,
                "top": initial.top(),
            },
            "moves": playback.moves(),
            "operations": operations,
            "initial": initial.runs(),
            "rapid_cuts": rapid_cuts,
            "removed": playback.removed,
            "keyframes": {"count": keyframes, "interval": interval, "bytes": playback.keyframe_bytes()},
        });
        let bodies = self.cam_setup_bodies(setup).map_err(invalid)?;
        if !bodies.is_empty() {
            let mesh = self
                .cam_work_mesh(&bodies, sf, mesh_deviation(&grid))
                .map_err(invalid)?;
            let part = HeightMap::top_of_mesh(grid, initial.bottom, &mesh);
            header["part"] = json!(part.runs());
            let tolerance = query
                .tolerance
                .filter(|t| t.is_finite() && *t >= 0.0)
                .unwrap_or(REMAINING_TOLERANCE);
            let spacing = program
                .operations
                .iter()
                .map(|op| op.tool.diameter)
                .fold(f64::INFINITY, f64::min);
            let spacing = if spacing.is_finite() { spacing } else { 1.0 };
            let left = sim::remaining(&playback.end, &part, tolerance, spacing);
            header["remaining"] = Self::cam_remaining_json(&left, sf);
        }
        Ok(Session {
            key,
            id: NEXT_SESSION.fetch_add(1, Ordering::Relaxed),
            playing: Playing::Mill {
                playback,
                shown: None,
            },
            header,
        })
    }

    /// A new session of a lathe setup (two axes for now): the program cut
    /// out of the turned section, on nodes `resolution` apart (0.05 mm) as
    /// `cam_simulate` cuts it, with keyframes; the end compared with the
    /// part as that simulation compares it.
    fn cam_turn_playback_session(
        &self,
        index: usize,
        query: &PlaybackQuery,
        key: SessionKey,
    ) -> Result<Session, ModelError> {
        let setup = &self.state.cam.setups[index];
        let run = self.compute_turning(index, None)?;
        let program = Self::turn_program(setup, &run).map_err(invalid)?;
        turn::playback::two_axis(&program).map_err(invalid)?;
        let tf = run.frame.as_ref().map_err(|e| invalid(e.clone()))?;
        // What the turned stock is cut from and compared with
        // (mitcad#2766), as `cam_simulate`.
        let part = self.turn_target_part(setup, tf);
        let step = query
            .resolution
            .filter(|r| r.is_finite() && *r > 0.0)
            .unwrap_or(0.05);
        let tolerance = query
            .tolerance
            .filter(|t| t.is_finite() && *t >= 0.0)
            .unwrap_or(REMAINING_TOLERANCE);
        let z_min = tf.stock_back.min(part.back_z()) - 10.0;
        let ids: Vec<u32> = run
            .operations
            .iter()
            .filter(|c| matches!(c.result, Some(Ok(_))))
            .map(|c| c.id)
            .collect();
        let monitor = self.monitor().cloned();
        if let Some(m) = &monitor {
            m.evaluating(&format!("Simulating {}", setup.name));
        }
        let playback = TurnPlayback::build(
            &part,
            &program,
            z_min,
            step,
            DEFAULT_BUDGET,
            |done, total| {
                if done % 256 == 0
                    && let Some(m) = &monitor
                    && m.enter(done, total).is_err()
                {
                    return false;
                }
                true
            },
        )
        .map_err(|_| ModelError::Cancelled)?;
        let (left, left_at, gouges) = turn::stock::compare_turned(&part, playback.end(), tolerance);
        let mut operations = Vec::new();
        let mut first = 0usize;
        for (k, op) in program.operations.iter().enumerate() {
            let moves = op.path.moves.len();
            operations
                .push(json!({"id": ids.get(k), "name": op.name, "first": first, "moves": moves}));
            first += moves;
        }
        let rapid_cuts: Vec<Value> = playback
            .rapid_cuts
            .iter()
            .map(|c| json!({"message": c.message, "operation": ids.get(c.operation), "at": c.at}))
            .collect();
        let (zones, turret) = Self::turn_drawn_json(setup, &run.machine.machine, &program, &ids);
        let initial = playback.initial();
        let (keyframes, interval) = playback.keyframes();
        let header = json!({
            "setup": setup.id,
            "turning": true,
            "work": Self::turn_frame_json(&run.frame),
            "moves": playback.moves(),
            "operations": operations,
            "section": initial.z,
            "initial": {"inner": sim::value_runs(&initial.inner), "outer": sim::value_runs(&initial.outer)},
            "rapid_cuts": rapid_cuts,
            "left": left,
            "left_at": left_at,
            "gouges": gouges,
            "zones": zones,
            "turret": turret,
            "keyframes": {"count": keyframes, "interval": interval, "bytes": playback.keyframe_bytes()},
        });
        Ok(Session {
            key,
            id: NEXT_SESSION.fetch_add(1, Ordering::Relaxed),
            playing: Playing::Turn {
                playback,
                shown: None,
            },
            header,
        })
    }
}
