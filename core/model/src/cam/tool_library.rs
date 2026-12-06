// SPDX-License-Identifier: MIT
//! Standard tool libraries and tool cribs (docs/cam.md, "Standard tool
//! libraries and tool cribs").
//!
//! - A **standard library** is a file of tools without numbers,
//!   `cam/tools/<id>.json` beside the machine files, in the user's library
//!   folder (which may be a folder the shop shares) or a project's:
//!   `{"format": "mitcad-cam-tool-library", "version": N, "name": "Shop
//!   library", "tools": [{"id": "t-…", "version": 3, "tool": {…}}]}`. A
//!   tool's `id` is made once and never changes; its `version` counts its
//!   edits. The file's `version` counts its saves: a save names the version
//!   it read, and one made elsewhere in between refuses it (two people on
//!   a shared folder).
//! - A **tool crib** is a machine file's numbered tools, as before; an
//!   entry taken from a library names it (`source`: library, file, tool,
//!   version) and keeps some fields as its own (`own`), which an update
//!   from the library leaves alone. A tool without `source` is the
//!   machine's only, as every tool was before.
//! - **Library changed**: a crib entry whose library tool differs from it
//!   in a field it does not keep as its own. An update shows those fields
//!   first and changes nothing by itself; a design's copy follows its
//!   crib the same way ([`crate::document`], `cam_design_tool_changes`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::library::{CamLibrary, MAX_FILE};
use super::{CamTool, MAX_NAME, ToolSource, valid_id};
use crate::sha256::Sha256;

/// The `format` of a standard library's file.
pub const TOOL_LIBRARY_FORMAT: &str = "mitcad-cam-tool-library";
/// The standard libraries' folder in a library folder.
pub const TOOL_LIBRARIES_DIR: &str = "cam/tools";
/// The most tools a standard library holds.
pub const MAX_LIBRARY_TOOLS: usize = 5000;

/// The fields a crib entry may keep as its own, in the order an update's
/// changes are listed: what an update from the library copies unless the
/// entry keeps it. The number, a lathe's mount and offset and the source
/// are the crib's always.
pub const OWN_FIELDS: &[&str] = &[
    "name",
    "shape",
    "diameter",
    "shank_diameter",
    "flute_length",
    "flutes",
    "neck",
    "tool_material",
    "catalog",
    "holder",
    "length",
    "cutting",
];

/// A tool of a standard library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryTool {
    pub id: String,
    #[serde(default)]
    pub version: u32,
    /// The tool; its number means nothing in a library (0).
    pub tool: CamTool,
}

/// A standard library's file as it is written.
#[derive(Serialize, Deserialize)]
struct ToolLibraryFile {
    format: String,
    #[serde(default)]
    version: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    tools: Vec<LibraryTool>,
}

/// A standard library read from its file.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolLibrary {
    pub library: CamLibrary,
    /// Its file's name without `.json`.
    pub id: String,
    pub name: String,
    pub version: u32,
    pub path: PathBuf,
    pub tools: Vec<LibraryTool>,
}

impl ToolLibrary {
    pub fn get(&self, id: &str) -> Option<&LibraryTool> {
        self.tools.iter().find(|t| t.id == id)
    }
}

/// A new tool id: `t-` and 12 hexadecimal digits of a hash of the time,
/// the process and a counter.
pub fn new_tool_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seed = format!(
        "{nanos}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    format!("t-{}", &Sha256::of(seed.as_bytes()).to_string()[..12])
}

/// Whether a text is a tool id: `t-` and 1 to 62 letters, digits, `_` or
/// `-` (a machine id's characters).
pub fn valid_tool_id(id: &str) -> bool {
    id.starts_with("t-") && id.len() > 2 && valid_id(id)
}

/// A tool as a library keeps it: no number, no source, nothing of its own
/// and no lathe mount or offset.
pub fn as_library_tool(tool: &CamTool) -> CamTool {
    let mut kept = tool.clone();
    kept.number = 0;
    kept.source = None;
    kept.own.clear();
    kept.mount = None;
    kept.offset = None;
    kept
}

/// What is wrong with a library tool, in words (checked as a numbered
/// milling tool).
pub fn check_library_tool(tool: &LibraryTool) -> Result<(), String> {
    if !valid_tool_id(&tool.id) {
        return Err(format!("“{}” is not a tool id.", tool.id));
    }
    if tool.tool.shape.is_turning() {
        return Err("A standard library holds milling tools only.".to_owned());
    }
    let mut numbered = tool.tool.clone();
    numbered.number = 1;
    numbered
        .check()
        .map_err(|e| e.replacen("Tool 1", &format!("The library's tool {}", tool.id), 1))
}

/// A standard library's file read: its version, name and tools.
pub fn parse_tool_library(text: &str) -> Result<(u32, String, Vec<LibraryTool>), String> {
    let file: ToolLibraryFile =
        serde_json::from_str(text).map_err(|e| format!("not a tool library: {e}"))?;
    if file.format != TOOL_LIBRARY_FORMAT {
        return Err(format!("not a tool library: its format is {}", file.format));
    }
    check_tools(&file.tools)?;
    Ok((file.version, file.name, file.tools))
}

fn check_tools(tools: &[LibraryTool]) -> Result<(), String> {
    if tools.len() > MAX_LIBRARY_TOOLS {
        return Err(format!(
            "A standard library holds at most {MAX_LIBRARY_TOOLS} tools."
        ));
    }
    for (i, t) in tools.iter().enumerate() {
        check_library_tool(t)?;
        if tools[..i].iter().any(|o| o.id == t.id) {
            return Err(format!("Two tools have the id {}.", t.id));
        }
    }
    Ok(())
}

/// A standard library's file text.
pub fn tool_library_text(name: &str, version: u32, tools: &[LibraryTool]) -> String {
    let file = ToolLibraryFile {
        format: TOOL_LIBRARY_FORMAT.to_owned(),
        version,
        name: name.to_owned(),
        tools: tools.to_vec(),
    };
    let mut text = serde_json::to_string_pretty(&file).expect("a tool library always serializes");
    text.push('\n');
    text
}

/// The standard libraries of a library folder, and what could not be read.
/// Links are not followed; files larger than [`MAX_FILE`] are left out.
pub fn read_tool_libraries(library: CamLibrary, folder: &Path) -> (Vec<ToolLibrary>, Vec<String>) {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    let Ok(entries) = std::fs::read_dir(folder.join(TOOL_LIBRARIES_DIR)) else {
        return (out, problems);
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        if !valid_id(id) || !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        if !entry.metadata().is_ok_and(|m| m.len() <= MAX_FILE) {
            problems.push(format!("{}: {name} is too large", library.id()));
            continue;
        }
        let parsed = std::fs::read_to_string(entry.path())
            .map_err(|e| e.to_string())
            .and_then(|text| parse_tool_library(&text));
        match parsed {
            Ok((version, title, tools)) => out.push(ToolLibrary {
                library,
                id: id.to_owned(),
                name: if title.trim().is_empty() {
                    id.to_owned()
                } else {
                    title
                },
                version,
                path: entry.path(),
                tools,
            }),
            Err(e) => problems.push(format!("{}: {name}: {e}", library.id())),
        }
    }
    (out, problems)
}

/// The version of the file at `path` as it is now (0 when there is none or
/// it cannot be read), read by `parse`.
pub(crate) fn current_version(path: &Path, parse: impl Fn(&str) -> Option<u32>) -> u32 {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| parse(&text))
        .unwrap_or(0)
}

/// Refuses a save of a file another save changed since it was read: the
/// version read (`expected`, 0 for a file that must be new) and the
/// version the file has now.
pub(crate) fn check_expected(what: &str, expected: Option<u32>, now: u32) -> Result<(), String> {
    match expected {
        Some(0) if now > 0 => Err(format!("{what} exists already.")),
        Some(e) if e != now => Err(format!(
            "{what} was changed elsewhere since you opened it (it is at version {now}, you had \
             {e}): open it again and repeat the change."
        )),
        _ => Ok(()),
    }
}

/// Writes a standard library as `id` in a library folder: the next version
/// of its file, version 1 of a new one; refused when the file's version is
/// no longer `expected` ([`check_expected`]). Returns the file and version.
pub fn write_tool_library(
    folder: &Path,
    id: &str,
    name: &str,
    tools: &[LibraryTool],
    expected: Option<u32>,
) -> Result<(PathBuf, u32), String> {
    if !valid_id(id) {
        return Err(
            "A library's id is 1 to 64 letters, digits, underscores or hyphens.".to_owned(),
        );
    }
    if name.chars().count() > MAX_NAME {
        return Err("The library's name is too long.".to_owned());
    }
    check_tools(tools)?;
    let dir = folder.join(TOOL_LIBRARIES_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| format!("The library folder cannot be made: {e}"))?;
    let path = dir.join(format!("{id}.json"));
    let now = current_version(&path, |t| parse_tool_library(t).ok().map(|(v, _, _)| v));
    check_expected(&format!("The tool library {id}"), expected, now)?;
    let version = now + 1;
    crate::file::write_atomically(&path, tool_library_text(name, version, tools).as_bytes())
        .map_err(|e| format!("The tool library cannot be written: {e}"))?;
    Ok((path, version))
}

/// Takes a standard library's file out of a library folder.
pub fn remove_tool_library(folder: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("The library has no such tool library.".to_owned());
    }
    let path = folder.join(TOOL_LIBRARIES_DIR).join(format!("{id}.json"));
    if !path.is_file() {
        return Err("The library has no such tool library.".to_owned());
    }
    std::fs::remove_file(&path).map_err(|e| format!("The tool library cannot be taken out: {e}"))
}

// Crib entries and their library tools.

/// A standard library's tool, by where it is (`cam_crib_add`'s `from`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryToolRef {
    /// `user` or `project`.
    pub library: String,
    /// The library file's id.
    pub file: String,
    /// The tool's id.
    pub tool: String,
}

/// A field where a crib entry (or a design's tool) and what it follows
/// differ.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldChange {
    pub field: String,
    /// The value it has (null: none).
    pub now: Value,
    /// The value an update would give it.
    pub then: Value,
    /// Kept as the entry's own: an update leaves it.
    pub own: bool,
}

/// How a crib entry stands to its library tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CribStatus {
    /// The machine's tool only (no source).
    CribOnly,
    /// As its library tool, but for its own values.
    UpToDate,
    /// Its library tool differs in a field it does not keep.
    LibraryChanged,
    /// Its library or its library tool is gone; it works as before.
    LibraryToolGone,
}

/// The fields of [`OWN_FIELDS`] of a tool, as its JSON has them (absent:
/// null).
fn fields(tool: &CamTool) -> Map<String, Value> {
    let value = serde_json::to_value(tool).unwrap_or(Value::Null);
    OWN_FIELDS
        .iter()
        .map(|f| {
            (
                (*f).to_owned(),
                value.get(*f).cloned().unwrap_or(Value::Null),
            )
        })
        .collect()
}

/// The fields where `now` differs from `then`, with whether `now` keeps
/// each as its own.
pub fn differences(now: &CamTool, then: &CamTool) -> Vec<FieldChange> {
    let (a, b) = (fields(now), fields(then));
    OWN_FIELDS
        .iter()
        .filter(|f| a[**f] != b[**f])
        .map(|f| FieldChange {
            field: (*f).to_owned(),
            now: a[*f].clone(),
            then: b[*f].clone(),
            own: now.own.iter().any(|o| o == f),
        })
        .collect()
}

/// The fields a library tool gives as a default a crib usually has its
/// own of: a library tool without one leaves the crib's as it is (user
/// 2026-12-07: holder and stick-out are library defaults that cribs
/// usually own; speeds and feeds alike).
pub const MACHINE_DEFAULTS: &[&str] = &["holder", "cutting"];

/// The fields where a crib entry differs from its library tool, leaving
/// out a [`MACHINE_DEFAULTS`] field the library tool has not got.
pub fn library_differences(entry: &CamTool, library_tool: &CamTool) -> Vec<FieldChange> {
    let then = fields(library_tool);
    differences(entry, library_tool)
        .into_iter()
        .filter(|c| !(MACHINE_DEFAULTS.contains(&c.field.as_str()) && then[&c.field].is_null()))
        .collect()
}

/// How a crib entry stands to its library tool (`library_tool`: the tool
/// its source names, if that is still there), and the fields that differ.
pub fn crib_status(
    entry: &CamTool,
    library_tool: Option<&LibraryTool>,
) -> (CribStatus, Vec<FieldChange>) {
    if entry.source.is_none() {
        return (CribStatus::CribOnly, Vec::new());
    }
    let Some(found) = library_tool else {
        return (CribStatus::LibraryToolGone, Vec::new());
    };
    let changes = library_differences(entry, &found.tool);
    let status = if changes.iter().any(|c| !c.own) {
        CribStatus::LibraryChanged
    } else {
        CribStatus::UpToDate
    };
    (status, changes)
}

/// A crib entry updated from its library tool: every field it does not
/// keep as its own takes the library's value (a field the library tool has
/// not got is taken away, but for the [`MACHINE_DEFAULTS`]); the number, mount, offset, insert and own
/// fields stay; the source names the library tool's version.
pub fn updated_entry(entry: &CamTool, library_tool: &LibraryTool) -> Result<CamTool, String> {
    let mut value = serde_json::to_value(entry).map_err(|e| e.to_string())?;
    let then = fields(&library_tool.tool);
    let object = value.as_object_mut().expect("a tool is an object");
    for field in OWN_FIELDS {
        if entry.own.iter().any(|o| o == field) {
            continue;
        }
        match &then[*field] {
            Value::Null if MACHINE_DEFAULTS.contains(field) => {}
            Value::Null => {
                object.remove(*field);
            }
            v => {
                object.insert((*field).to_owned(), v.clone());
            }
        }
    }
    let mut out: CamTool = serde_json::from_value(value).map_err(|e| e.to_string())?;
    if let Some(source) = &mut out.source {
        source.version = library_tool.version;
    }
    Ok(out)
}

/// A new crib entry from a library tool: the tool as the library has it,
/// numbered, naming where it came from.
pub fn crib_entry(
    library_tool: &LibraryTool,
    library: CamLibrary,
    file: &str,
    number: u32,
) -> CamTool {
    let mut tool = as_library_tool(&library_tool.tool);
    tool.number = number;
    tool.source = Some(ToolSource {
        library: library.id().to_owned(),
        file: file.to_owned(),
        tool: library_tool.id.clone(),
        version: library_tool.version,
    });
    tool
}

/// A crib entry edited (`edited`, as the editor sent it, which knows
/// nothing of sources) over the entry it replaces (`previous`, same
/// number): it keeps the previous entry's source, and a field the edit
/// changed becomes its own, unless it now has the library tool's value
/// (`library_tool`, when known), which gives it back to the library.
/// Fields the edit left keep what they were.
pub fn edited_entry(
    previous: &CamTool,
    mut edited: CamTool,
    library_tool: Option<&LibraryTool>,
) -> CamTool {
    edited.source = previous.source.clone();
    edited.own = previous.own.clone();
    if edited.source.is_none() {
        edited.own.clear();
        return edited;
    }
    let (before, after) = (fields(previous), fields(&edited));
    let library = library_tool.map(|t| fields(&t.tool));
    for field in OWN_FIELDS {
        if before[*field] == after[*field] {
            continue;
        }
        let back_to_library = library.as_ref().is_some_and(|l| l[*field] == after[*field]);
        edited.own.retain(|o| o != field);
        if !back_to_library {
            edited.own.push((*field).to_owned());
        }
    }
    // In OWN_FIELDS' order.
    edited
        .own
        .sort_by_key(|f| OWN_FIELDS.iter().position(|o| o == f));
    edited
}

/// A field given back to the library (`back to library value`): the
/// entry takes the library tool's value for it and keeps it no longer.
pub fn entry_back_to_library(
    entry: &CamTool,
    library_tool: &LibraryTool,
    field: &str,
) -> Result<CamTool, String> {
    if !OWN_FIELDS.contains(&field) {
        return Err(format!("“{field}” is no tool field."));
    }
    let mut keep = entry.clone();
    keep.own.retain(|o| o != field);
    // Every other field stays as it is: kept as own for the update, then
    // given back as it was.
    let others: Vec<String> = OWN_FIELDS
        .iter()
        .filter(|f| **f != field)
        .map(|f| (*f).to_owned())
        .collect();
    let mut temporary = keep.clone();
    temporary.own = others;
    let mut out = updated_entry(&temporary, library_tool)?;
    out.own = keep.own;
    if let (Some(s), Some(e)) = (&mut out.source, &entry.source) {
        s.version = e.version;
    }
    Ok(out)
}

#[cfg(test)]
#[path = "tool_library_tests.rs"]
mod tool_library_tests;
