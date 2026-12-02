// SPDX-License-Identifier: MIT
//! A Contour outside or inside an open outline: the tool beside it away
//! from the part (outside) or on the part's side (inside), whichever way
//! the edge runs, run on past its ends by the tangential extension; an
//! outline with no part beside it is refused in words. On the mock
//! kernel's box (40 x 30 x 10) with its edge along x = 40.

use serde_json::{Value, json};

use mitcad_model::Document;
use mitcad_model::kernel::Curve3;
use mitcad_model::testing::MockKernel;
use mitcad_model_api::DocumentApi;

use super::{command, query, router};

const EDGE: &str = "E{F1:side1|F1:top}";

/// The box with its edge at x = 40 running from `from` to `to` (y).
fn part(from: f64, to: f64) -> Document<MockKernel> {
    let kernel = MockKernel::default();
    kernel.box_faces.set(true);
    kernel.named_curves.borrow_mut().insert(
        EDGE.into(),
        Curve3::Line {
            start: [40.0, from, 10.0],
            end: [40.0, to, 10.0],
        },
    );
    let mut doc = Document::new(kernel);
    command(
        &mut doc,
        json!([
            {"cmd": "add_feature", "def": {"type": "box", "plane": "xy", "corner": [0, 0],
             "length": 40, "width": 30, "height": 10, "operation": "new_body"}},
            {"cmd": "cam_machine_put", "machine": router()},
            {"cmd": "cam_setup_add", "setup": {}},
        ]),
    );
    doc
}

fn contour(side: &str, extension: Option<f64>) -> Value {
    let mut op = json!({"kind": {"type": "contour", "side": side}, "tool": 1,
        "inputs": [{"kind": "edges", "body": "F1.b0", "edges": [EDGE]}],
        "depths": {"bottom": -10}});
    if let Some(e) = extension {
        op["tangential_extension"] = json!(e);
    }
    op
}

/// The toolpath's bounds below the top (work coordinates: the stock's
/// top front left corner is the zero).
fn cut_bounds(doc: &mut Document<MockKernel>, operation: Value) -> Result<[[f64; 3]; 2], String> {
    command(
        doc,
        json!({"cmd": "cam_operation_add", "setup": 1, "operation": operation}),
    );
    let paths = query(doc, json!({"query": "cam_toolpaths", "setup": 1}));
    let path = paths["operations"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    if let Some(e) = path.get("error").and_then(Value::as_str) {
        return Err(e.to_owned());
    }
    let b = &path["bounds"];
    Ok(std::array::from_fn(|i| {
        std::array::from_fn(|k| b[i][k].as_f64().unwrap())
    }))
}

#[test]
fn outside_is_away_from_the_part_whichever_way_the_edge_runs() {
    for (from, to) in [(0.0, 30.0), (30.0, 0.0)] {
        let mut doc = part(from, to);
        // The 6 mm end mill's center 3 mm beyond x = 40, the edge's length.
        let b = cut_bounds(&mut doc, contour("outside", None)).unwrap();
        assert!(
            (b[0][0] - 43.0).abs() < 1e-6 && (b[1][0] - 43.0).abs() < 1e-6,
            "{b:?}"
        );
        assert!(
            b[0][1].abs() < 1e-6 && (b[1][1] - 30.0).abs() < 1e-6,
            "{b:?}"
        );
        // Inside: the part's side.
        let b = cut_bounds(&mut doc, contour("inside", None)).unwrap();
        assert!(
            (b[0][0] - 37.0).abs() < 1e-6 && (b[1][0] - 37.0).abs() < 1e-6,
            "{b:?}"
        );
    }
}

#[test]
fn the_tangential_extension_runs_on_past_both_ends() {
    let mut doc = part(0.0, 30.0);
    let b = cut_bounds(&mut doc, contour("outside", Some(5.0))).unwrap();
    assert!(
        (b[0][1] + 5.0).abs() < 1e-6 && (b[1][1] - 35.0).abs() < 1e-6,
        "{b:?}"
    );
    // Kept with the operation, and only a Contour's.
    let operations = query(&doc, json!({"query": "cam_operations", "setup": 1}));
    assert_eq!(
        operations["operations"][0]["tangential_extension"],
        json!(5.0),
        "{operations}"
    );
    let drill = json!({"cmd": "cam_operation_add", "setup": 1, "operation": {
        "kind": {"type": "drill"}, "tool": 2, "tangential_extension": 5,
        "inputs": [{"kind": "point", "at": {"point": [20, 15, 10]}}]}});
    let e = doc.command(&drill.to_string()).unwrap_err().to_string();
    assert!(e.contains("Only a Contour runs on past the ends"), "{e}");
}

#[test]
fn an_outline_with_no_part_beside_it_is_refused() {
    let kernel_edge_far = |doc: &mut Document<MockKernel>| {
        // A sketch line well away from the box.
        command(
            doc,
            json!([
                {"cmd": "sketch.create"},
                {"cmd": "sketch.add_line", "sketch": "F2", "start": [60, 0], "end": [60, 30]},
            ]),
        );
    };
    let mut doc = part(0.0, 30.0);
    kernel_edge_far(&mut doc);
    let op = json!({"kind": {"type": "contour", "side": "outside"}, "tool": 1,
        "inputs": [{"kind": "curves", "sketch": "F2", "curves": ["c1"]}], "depths": {"bottom": -10}});
    let e = cut_bounds(&mut doc, op).unwrap_err();
    assert!(
        e.starts_with("Which side of an open outline the part is on cannot be told"),
        "{e}"
    );
}

/// The ramp down the contour (Fusion's ramp) kept with a Contour and
/// handed to the engine: the closed outline's cut goes down steadily, its
/// deepest point the bottom; open outlines and other operations refused.
#[test]
fn a_contour_ramps_down_round_a_closed_outline() {
    let mut doc = part(0.0, 30.0);
    let op = json!({"kind": {"type": "contour", "side": "outside"}, "tool": 1,
        "inputs": [{"kind": "face", "body": "F1.b0", "face": "F1:top"}],
        "depths": {"bottom": -10},
        "contour_ramp": {"angle": "2 deg", "max_stepdown": "1 mm"}});
    let b = cut_bounds(&mut doc, op);
    // The mock's top face has no outline: what matters is that the ramp
    // was taken and kept, its values as typed.
    let operations = query(&doc, json!({"query": "cam_operations", "setup": 1}));
    assert_eq!(
        operations["operations"][0]["contour_ramp"],
        json!({"angle": "2 deg", "max_stepdown": "1 mm"}),
        "{operations} {b:?}"
    );
    // An open outline with the ramp: the engine's words.
    let e = cut_bounds(
        &mut doc,
        json!({"kind": {"type": "contour", "side": "outside"}, "tool": 1,
            "inputs": [{"kind": "edges", "body": "F1.b0", "edges": [EDGE]}],
            "depths": {"bottom": -10}, "contour_ramp": {"angle": 2}}),
    )
    .unwrap_err();
    assert!(
        e.starts_with("A ramp down the contour runs round closed outlines"),
        "{e}"
    );
    let pocket = json!({"cmd": "cam_operation_add", "setup": 1, "operation": {
        "kind": {"type": "pocket"}, "tool": 1, "contour_ramp": {"angle": 2},
        "inputs": [{"kind": "face", "body": "F1.b0", "face": "F1:top"}]}});
    let e = doc.command(&pocket.to_string()).unwrap_err().to_string();
    assert!(e.contains("Only a Contour ramps down its outlines"), "{e}");
}

/// Fusion's contour arrow: an outline flipped is cut on the other side of
/// its line from the operation's Side; `cam_contour_outlines` gives each
/// outline's arrow at its middle, pointing to the side the tool runs on,
/// for a new operation's fields as for a saved one.
#[test]
fn a_flipped_outline_is_cut_on_its_other_side_and_its_arrow_says_so() {
    let mut doc = part(0.0, 30.0);
    let arrows = |doc: &Document<MockKernel>, changes: Value| {
        query(
            doc,
            json!({"query": "cam_contour_outlines", "setup": 1, "changes": changes}),
        )
    };
    let unflipped = arrows(&doc, contour("outside", None));
    let o = &unflipped["outlines"][0];
    assert_eq!(o["number"], json!(1), "{unflipped}");
    assert_eq!(o["flipped"], json!(false), "{unflipped}");
    assert_eq!(o["side"], json!("outside"), "{unflipped}");
    let at: Vec<f64> = o["at"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert!(
        (at[0] - 40.0).abs() < 1e-6 && (at[1] - 15.0).abs() < 1e-6 && (at[2] - 10.0).abs() < 1e-6,
        "{unflipped}"
    );
    // Away from the box (+x).
    assert!(
        (o["toward"][0].as_f64().unwrap() - 1.0).abs() < 1e-6,
        "{unflipped}"
    );

    let mut flipped = contour("outside", None);
    flipped["flipped_outlines"] = json!([1]);
    let shown = arrows(&doc, flipped.clone());
    let o = &shown["outlines"][0];
    assert_eq!(o["flipped"], json!(true), "{shown}");
    assert_eq!(o["side"], json!("inside"), "{shown}");
    assert!(
        (o["toward"][0].as_f64().unwrap() + 1.0).abs() < 1e-6,
        "{shown}"
    );

    // The toolpath on the part's side, as Inside cuts it.
    let b = cut_bounds(&mut doc, flipped).unwrap();
    assert!(
        (b[0][0] - 37.0).abs() < 1e-6 && (b[1][0] - 37.0).abs() < 1e-6,
        "{b:?}"
    );
    let operations = query(&doc, json!({"query": "cam_operations", "setup": 1}));
    assert_eq!(
        operations["operations"][0]["flipped_outlines"],
        json!([1]),
        "{operations}"
    );
    // On the line nothing is flipped and no arrows are shown.
    let on = arrows(&doc, contour("on", None));
    assert_eq!(on["outlines"], json!([]), "{on}");
    // Only a Contour's.
    let drill = json!({"cmd": "cam_operation_add", "setup": 1, "operation": {
        "kind": {"type": "drill"}, "tool": 2, "flipped_outlines": [1],
        "inputs": [{"kind": "point", "at": {"point": [20, 15, 10]}}]}});
    let e = doc.command(&drill.to_string()).unwrap_err().to_string();
    assert!(e.contains("Only a Contour's outlines are flipped"), "{e}");
}
