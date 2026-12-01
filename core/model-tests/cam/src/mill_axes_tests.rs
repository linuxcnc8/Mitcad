// SPDX-License-Identifier: MIT
//! A mill setup's work axes by its orientation (as Fusion's setup: Z and
//! X, Z and Y, X and Y given, the third following), a Y pick and a flip of
//! each given axis, through the JSON api on the mock kernel: the block
//! 40 x 30 x 10 on a router. A flip turns its axis and the one that
//! follows, so the axes stay right-handed, and the stock corners follow
//! the work axes. The axis that follows is neither picked nor flipped,
//! picks along each other are refused, and a lathe keeps its own axes.
//! A setup without any of it keeps its axes and its JSON as before.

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

fn refused(doc: &mut Document<MockKernel>, command: Value) -> String {
    match doc.command(&command.to_string()) {
        Ok(result) => panic!("{command} was taken: {result}"),
        Err(e) => e.to_string(),
    }
}

/// The block 40 x 30 x 10 from the origin with a router.
fn block() -> Document<MockKernel> {
    let mut doc = Document::new(MockKernel::default());
    command(
        &mut doc,
        json!([
            {"cmd": "sketch.create"},
            {"cmd": "sketch.add_rectangle", "sketch": "F1", "corner": [0, 0], "width": 40, "height": 30},
            {"cmd": "add_feature", "def": {"type": "extrude", "profiles": [{"sketch": "F1", "region": R}],
              "extent": {"type": "distance", "distance": 10}, "operation": "new_body"}},
            {"cmd": "cam_machine_put", "machine": {
                "id": "router",
                "machine": {
                    "name": "Router", "controller": "linuxcnc",
                    "travel": {"min": [0, 0, -120], "max": [600, 400, 0]},
                    "spindle": {"min_rpm": 1000, "max_rpm": 10000, "nose_diameter": 50, "nose_length": 80},
                    "max_feed": 5000, "rapid_feed": 6000, "tool_changer": {"kind": "manual"}
                },
                "tools": {"tools": [{"number": 1, "shape": {"kind": "flat"}, "diameter": 6,
                                     "flute_length": 18, "length": 25}]}
            }},
        ]),
    );
    doc
}

/// A setup with `wcs` on the block: its work (origin and axes, model
/// coordinates) and its stored `wcs`.
fn setup_work(wcs: Value) -> (Value, Value) {
    let mut doc = block();
    command(
        &mut doc,
        json!({"cmd": "cam_setup_add", "setup": {"machine": "router", "wcs": wcs}}),
    );
    let setups = query(&doc, json!({"query": "cam_setups"}));
    let setup = &setups["setups"][0];
    (setup["work"].clone(), setup["wcs"].clone())
}

fn vector(v: &Value) -> [f64; 3] {
    std::array::from_fn(|k| v[k].as_f64().unwrap())
}

#[track_caller]
fn axes_are(work: &Value, x: [f64; 3], y: [f64; 3], z: [f64; 3]) {
    assert!(work.get("error").is_none(), "{work}");
    for (key, want) in [("x", x), ("y", y), ("z", z)] {
        let got = vector(&work[key]);
        assert!(
            (0..3).all(|k| (got[k] - want[k]).abs() < 1e-9),
            "{key}: {got:?}, wanted {want:?} in {work}"
        );
    }
}

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn neg(v: [f64; 3]) -> [f64; 3] {
    v.map(|c| -c)
}

#[test]
fn no_orientation_keeps_the_design_axes_and_the_json() {
    let (work, wcs) = setup_work(json!({}));
    axes_are(&work, X, Y, Z);
    for key in ["orientation", "y", "flip_x", "flip_y", "flip_z"] {
        assert!(wcs.get(key).is_none(), "{key} written: {wcs}");
    }
}

#[test]
fn flips_of_z_and_x_turn_y_with_them() {
    let (work, wcs) = setup_work(json!({"flip_z": true}));
    axes_are(&work, X, neg(Y), neg(Z));
    assert_eq!(wcs["flip_z"], json!(true));
    let (work, _) = setup_work(json!({"flip_x": true}));
    axes_are(&work, neg(X), neg(Y), Z);
    let (work, _) = setup_work(json!({"flip_x": true, "flip_z": true}));
    axes_are(&work, neg(X), Y, neg(Z));
}

#[test]
fn z_and_y_takes_y_and_works_out_x() {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let (work, wcs) = setup_work(json!({"orientation": "z_and_y",
        "y": {"origin": [0, 0, 0], "direction": [1, 1, 0]}}));
    axes_are(&work, [s, -s, 0.0], [s, s, 0.0], Z);
    assert_eq!(wcs["orientation"], json!("z_and_y"));
    // Without a pick, the design's Y; a flip of Y turns X with it.
    let (work, _) = setup_work(json!({"orientation": "z_and_y"}));
    axes_are(&work, X, Y, Z);
    let (work, _) = setup_work(json!({"orientation": "z_and_y", "flip_y": true}));
    axes_are(&work, neg(X), neg(Y), Z);
    let (work, _) = setup_work(json!({"orientation": "z_and_y", "flip_z": true}));
    axes_are(&work, neg(X), Y, neg(Z));
}

#[test]
fn x_and_y_works_out_z() {
    // X along the design's X and Y up the design's Z: the tool along the
    // design's -Y (the block's front face up).
    let (work, _) = setup_work(json!({"orientation": "x_and_y", "x": "x", "y": "z"}));
    axes_are(&work, X, Z, neg(Y));
    let (work, _) =
        setup_work(json!({"orientation": "x_and_y", "x": "x", "y": "z", "flip_y": true}));
    axes_are(&work, X, neg(Z), Y);
    let (work, _) =
        setup_work(json!({"orientation": "x_and_y", "x": "x", "y": "z", "flip_x": true}));
    axes_are(&work, neg(X), Z, Y);
}

#[test]
fn the_stock_corner_follows_the_flipped_axes() {
    // The top's front left corner in the work axes: turned half round Z,
    // it is the design's corner at the highest X and Y.
    let (work, _) = setup_work(json!({"origin": {"kind": "stock", "corner": "top_front_left"}}));
    assert_eq!(vector(&work["origin"]), [0.0, 0.0, 10.0], "{work}");
    let (work, _) = setup_work(
        json!({"origin": {"kind": "stock", "corner": "top_front_left"}, "flip_x": true}),
    );
    assert_eq!(vector(&work["origin"]), [40.0, 30.0, 10.0], "{work}");
    // Upside down (Z flipped): the top is the design's bottom.
    let (work, _) = setup_work(
        json!({"origin": {"kind": "stock", "corner": "top_front_left"}, "flip_z": true}),
    );
    assert_eq!(vector(&work["origin"]), [0.0, 30.0, 0.0], "{work}");
}

#[test]
fn the_axis_that_follows_is_neither_picked_nor_flipped() {
    let mut doc = block();
    let add =
        |wcs: Value| json!({"cmd": "cam_setup_add", "setup": {"machine": "router", "wcs": wcs}});
    let cases = [
        (
            json!({"y": "y"}),
            "Y follows from Z and X: clear the Y pick",
        ),
        (
            json!({"flip_y": true}),
            "Y follows from Z and X: flip Z or X instead.",
        ),
        (
            json!({"orientation": "z_and_y", "x": "x"}),
            "X follows from Z and Y: clear the X pick",
        ),
        (
            json!({"orientation": "z_and_y", "flip_x": true}),
            "X follows from Z and Y: flip Z or Y instead.",
        ),
        (
            json!({"orientation": "x_and_y", "z": "z"}),
            "Z follows from X and Y: clear the Z pick",
        ),
        (
            json!({"orientation": "x_and_y", "flip_z": true}),
            "Z follows from X and Y: flip X or Y instead.",
        ),
    ];
    for (wcs, want) in cases {
        let e = refused(&mut doc, add(wcs.clone()));
        assert!(e.contains(want), "{wcs}: {e}");
    }
}

#[test]
fn picks_along_each_other_are_refused() {
    let (work, _) = setup_work(json!({"orientation": "x_and_y", "x": "x",
        "y": {"origin": [0, 0, 0], "direction": [-2, 0, 0]}}));
    assert_eq!(
        work["error"],
        json!("The work axes picked lie along each other: pick axes at right angles."),
        "{work}"
    );
    let (work, _) = setup_work(json!({"orientation": "z_and_y", "y": "z"}));
    assert!(
        work["error"]
            .as_str()
            .unwrap()
            .contains("lie along each other"),
        "{work}"
    );
}

#[test]
fn a_lathe_keeps_its_own_axes() {
    let mut doc = block();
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
            "tools": {"tools": [{"number": 1, "shape": {"kind": "turning", "nose_radius": 0.4},
                                 "diameter": 20, "flute_length": 3, "length": 30}]}
        }}),
    );
    for wcs in [json!({"flip_z": true}), json!({"orientation": "z_and_y"})] {
        let e = refused(
            &mut doc,
            json!({"cmd": "cam_setup_add", "setup": {"machine": "lathe", "wcs": wcs}}),
        );
        assert!(e.contains("A lathe's axes are its own"), "{e}");
    }
}
