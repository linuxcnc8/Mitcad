// SPDX-License-Identifier: MIT
//! `cam_playback` (docs/cam.md "Simulation playback"): a session's stock
//! at any place, given whole once and then as the nodes changed, forwards
//! and backwards; the session kept while nothing changes and made again
//! when the design does. On the mock kernel's box (40 x 30 x 10).

use serde_json::{Value, json};

use mitcad_model::Document;
use mitcad_model::testing::MockKernel;
use mitcad_model_api::DocumentApi;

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

/// A mill with a 10 mm (1) and a 6 mm (3) end mill; Facing 1 to -1 with
/// T1, Facing 2 to -2.5 with T3.
fn part() -> Document<MockKernel> {
    let kernel = MockKernel::default();
    kernel.box_faces.set(true);
    let mut doc = Document::new(kernel);
    command(
        &mut doc,
        json!([
            {"cmd": "add_feature", "def": {"type": "box", "plane": "xy", "corner": [0, 0],
             "length": 40, "width": 30, "height": 10, "operation": "new_body"}},
            {"cmd": "cam_machine_put", "machine": {
                "id": "mill",
                "machine": {"name": "Mill", "controller": "linuxcnc",
                    "travel": {"min": [0, 0, -300], "max": [600, 400, 0]},
                    "spindle": {"min_rpm": 100, "max_rpm": 10000, "spin_up_seconds": 2,
                                "nose_diameter": 60, "nose_length": 80},
                    "max_feed": 6000, "rapid_feed": 6000,
                    "tool_changer": {"kind": "controller"}},
                "tools": {"tools": [
                    {"number": 1, "name": "10 mm end mill", "shape": {"kind": "flat"}, "diameter": 10,
                     "flute_length": 25, "length": 40,
                     "cutting": {"spindle_rpm": 8000, "feed": 1000, "plunge_feed": 300}},
                    {"number": 3, "name": "6 mm end mill", "shape": {"kind": "flat"}, "diameter": 6,
                     "flute_length": 15, "length": 30,
                     "cutting": {"spindle_rpm": 9000, "feed": 800, "plunge_feed": 200}}
                ]}}},
            {"cmd": "cam_setup_add", "setup": {"machine": "mill",
                "stock": {"kind": "around_bodies", "side": 2, "top": 1, "bottom": 1}}},
            {"cmd": "cam_operation_add", "setup": 1, "operation": {
                "kind": {"type": "facing"}, "tool": 1, "depths": {"bottom": -1}}},
            {"cmd": "cam_operation_add", "setup": 1, "operation": {
                "kind": {"type": "facing"}, "tool": 3, "depths": {"bottom": -2.5}}},
        ]),
    );
    doc
}

fn runs(v: &Value) -> Vec<i64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_i64().unwrap())
        .collect()
}

/// Applies runs (whole, or changes with `0, -n` for unchanged nodes).
fn apply(heights: &mut [i64], runs: &[i64]) {
    let mut k = 0usize;
    for pair in runs.chunks(2) {
        let n = pair[1].unsigned_abs() as usize;
        if pair[1] > 0 {
            for h in &mut heights[k..k + n] {
                *h = pair[0];
            }
        }
        k += n;
    }
    assert_eq!(k, heights.len(), "the runs cover the grid");
}

fn expand(runs: &[i64]) -> Vec<i64> {
    let mut out = Vec::new();
    for pair in runs.chunks(2) {
        out.extend(std::iter::repeat_n(pair[0], pair[1] as usize));
    }
    out
}

#[test]
fn a_session_gives_the_stock_anywhere_as_changes() {
    let doc = part();
    let first = query(
        &doc,
        json!({"query": "cam_playback", "setup": 1, "max_nodes": 20000,
                                   "at": {"done": 0}}),
    );
    assert_eq!(first["full"], json!(true), "{}", first["grid"]);
    let session = first["session"].as_u64().unwrap();
    let total = first["moves"].as_u64().unwrap() as usize;
    assert!(total > 10);
    // The operations' first moves.
    let ops = first["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    assert_eq!(ops[0]["first"], json!(0));
    assert_eq!(
        ops[1]["first"].as_u64().unwrap(),
        ops[0]["moves"].as_u64().unwrap()
    );
    // Before the cut: the stock as it was.
    let initial = expand(&runs(&first["initial"]));
    let mut shown = expand(&runs(&first["heights"]));
    assert_eq!(shown, initial);
    // Forwards, back, half a move, to the end and back to the start: the
    // changes applied give what a new session gives whole.
    let places = [
        (5, 0.0),
        (total / 2, 0.0),
        (3, 0.5),
        (total, 0.0),
        (total - 2, 0.25),
        (0, 0.0),
        (7, 1.0),
    ];
    for (done, fraction) in places {
        let step = query(
            &doc,
            json!({"query": "cam_playback", "setup": 1, "max_nodes": 20000,
                                      "session": session, "at": {"done": done, "fraction": fraction}}),
        );
        assert_eq!(step["full"], json!(false));
        assert_eq!(step["session"].as_u64(), Some(session), "the same session");
        apply(&mut shown, &runs(&step["runs"]));
        // Asked without the session: whole.
        let whole = query(
            &doc,
            json!({"query": "cam_playback", "setup": 1, "max_nodes": 20000,
                                       "at": {"done": done, "fraction": fraction}}),
        );
        assert_eq!(whole["full"], json!(true));
        assert_eq!(
            shown,
            expand(&runs(&whole["heights"])),
            "at {done} + {fraction}"
        );
        assert_eq!(step["tip"], whole["tip"]);
        // The whole answer became what the session last gave: carry on
        // from it.
        shown = expand(&runs(&whole["heights"]));
    }
    // At the end something was cut; the tip is the last move's end.
    let end = query(
        &doc,
        json!({"query": "cam_playback", "setup": 1, "max_nodes": 20000}),
    );
    assert_ne!(expand(&runs(&end["heights"])), initial);
    assert_eq!(end["at"]["done"].as_u64(), Some(total as u64));
    assert!(
        end["remaining"].is_object(),
        "the material left over the part"
    );
}

#[test]
fn a_change_to_the_design_makes_a_new_session() {
    let mut doc = part();
    let a = query(
        &doc,
        json!({"query": "cam_playback", "setup": 1, "max_nodes": 20000}),
    );
    let b = query(
        &doc,
        json!({"query": "cam_playback", "setup": 1, "max_nodes": 20000,
                               "session": a["session"]}),
    );
    assert_eq!(a["session"], b["session"]);
    assert_eq!(b["full"], json!(false));
    command(
        &mut doc,
        json!({"cmd": "cam_operation_edit", "operation": 3, "changes": {"depths": {"bottom": -3}}}),
    );
    let c = query(
        &doc,
        json!({"query": "cam_playback", "setup": 1, "max_nodes": 20000,
                               "session": a["session"]}),
    );
    assert_ne!(c["session"], a["session"]);
    assert_eq!(c["full"], json!(true));
    // Another grid: a new session too.
    let d = query(
        &doc,
        json!({"query": "cam_playback", "setup": 1, "max_nodes": 10000,
                               "session": c["session"]}),
    );
    assert_ne!(d["session"], c["session"]);
}
