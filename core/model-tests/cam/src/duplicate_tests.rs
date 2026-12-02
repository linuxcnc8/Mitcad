// SPDX-License-Identifier: MIT
//! Duplicate (Fusion's): `cam_operation_duplicate` puts a copy of an
//! operation right after it in its setup, named " (2)" (the next free
//! number), not generated yet, to change and use again.

use serde_json::{Value, json};

use mitcad_model::Document;
use mitcad_model::testing::MockKernel;
use mitcad_model_api::DocumentApi;

/// The region of a sketch's first rectangle.
const R: &str = "r{c1[c4,c2],c2[c1,c3],c3[c2,c4],c4[c3,c1]}";

fn command(doc: &mut Document<MockKernel>, command: Value) -> Value {
    let result = doc
        .command(&command.to_string())
        .unwrap_or_else(|e| panic!("{command}: {e}"));
    serde_json::from_str(&result).unwrap()
}

fn query(doc: &Document<MockKernel>, query: Value) -> Value {
    let answer = doc
        .query(&query.to_string())
        .unwrap_or_else(|e| panic!("{query}: {e}"));
    serde_json::from_str(&answer).unwrap()
}

/// A 40 x 30 block 10 high, a 12 x 10 rectangle at (10, 10) on a second
/// sketch (F3), a router with a 6 mm flat end mill (1), a 90 degree
/// engraving cutter with a sharp tip (3) and a 90 degree chamfer mill
/// with a 1 mm tip (4), and a setup whose stock's top is the block's (the
/// work zero at its front left corner, so that work X and Y are the
/// design's).
fn engraved() -> Document<MockKernel> {
    let mut doc = Document::new(MockKernel::default());
    command(
        &mut doc,
        json!([
            {"cmd": "sketch.create"},
            {"cmd": "sketch.add_rectangle", "sketch": "F1", "corner": [0, 0], "width": 40, "height": 30},
            {"cmd": "add_feature", "def": {"type": "extrude", "profiles": [{"sketch": "F1", "region": R}],
              "extent": {"type": "distance", "distance": 10}, "operation": "new_body"}},
            {"cmd": "sketch.create"},
            {"cmd": "sketch.add_rectangle", "sketch": "F3", "corner": [10, 10], "width": 12, "height": 10},
        ]),
    );
    command(
        &mut doc,
        json!({"cmd": "cam_machine_put", "machine": {
            "id": "router",
            "machine": {
                "name": "Bench router",
                "controller": "grbl",
                "travel": {"min": [0, 0, -120], "max": [600, 400, 0]},
                "spindle": {"min_rpm": 8000, "max_rpm": 24000, "spin_up_seconds": 2,
                            "nose_diameter": 50, "nose_length": 80},
                "max_feed": 5000,
                "rapid_feed": 6000,
                "tool_changer": {"kind": "manual"}
            },
            "tools": {"tools": [
                {"number": 1, "name": "6 mm flat end mill", "shape": {"kind": "flat"}, "diameter": 6,
                 "flute_length": 18, "length": 25,
                 "cutting": {"spindle_rpm": 18000, "feed": 1200, "plunge_feed": 300}},
                {"number": 3, "name": "Engraver", "shape": {"kind": "engraver", "angle": 90, "tip_diameter": 0},
                 "diameter": 6, "flute_length": 3, "length": 20,
                 "cutting": {"spindle_rpm": 18000, "feed": 600, "plunge_feed": 200}},
                {"number": 4, "name": "Chamfer", "shape": {"kind": "chamfer", "angle": 90, "tip_diameter": 1},
                 "diameter": 10, "flute_length": 5, "length": 20,
                 "cutting": {"spindle_rpm": 18000, "feed": 600, "plunge_feed": 200}}
            ]}
        }}),
    );
    command(
        &mut doc,
        json!({"cmd": "cam_setup_add", "setup": {"stock": {"kind": "around_bodies", "top": 0}}}),
    );
    doc
}

fn outside() -> Value {
    json!({"kind": {"type": "contour", "side": "outside"}, "tool": 1,
        "inputs": [{"kind": "region", "sketch": "F3", "region": R}],
        "depths": {"bottom": -2}, "stock_to_leave": 0.5})
}

#[test]
fn duplicate_puts_a_copy_right_after_the_operation_to_change() {
    let mut doc = engraved();
    let first = command(
        &mut doc,
        json!({"cmd": "cam_operation_add", "setup": 1, "operation": outside()}),
    )["operation"]
        .clone();
    command(
        &mut doc,
        json!({"cmd": "cam_operation_add", "setup": 1, "operation": outside()}),
    );
    let copy = command(
        &mut doc,
        json!({"cmd": "cam_operation_duplicate", "operation": first}),
    )["operation"]
        .clone();
    let again = command(
        &mut doc,
        json!({"cmd": "cam_operation_duplicate", "operation": first}),
    )["operation"]
        .clone();
    let ops = query(&doc, json!({"query": "cam_operations", "setup": 1}))["operations"].clone();
    let names: Vec<&str> = ops
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["Contour 1", "Contour 1 (3)", "Contour 1 (2)", "Contour 2"],
        "{ops}"
    );
    assert_eq!(ops[2]["id"], copy);
    assert_eq!(ops[1]["id"], again);
    assert_eq!(ops[2]["stock_to_leave"], ops[0]["stock_to_leave"]);
    // The copy changed alone.
    command(
        &mut doc,
        json!({"cmd": "cam_operation_edit", "operation": copy, "changes": {"stock_to_leave": 1}}),
    );
    let ops = query(&doc, json!({"query": "cam_operations", "setup": 1}))["operations"].clone();
    assert_ne!(ops[2]["stock_to_leave"], ops[0]["stock_to_leave"], "{ops}");
    let generated = command(&mut doc, json!({"cmd": "cam_generate", "setup": 1}));
    for op in generated["setups"][0]["operations"].as_array().unwrap() {
        assert_eq!(op["state"], json!("up_to_date"), "{op}");
    }
    // An operation the design does not have.
    let refused =
        doc.command(&json!({"cmd": "cam_operation_duplicate", "operation": 999}).to_string());
    assert!(refused.is_err());
}
