// SPDX-License-Identifier: MIT
//! The `cam_playback` query (docs/cam.md "Simulation playback"): the stock
//! of a milling setup's program at any place, forwards and backwards, for
//! Simulate's player. The model keeps one **session** per document (a side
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
//! Building it reports its progress to the document's job and stops when
//! the job is cancelled.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use super::super::{Document, ModelError, invalid};
use super::simulate::mesh_deviation;
use crate::cam::engine::playback::{DEFAULT_BUDGET, Playback};
use crate::cam::engine::stock::{self as sim, HeightMap, MAX_NODES, finest_step};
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

struct Session {
    key: SessionKey,
    id: u64,
    playback: Playback,
    /// The stock last given.
    shown: Option<HeightMap>,
    /// The new session's answer without its heights.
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
        if self.cam_on_lathe(setup) {
            return Err(invalid("The playback is worked out for milling setups."));
        }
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
            *slot = Some(self.cam_playback_session(index, query, key, max_nodes)?);
        }
        let session = slot.as_mut().expect("a session was just made");
        let at = query.at.unwrap_or(PlaybackAt {
            done: session.playback.moves(),
            fraction: 0.0,
        });
        let (map, tip) = session.playback.seek_partial(at.done, at.fraction);
        let continued = query.session == Some(session.id) && session.shown.is_some();
        let mut answer = if continued {
            let shown = session.shown.as_ref().expect("checked above");
            json!({"session": session.id, "full": false, "runs": map.runs_since(shown)})
        } else {
            let mut answer = session.header.clone();
            answer["session"] = json!(session.id);
            answer["full"] = json!(true);
            answer["heights"] = json!(map.runs());
            answer
        };
        answer["at"] = json!({"done": at.done.min(session.playback.moves()), "fraction": at.fraction.clamp(0.0, 1.0)});
        answer["tip"] = json!(tip);
        session.shown = Some(map);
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
            playback,
            shown: None,
            header,
        })
    }
}
