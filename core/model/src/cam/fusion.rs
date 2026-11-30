// SPDX-License-Identifier: MIT
//! Fusion's tool libraries read into a machine's tools: the `.json` a
//! library is exported as, or a `.tools` file (a zip with `tools.json`).
//! Each milling tool becomes a [`CamTool`] in millimetres:
//!
//! - its kind: flat, ball and bull nose end mills (the corner radius
//!   `RE`), chamfer mills (twice the half angle `TA`, the tip diameter),
//!   drills and spot drills (the point angle `SIG`), face mills as flat end
//!   mills;
//! - its sizes: the cutting diameter `DC`, the shank `SFDM` when it
//!   differs, the flute length `LCF`, the stick-out from the holder `LB`
//!   (else the overall length `OAL`) and the flutes `NOF`;
//! - its name (the description, else the product id), its holder's name
//!   and its first preset's speed, feed and plunge feed (`n`, `v_f`,
//!   `v_f_plunge`), converted from inches when the library is in inches.
//!
//! Tool numbers: Fusion's `post-process.number` when it is free, else the
//! next free number, never one of `taken` (the machine's own) nor one
//! given to another tool read here. What is not read is said in words:
//! holders, lathe tools, tapered mills (MitCad has no tapered tools, and
//! a tapered mill cut as a straight one would rub the wall above its
//! tip), probes and the rest.

use serde_json::Value;

use super::{CamTool, ToolKind};
use crate::cam::engine::Cutting;

/// A tool of the library that was not read, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

/// The tools read from a Fusion tool library file's bytes, and those
/// left out.
pub fn read_fusion_tools(bytes: &[u8], taken: &[u32]) -> Result<(Vec<CamTool>, Vec<Skipped>), String> {
    let text = if bytes.starts_with(b"PK") {
        let archive = mitcad_zip::Archive::new(bytes.to_vec())
            .map_err(|e| format!("The .tools file cannot be opened: {e:?}"))?;
        let name = archive
            .entries()
            .iter()
            .map(|e| e.name.clone())
            .find(|n| n.to_ascii_lowercase().ends_with(".json"))
            .ok_or_else(|| "The .tools file holds no tool library.".to_owned())?;
        archive
            .read_by_name_with_limit(&name, 64 << 20)
            .map_err(|e| format!("The .tools file cannot be read: {e:?}"))?
    } else {
        bytes.to_vec()
    };
    let value: Value = serde_json::from_slice(&text)
        .map_err(|e| format!("This is not a Fusion tool library: {e}"))?;
    let entries = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "This is not a Fusion tool library: it has no tools (data).".to_owned())?;
    let mut tools: Vec<CamTool> = Vec::new();
    let mut skipped = Vec::new();
    for entry in entries {
        let name = tool_name(entry);
        match fusion_tool(entry) {
            Ok(mut tool) => {
                let used = |n: u32| taken.contains(&n) || tools.iter().any(|t| t.number == n);
                let wanted = entry
                    .pointer("/post-process/number")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| (1..=999).contains(n) && !used(*n));
                let number = match wanted {
                    Some(n) => n,
                    None => match (1..=999).find(|n| !used(*n)) {
                        Some(n) => n,
                        None => {
                            skipped.push(Skipped {
                                name,
                                reason: "no tool number is free (1 to 999)".to_owned(),
                            });
                            continue;
                        }
                    },
                };
                tool.number = number;
                match tool.check() {
                    Ok(()) => tools.push(tool),
                    Err(reason) => skipped.push(Skipped { name, reason }),
                }
            }
            Err(reason) => skipped.push(Skipped { name, reason }),
        }
    }
    Ok((tools, skipped))
}

fn tool_name(entry: &Value) -> String {
    let text = |key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let name = text("description")
        .or_else(|| text("product-id"))
        .unwrap_or_else(|| "A tool".to_owned());
    name.chars().take(80).collect()
}

fn fusion_tool(entry: &Value) -> Result<CamTool, String> {
    let kind = entry.get("type").and_then(Value::as_str).unwrap_or_default();
    let scale = match entry.get("unit").and_then(Value::as_str) {
        Some("inches") => 25.4,
        _ => 1.0,
    };
    let geometry = entry.get("geometry").cloned().unwrap_or(Value::Null);
    let number = |key: &str| geometry.get(key).and_then(Value::as_f64);
    let length = |key: &str| number(key).map(|v| round(v * scale));
    let shape = match kind {
        "flat end mill" | "face mill" | "slot mill" => ToolKind::Flat,
        "ball end mill" | "lollipop mill" => ToolKind::Ball,
        "bull nose end mill" | "radius mill" => match length("RE") {
            Some(r) if r > 0.0 => ToolKind::Bull { corner_radius: r },
            _ => ToolKind::Flat,
        },
        "chamfer mill" | "engrave mill" => ToolKind::Chamfer {
            angle: number("TA").map_or(90.0, |a| 2.0 * a),
            tip_diameter: length("tip-diameter").unwrap_or(0.0),
        },
        "drill" | "spot drill" | "center drill" => ToolKind::Drill {
            point_angle: number("SIG").unwrap_or(118.0),
        },
        "tapered mill" => {
            return Err("a tapered mill: MitCad has no tapered tools yet".to_owned());
        }
        "holder" => return Err("a holder, not a tool".to_owned()),
        "probe" => return Err("a probe, not a cutting tool".to_owned()),
        k if k.starts_with("turning") || k.starts_with("boring") || k.contains("thread") => {
            return Err(format!("a lathe tool ({k}): add it with Add Tool…"));
        }
        k => return Err(format!("a {k}: not read")),
    };
    let diameter = length("DC").ok_or_else(|| "it has no cutting diameter (DC)".to_owned())?;
    let flute_length = length("LCF").unwrap_or(diameter * 3.0);
    let stick_out = length("LB")
        .or_else(|| length("OAL"))
        .unwrap_or(flute_length);
    let shank_diameter = length("SFDM").filter(|s| (s - diameter).abs() > 1e-6);
    let flutes = number("NOF")
        .filter(|n| *n >= 1.0)
        .map_or(2, |n| n.round() as u32);
    let holder = entry
        .pointer("/holder/description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(80).collect::<String>());
    // The first preset: Fusion's feeds are per minute in the library's
    // unit.
    let cutting = entry
        .pointer("/start-values/presets/0")
        .and_then(|p| {
            let rpm = p.get("n").and_then(Value::as_f64)?;
            let feed = p.get("v_f").and_then(Value::as_f64)? * scale;
            let plunge = p
                .get("v_f_plunge")
                .and_then(Value::as_f64)
                .map_or(feed / 2.0, |f| f * scale);
            (rpm > 0.0 && feed > 0.0 && plunge > 0.0).then(|| Cutting {
                spindle_rpm: rpm.round(),
                feed: round(feed),
                plunge_feed: round(plunge),
            })
        });
    Ok(CamTool {
        number: 1,
        name: tool_name(entry),
        shape,
        diameter,
        shank_diameter,
        flute_length,
        length: stick_out,
        flutes,
        holder,
        cutting,
        mount: None,
        insert: None,
    })
}

/// Millimetres to 0.1 µm: inches converted without float noise.
fn round(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn library() -> Vec<u8> {
        json!({"version": 14, "data": [
            {"type": "flat end mill", "unit": "inches", "description": "1/4\" compression",
             "geometry": {"DC": 0.25, "LCF": 1, "LB": 1.5, "OAL": 2.5, "NOF": 2, "SFDM": 0.25},
             "holder": {"description": "Maritool CAT40-ER32"},
             "post-process": {"number": 1},
             "start-values": {"presets": [{"name": "Wood", "n": 16000.000000000002, "v_f": 140, "v_f_plunge": 80}]}},
            {"type": "bull nose end mill", "unit": "inches", "description": "cove nose",
             "geometry": {"DC": 0.25, "LCF": 1, "LB": 1.5, "NOF": 2, "RE": 0.0625},
             "post-process": {"number": 1}},
            {"type": "chamfer mill", "unit": "millimeters", "description": "V 90",
             "geometry": {"DC": 12, "LCF": 6, "LB": 30, "NOF": 2, "TA": 45, "tip-diameter": 0.2},
             "post-process": {"number": 0}},
            {"type": "tapered mill", "unit": "inches", "description": "1 degree taper",
             "geometry": {"DC": 0.0625, "TA": 1}},
            {"type": "holder", "description": "TTS set screw"}
        ]})
        .to_string()
        .into_bytes()
    }

    #[test]
    fn a_fusion_library_reads_into_tools_in_millimetres() {
        let (tools, skipped) = read_fusion_tools(&library(), &[3]).unwrap();
        assert_eq!(tools.len(), 3, "{tools:?}");
        let flat = &tools[0];
        assert_eq!(flat.number, 1);
        assert_eq!(flat.shape, ToolKind::Flat);
        assert_eq!(flat.diameter, 6.35);
        assert_eq!(flat.flute_length, 25.4);
        assert_eq!(flat.length, 38.1);
        assert_eq!(flat.shank_diameter, None);
        assert_eq!(flat.holder.as_deref(), Some("Maritool CAT40-ER32"));
        let cutting = flat.cutting.as_ref().unwrap();
        assert_eq!(cutting.spindle_rpm, 16000.0);
        assert_eq!(cutting.feed, 3556.0);
        assert_eq!(cutting.plunge_feed, 2032.0);
        // Number 1 is taken by the first: the next free, never 3 (taken).
        assert_eq!(tools[1].number, 2);
        assert_eq!(tools[1].shape, ToolKind::Bull { corner_radius: 1.5875 });
        assert_eq!(tools[2].number, 4);
        assert_eq!(
            tools[2].shape,
            ToolKind::Chamfer {
                angle: 90.0,
                tip_diameter: 0.2
            }
        );
        let reasons: Vec<&str> = skipped.iter().map(|s| s.reason.as_str()).collect();
        assert_eq!(
            reasons,
            ["a tapered mill: MitCad has no tapered tools yet", "a holder, not a tool"]
        );
    }

    #[test]
    fn a_tools_file_is_a_zip_of_the_library() {
        let zip = mitcad_zip::stored_zip(&[("tools.json", library().as_slice())]);
        let (tools, _) = read_fusion_tools(&zip, &[]).unwrap();
        assert_eq!(tools.len(), 3);
        assert!(read_fusion_tools(b"{}", &[]).unwrap_err().contains("not a Fusion tool library"));
    }
}
