// SPDX-License-Identifier: MIT
//! A quick job without a model: a lathe setup in a design with no bodies
//! takes the bar of its size (`lathe.stock_diameter`, `stock_length`) as
//! its part, faced by the stock in front of its face, and its roughing and
//! finishing follow a points profile.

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

/// A two-axis lathe on a Fanuc control: a turning tool and a parting
/// blade.
fn lathe() -> Value {
    json!({
        "id": "lathe",
        "machine": {
            "name": "Lathe",
            "controller": "fanuc_turning",
            "travel": {"min": [-5, 0, -300], "max": [150, 0, 200]},
            "spindle": {"min_rpm": 50, "max_rpm": 3000, "nose_diameter": 0, "nose_length": 0},
            "max_feed": 5000,
            "rapid_feed": 20000,
            "lathe": {"turret_stations": 8, "chuck_diameter": 160, "chuck_length": 50}
        },
        "tools": {"tools": [
            {"number": 1, "name": "Turning", "shape": {"kind": "turning", "nose_radius": 0.4},
             "diameter": 20, "flute_length": 3, "length": 30},
            {"number": 2, "name": "Parting", "shape": {"kind": "parting", "width": 3},
             "diameter": 20, "flute_length": 25, "length": 30}
        ]}
    })
}

/// A pin from a 30 mm bar, 60 long with 1 mm to face: 20 mm with a
/// chamfer to -25, 26 mm to -40, out to the bar.
fn pin() -> Value {
    json!([
        {"x": 0, "z": 0}, {"x": 20, "z": 0, "corner": 1, "chamfer": true},
        {"x": 20, "z": -25}, {"x": 26, "z": -25}, {"x": 26, "z": -40}, {"x": 30, "z": -40}])
}

/// An empty design with the lathe and a setup on the bar alone.
fn quick_job() -> Document<MockKernel> {
    let mut doc = Document::new(MockKernel::default());
    command(
        &mut doc,
        json!({"cmd": "cam_machine_put", "machine": lathe()}),
    );
    command(
        &mut doc,
        json!({"cmd": "cam_setup_add", "setup": {
            "stock": {"kind": "around_bodies", "top": 1},
            "post": {"canned_cycles": true},
            "lathe": {"program_number": 3001, "stock_diameter": 30, "stock_length": 60,
                      "profiles": [{"id": 1, "name": "Pin", "points": pin()}]}
        }}),
    );
    for operation in [
        json!({"kind": {"type": "turn_face"}, "tool": 1}),
        json!({"kind": {"type": "turn_rough", "side": "outside"}, "tool": 1, "stock_to_leave": 0.2}),
        json!({"kind": {"type": "turn_finish", "side": "outside"}, "tool": 1}),
    ] {
        command(
            &mut doc,
            json!({"cmd": "cam_operation_add", "setup": 1, "operation": operation}),
        );
    }
    doc
}

/// The moves of one operation of the setup's toolpaths.
fn moves(paths: &Value, op: u64) -> Vec<Value> {
    paths["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == json!(op))
        .unwrap()["toolpath"]["moves"]
        .as_array()
        .unwrap()
        .clone()
}

/// The smallest radius a toolpath reaches between two Z.
fn lowest(moves: &[Value], z: std::ops::RangeInclusive<f64>) -> f64 {
    moves
        .iter()
        .filter(|m| z.contains(&m["to"][2].as_f64().unwrap()))
        .map(|m| m["to"][0].as_f64().unwrap())
        .fold(f64::INFINITY, f64::min)
}

/// The bar alone is the part: faced by the stock in front of its face,
/// roughed and finished to the points profile, posted as G71 and G70,
/// simulated against the profile; a roughing or finishing without a
/// profile is refused in words.
#[test]
fn a_bar_alone_is_turned_to_a_points_profile() {
    let mut doc = quick_job();
    let setups = query(&doc, json!({"query": "cam_setups"}));
    let work = &setups["setups"][0]["work"];
    let part = &work["turning"]["part"];
    assert_eq!(
        part["outside"],
        json!([{"bulge": 0.0, "x": 0.0, "z": 0.0}, {"bulge": 0.0, "x": 15.0, "z": 0.0},
               {"bulge": 0.0, "x": 15.0, "z": -59.0}]),
        "{work}"
    );
    assert_eq!(part["stock_face"], json!(1.0), "{work}");
    assert_eq!(work["turning"]["stock_back"], json!(-59.0), "{work}");
    let (facing, roughing, finishing) = (2, 3, 4);

    // Without a profile only the facing has something to cut.
    let generated = command(&mut doc, json!({"cmd": "cam_generate", "setup": 1}));
    let ops = generated["setups"][0]["operations"].as_array().unwrap();
    assert_eq!(ops[0]["state"], json!("up_to_date"), "{generated}");
    for op in &ops[1..] {
        assert_eq!(
            op["error"],
            json!("The setup has no model: choose a points profile as the operation's Geometry."),
            "{generated}"
        );
    }

    for op in [roughing, finishing] {
        command(
            &mut doc,
            json!({"cmd": "cam_operation_edit", "operation": op, "changes": {
                "turning": {"profile": 1}}}),
        );
    }
    let generated = command(&mut doc, json!({"cmd": "cam_generate", "setup": 1}));
    for op in generated["setups"][0]["operations"].as_array().unwrap() {
        assert_eq!(op["state"], json!("up_to_date"), "{op}");
    }
    let paths = query(&doc, json!({"query": "cam_toolpaths", "setup": 1}));
    // The face cut at Z 0 over the centre, from the stock's face at 1.
    let face = moves(&paths, facing);
    assert!(
        face.iter()
            .any(|m| m["to"][2] == json!(0.0) && m["to"][0].as_f64().unwrap() < 0.0),
        "{face:?}"
    );
    // The 20 mm and 26 mm diameters with the roughing's allowance, then
    // finished (radii).
    let (rough, finish) = (moves(&paths, roughing), moves(&paths, finishing));
    assert!(
        (lowest(&rough, -24.95..=-1.39) - 10.2).abs() < 0.01,
        "{rough:?}"
    );
    assert!(
        (lowest(&finish, -24.95..=-1.39) - 10.0).abs() < 0.01,
        "{finish:?}"
    );
    assert!(
        (lowest(&rough, -40.0..=-25.39) - 13.2).abs() < 0.01,
        "{rough:?}"
    );
    assert!(
        (lowest(&finish, -40.0..=-25.39) - 13.0).abs() < 0.01,
        "{finish:?}"
    );

    let post = query(&doc, json!({"query": "cam_post", "setup": 1}));
    let text = post["text"].as_str().unwrap();
    assert!(text.starts_with("%\nO3001 (SETUP 1)\n"), "{text}");
    assert!(text.contains("G71 P1000 Q1010 U0.4 W0.1 F0.25\n"), "{text}");
    assert!(text.contains("G70 P1000 Q1010\n"), "{text}");

    // Simulated against the profile: no gouge, no rapid through the
    // stock, nothing left but the nose's radius in the shoulder's corner.
    let sim = query(&doc, json!({"query": "cam_simulate", "setup": 1}));
    assert!(
        sim["gouges"].as_array().unwrap().is_empty(),
        "{}",
        sim["gouges"]
    );
    assert!(
        sim["rapid_cuts"].as_array().unwrap().is_empty(),
        "{}",
        sim["rapid_cuts"]
    );
    assert!(sim["left"].as_f64().unwrap() < 0.41, "{}", sim["left"]);
    assert_eq!(sim["solid"]["gouge"], json!(0.0));
}

/// Without a model the setup needs the bar's diameter and length, and the
/// bar must be longer than the stock to face; a tube's bore is its own.
#[test]
fn a_setup_without_a_model_needs_the_bars_size() {
    let mut doc = quick_job();
    let lathe = |changes: Value| json!({"cmd": "cam_setup_edit", "setup": 1, "changes": {"lathe": changes}});
    let error = |doc: &Document<MockKernel>| {
        query(doc, json!({"query": "cam_setups"}))["setups"][0]["work"]["error"].clone()
    };
    command(&mut doc, lathe(json!({"stock_diameter": 30})));
    assert_eq!(
        error(&doc),
        json!(
            "The setup has no bodies to turn: draw the part, or give the bar's diameter and length and follow points profiles."
        )
    );
    command(
        &mut doc,
        lathe(json!({"stock_diameter": 30, "stock_length": 1})),
    );
    assert_eq!(
        error(&doc),
        json!("The bar must be longer than the stock in front of its face.")
    );
    // A tube: the bore from the face, the outside from the bore out.
    command(
        &mut doc,
        lathe(json!({"stock_diameter": 30, "stock_length": 60, "stock_bore": 10})),
    );
    let part =
        query(&doc, json!({"query": "cam_setups"}))["setups"][0]["work"]["turning"]["part"].clone();
    assert_eq!(
        part["inside"],
        json!([{"bulge": 0.0, "x": 5.0, "z": 0.0}, {"bulge": 0.0, "x": 5.0, "z": -59.0}]),
        "{part}"
    );
    assert_eq!(
        part["outside"][0],
        json!({"bulge": 0.0, "x": 5.0, "z": 0.0}),
        "{part}"
    );
}
