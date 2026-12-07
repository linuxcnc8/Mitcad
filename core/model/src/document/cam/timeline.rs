// SPDX-License-Identifier: MIT
//! The `cam_timeline` query (docs/cam.md "Simulation timeline"): a milling
//! setup's program, computed now, as a timeline (`mitcad_cam::timeline`):
//! every move's start and duration in seconds, its kind, feed and end in
//! work coordinates, the post's retracts, tool changes and spin-up
//! between the operations, and the totals per operation and per tool.
//! Machine coordinates are the work coordinates plus `machine_origin`
//! (the setup's work zero machine position), null when it is not set.

use serde_json::{Value, json};

use super::super::{Document, ModelError, invalid};
use super::NO_MACHINE;
use super::post_selection::PostSelection;
use crate::cam::SetupRef;
use crate::cam::engine::timeline::{TimelineSettings, timeline};
use crate::kernel::Kernel;

/// Seconds to the microsecond.
fn secs(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

impl<K: Kernel> Document<K> {
    /// The `cam_timeline` query (the module's documentation): the whole
    /// setup, or only `operations` (ids) as Post Process writes them.
    pub fn cam_timeline_json(
        &self,
        setup: &SetupRef,
        operations: Option<&[u32]>,
    ) -> Result<Value, ModelError> {
        let index = self.cam_setup_index(setup)?;
        if self.cam_on_lathe(&self.state.cam.setups[index]) {
            return Err(invalid("The timeline is worked out for milling setups."));
        }
        let selection = PostSelection::of(&self.state.cam.setups[index], operations)?;
        let setup = &self.state.cam.setups[index];
        let only = selection.as_ref().map(|s| s.ids.as_slice());
        let run = self.compute_cam_setup(index, only);
        let machine = run.machine.ok_or_else(|| invalid(NO_MACHINE))?;
        let program = Self::cam_program(setup, &run).map_err(invalid)?;
        // The program's operations are the computed ones, in order.
        let ids: Vec<u32> = run
            .operations
            .iter()
            .filter(|c| matches!(c.result, Some(Ok(_))))
            .map(|c| c.id)
            .collect();
        let t = timeline(
            &program,
            &TimelineSettings {
                machine: Some(&machine.machine),
                work_origin: setup.placement,
            },
        );
        let operations: Vec<Value> = t
            .operations
            .iter()
            .map(|op| {
                let moves: Vec<Value> = op
                    .moves
                    .iter()
                    .map(|m| {
                        json!([
                            secs(m.start),
                            secs(m.duration),
                            m.kind,
                            m.feed,
                            m.to[0],
                            m.to[1],
                            m.to[2]
                        ])
                    })
                    .collect();
                json!({
                    "id": ids.get(op.index),
                    "name": op.name,
                    "tool": {"number": op.tool, "name": op.tool_name},
                    "spindle_rpm": op.spindle_rpm,
                    "start": secs(op.start),
                    "link": secs(op.link),
                    "duration": secs(op.duration),
                    "moves": moves,
                })
            })
            .collect();
        let events: Vec<Value> = t
            .events
            .iter()
            .map(|e| {
                let mut v = serde_json::to_value(e).unwrap_or_else(|_| json!({}));
                for key in ["start", "duration"] {
                    if let Some(x) = v.get(key).and_then(Value::as_f64) {
                        v[key] = json!(secs(x));
                    }
                }
                v
            })
            .collect();
        let tools: Vec<Value> = t
            .tools
            .iter()
            .map(|tool| {
                json!({"number": tool.tool, "name": tool.name,
                       "duration": secs(tool.duration), "operations": tool.operations})
            })
            .collect();
        let mut answer = json!({
            "setup": setup.id,
            "work_offset": format!("G{}", 53 + u32::from(program.work_offset.clamp(1, 6))),
            "machine_origin": setup.placement,
            "rapid_feed": machine.machine.rapid_feed,
            "total": secs(t.total),
            "tool_changes": t.tool_changes,
            "operator_stops": t.operator_stops,
            "operations": operations,
            "events": events,
            "tools": tools,
        });
        if let Some(selection) = &selection {
            answer["earlier_left_out"] = json!(selection.earlier);
        }
        Ok(answer)
    }
}
