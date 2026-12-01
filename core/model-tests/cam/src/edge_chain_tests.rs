// SPDX-License-Identifier: MIT
//! Select Chain (`cam_edge_chain`): one edge picked stands for the loop of
//! the level face beside it that holds it, in order round the loop: the
//! slot's four edges for one of the slot's, the outside's for one of the
//! outside's; an edge beside no level face is refused in words. On the
//! mock kernel: the box's top with a slot's loop in its boundary.

use serde_json::{Value, json};

use mitcad_model::kernel::{Curve3, Plane};
use mitcad_model::testing::MockKernel;
use mitcad_model::{Document, EdgeName, FaceName};
use mitcad_model_api::DocumentApi;

use super::{command, query, router};

const TOP: &str = "F1:top";

/// A loop of lines through `points` at z 10, each edge between `TOP` and
/// a side face of `feature`, listed starting at `first`.
fn loop_edges(feature: &str, points: &[[f64; 2]], first: usize) -> Vec<(EdgeName, Curve3)> {
    let top: FaceName = TOP.parse().unwrap();
    let n = points.len();
    (0..n)
        .map(|k| (k + first) % n)
        .map(|i| {
            let side: FaceName = format!("{feature}:side{i}").parse().unwrap();
            let (a, b) = (points[i], points[(i + 1) % n]);
            (
                EdgeName::new(top.clone(), side),
                Curve3::Line {
                    start: [a[0], a[1], 10.0],
                    end: [b[0], b[1], 10.0],
                },
            )
        })
        .collect()
}

fn plate() -> Document<MockKernel> {
    let kernel = MockKernel::default();
    kernel.measures_selections.set(true);
    kernel.side_planes.borrow_mut().insert(
        TOP.into(),
        Plane {
            origin: [0.0, 0.0, 10.0],
            normal: [0.0, 0.0, 1.0],
        },
    );
    // The boundary lists the loops mixed: the slot's from its third edge.
    let mut boundary = loop_edges(
        "F1",
        &[[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]],
        0,
    );
    let slot = loop_edges(
        "F9",
        &[[10.0, 10.0], [30.0, 10.0], [30.0, 20.0], [10.0, 20.0]],
        2,
    );
    boundary.splice(2..2, slot);
    kernel
        .face_boundaries
        .borrow_mut()
        .insert(TOP.into(), boundary);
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

fn chain(doc: &Document<MockKernel>, edge: &str) -> Value {
    query(
        doc,
        json!({"query": "cam_edge_chain", "setup": 1, "body": "F1.b0", "edge": edge}),
    )
}

fn edge(feature: &str, side: usize) -> String {
    let side: FaceName = format!("{feature}:side{side}").parse().unwrap();
    EdgeName::new(TOP.parse().unwrap(), side).to_string()
}

#[test]
fn one_edge_stands_for_its_loop_in_order() {
    let doc = plate();
    let answer = chain(&doc, &edge("F9", 1));
    assert_eq!(answer["face"], TOP);
    let want: Vec<String> = [1, 2, 3, 0].iter().map(|&i| edge("F9", i)).collect();
    assert_eq!(answer["edges"], json!(want), "{answer}");
    let answer = chain(&doc, &edge("F1", 3));
    let want: Vec<String> = [3, 0, 1, 2].iter().map(|&i| edge("F1", i)).collect();
    assert_eq!(answer["edges"], json!(want), "{answer}");
}

#[test]
fn an_edge_beside_no_level_face_is_refused() {
    let doc = plate();
    let request = json!({"query": "cam_edge_chain", "setup": 1, "body": "F1.b0",
        "edge": "E{F1:side0|F1:side1}"});
    let e = doc.query(&request.to_string()).unwrap_err().to_string();
    assert!(
        e.contains("The edge borders no face level with the work plane"),
        "{e}"
    );
}
