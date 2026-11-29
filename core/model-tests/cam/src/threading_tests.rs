// SPDX-License-Identifier: MIT
//! Turn Threading from a standard thread: the numbers of the thread table
//! (`cam_thread_standard`), the depth from the thread's form, a partial
//! profile insert's tip correction, a taper pipe thread's passes along its
//! cone (X1 at Z start, X2 at Z end), written as moves.

use serde_json::{Value, json};

use mitcad_model::Document;
use mitcad_model::testing::MockKernel;
use mitcad_model_api::DocumentApi;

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

/// A block 40 x 30 x 10 turned about Z (a part 40 mm across, 10 long), a
/// lathe with a full-profile threading tool (1) and a partial-profile one
/// (2, tip radius 0.05), no cycles.
fn threaded(cycles: bool) -> Document<MockKernel> {
    let mut doc = Document::new(MockKernel::default());
    command(
        &mut doc,
        json!([
            {"cmd": "sketch.create"},
            {"cmd": "sketch.add_rectangle", "sketch": "F1", "corner": [0, 0], "width": 40, "height": 30},
            {"cmd": "add_feature", "def": {"type": "extrude", "profiles": [{"sketch": "F1", "region": R}],
              "extent": {"type": "distance", "distance": 10}, "operation": "new_body"}},
        ]),
    );
    command(
        &mut doc,
        json!({"cmd": "cam_machine_put", "machine": {
            "id": "lathe",
            "machine": {
                "name": "Lathe", "controller": "fanuc_turning",
                "travel": {"min": [-5, 0, -300], "max": [150, 0, 200]},
                "spindle": {"min_rpm": 50, "max_rpm": 3000, "nose_diameter": 0, "nose_length": 0},
                "max_feed": 5000, "rapid_feed": 20000,
                "lathe": {"turret_stations": 8, "chuck_diameter": 160, "chuck_length": 50}
            },
            "tools": {"tools": [
                {"number": 1, "name": "Full", "shape": {"kind": "threading", "angle": 60},
                 "diameter": 16, "flute_length": 3, "length": 30},
                {"number": 2, "name": "Partial", "shape": {"kind": "threading", "angle": 60, "tip_radius": 0.05},
                 "diameter": 16, "flute_length": 3, "length": 30}
            ]}
        }}),
    );
    command(
        &mut doc,
        json!({"cmd": "cam_setup_add", "setup": {
            "stock": {"kind": "around_bodies", "side": 2, "top": 1, "bottom": 5},
            "post": {"canned_cycles": cycles}
        }}),
    );
    doc
}

fn thread_moves(doc: &Document<MockKernel>) -> Vec<[f64; 2]> {
    let paths = query(doc, json!({"query": "cam_toolpaths", "setup": 1}));
    paths["operations"][0]["toolpath"]["moves"]
        .as_array()
        .unwrap_or_else(|| panic!("{paths}"))
        .iter()
        .filter(|m| m["kind"] == json!("line"))
        .map(|m| [m["to"][0].as_f64().unwrap(), m["to"][2].as_f64().unwrap()])
        .collect()
}

/// The thread table's numbers for the panel: X1, X2, the pitch and the
/// depth of the form, a partial profile's depth.
#[test]
fn a_standard_threads_numbers() {
    let doc = threaded(true);
    let m20 = query(
        &doc,
        json!({"query": "cam_thread_standard", "standard": "iso_metric", "designation": "M20x1.5"}),
    );
    assert_eq!(m20["diameter"], json!(20.0), "{m20}");
    assert_eq!(m20["diameter_end"], json!(20.0), "{m20}");
    assert_eq!(m20["pitch"], json!(1.5), "{m20}");
    assert!(
        (m20["depth"].as_f64().unwrap() - 0.9202).abs() < 1e-3,
        "{m20}"
    );
    let partial = query(
        &doc,
        json!({"query": "cam_thread_standard", "standard": "iso_metric", "designation": "M20x1.5",
               "tip_radius": 0.05}),
    );
    assert!(
        (partial["depth"].as_f64().unwrap() - (0.9202 + 0.2165 - 0.05)).abs() < 1e-3,
        "{partial}"
    );
    let npt = query(
        &doc,
        json!({"query": "cam_thread_standard", "standard": "npt", "designation": "1/2-14 NPT",
               "length": 16}),
    );
    assert!(
        (npt["diameter_end"].as_f64().unwrap() - npt["diameter"].as_f64().unwrap() - 1.0).abs()
            < 1e-9,
        "{npt}"
    );
    assert_eq!(npt["form"], json!("npt"));
}

/// The depth from the thread's form when none is given: the standard
/// thread's (Whitworth here), a partial-profile insert's correction on it;
/// the G76 cycle for a straight thread.
#[test]
fn the_depth_follows_the_form_and_the_insert() {
    let mut doc = threaded(true);
    let pitch = 25.4 / 19.0;
    command(
        &mut doc,
        json!({"cmd": "cam_operation_add", "setup": 1, "operation": {
            "kind": {"type": "turn_thread", "pitch": pitch, "diameter": 20.955,
                     "z_start": 2, "z_end": -8,
                     "thread": {"standard": "whitworth", "designation": "G 1/2"}},
            "tool": 1}}),
    );
    let generated = command(&mut doc, json!({"cmd": "cam_generate", "setup": 1}));
    assert_eq!(
        generated["setups"][0]["operations"][0]["state"],
        json!("up_to_date"),
        "{generated}"
    );
    let passes = thread_moves(&doc);
    let deepest = passes.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let whitworth = 0.640327 * pitch;
    assert!(
        (20.955 / 2.0 - deepest - whitworth).abs() < 1e-3,
        "{passes:?}"
    );
    let post = query(&doc, json!({"query": "cam_post", "setup": 1}));
    assert!(post["text"].as_str().unwrap().contains("G76"), "{post}");
}

/// A taper pipe thread: X1 at Z start, X2 at Z end, every pass along the
/// cone, written as moves (no G76), the tool backing off clear of the
/// larger end.
#[test]
fn a_tapered_thread_follows_its_cone() {
    let mut doc = threaded(true);
    command(
        &mut doc,
        json!({"cmd": "cam_operation_add", "setup": 1, "operation": {
            "kind": {"type": "turn_thread", "pitch": 1.814, "diameter": 20, "diameter_end": 21,
                     "z_start": 0, "z_end": -16,
                     "thread": {"standard": "npt", "designation": "1/2-14 NPT"}},
            "tool": 2}}),
    );
    let generated = command(&mut doc, json!({"cmd": "cam_generate", "setup": 1}));
    assert_eq!(
        generated["setups"][0]["operations"][0]["state"],
        json!("up_to_date"),
        "{generated}"
    );
    let passes = thread_moves(&doc);
    assert!(passes.len() > 3, "{passes:?}");
    // Each pass ends at Z -16, 0.5 mm (radius) up the cone from where it
    // started at the run-in.
    let paths = query(&doc, json!({"query": "cam_toolpaths", "setup": 1}));
    let moves = paths["operations"][0]["toolpath"]["moves"]
        .as_array()
        .unwrap()
        .clone();
    for (i, m) in moves.iter().enumerate() {
        if m["kind"] != json!("line") {
            continue;
        }
        let from = &moves[i - 1]["to"];
        let (x0, z0) = (from[0].as_f64().unwrap(), from[2].as_f64().unwrap());
        let (x1, z1) = (m["to"][0].as_f64().unwrap(), m["to"][2].as_f64().unwrap());
        assert_eq!(z1, -16.0);
        let slope = (x1 - x0) / (z0 - z1);
        assert!((slope - 0.5 / 16.0).abs() < 1e-9, "{from} {m}");
    }
    let post = query(&doc, json!({"query": "cam_post", "setup": 1}));
    let text = post["text"].as_str().unwrap();
    assert!(!text.contains("G76"), "{text}");
    assert!(text.contains("G32 X"), "{text}");
    // The deepest pass: NPT's 0.8 P with the 0.05 tip's correction.
    let deepest_end = passes.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let depth = 0.8 * 1.814 + (0.033 * 1.814 - 0.05);
    assert!((10.5 - deepest_end - depth).abs() < 1e-3, "{passes:?}");
}
