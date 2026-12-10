// SPDX-License-Identifier: MIT
//! Hole selection, finding the holes (H1a, `cam_holes`): every cylindrical
//! face of a mill setup's bodies whose axis lies along the setup's Z, in
//! work coordinates. A face whose material lies outside it is a hole's
//! wall, else a boss's. The pieces of a split face are one; coaxial walls
//! meeting end to end (a counterbore over its hole, the hole under a
//! counter-drill) are one hole with steps, its diameter the smallest. A
//! hole ends in a drill point when a cone on its axis meets its lowest
//! wall's bottom, else it is through when the material does not go on past
//! its bottom (the kernel's point test just under it on the axis; without
//! one, when it reaches the body's lowest point), else flat. It is partial
//! when its wall is not a whole turn (an open side at an edge), countersunk
//! when a cone meets its top, and open when a tool can come to it from
//! above (no material just over its top; without the point test, when its
//! top is the body's highest point, else not known). Holes with the same steps, end, sides
//! and kind make a group.

use std::str::FromStr;

use serde_json::{Value, json};

use super::super::{Document, ModelError, invalid};
use super::SetupFrame;
use crate::cam::outline::WorkFrame;
use std::borrow::Cow;

use crate::cam::{
    CamInput, CamOperation, CamOperationInput, CamSetup, HoleSelectMode, OperationKind, SetupRef,
    ValueKind,
};
use crate::datum::SurfaceGeometry;
use crate::features::OccurrencePath;
use crate::features::geom_ref::GeomRef;
use crate::ids::BodyUid;
use crate::kernel::Kernel;
use crate::topo::FaceName;
use crate::transform::Transform;

/// Lengths within this (mm) are the same: the axes of one hole, ends
/// that meet, diameters and depths of one group.
const SAME: f64 = 1e-3;
/// An axis this close to the work Z (cosine of 0.1°) is along it.
const ALONG_Z: f64 = 0.999_998_5;
/// A wall whose area is less than this share of a whole turn's is partial.
const WHOLE_TURN: f64 = 0.98;
/// Hole Selection on a lathe setup.
pub(super) const LATHE_SELECTION: &str =
    "Hole Selection finds holes in a mill setup's bodies: on a lathe pick the points.";
/// How far under a hole's bottom the point test looks (mm).
const UNDER: f64 = 0.02;

/// One step of a hole: a wall's diameter and its top and bottom (work Z).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoleStep {
    pub diameter: f64,
    pub top: f64,
    pub bottom: f64,
}

/// How a hole ends at its bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoleBottom {
    /// The material does not go on past it.
    Through,
    /// A flat floor (or one not known).
    Flat,
    /// A cone on its axis: a drill's point.
    DrillPoint,
}

impl HoleBottom {
    fn word(self) -> &'static str {
        match self {
            HoleBottom::Through => "through",
            HoleBottom::Flat => "flat",
            HoleBottom::DrillPoint => "drill_point",
        }
    }
}

/// A hole or a boss found in a setup's bodies.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundHole {
    pub body: BodyUid,
    /// The placement it is in (empty: the root's, or a component placed
    /// once).
    pub occurrence: OccurrencePath,
    /// The names of its walls' faces.
    pub faces: Vec<String>,
    /// Every name of those faces (a pick of one of them is this hole).
    pub aliases: Vec<FaceName>,
    /// A face of its smallest step's wall (a boss's largest): where a
    /// drill input points (its axis, its blind floor).
    pub drill_face: String,
    /// A hole (the material outside its walls), else a boss.
    pub hole: bool,
    /// Its axis in work X and Y.
    pub center: [f64; 2],
    /// A hole's smallest step, a boss's largest.
    pub diameter: f64,
    pub top: f64,
    pub bottom: f64,
    /// From the top down.
    pub steps: Vec<HoleStep>,
    /// A hole's end (a boss: none).
    pub end: Option<HoleBottom>,
    /// Its wall is not a whole turn.
    pub partial: bool,
    /// A cone at a hole's top.
    pub countersink: bool,
    /// No material over its top: a tool comes to it from the setup's side
    /// (None: not known, the kernel cannot test points).
    pub open: Option<bool>,
}

impl FoundHole {
    pub fn depth(&self) -> f64 {
        self.top - self.bottom
    }

    fn json(&self, id: usize) -> Value {
        let mut value = json!({
            "id": id,
            "kind": if self.hole { "hole" } else { "boss" },
            "body": self.body.to_string(),
            "faces": self.faces,
            "center": [round(self.center[0]), round(self.center[1])],
            "diameter": round(self.diameter),
            "top": round(self.top),
            "bottom": round(self.bottom),
            "depth": round(self.depth()),
            "end": self.end.map(HoleBottom::word),
            "partial": self.partial,
            "countersink": self.countersink,
            "open": self.open,
            "steps": self.steps.iter().map(|s| json!({
                "diameter": round(s.diameter), "top": round(s.top), "bottom": round(s.bottom)
            })).collect::<Vec<_>>(),
        });
        if !self.occurrence.is_empty() {
            value["occurrence"] = json!(self.occurrence.to_string());
        }
        value
    }
}

/// A length in mm in words: "6 mm", "6.35 mm".
fn length_words(v: f64) -> String {
    format!("{} mm", round(v))
}

/// To the micrometre, for the answer (the sums of placements leave
/// digits that mean nothing).
fn round(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

/// A cylindrical face (or the pieces of one) in work coordinates.
#[derive(Debug, Clone)]
struct Wall {
    names: Vec<String>,
    /// Every name of its faces, for a pick to match.
    aliases: Vec<FaceName>,
    center: [f64; 2],
    radius: f64,
    bottom: f64,
    top: f64,
    internal: bool,
    /// The faces' area (0: not known).
    area: f64,
    /// The ends lower and higher in work Z and the unit direction up the
    /// axis, in the body's own coordinates (for the point tests under and
    /// over it).
    low_end: [f64; 3],
    high_end: [f64; 3],
    up: [f64; 3],
}

/// A cone on an axis along the work Z: its radius at a work Z.
#[derive(Debug, Clone, Copy)]
struct Cone {
    center: [f64; 2],
    /// Radius `r0` at work Z `z0`, changing by `slope` per mm up.
    z0: f64,
    r0: f64,
    slope: f64,
}

impl Cone {
    fn radius_at(&self, z: f64) -> f64 {
        self.r0 + self.slope * (z - self.z0)
    }

    /// It is on the axis at `center` and meets a wall of `radius` at `z`,
    /// wider above (a drill point under a hole's bottom, a countersink over
    /// its top).
    fn meets(&self, center: [f64; 2], radius: f64, z: f64) -> bool {
        let tol = (radius * 0.01).max(SAME);
        same_axis(self.center, center)
            && (self.radius_at(z) - radius).abs() < tol
            && self.slope > 1e-9
    }
}

fn same_axis(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) < SAME
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let l = dot(v, v).sqrt();
    (l > 1e-12).then(|| [v[0] / l, v[1] / l, v[2] / l])
}

/// A body's walls and cones along the work Z.
fn walls_of<K: Kernel>(
    kernel: &K,
    shape: &K::Shape,
    placed: &Transform,
    frame: &WorkFrame,
) -> Result<(Vec<Wall>, Vec<Cone>), String> {
    let faces = kernel
        .faces(shape)
        .map_err(|e| format!("The setup's bodies' faces cannot be listed: {e}"))?;
    let work_point = |p: [f64; 3]| frame.to_work(placed.apply_point(p));
    let work_direction = |v: [f64; 3]| unit(frame.direction(placed.apply_vector(v)));
    let mut walls = Vec::new();
    let mut cones = Vec::new();
    for face in &faces {
        let Some(name) = face.names.iter().find_map(|n| FaceName::from_str(n).ok()) else {
            continue;
        };
        match face.surface.as_str() {
            "cylinder" => {
                let Ok(c) = kernel.face_cylinder(shape, &name) else {
                    continue;
                };
                let Some(d) = work_direction(c.axis.direction) else {
                    continue;
                };
                if d[2].abs() < ALONG_Z || !(c.radius > 0.0 && c.length > 0.0) {
                    continue;
                }
                let start = c.axis.origin;
                let end: [f64; 3] =
                    std::array::from_fn(|i| start[i] + c.axis.direction[i] * c.length);
                let (a, b) = (work_point(start), work_point(end));
                let (low, high, low_end, high_end) = if a[2] <= b[2] {
                    (a, b, start, end)
                } else {
                    (b, a, end, start)
                };
                let up_body = unit(if a[2] <= b[2] {
                    c.axis.direction
                } else {
                    [
                        -c.axis.direction[0],
                        -c.axis.direction[1],
                        -c.axis.direction[2],
                    ]
                })
                .unwrap_or([0.0, 0.0, 1.0]);
                walls.push(Wall {
                    names: vec![face.names[0].clone()],
                    aliases: face
                        .names
                        .iter()
                        .filter_map(|n| FaceName::from_str(n).ok())
                        .collect(),
                    center: [low[0], low[1]],
                    radius: c.radius,
                    bottom: low[2],
                    top: high[2],
                    internal: c.internal,
                    area: face.area.max(0.0),
                    low_end,
                    high_end,
                    up: up_body,
                });
            }
            "cone" => {
                let Ok(SurfaceGeometry::Cone {
                    origin,
                    axis,
                    radius,
                    half_angle,
                }) = kernel.face_geometry(shape, &name)
                else {
                    continue;
                };
                let Some(d) = work_direction(axis) else {
                    continue;
                };
                if d[2].abs() < ALONG_Z {
                    continue;
                }
                let o = work_point(origin);
                // The radius grows along the axis: up the work Z when the
                // axis points up.
                let slope = half_angle.tan() * d[2].signum();
                cones.push(Cone {
                    center: [o[0], o[1]],
                    z0: o[2],
                    r0: radius,
                    slope,
                });
            }
            _ => {}
        }
    }
    Ok((walls, cones))
}

/// The pieces of a split face as one wall: same axis, radius and side,
/// overlapping along the axis.
fn join_pieces(mut walls: Vec<Wall>) -> Vec<Wall> {
    let mut joined: Vec<Wall> = Vec::new();
    walls.sort_by(|a, b| a.bottom.total_cmp(&b.bottom));
    'next: for w in walls {
        for j in joined.iter_mut() {
            if j.internal == w.internal
                && same_axis(j.center, w.center)
                && (j.radius - w.radius).abs() < SAME
                && w.bottom < j.top - SAME
                && w.top > j.bottom + SAME
            {
                j.names.extend(w.names);
                j.aliases.extend(w.aliases);
                j.area += w.area;
                if w.top > j.top {
                    j.top = w.top;
                    j.high_end = w.high_end;
                }
                continue 'next;
            }
        }
        joined.push(w);
    }
    joined
}

impl<K: Kernel> Document<K> {
    /// The holes and bosses of a mill setup's bodies (H1a), in the order:
    /// holes before bosses, by diameter, then from the highest top, then
    /// by Y and X.
    pub(super) fn cam_holes(
        &self,
        setup: &CamSetup,
        sf: &SetupFrame,
    ) -> Result<Vec<FoundHole>, String> {
        let kernel = self.kernel();
        let mut found = Vec::new();
        for (body, placed, occurrence) in self.cam_setup_bodies_at(setup)? {
            let Some(shape) = self.body_shape(body) else {
                continue;
            };
            let (walls, cones) = walls_of(kernel, shape, &placed, &sf.frame)?;
            let walls = join_pieces(walls);
            // The body's lowest and highest work Z, when the kernel cannot
            // test points.
            let span = kernel.bounding_box(shape).ok().flatten().map(|b| {
                let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
                for i in 0..8 {
                    let p = [
                        if i & 1 == 0 { b.min[0] } else { b.max[0] },
                        if i & 2 == 0 { b.min[1] } else { b.max[1] },
                        if i & 4 == 0 { b.min[2] } else { b.max[2] },
                    ];
                    let z = sf.frame.to_work(placed.apply_point(p))[2];
                    low = low.min(z);
                    high = high.max(z);
                }
                (low, high)
            });
            // Chains of coaxial walls of one side meeting end to end (or
            // across a cone between them), from the top down.
            let mut used = vec![false; walls.len()];
            let mut order: Vec<usize> = (0..walls.len()).collect();
            order.sort_by(|&a, &b| walls[b].top.total_cmp(&walls[a].top));
            for &first in &order {
                if used[first] {
                    continue;
                }
                used[first] = true;
                let mut chain = vec![first];
                loop {
                    let last = &walls[*chain.last().unwrap_or(&first)];
                    let next = order.iter().copied().find(|&k| {
                        let w = &walls[k];
                        !used[k]
                            && w.internal == last.internal
                            && same_axis(w.center, last.center)
                            && (w.top - last.bottom).abs() < SAME.max(gap_cone(&cones, last, w))
                    });
                    let Some(k) = next else { break };
                    used[k] = true;
                    chain.push(k);
                }
                let steps: Vec<HoleStep> = chain
                    .iter()
                    .map(|&k| HoleStep {
                        diameter: 2.0 * walls[k].radius,
                        top: walls[k].top,
                        bottom: walls[k].bottom,
                    })
                    .collect();
                let first_wall = &walls[chain[0]];
                let last_wall = &walls[*chain.last().unwrap_or(&chain[0])];
                let hole = first_wall.internal;
                let diameters = steps.iter().map(|s| s.diameter);
                let diameter = if hole {
                    diameters.fold(f64::INFINITY, f64::min)
                } else {
                    diameters.fold(0.0, f64::max)
                };
                let partial = chain.iter().any(|&k| {
                    let w = &walls[k];
                    let whole = std::f64::consts::TAU * w.radius * (w.top - w.bottom);
                    w.area > 0.0 && w.area < WHOLE_TURN * whole
                });
                let (top, bottom) = (first_wall.top, last_wall.bottom);
                let end = hole.then(|| {
                    if cones
                        .iter()
                        .any(|c| c.meets(last_wall.center, last_wall.radius, bottom))
                    {
                        HoleBottom::DrillPoint
                    } else if self.cam_hole_open(shape, last_wall, false, span) == Some(true) {
                        HoleBottom::Through
                    } else {
                        HoleBottom::Flat
                    }
                });
                let countersink = hole
                    && cones
                        .iter()
                        .any(|c| c.meets(first_wall.center, first_wall.radius, top));
                // (A countersink's cone is over a hole's top wall.)
                let open = if countersink {
                    Some(true)
                } else {
                    self.cam_hole_open(shape, first_wall, true, span)
                };
                let drill_wall = chain
                    .iter()
                    .copied()
                    .min_by(|&a, &b| {
                        let (ra, rb) = (walls[a].radius, walls[b].radius);
                        if hole {
                            ra.total_cmp(&rb)
                        } else {
                            rb.total_cmp(&ra)
                        }
                    })
                    .unwrap_or(chain[0]);
                found.push(FoundHole {
                    body,
                    occurrence: occurrence.clone(),
                    drill_face: walls[drill_wall].names[0].clone(),
                    faces: chain.iter().flat_map(|&k| walls[k].names.clone()).collect(),
                    aliases: chain
                        .iter()
                        .flat_map(|&k| walls[k].aliases.clone())
                        .collect(),
                    hole,
                    center: first_wall.center,
                    diameter,
                    top,
                    bottom,
                    steps,
                    end,
                    partial,
                    countersink,
                    open,
                });
            }
        }
        found.sort_by(|a, b| {
            b.hole
                .cmp(&a.hole)
                .then(a.diameter.total_cmp(&b.diameter))
                .then(b.top.total_cmp(&a.top))
                .then(a.center[1].total_cmp(&b.center[1]))
                .then(a.center[0].total_cmp(&b.center[0]))
        });
        Ok(found)
    }

    /// Whether there is no material past a wall's end (`above`: its top,
    /// else its bottom): for a hole the point on its axis just past it (a
    /// floor thinner than that is a break-out), for a boss a point just
    /// outside its wall there; without the kernel's point test, yes when
    /// the end is the body's highest or lowest point, else not known.
    fn cam_hole_open(
        &self,
        shape: &K::Shape,
        wall: &Wall,
        above: bool,
        span: Option<(f64, f64)>,
    ) -> Option<bool> {
        let (end, step) = if above {
            (wall.high_end, UNDER)
        } else {
            (wall.low_end, -UNDER)
        };
        let mut probe: [f64; 3] = std::array::from_fn(|i| end[i] + wall.up[i] * step);
        if !wall.internal {
            // Beside the boss, any way square to its axis, back inside its
            // height.
            let side = unit(cross(wall.up, [1.0, 0.0, 0.0]))
                .or_else(|| unit(cross(wall.up, [0.0, 1.0, 0.0])))
                .unwrap_or([1.0, 0.0, 0.0]);
            let off = wall.radius + UNDER;
            probe = std::array::from_fn(|i| end[i] + side[i] * off - wall.up[i] * step);
        }
        match self.kernel().points_inside(shape, &[probe]) {
            Ok(inside) => inside.first().map(|inside| !inside),
            Err(_) => span
                .is_some_and(|(low, high)| {
                    if above {
                        wall.top >= high - SAME
                    } else {
                        wall.bottom <= low + SAME
                    }
                })
                .then_some(true),
        }
    }

    /// The holes a drilling's Hole Selection (H1b) adds to its picks: the
    /// indices in `holes` of the picked holes and of the added ones, in
    /// that order. A pick that is no hole's wall (a sketch point, an
    /// edge) is drilled but compares with nothing. A found blind hole
    /// the drilling's Bottom would go deeper than is refused (the drill's
    /// point may go past a drill point's wall by its own length).
    pub(super) fn cam_hole_selection(
        &self,
        setup: &CamSetup,
        op: &CamOperation,
        holes: &[FoundHole],
    ) -> Result<(Vec<usize>, Vec<usize>), String> {
        let picked: Vec<usize> = op
            .inputs
            .iter()
            .filter_map(|input| {
                let CamInput::Point {
                    at: GeomRef::Face { body, face },
                    occurrence,
                } = input
                else {
                    return None;
                };
                holes.iter().position(|h| {
                    h.hole
                        && h.body == *body
                        && (occurrence.is_empty() || h.occurrence == *occurrence)
                        && h.aliases.iter().any(|n| n.matches(face))
                })
            })
            .collect();
        let OperationKind::Drill {
            holes: Some(rule),
            tip_through,
            break_through,
            ..
        } = &op.kind
        else {
            return Ok((picked, Vec::new()));
        };
        rule.check()?;
        let min = self.cam_value(&rule.min, ValueKind::Length)?;
        let max = self.cam_value(&rule.max, ValueKind::Length)?;
        if let (Some(min), Some(max)) = (min, max)
            && min > max + SAME
        {
            return Err(
                "Hole Selection's smallest diameter is larger than its largest.".to_owned(),
            );
        }
        let compares =
            rule.mode == HoleSelectMode::SameDiameter || rule.same_depth || rule.same_top;
        if compares && picked.is_empty() {
            return Err(if rule.mode == HoleSelectMode::SameDiameter {
                "Same Diameter takes the diameter of a picked hole: pick a hole's wall."
            } else {
                "Only Same Hole Depth and Only Same Z Top compare with a picked hole: pick a hole's wall."
            }
            .to_owned());
        }
        let near = |a: f64, b: f64| (a - b).abs() < SAME;
        let like = |c: &FoundHole, p: &FoundHole| {
            (rule.mode != HoleSelectMode::SameDiameter || near(c.diameter, p.diameter))
                && (!rule.same_depth || near(c.depth(), p.depth()))
                && (!rule.same_top || near(c.top, p.top))
        };
        let in_range = |c: &FoundHole| {
            rule.mode != HoleSelectMode::DiameterRange
                || (min.is_none_or(|m| c.diameter >= m - SAME)
                    && max.is_none_or(|m| c.diameter <= m + SAME))
        };
        let added: Vec<usize> = (0..holes.len())
            .filter(|i| !picked.contains(i))
            .filter(|&i| {
                let c = &holes[i];
                // Never a hole under material or not known to be open.
                c.hole
                    && c.open == Some(true)
                    && (rule.partial || !c.partial)
                    && in_range(c)
                    && (!compares || picked.iter().any(|&p| like(c, &holes[p])))
            })
            .collect();
        // The tip's lowest Z with a Bottom given (Auto Bottom takes the
        // blind walls' shared floor itself).
        if let Some(bottom) = self.cam_value(&op.depths.bottom, ValueKind::Length)? {
            let point = setup
                .machine
                .as_deref()
                .and_then(|m| self.state.cam.machine(m))
                .and_then(|m| m.tools.get(op.tool))
                .map_or(0.0, super::drill_point_length);
            let tip = if *tip_through {
                bottom
                    - point
                    - self
                        .cam_value(break_through, ValueKind::Length)?
                        .unwrap_or(0.0)
            } else {
                bottom
            };
            for &i in &added {
                let h = &holes[i];
                let allowed = match h.end {
                    Some(HoleBottom::Through) | None => continue,
                    Some(HoleBottom::DrillPoint) => h.bottom - point,
                    Some(HoleBottom::Flat) => h.bottom,
                };
                if tip < allowed - SAME {
                    return Err(format!(
                        "Hole Selection found a hole {} deep at X{} Y{}: the drilling's Bottom goes deeper. \
                         Tick Only Same Hole Depth, or set the Bottom.",
                        length_words(h.depth()),
                        round(h.center[0]),
                        round(h.center[1]),
                    ));
                }
            }
        }
        Ok((picked, added))
    }

    /// `op` with the holes its Hole Selection finds added to its inputs
    /// (H1b), as Generate, Auto Bottom and the panel's values read it;
    /// itself when it has none.
    pub(super) fn cam_op_with_holes<'a>(
        &self,
        setup: &CamSetup,
        sf: &SetupFrame,
        op: &'a CamOperation,
    ) -> Result<Cow<'a, CamOperation>, String> {
        let OperationKind::Drill { holes: Some(_), .. } = &op.kind else {
            return Ok(Cow::Borrowed(op));
        };
        if self.cam_on_lathe(setup) {
            return Err(LATHE_SELECTION.to_owned());
        }
        let found = self.cam_holes(setup, sf)?;
        let (_, added) = self.cam_hole_selection(setup, op, &found)?;
        let mut op = op.clone();
        for i in added {
            let h = &found[i];
            let face = FaceName::from_str(&h.drill_face)
                .map_err(|_| format!("A found hole's face {} has no name.", h.drill_face))?;
            op.inputs.push(CamInput::Point {
                at: GeomRef::Face { body: h.body, face },
                occurrence: h.occurrence.clone(),
            });
        }
        Ok(Cow::Owned(op))
    }

    /// `cam_holes` (H1a): the holes and bosses of a mill setup's bodies
    /// along its Z, and their groups.
    /// With a drilling (`operation` edited with `changes`, or a new one's
    /// `changes`), also `drilled`: `{picked, added}` the ids of the holes
    /// it picks and its Hole Selection adds, or `{error}`.
    pub fn cam_holes_json(
        &self,
        setup: &SetupRef,
        operation: Option<u32>,
        changes: Option<CamOperationInput>,
    ) -> Result<Value, ModelError> {
        let index = self.cam_setup_index(setup)?;
        let setup = &self.state.cam.setups[index];
        if self.cam_on_lathe(setup) {
            return Err(invalid(
                "Holes are found in a mill setup's bodies: a lathe setup drills on its axis.",
            ));
        }
        let sf = self.cam_setup_frame(setup).map_err(invalid)?;
        let holes = self.cam_holes(setup, &sf).map_err(invalid)?;
        let mut answer = json!({
            "holes": holes.iter().enumerate().map(|(i, h)| h.json(i)).collect::<Vec<_>>(),
            "groups": groups(&holes),
        });
        if operation.is_some() || changes.is_some() {
            let op = self.cam_operation_with(setup, operation, changes.unwrap_or_default())?;
            answer["drilled"] = match self.cam_hole_selection(setup, &op, &holes) {
                Ok((picked, added)) => json!({"picked": picked, "added": added}),
                Err(e) => json!({"error": e}),
            };
        }
        Ok(answer)
    }
}

/// How far apart two coaxial walls may be and still be one hole: the
/// height of a cone on their axis that meets the upper wall's bottom and
/// the lower wall's top (a counter-drill's or a countersink's taper).
fn gap_cone(cones: &[Cone], upper: &Wall, lower: &Wall) -> f64 {
    cones
        .iter()
        .filter(|c| {
            let tol = (upper.radius * 0.01).max(SAME);
            same_axis(c.center, upper.center)
                && (c.radius_at(upper.bottom) - upper.radius).abs() < tol
                && (c.radius_at(lower.top) - lower.radius).abs() < tol
        })
        .map(|_| (upper.bottom - lower.top).abs() + SAME)
        .fold(0.0, f64::max)
}

/// Whether two holes are alike: the same kind, steps (diameters, tops and
/// bottoms), end, and whole or partial.
pub fn alike(a: &FoundHole, b: &FoundHole) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() < SAME;
    a.hole == b.hole
        && a.end == b.end
        && a.partial == b.partial
        && a.countersink == b.countersink
        && a.open == b.open
        && a.steps.len() == b.steps.len()
        && a.steps.iter().zip(&b.steps).all(|(s, t)| {
            near(s.diameter, t.diameter) && near(s.top, t.top) && near(s.bottom, t.bottom)
        })
}

/// Alike holes ([`alike`]), each group with its holes' ids (the order of
/// `holes`).
fn groups(holes: &[FoundHole]) -> Vec<Value> {
    let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
    for (i, h) in holes.iter().enumerate() {
        let same = |g: &FoundHole| alike(g, h);
        match groups.iter_mut().find(|(first, _)| same(&holes[*first])) {
            Some((_, members)) => members.push(i),
            None => groups.push((i, vec![i])),
        }
    }
    groups
        .into_iter()
        .map(|(first, members)| {
            let h = &holes[first];
            json!({
                "kind": if h.hole { "hole" } else { "boss" },
                "diameter": round(h.diameter),
                "depth": round(h.depth()),
                "top": round(h.top),
                "end": h.end.map(HoleBottom::word),
                "steps": h.steps.len(),
                "partial": h.partial,
                "count": members.len(),
                "holes": members,
            })
        })
        .collect()
}
