// SPDX-License-Identifier: MIT
//! The `cam_table` query (FX1, docs/cam.md "The machine's table"): the
//! table of a milling setup's machine in the setup's work coordinates, as
//! Simulate draws it. Nothing is checked against it.

use serde_json::{Value, json};

use super::super::{Document, ModelError, invalid};
use super::NO_MACHINE;
use crate::cam::SetupRef;
use crate::cam::engine::machine::{Bounds, Placement};
use crate::cam::engine::table::TableKind;
use crate::kernel::Kernel;

impl<K: Kernel> Document<K> {
    /// The `cam_table` query (the module's documentation): `table` null
    /// when the machine has none.
    pub fn cam_table_json(&self, setup: &SetupRef) -> Result<Value, ModelError> {
        let index = self.cam_setup_index(setup)?;
        let setup = &self.state.cam.setups[index];
        let machine = setup
            .machine
            .as_deref()
            .and_then(|m| self.state.cam.machine(m))
            .ok_or_else(|| invalid(NO_MACHINE))?;
        let Some(table) = &machine.machine.table else {
            return Ok(json!({"setup": setup.id, "table": null}));
        };
        let sf = self.cam_setup_frame(setup).map_err(invalid)?;
        let stock = Bounds {
            min: sf.stock_min,
            max: sf.stock_max,
        };
        let placement = setup.placement.map(|work_origin| Placement { work_origin });
        let (o, placed) = table.origin_in_work(placement.as_ref(), &stock);
        let at = |p: [f64; 3]| [p[0] + o[0], p[1] + o[1], p[2] + o[2]];
        let boxes: Vec<Value> = table
            .boxes()
            .iter()
            .map(|b| json!({"min": at(b.min), "max": at(b.max)}))
            .collect();
        let holes: Vec<Value> = table
            .holes()
            .iter()
            .map(|h| json!({"name": h.name, "at": [h.at[0] + o[0], h.at[1] + o[1]]}))
            .collect();
        let (hole_diameter, counterbore) = match table.kind {
            TableKind::GridPlate {
                hole_diameter,
                counterbore,
                ..
            } => (Some(hole_diameter), counterbore),
            _ => (None, None),
        };
        Ok(json!({
            "setup": setup.id,
            "table": {
                "kind": table.kind.id(),
                "origin": o,
                "placed": if placed { "position" } else { "under_stock" },
                "boxes": boxes,
                "holes": holes,
                "hole_diameter": hole_diameter,
                "counterbore": counterbore,
            },
        }))
    }
}
