// SPDX-License-Identifier: MIT
//! The holder library (TL6a, `designs/MitCad holder library - plan.md`)
//! through the JSON api: `cam_holders` lists the common holders and makes
//! one from a name, `cam_tool_put` keeps a library holder by its name as
//! the library writes it and refuses a name that makes none, any other
//! holder named in words is kept as before, `cam_tool_shape` gives a
//! milling tool's holder and a note when its shank does not fit, and the
//! holder changes no G-code.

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

fn refused(doc: &mut Document<MockKernel>, command: Value) -> String {
    match doc.command(&command.to_string()) {
        Ok(result) => panic!("{command} was taken: {result}"),
        Err(e) => e.to_string(),
    }
}

fn query_refused(doc: &Document<MockKernel>, query: Value) -> String {
    match doc.query(&query.to_string()) {
        Ok(answer) => panic!("{query} was answered: {answer}"),
        Err(e) => e.to_string(),
    }
}

/// A BT40 mill with a 10 mm flat end mill, on the mock kernel's box with
/// one setup.
fn mill() -> Document<MockKernel> {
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
                "machine": {
                    "name": "BT40 mill", "controller": "linuxcnc",
                    "travel": {"min": [0, 0, -400], "max": [800, 500, 0]},
                    "spindle": {"min_rpm": 100, "max_rpm": 8000,
                                "nose_diameter": 100, "nose_length": 80},
                    "max_feed": 10000, "rapid_feed": 12000,
                    "tool_changer": {"kind": "manual"}
                },
                "tools": {"tools": [
                    {"number": 1, "name": "10 mm flat end mill", "shape": {"kind": "flat"},
                     "diameter": 10, "flute_length": 22, "length": 40,
                     "cutting": {"spindle_rpm": 6000, "feed": 900, "plunge_feed": 300}}
                ]}
            }},
            {"cmd": "cam_setup_add", "setup": {}},
        ]),
    );
    doc
}

fn tool(holder: &str) -> Value {
    json!({"number": 1, "name": "10 mm flat end mill", "shape": {"kind": "flat"},
           "diameter": 10, "flute_length": 22, "length": 40, "holder": holder,
           "cutting": {"spindle_rpm": 6000, "feed": 900, "plunge_feed": 300}})
}

fn put(doc: &mut Document<MockKernel>, holder: &str) -> Value {
    command(
        doc,
        json!({"cmd": "cam_tool_put", "machine": "mill", "tool": tool(holder)}),
    )["tool"]
        .clone()
}

#[test]
fn the_library_lists_the_common_holders_and_makes_one_from_a_name() {
    let doc = mill();
    let all = query(&doc, json!({"query": "cam_holders"}));
    let names: Vec<&str> = all["holders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["name"].as_str().unwrap())
        .collect();
    for wanted in [
        "BT30-ER20-60",
        "BT40-ER32-70",
        "BT40-DC16-82",
        "BT50-ER40-100",
        "TTS-ER20-52",
    ] {
        assert!(names.contains(&wanted), "{wanted}");
    }
    let tapers: Vec<&str> = all["tapers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(tapers, ["BT30", "BT40", "BT50", "TTS"]);
    assert_eq!(all["systems"][4]["name"], json!("ER32"));
    assert_eq!(all["systems"][4]["grips"], json!([2.0, 20.0]));

    let one = query(
        &doc,
        json!({"query": "cam_holders", "name": "bt40 er32 85"}),
    );
    assert_eq!(one["holder"]["name"], json!("BT40-ER32-85"));
    assert_eq!(one["holder"]["kind"], json!("collet_chuck"));
    assert_eq!(one["holder"]["gauge_length"], json!(85.0));
    assert_eq!(
        one["holder"]["profile"].as_array().unwrap().last(),
        Some(&json!([0.0, 85.0]))
    );
    assert_eq!(
        query_refused(&doc, json!({"query": "cam_holders", "name": "Shrink fit"})),
        "Shrink fit is not a holder of the holder library: name it as taper, system and gauge length, such as BT40-ER32-70."
    );
    assert_eq!(
        query_refused(
            &doc,
            json!({"query": "cam_holders", "name": "BT40-ER32-50"})
        ),
        "A BT40 ER32 holder needs a gauge length of 63.5 to 400 mm."
    );
}

#[test]
fn a_library_holder_is_kept_by_its_name_and_other_names_as_before() {
    let mut doc = mill();
    assert_eq!(
        put(&mut doc, "bt40 er32 70")["holder"],
        json!("BT40-ER32-70")
    );
    assert_eq!(
        put(&mut doc, "BT40 shell mill arbor")["holder"],
        json!("BT40 shell mill arbor"),
        "a name in words that starts like a taper is a free name only when it makes no system"
    );
    assert_eq!(put(&mut doc, "ER32 collet")["holder"], json!("ER32 collet"));
    assert_eq!(
        refused(
            &mut doc,
            json!({"cmd": "cam_tool_put", "machine": "mill", "tool": tool("BT30-ER50-100")})
        ),
        "Tool 1: The holder library has no ER50 on BT30: it has ER11, ER16, ER20, ER25, ER32, APU13."
    );
}

#[test]
fn the_tool_shape_gives_the_holder_and_says_when_the_shank_does_not_fit() {
    let doc = mill();
    let shape = query(
        &doc,
        json!({"query": "cam_tool_shape", "tool": tool("BT40-ER32-70")}),
    );
    assert_eq!(shape["tool_holder"]["name"], json!("BT40-ER32-70"));
    assert_eq!(shape["tool_holder"]["profile"][1], json!([25.0, 0.0]));
    assert_eq!(shape["holder_note"], Value::Null);

    let mut big = tool("BT40-ER16-70");
    big["shank_diameter"] = json!(12);
    let shape = query(&doc, json!({"query": "cam_tool_shape", "tool": big}));
    assert_eq!(
        shape["holder_note"],
        json!("BT40-ER16-70 grips shanks of 1 to 10 mm, not 12 mm.")
    );

    let shape = query(
        &doc,
        json!({"query": "cam_tool_shape", "tool": tool("Shrink fit")}),
    );
    assert_eq!(shape["tool_holder"], Value::Null);
    assert_eq!(
        shape["holder_note"],
        json!(
            "Shrink fit is not in the holder library: the simulation draws the machine's spindle nose above the tool."
        )
    );
    let shape = query(&doc, json!({"query": "cam_tool_shape", "tool": tool("")}));
    assert_eq!(
        (shape["tool_holder"].clone(), shape["holder_note"].clone()),
        (Value::Null, Value::Null)
    );
}

#[test]
fn the_holder_changes_no_g_code() {
    let mut doc = mill();
    command(
        &mut doc,
        json!({"cmd": "cam_operation_add", "setup": 1, "operation": {
            "kind": {"type": "drill"}, "tool": 1, "depths": {"bottom": -2},
            "inputs": [{"kind": "point", "at": {"point": [20, 15, 10]}}]}}),
    );
    let before = query(&doc, json!({"query": "cam_post", "setup": 1}));
    put(&mut doc, "BT40-ER32-70");
    let after = query(&doc, json!({"query": "cam_post", "setup": 1}));
    assert!(
        before["text"].as_str().is_some_and(|g| !g.is_empty()),
        "{before}"
    );
    assert_eq!(before["text"], after["text"]);
}
