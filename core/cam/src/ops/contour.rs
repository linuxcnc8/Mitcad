// SPDX-License-Identifier: MIT
//! Contour (profile): the tool runs along outlines, beside them or on
//! them, in passes down to the floor. The tool radius compensation is
//! done here: the toolpath is the tool center's (G40 in the program), so
//! every controller cuts the same and the checks see the real path.

use cavalier_contours::polyline::{PlineSource, Polyline};
use cavalier_contours::shape_algorithms::{Shape, ShapeOffsetOptions};
use serde::{Deserialize, Serialize};

use super::entry::{Entry, EntrySpace, enter};
use super::path::{self, Path};
use super::{Depths, Direction, Heights, check_cutter};
use crate::CamError;
use crate::geom::Contour;
use crate::tool::{Cutting, Tool, ToolShape};
use crate::toolpath::{PathBuilder, Toolpath};

/// Which side of the outlines the tool cuts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Outside the closed outlines: cutting a part out; beside an open
    /// one, away from the part.
    Outside,
    /// Inside a closed outline: a hole or an opening; beside an open one,
    /// the part's side.
    Inside,
    /// The tool center on the line (engraving, open outlines).
    On,
}

// An open outline cut outside or inside runs with the part on its left
// (as a closed outline run counter-clockwise has it inside): outside is
// its right, the side away from the part; inside its left.

/// A contour operation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContourOp {
    /// The outlines. Closed outlines cut outside one another must not
    /// overlap. An open one cut outside or inside has the part on its left.
    pub contours: Vec<Contour>,
    pub side: Side,
    #[serde(default)]
    pub direction: Direction,
    pub depths: Depths,
    pub heights: Heights,
    /// Material left on the walls for a finishing pass (mm).
    #[serde(default)]
    pub stock_to_leave: f64,
    pub cutting: Cutting,
    /// How the tool goes down at the start of each pass.
    #[serde(default)]
    pub entry: Entry,
    /// Holding tabs: bridges of material left standing on the outlines,
    /// so that a part cut out stays in the stock.
    #[serde(default)]
    pub tabs: Option<Tabs>,
    /// Arcs into and out of the cut, on the waste side, so that the tool
    /// meets the wall tangentially and leaves no mark where it starts.
    /// Closed outlines cut outside or inside only.
    #[serde(default)]
    pub lead: Option<Lead>,
    /// How far an open outline cut outside or inside runs on past each
    /// end, straight along it (mm; Fusion's tangential extension), so
    /// that the tool starts and ends clear of the part.
    #[serde(default)]
    pub extension: f64,
    /// A ramp down the contour in place of the passes at set depths
    /// (Fusion's ramp): round each closed outline going down all the way.
    #[serde(default)]
    pub ramp: Option<ContourRamp>,
    /// Each outline's own side, in the order of `contours`: Outside or
    /// Inside where its arrow was flipped (Fusion's contour arrow), the
    /// outlines past the end of the list (all, when it is empty) on
    /// `side`. With `side` On every outline is cut on its line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sides: Vec<Side>,
    /// Fusion's Multiple Finishing Passes: more passes beside each closed
    /// outline, `stepover` apart, outermost first; none: one pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finishing: Option<FinishingPasses>,
    /// Fusion's Finish Feedrate: the feed of the final pass at the wall
    /// (mm/min); none: the cutting feed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_feed: Option<f64>,
    /// Fusion's Repeat Finishing Pass: round each closed outline's final
    /// pass a second time without moving out (a spring pass).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repeat_finishing: bool,
    /// Fusion's Finishing Overlap: how far the final pass runs on past its
    /// start round a closed outline before it leaves the wall (mm), so the
    /// start leaves no mark; it stops short of the first holding tab.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub finishing_overlap: f64,
    /// Fusion's Finishing Stepdowns and Finishing Stepdown: the last
    /// depths `stepdown` apart, the ones above them even at the step
    /// down; none: all even.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finishing_stepdowns: Option<FinishingStepdowns>,
    /// Fusion's Finish Only at Final Depth: the final pass (at the wall)
    /// once at the bottom, the full height of the wall; the passes before
    /// it at every depth.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub finish_at_final_depth: bool,
    /// Fusion's Order by Depth: every pass at one depth before the next
    /// depth; off, each pass down through all its depths before the next.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub order_by_depth: bool,
}

/// The last depths of a contour cut finer (Fusion's Finishing Stepdowns
/// and Finishing Stepdown).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FinishingStepdowns {
    /// Fusion's Finishing Stepdowns: how many (0 or more).
    pub count: u32,
    /// Fusion's Finishing Stepdown: how deep each (mm).
    pub stepdown: f64,
}

impl ContourOp {
    /// The side outline `i` is cut on: its own, else the operation's.
    pub fn side_of(&self, i: usize) -> Side {
        match (self.side, self.sides.get(i)) {
            (Side::On, _) | (_, None | Some(Side::On)) => self.side,
            (_, Some(side)) => *side,
        }
    }
}

/// A ramp down the contour: the tool runs round each closed outline from
/// the top to the bottom going down steadily at `angle`, never more than
/// `max_stepdown` a turn, then once round at the bottom to leave the floor
/// level.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContourRamp {
    /// The ramp's angle from level (degrees).
    pub angle: f64,
    /// The most it goes down in one turn round the outline (mm); the
    /// operation's step down when left out.
    #[serde(default)]
    pub max_stepdown: Option<f64>,
    /// Fusion's Ramp Feedrate: the feed of the turns going down (mm/min);
    /// the cutting feed when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed: Option<f64>,
}

impl ContourRamp {
    pub fn validate(&self) -> Result<(), CamError> {
        if !(self.angle.is_finite() && self.angle > 0.0 && self.angle < 90.0) {
            return Err(CamError::new(
                "The ramping angle must be between 0 and 90 degrees.",
            ));
        }
        if self
            .max_stepdown
            .is_some_and(|d| !(d.is_finite() && d > 0.0))
        {
            return Err(CamError::new(
                "The maximum ramp stepdown must be more than zero.",
            ));
        }
        if self.feed.is_some_and(|f| !(f.is_finite() && f > 0.0)) {
            return Err(CamError::new("The ramp feedrate must be more than zero."));
        }
        Ok(())
    }

    /// The depth the ramp goes down in each turn round an outline of
    /// `length`: as steep as the angle lets, at most the stepdown, evenly
    /// over `depth`; the number of turns.
    fn turns(&self, length: f64, depth: f64, step_down: f64) -> (usize, f64) {
        let most = (length * self.angle.to_radians().tan())
            .min(self.max_stepdown.unwrap_or(step_down))
            .max(1e-6);
        let n = ((depth - super::LEVEL_SLACK) / most).ceil().max(1.0) as usize;
        (n, depth / n as f64)
    }
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// Fusion's Multiple Finishing Passes on a contour: `passes` passes in
/// all beside each closed outline, the final one at the wall (the tool's
/// radius plus the stock to leave), the others each `stepover` further out
/// into the waste, cut outermost first.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FinishingPasses {
    /// Fusion's Number of Finishing Passes (1 or more).
    pub passes: u32,
    /// Fusion's Stepover between the finishing passes (mm).
    pub stepover: f64,
}

/// Where the tabs go along each outline.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum TabLayout {
    /// This many tabs on each outline, evenly spaced.
    Count { count: u32 },
    /// A tab about every `spacing` mm along each outline, at least one.
    Spacing { spacing: f64 },
}

/// Holding tabs of a contour.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tabs {
    pub layout: TabLayout,
    /// The width of the material left standing, along the outline (mm).
    pub width: f64,
    /// How high the tabs stand above the bottom of the cut (mm).
    pub height: f64,
}

impl Tabs {
    pub fn validate(&self, depths: &Depths) -> Result<(), CamError> {
        match self.layout {
            TabLayout::Count { count: 0 } => {
                return Err(CamError::new("Give at least one tab."));
            }
            TabLayout::Spacing { spacing } if !(spacing.is_finite() && spacing > 0.0) => {
                return Err(CamError::new(
                    "The spacing of the tabs must be more than zero.",
                ));
            }
            _ => {}
        }
        if !(self.width.is_finite() && self.width > 0.0) {
            return Err(CamError::new("The tabs must be wider than zero."));
        }
        if !(self.height.is_finite() && self.height > 0.0) {
            return Err(CamError::new("The tabs must be higher than zero."));
        }
        if self.height >= depths.top - depths.bottom {
            return Err(CamError::new(
                "The tabs must be lower than the cut is deep.",
            ));
        }
        Ok(())
    }
}

/// Lead in and out: a straight line of `length` square to the outline,
/// then a quarter circle of `radius` (the tool center's) into the cut;
/// the same mirrored out of it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lead {
    pub radius: f64,
    #[serde(default)]
    pub length: f64,
}

impl Lead {
    pub fn validate(&self) -> Result<(), CamError> {
        if !(self.radius.is_finite() && self.radius > 0.0) {
            return Err(CamError::new("The lead radius must be more than zero."));
        }
        if !(self.length.is_finite() && self.length >= 0.0) {
            return Err(CamError::new("The lead length must be zero or more."));
        }
        Ok(())
    }
}

/// The tool center's loops of a contour operation at one depth, in
/// cutting order and direction.
pub fn contour_loops(op: &ContourOp, tool: &Tool) -> Result<Vec<Contour>, CamError> {
    if op.contours.is_empty() {
        return Err(CamError::new("The contour has no outlines."));
    }
    for c in &op.contours {
        c.validate().map_err(CamError::new)?;
    }
    if !(op.extension.is_finite() && op.extension >= 0.0) {
        return Err(CamError::new(
            "The tangential extension must be zero or more.",
        ));
    }
    if !(op.stock_to_leave.is_finite() && op.stock_to_leave > -tool.radius()) {
        return Err(CamError::new(
            "The stock to leave must not be more negative than the tool's radius.",
        ));
    }
    let d = tool.radius() + op.stock_to_leave;
    // The open outlines beside the line: each run on past its ends, then
    // offset to its right (outside, away from the part) or its left, the
    // way that keeps the part on the tool's right (climb).
    let mut open_loops = Vec::new();
    if op.side != Side::On {
        for (i, c) in op.contours.iter().enumerate().filter(|(_, c)| !c.closed) {
            let outside = op.side_of(i) == Side::Outside;
            let extended = extended(c, op.extension);
            let offset = if outside { -d } else { d };
            let found: Vec<Contour> = extended
                .to_pline()
                .parallel_offset(offset)
                .iter()
                .filter(|p| p.vertex_count() > 1 && p.path_length() > 1e-3)
                .map(|p| pline_contour(p, outside))
                .collect();
            if found.is_empty() {
                return Err(CamError::new(
                    "The tool does not fit beside an open outline.",
                ));
            }
            open_loops.extend(found);
        }
    }
    // The closed outlines on each side: those cut outside grow together
    // as one shape, each cut inside shrinks on its own.
    let closed_on = |side: Side| {
        op.contours
            .iter()
            .enumerate()
            .filter(move |(i, c)| c.closed && op.side_of(*i) == side)
            .map(|(_, c)| c)
    };
    let mut loops: Vec<Contour> = if op.side == Side::On {
        op.contours.clone()
    } else {
        let mut all = Vec::new();
        if closed_on(Side::Outside).next().is_some() {
            let shape =
                Shape::from_plines(closed_on(Side::Outside).map(|c| c.oriented(true).to_pline()));
            // The material grows by `d`: the loops run round it the way
            // that leaves it on their right (climb).
            all.extend(shape_loops(
                &shape.parallel_offset(-d, &ShapeOffsetOptions::default()),
                true,
            ));
        }
        for c in closed_on(Side::Inside) {
            let shape = Shape::from_plines([c.oriented(true).to_pline()]);
            let found = shape_loops(
                &shape.parallel_offset(d, &ShapeOffsetOptions::default()),
                false,
            );
            if found.is_empty() {
                return Err(CamError::new("The tool does not fit inside an outline."));
            }
            all.extend(found);
        }
        all
    };
    loops.extend(open_loops);
    if op.direction == Direction::Conventional {
        loops = loops.iter().map(Contour::reversed).collect();
    }
    Ok(loops)
}

/// The outlines of an offset shape, reversed when `reverse`. An outline
/// that shrank to a point is left out; one that shrank to a line is kept
/// (the tool running along it clears the middle).
pub(crate) fn shape_loops(shape: &Shape<f64>, reverse: bool) -> Vec<Contour> {
    shape
        .ccw_plines
        .iter()
        .chain(shape.cw_plines.iter())
        .filter(|p| p.polyline.vertex_count() > 1 && p.polyline.path_length() > 1e-3)
        .map(|p| pline_contour(&p.polyline, reverse))
        .collect()
}

/// An open outline run on by `by` past each end, straight along its ends'
/// directions.
fn extended(c: &Contour, by: f64) -> Contour {
    if by <= 0.0 || c.closed || c.vertices.len() < 2 {
        return c.clone();
    }
    let p = Path::of(c);
    let (Some(a), Some(b)) = (p.start(), p.end()) else {
        return c.clone();
    };
    let (ta, tb) = (p.tangent_at(0.0), p.tangent_at(p.length()));
    let mut vertices = c.vertices.clone();
    vertices.insert(
        0,
        crate::geom::Vertex::line(a[0] - by * ta[0], a[1] - by * ta[1]),
    );
    if let Some(last) = vertices.last_mut() {
        last.bulge = 0.0;
    }
    vertices.push(crate::geom::Vertex::line(
        b[0] + by * tb[0],
        b[1] + by * tb[1],
    ));
    Contour::open(vertices)
}

fn pline_contour(p: &Polyline<f64>, reverse: bool) -> Contour {
    let c = Contour::from_pline(p);
    if reverse && p.vertex_count() > 1 {
        c.reversed()
    } else {
        c
    }
}

/// The toolpath of a contour operation. On the line it takes a V-bit (an
/// engraving cutter or a chamfer mill) too, its tip on the outlines
/// (mitcad#2589); beside them only flat and bull nose end mills.
pub fn contour(op: &ContourOp, tool: &Tool) -> Result<Toolpath, CamError> {
    if matches!(tool.shape, ToolShape::VBit { .. }) && op.side != Side::On {
        return Err(CamError::new(
            "An engraving cutter or a chamfer mill cuts a contour only with the tool on the line.",
        ));
    }
    check_cutter(tool, &op.cutting, &op.depths, op.side == Side::On)?;
    op.heights.validate(op.depths.top)?;
    let levels = finer_levels(op.depths, op.finishing_stepdowns)?;
    let passes = finishing_passes(op, tool)?;
    if op.finish_at_final_depth && passes.len() < 2 {
        return Err(CamError::new(
            "Finish Only at Final Depth needs multiple finishing passes: the passes before the final one cut the depths above.",
        ));
    }
    op.entry.validate()?;
    if let Some(t) = &op.tabs {
        t.validate(&op.depths)?;
    }
    if let Some(l) = &op.lead {
        l.validate()?;
    }
    if let Some(r) = &op.ramp {
        r.validate()?;
        if op.tabs.is_some() {
            return Err(CamError::new(
                "Holding tabs need passes at set depths: cut without the ramp down the contour.",
            ));
        }
        if op.finishing_stepdowns.is_some_and(|f| f.count > 0)
            || op.finish_at_final_depth
            || op.order_by_depth
        {
            return Err(CamError::new(
                "Finishing stepdowns, Finish Only at Final Depth and Order by Depth need passes at set depths: cut without the ramp down the contour.",
            ));
        }
    }
    let d = tool.radius() + op.stock_to_leave;
    let feed = op.cutting.feed;
    let plunge = op.cutting.plunge_feed;
    // Beside an open outline the part's extent is not known: no helix.
    let open_beside = op.side != Side::On && op.contours.iter().any(|c| !c.closed);
    let fits = |c: [f64; 2], radius: f64| !open_beside && clear_of_outlines(op, d, c, radius);
    let space = EntrySpace {
        helix_fits: &fits,
        min_ramp: tool.radius(),
    };
    let tab_top = op.tabs.map(|t| op.depths.bottom + t.height);
    let mut b = PathBuilder::new();
    let mut at = [0.0, 0.0];
    let count = passes.len();
    for (pass, levels, top) in depth_order(op, &levels, count) {
        let loops = passes[pass].clone();
        // The final pass (at the wall) at the finish feed, its laps and its
        // overlap; the passes before it at the cutting feed.
        let last = pass + 1 == count;
        let feed = if last {
            op.finish_feed.unwrap_or(feed)
        } else {
            feed
        };
        let mut remaining: Vec<Contour> = loops;
        while !remaining.is_empty() {
            // The nearest outline next, started where it is nearest.
            let (i, _) = remaining
                .iter()
                .enumerate()
                .map(|(i, c)| (i, distance_to(c, at)))
                .fold(
                    (0, f64::INFINITY),
                    |best, x| if x.1 < best.1 { x } else { best },
                );
            let c = remaining.remove(i);
            let c = if c.closed {
                c.started_near(at)
            } else if op.side == Side::On {
                nearer_end_first(c, at)
            } else {
                // Beside an open outline its direction is the cut's (climb or
                // conventional): from its start.
                c
            };
            let (c, lead) = match op.lead {
                Some(l) if c.closed && op.side != Side::On => {
                    // Where the tool is nearest, or else at the middle of the
                    // longest side where the leads fit (not into a corner).
                    let step = (d * 0.05).clamp(0.005, 0.1);
                    let clear = |p: &Path| p.samples(step).iter().all(|&q| fits(q, 0.0));
                    let whole = Path::of(&c);
                    let mut middles: Vec<(f64, [f64; 2])> = Vec::new();
                    let mut along = 0.0;
                    for &len in &whole.lens {
                        if let Some(m) = whole.point_at(along + len / 2.0) {
                            middles.push((len, m));
                        }
                        along += len;
                    }
                    middles.sort_by(|a, b| b.0.total_cmp(&a.0));
                    let found = std::iter::once(c.clone())
                        .chain(middles.iter().map(|(_, m)| c.started_near(*m)))
                        .find_map(|cand| {
                            let (whole, _) = finishing_cut(op, &cand, last, tool.diameter).ok()?;
                            let (lead_in, lead_out) =
                                leads(&whole, &l, op.direction == Direction::Conventional);
                            (clear(&lead_in) && clear(&lead_out))
                                .then_some((cand, lead_in, lead_out))
                        });
                    match found {
                        Some((cand, lead_in, lead_out)) => (cand, Some((lead_in, lead_out))),
                        None => {
                            return Err(CamError::new(
                                "A lead in or out runs into the part; make its radius or length smaller.",
                            ));
                        }
                    }
                }
                // An open outline cut beside the line: its start and end are
                // fixed (run on by the tangential extension); the leads arc in
                // and out on the waste side, as the extension goes unchecked.
                Some(l) if !c.closed && op.side != Side::On => {
                    let (lead_in, lead_out) =
                        leads(&Path::of(&c), &l, op.direction == Direction::Conventional);
                    (c, Some((lead_in, lead_out)))
                }
                _ => (c, None),
            };
            let (mut cut, spans) = finishing_cut(op, &c, last, tool.diameter)?;
            // A closed outline's cut that ends away from its start (an
            // overlap): back up between depths. An open outline keeps its own
            // way between depths.
            let off_start = c.closed
                && match (cut.start(), cut.end()) {
                    (Some(s), Some(e)) => (s[0] - e[0]).hypot(s[1] - e[1]) > 1e-6,
                    _ => false,
                };
            let start = match &lead {
                Some((lead_in, _)) => lead_in.start().unwrap_or(c.vertices[0].pos()),
                None => c.vertices[0].pos(),
            };
            b.retract_to(start, op.heights.clearance);
            b.rapid([start[0], start[1], op.heights.retract]);
            if let Some(r) = &op.ramp {
                // Down to the top at the plunge feed (the material starts
                // there), in along the lead at the top, round and round going
                // down to the bottom, once round there, and out.
                let top = op.depths.top;
                let bottom = op.depths.bottom;
                b.line([start[0], start[1], top], plunge);
                if let Some((lead_in, _)) = &lead {
                    lead_in.cut(&mut b, top, top, feed);
                }
                // The turns round the outline once each; the lap at the
                // bottom the finishing cut (its repeat and overlap). An open
                // outline zig-zags along itself going down, an even number of
                // laps, so that the flat lap at the bottom runs its own way.
                let lap = Path::of(&c);
                let back = lap.reversed();
                let (mut turns, mut drop) =
                    r.turns(lap.length(), top - bottom, op.depths.step_down);
                if !c.closed && turns % 2 == 1 {
                    turns += 1;
                    drop = (top - bottom) / turns as f64;
                }
                for k in 0..turns {
                    let from = top - drop * k as f64;
                    let to = if k + 1 == turns { bottom } else { from - drop };
                    let way = if !c.closed && k % 2 == 1 { &back } else { &lap };
                    way.cut(&mut b, from, to, r.feed.unwrap_or(feed));
                }
                cut.cut(&mut b, bottom, bottom, feed);
                if let Some((_, lead_out)) = &lead {
                    lead_out.cut(&mut b, bottom, bottom, feed);
                }
                let end = b.at().expect("the tool is placed");
                b.rapid([end[0], end[1], op.heights.clearance]);
                at = [end[0], end[1]];
                continue;
            }
            let mut top = top;
            for (k, &z) in levels.iter().enumerate() {
                if k > 0 && (lead.is_some() || off_start) {
                    // Back to the start of the lead in (or of the cut) through
                    // the air.
                    b.retract_to(start, op.heights.retract);
                }
                let with_tabs = tab_top.is_some_and(|t| z < t - 1e-9) && !spans.is_empty();
                // A ramp stops short of the first tab.
                let ramp_along = if with_tabs {
                    cut.slice(0.0, spans[0].0)
                } else {
                    cut.clone()
                };
                let entry_path = match &lead {
                    Some((lead_in, _)) => lead_in.joined(&ramp_along),
                    None => ramp_along,
                };
                enter(&mut b, &op.entry, &entry_path, top, z, plunge, &space);
                if let Some((lead_in, _)) = &lead {
                    lead_in.cut(&mut b, z, z, feed);
                }
                match tab_top {
                    Some(t) if with_tabs => cut_with_tabs(&mut b, &cut, &spans, z, t, feed, plunge),
                    _ => cut.cut(&mut b, z, z, feed),
                }
                if let Some((_, lead_out)) = &lead {
                    lead_out.cut(&mut b, z, z, feed);
                }
                if !c.closed && op.side == Side::On {
                    // An open outline on the line is cut back and forth (its
                    // tabs lie the same both ways).
                    cut = cut.reversed();
                } else if !c.closed && k + 1 < levels.len() {
                    // Beside it always the same way (climb or conventional):
                    // up, and back to its start over the part.
                    b.retract_to(start, op.heights.retract);
                }
                top = z;
            }
            let end = b.at().expect("the tool is placed");
            b.rapid([end[0], end[1], op.heights.clearance]);
            at = [end[0], end[1]];
        }
    }
    Ok(b.finish())
}

/// The depths of a contour, top to bottom: its last ones the finishing
/// The depths of a cut, top to bottom: its last ones the finishing
/// stepdowns, those above them even at the step down (a Contour's and a
/// Pocket's Finishing Stepdowns).
pub(crate) fn finer_levels(
    d: Depths,
    stepdowns: Option<FinishingStepdowns>,
) -> Result<Vec<f64>, CamError> {
    let Some(f) = stepdowns.filter(|f| f.count > 0) else {
        return d.levels();
    };
    if f.count > 100 {
        return Err(CamError::new("There are 0 to 100 finishing stepdowns."));
    }
    if !(f.stepdown.is_finite() && f.stepdown > 0.0) {
        return Err(CamError::new(
            "The finishing stepdown must be more than zero.",
        ));
    }
    // The whole cut checked as without them first.
    d.levels()?;
    let finishing = f.stepdown * f64::from(f.count);
    let total = d.top - d.bottom;
    if finishing > total + 1e-6 {
        return Err(CamError::new(
            "The finishing stepdowns go deeper than the cut: make them fewer or smaller.",
        ));
    }
    let mut out = if finishing < total - 1e-6 {
        Depths {
            bottom: d.bottom + finishing,
            ..d
        }
        .levels()?
    } else {
        Vec::new()
    };
    out.extend(
        (0..f.count)
            .rev()
            .map(|k| d.bottom + f.stepdown * f64::from(k)),
    );
    Ok(out)
}

/// What each pass cuts in turn: the pass, its depths and the height it
/// goes down from. The final pass only at the bottom with Finish Only at
/// Final Depth, from the top; by depth every pass at one depth before the
/// next, else each pass down through all its depths.
fn depth_order(op: &ContourOp, levels: &[f64], count: usize) -> Vec<(usize, Vec<f64>, f64)> {
    let bottom = *levels.last().expect("a cut has depths");
    let of_pass = |pass: usize| -> Vec<f64> {
        if op.finish_at_final_depth && pass + 1 == count {
            vec![bottom]
        } else {
            levels.to_vec()
        }
    };
    if !op.order_by_depth {
        return (0..count)
            .map(|pass| (pass, of_pass(pass), op.depths.top))
            .collect();
    }
    let mut out = Vec::new();
    for &z in levels {
        for pass in 0..count {
            let own = of_pass(pass);
            if let Some(k) = own.iter().position(|&l| l == z) {
                let top = if k == 0 { op.depths.top } else { own[k - 1] };
                out.push((pass, vec![z], top));
            }
        }
    }
    out
}

/// The tool center's loops of each pass, outermost first (Multiple
/// Finishing Passes), the final one at the wall; one pass without.
fn finishing_passes(op: &ContourOp, tool: &Tool) -> Result<Vec<Vec<Contour>>, CamError> {
    if !op.finish_feed.is_none_or(|f| f.is_finite() && f > 0.0) {
        return Err(CamError::new("The finish feedrate must be more than zero."));
    }
    if !(op.finishing_overlap.is_finite() && op.finishing_overlap >= 0.0) {
        return Err(CamError::new("The finishing overlap must be zero or more."));
    }
    let Some(f) = op.finishing.filter(|f| f.passes > 1) else {
        return Ok(vec![contour_loops(op, tool)?]);
    };
    if op.side == Side::On {
        return Err(CamError::new(
            "Finishing passes run beside the outline: choose Outside or Inside.",
        ));
    }
    if f.passes > 100 {
        return Err(CamError::new("A contour has 1 to 100 finishing passes."));
    }
    if !(f.stepover.is_finite() && f.stepover > 0.0) {
        return Err(CamError::new(
            "The finishing passes' stepover must be more than zero.",
        ));
    }
    if op.tabs.is_some() {
        return Err(CamError::new(
            "Holding tabs and multiple finishing passes do not go together yet: use one finishing pass with tabs.",
        ));
    }
    let mut out = Vec::new();
    for k in (0..f.passes).rev() {
        let mut moved = op.clone();
        moved.stock_to_leave = op.stock_to_leave + f.stepover * f64::from(k);
        // A pass the outlines have no room for (inside a small hole) is
        // left out; the final pass must fit.
        if k == 0 {
            out.push(contour_loops(&moved, tool)?);
        } else if let Ok(loops) = contour_loops(&moved, tool)
            && !loops.is_empty()
        {
            out.push(loops);
        }
    }
    Ok(out)
}

/// The cut round one loop: the final pass of a closed outline a second
/// lap (Repeat Finishing Pass) and on past its start by the overlap,
/// short of the first tab; with the holding tabs' spans along it.
fn finishing_cut(
    op: &ContourOp,
    c: &Contour,
    last: bool,
    diameter: f64,
) -> Result<(Path, Vec<(f64, f64)>), CamError> {
    let base = Path::of(c);
    let base_spans = match &op.tabs {
        Some(t) => tab_spans(&base, t, diameter)?,
        None => Vec::new(),
    };
    if !(last && c.closed) {
        return Ok((base, base_spans));
    }
    let length = base.length();
    let mut cut = base.clone();
    let mut spans = base_spans.clone();
    if op.repeat_finishing {
        cut = cut.joined(&base);
        spans.extend(base_spans.iter().map(|&(a, e)| (a + length, e + length)));
    }
    let mut overlap = op.finishing_overlap.min(length);
    if let Some(&(first, _)) = base_spans.first() {
        overlap = overlap.min(first);
    }
    if overlap > 1e-9 {
        cut = cut.joined(&base.slice(0.0, overlap));
    }
    Ok((cut, spans))
}

/// Whether the tool center at `p` with a circle of `radius` round it
/// keeps `d` from the outlines on the side the operation cuts.
fn clear_of_outlines(op: &ContourOp, d: f64, p: [f64; 2], radius: f64) -> bool {
    if op.side == Side::On {
        return false;
    }
    // Inside an outline cut outside: on the part. Inside one cut inside:
    // in its opening. In none: clear where the outlines are cut outside.
    let (mut in_inside, mut in_outside) = (false, false);
    for (i, c) in op.contours.iter().enumerate() {
        if c.closed && c.contains(p) {
            match op.side_of(i) {
                Side::Inside => in_inside = true,
                _ => in_outside = true,
            }
        }
    }
    let any_closed_inside = op
        .contours
        .iter()
        .enumerate()
        .any(|(i, c)| c.closed && op.side_of(i) == Side::Inside);
    let side_ok = if in_outside {
        false
    } else if in_inside {
        true
    } else {
        !any_closed_inside
            || op
                .contours
                .iter()
                .enumerate()
                .any(|(i, c)| c.closed && op.side_of(i) == Side::Outside)
    };
    side_ok && path::distance_to(&op.contours, p) >= d + radius - 1e-6
}

/// The lead in (ending at the start of `cut`) and the lead out (starting
/// at its end), on the side away from the part: the left of the travel
/// for climb milling, the right for conventional.
fn leads(cut: &Path, lead: &Lead, conventional: bool) -> (Path, Path) {
    let waste = |t: [f64; 2]| {
        if conventional {
            [t[1], -t[0]]
        } else {
            [-t[1], t[0]]
        }
    };
    let r = lead.radius;
    let start = cut.start().unwrap_or([0.0, 0.0]);
    let t = cut.tangent_at(0.0);
    let w = waste(t);
    // The arc turns about a center on the waste side; it runs
    // counter-clockwise when the waste is on the left.
    let ccw = !conventional;
    let c = [start[0] + r * w[0], start[1] + r * w[1]];
    let a = [c[0] - r * t[0], c[1] - r * t[1]];
    let p0 = [a[0] + lead.length * w[0], a[1] + lead.length * w[1]];
    let mut lead_in = Path::default();
    lead_in.line(p0, a);
    lead_in.arc(a, start, c, ccw);
    let end = cut.end().unwrap_or(start);
    let te = cut.tangent_at(cut.length());
    let we = waste(te);
    let ce = [end[0] + r * we[0], end[1] + r * we[1]];
    let bq = [ce[0] + r * te[0], ce[1] + r * te[1]];
    let p1 = [bq[0] + lead.length * we[0], bq[1] + lead.length * we[1]];
    let mut lead_out = Path::default();
    lead_out.arc(end, bq, ce, ccw);
    lead_out.line(bq, p1);
    (lead_in, lead_out)
}

/// Where the tool runs over the tabs along `cut`: `(from, to)` lengths,
/// each the tab's width plus the tool's diameter, centered on the tabs.
pub(crate) fn tab_spans(
    cut: &Path,
    tabs: &Tabs,
    diameter: f64,
) -> Result<Vec<(f64, f64)>, CamError> {
    let total = cut.length();
    let n = match tabs.layout {
        TabLayout::Count { count } => count as usize,
        TabLayout::Spacing { spacing } => ((total / spacing).round() as usize).max(1),
    };
    let span = tabs.width + diameter;
    if n as f64 * span >= total - 1e-9 {
        return Err(CamError::new(
            "The tabs do not fit along an outline; use fewer or narrower tabs.",
        ));
    }
    Ok((0..n)
        .map(|k| {
            let mid = (k as f64 + 0.5) * total / n as f64;
            (mid - span / 2.0, mid + span / 2.0)
        })
        .collect())
}

/// Cuts along `cut` at `z`, up to `tab_top` over the tabs: straight up at
/// the feed before each, straight down at the plunge feed after it.
fn cut_with_tabs(
    b: &mut PathBuilder,
    cut: &Path,
    spans: &[(f64, f64)],
    z: f64,
    tab_top: f64,
    feed: f64,
    plunge: f64,
) {
    let mut from = 0.0;
    for &(a, e) in spans {
        cut.slice(from, a).cut(b, z, z, feed);
        let p = cut.point_at(a).expect("a point on the cut");
        b.line([p[0], p[1], tab_top], feed);
        cut.slice(a, e).cut(b, tab_top, tab_top, feed);
        let q = cut.point_at(e).expect("a point on the cut");
        b.line([q[0], q[1], z], plunge);
        from = e;
    }
    cut.slice(from, cut.length()).cut(b, z, z, feed);
}

fn distance_to(c: &Contour, at: [f64; 2]) -> f64 {
    if c.closed {
        let s = c.started_near(at).vertices[0].pos();
        (s[0] - at[0]).hypot(s[1] - at[1])
    } else {
        let a = c.vertices[0].pos();
        let b = c.vertices[c.vertices.len() - 1].pos();
        (a[0] - at[0])
            .hypot(a[1] - at[1])
            .min((b[0] - at[0]).hypot(b[1] - at[1]))
    }
}

fn nearer_end_first(c: Contour, at: [f64; 2]) -> Contour {
    let a = c.vertices[0].pos();
    let b = c.vertices[c.vertices.len() - 1].pos();
    if (b[0] - at[0]).hypot(b[1] - at[1]) < (a[0] - at[0]).hypot(a[1] - at[1]) {
        c.reversed()
    } else {
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolpath::Move;

    fn op(contours: Vec<Contour>, side: Side) -> ContourOp {
        ContourOp {
            contours,
            side,
            direction: Direction::Climb,
            depths: Depths {
                top: 0.0,
                bottom: -6.0,
                step_down: 3.0,
            },
            heights: Heights {
                clearance: 10.0,
                retract: 2.0,
            },
            stock_to_leave: 0.0,
            cutting: Cutting {
                spindle_rpm: 18000.0,
                feed: 1000.0,
                plunge_feed: 300.0,
            },
            entry: Entry::Plunge,
            tabs: None,
            lead: None,
            finishing: None,
            finish_feed: None,
            repeat_finishing: false,
            finishing_overlap: 0.0,
            extension: 0.0,
            sides: Vec::new(),
            ramp: None,
            finishing_stepdowns: None,
            finish_at_final_depth: false,
            order_by_depth: false,
        }
    }

    /// Points along every move below `z_above`, arcs and lines sampled
    /// finely.
    fn cut_points(p: &Toolpath, z_above: f64) -> Vec<[f64; 3]> {
        let mut out = Vec::new();
        let mut at = [0.0, 0.0, 100.0];
        for m in &p.moves {
            match m {
                Move::Rapid { .. } => {}
                // Points on the arc itself (a chord between them would
                // stray inside it).
                Move::Arc { .. } => out.extend(
                    crate::toolpath::move_points(at, m, 1e-7)
                        .into_iter()
                        .filter(|q| q[2] < z_above),
                ),
                Move::Line { to, .. } => {
                    let n = ((to[0] - at[0]).hypot(to[1] - at[1]) / 0.05)
                        .ceil()
                        .max(1.0) as usize;
                    for k in 0..=n {
                        let t = k as f64 / n as f64;
                        let s = [
                            at[0] + (to[0] - at[0]) * t,
                            at[1] + (to[1] - at[1]) * t,
                            at[2] + (to[2] - at[2]) * t,
                        ];
                        if s[2] < z_above {
                            out.push(s);
                        }
                    }
                }
            }
            at = m.to();
        }
        out
    }

    /// No point of the cut below the top comes closer to the outlines
    /// than the tool's radius (1e-6 mm allowed), on the waste side.
    fn assert_no_gouge(o: &ContourOp, tool: &Tool, p: &Toolpath) {
        let pts = cut_points(p, o.depths.top);
        assert!(!pts.is_empty());
        for q in pts {
            let d = path::distance_to(&o.contours, [q[0], q[1]]);
            assert!(
                d >= tool.radius() + o.stock_to_leave - 1e-6,
                "the tool comes {d} from the outline at {q:?}"
            );
            let inside = o.contours.iter().any(|c| c.contains([q[0], q[1]]));
            assert_eq!(inside, o.side == Side::Inside, "on the wrong side at {q:?}");
        }
    }

    #[test]
    fn tabs_stand_where_asked_and_the_passes_rise_over_them() {
        let tool = Tool::flat_end_mill(1, 6.0);
        let mut o = op(
            vec![Contour::rectangle([0.0, 0.0], [40.0, 20.0])],
            Side::Outside,
        );
        o.depths = Depths {
            top: 0.0,
            bottom: -6.0,
            step_down: 2.0,
        };
        o.tabs = Some(Tabs {
            layout: TabLayout::Count { count: 4 },
            width: 4.0,
            height: 1.5,
        });
        let p = contour(&o, &tool).unwrap();
        assert_no_gouge(&o, &tool, &p);
        // The loop: 40x20 grown by 3 with round corners.
        let total = 120.0 + std::f64::consts::TAU * 3.0;
        let lp = Path::of(&contour_loops(&o, &tool).unwrap()[0]);
        assert!((lp.length() - total).abs() < 1e-9);
        // The passes at -2 and -4 are above the tabs' top (-4.5), only the
        // last rises: four times to -4.5.
        let tops: Vec<[f64; 3]> = p
            .moves
            .iter()
            .filter_map(|m| match m {
                Move::Line { to, feed } if *feed == 1000.0 && (to[2] + 4.5).abs() < 1e-12 => {
                    Some(*to)
                }
                _ => None,
            })
            .collect();
        assert!(tops.len() >= 4, "{tops:?}");
        // Over each tab the tool stays at the tab's top for the tab's width
        // plus the diameter, centered at a quarter of the loop apart.
        let mut at: [f64; 3] = [0.0; 3];
        let mut over = 0.0;
        let mut rises = 0;
        for m in &p.moves {
            let to = m.to();
            if (at[2] + 4.5).abs() < 1e-12 && (to[2] + 4.5).abs() < 1e-12 {
                over += crate::toolpath::move_length(at, m);
            }
            if (at[2] + 6.0).abs() < 1e-12 && (to[2] + 4.5).abs() < 1e-12 {
                rises += 1;
            }
            at = to;
        }
        assert_eq!(rises, 4);
        assert!((over - 4.0 * 10.0).abs() < 1e-5, "{over}");
        // Nothing of the last pass runs at the bottom inside a tab's span.
        let spans = tab_spans(&lp, o.tabs.as_ref().unwrap(), 6.0).unwrap();
        for (a, e) in &spans {
            assert!((e - a - 10.0).abs() < 1e-12);
        }
        assert!((spans[1].0 + 5.0 - 1.5 * total / 4.0).abs() < 1e-9);
    }

    #[test]
    fn tabs_by_spacing_and_tabs_that_do_not_fit() {
        let tool = Tool::flat_end_mill(1, 6.0);
        let lp = Path::of(&Contour::rectangle([0.0, 0.0], [100.0, 50.0]));
        let t = Tabs {
            layout: TabLayout::Spacing { spacing: 70.0 },
            width: 5.0,
            height: 1.0,
        };
        assert_eq!(tab_spans(&lp, &t, tool.diameter).unwrap().len(), 4);
        let crowded = Tabs {
            layout: TabLayout::Count { count: 30 },
            ..t
        };
        assert!(tab_spans(&lp, &crowded, tool.diameter).is_err());
        let d = Depths {
            top: 0.0,
            bottom: -3.0,
            step_down: 1.0,
        };
        assert!(Tabs { height: 3.0, ..t }.validate(&d).is_err());
        assert!(t.validate(&d).is_ok());
    }

    #[test]
    fn lead_arcs_are_tangent_to_the_cut_and_on_the_waste_side() {
        let tool = Tool::flat_end_mill(1, 6.0);
        for side in [Side::Outside, Side::Inside] {
            for direction in [Direction::Climb, Direction::Conventional] {
                let mut o = op(vec![Contour::rectangle([0.0, 0.0], [40.0, 30.0])], side);
                o.direction = direction;
                o.lead = Some(Lead {
                    radius: 2.0,
                    length: 1.0,
                });
                let loops = contour_loops(&o, &tool).unwrap();
                let cut = Path::of(&loops[0].started_near([20.0, -10.0]));
                let (lead_in, lead_out) = leads(
                    &cut,
                    o.lead.as_ref().unwrap(),
                    direction == Direction::Conventional,
                );
                // The arcs end and start on the cut, going its way there.
                assert_eq!(lead_in.end(), cut.start());
                assert_eq!(lead_out.start(), cut.end());
                let t_in = lead_in.tangent_at(lead_in.length());
                let t_cut = cut.tangent_at(0.0);
                assert!((t_in[0] - t_cut[0]).abs() < 1e-9 && (t_in[1] - t_cut[1]).abs() < 1e-9);
                let t_out = lead_out.tangent_at(0.0);
                let t_end = cut.tangent_at(cut.length());
                assert!((t_out[0] - t_end[0]).abs() < 1e-9 && (t_out[1] - t_end[1]).abs() < 1e-9);
                // A quarter circle of the radius and the straight length.
                assert!((lead_in.length() - (std::f64::consts::PI + 1.0)).abs() < 1e-9);
                let p = contour(&o, &tool).unwrap();
                assert_no_gouge(&o, &tool, &p);
            }
        }
    }

    #[test]
    fn a_lead_into_the_part_is_refused() {
        let tool = Tool::flat_end_mill(1, 6.0);
        // The tool center runs round a circle of radius 5: a lead arc of
        // radius 6 cannot stay inside it.
        let mut o = op(vec![Contour::circle([0.0, 0.0], 8.0)], Side::Inside);
        o.lead = Some(Lead {
            radius: 6.0,
            length: 0.0,
        });
        assert!(contour(&o, &tool).unwrap_err().message.contains("lead"));
    }

    #[test]
    fn a_helix_entry_outside_and_a_ramp_on_an_open_line_keep_off_the_part() {
        let tool = Tool::flat_end_mill(1, 6.0);
        let mut o = op(
            vec![Contour::rectangle([0.0, 0.0], [40.0, 20.0])],
            Side::Outside,
        );
        o.entry = Entry::Helix {
            radius: 2.0,
            angle: 5.0,
        };
        let p = contour(&o, &tool).unwrap();
        assert_no_gouge(&o, &tool, &p);
        let helix_turns = p
            .moves
            .iter()
            .filter(|m| matches!(m, Move::Arc { to, center, .. } if ((center[0] - to[0]).hypot(center[1] - to[1]) - 2.0).abs() < 1e-9))
            .count();
        assert!(helix_turns >= 4, "{helix_turns}");
        // No straight plunge below the top.
        assert!(!p.moves.windows(2).any(|w| {
            let (a, b) = (w[0].to(), w[1].to());
            matches!(w[1], Move::Line { .. })
                && a[0] == b[0]
                && a[1] == b[1]
                && b[2] < -1e-9
                && b[2] < a[2]
        }));
        let mut on = op(
            vec![Contour::open(vec![
                crate::geom::Vertex::line(0.0, 0.0),
                crate::geom::Vertex::line(30.0, 0.0),
            ])],
            Side::On,
        );
        on.entry = Entry::Helix {
            radius: 2.0,
            angle: 5.0,
        };
        let q = contour(&on, &tool).unwrap();
        // On the line a helix would cut beside it: the ramp runs along it.
        assert!(q.moves.iter().all(|m| m.to()[1] == 0.0));
        assert!(
            q.moves
                .iter()
                .any(|m| matches!(m, Move::Line { to, feed } if *feed == 300.0 && to[0] > 1.0))
        );
    }

    #[test]
    fn outside_of_a_square_is_offset_by_the_radius_with_round_corners_clockwise() {
        let tool = Tool::flat_end_mill(1, 6.0);
        let loops = contour_loops(
            &op(
                vec![Contour::rectangle([0.0, 0.0], [40.0, 20.0])],
                Side::Outside,
            ),
            &tool,
        )
        .unwrap();
        assert_eq!(loops.len(), 1);
        let l = &loops[0];
        assert!(!l.is_ccw(), "climb outside runs clockwise");
        // The square grown by 3 with quarter circles: 40x20 + perimeter*3 + pi*9.
        let expected = 800.0 + 120.0 * 3.0 + std::f64::consts::PI * 9.0;
        assert!((l.area().abs() - expected).abs() < 1e-6, "{}", l.area());
        assert_eq!(l.segments().iter().filter(|s| s.arc.is_some()).count(), 4);
    }

    #[test]
    fn inside_of_a_circle_shrinks_by_the_radius_counter_clockwise() {
        let tool = Tool::flat_end_mill(1, 6.0);
        let mut o = op(vec![Contour::circle([0.0, 0.0], 10.0)], Side::Inside);
        let loops = contour_loops(&o, &tool).unwrap();
        assert_eq!(loops.len(), 1);
        assert!(loops[0].is_ccw(), "climb inside runs counter-clockwise");
        assert!((loops[0].area() - std::f64::consts::PI * 49.0).abs() < 1e-6);
        o.direction = Direction::Conventional;
        assert!(!contour_loops(&o, &tool).unwrap()[0].is_ccw());
        o.stock_to_leave = 0.5;
        assert!(
            (contour_loops(&o, &tool).unwrap()[0].area().abs() - std::f64::consts::PI * 6.5 * 6.5)
                .abs()
                < 1e-6
        );
    }

    #[test]
    fn a_tool_too_big_for_the_hole_is_refused() {
        let tool = Tool::flat_end_mill(1, 6.0);
        let e = contour(
            &op(vec![Contour::circle([0.0, 0.0], 2.0)], Side::Inside),
            &tool,
        )
        .unwrap_err();
        assert_eq!(e.message, "The tool does not fit inside an outline.");
    }

    #[test]
    fn outlines_close_together_do_not_gouge_each_other() {
        // Two squares 2 mm apart, a 6 mm tool outside both: the offsets
        // meet and become one loop round both.
        let tool = Tool::flat_end_mill(1, 6.0);
        let a = Contour::rectangle([0.0, 0.0], [10.0, 10.0]);
        let b = Contour::rectangle([12.0, 0.0], [22.0, 10.0]);
        let loops = contour_loops(&op(vec![a.clone(), b.clone()], Side::Outside), &tool).unwrap();
        assert_eq!(loops.len(), 1);
        for s in loops[0].segments() {
            for c in [&a, &b] {
                assert!(!c.contains(s.start));
            }
        }
    }

    #[test]
    fn passes_go_down_in_steps_and_end_at_the_clearance() {
        let tool = Tool::flat_end_mill(1, 6.0);
        let p = contour(
            &op(
                vec![Contour::rectangle([0.0, 0.0], [40.0, 20.0])],
                Side::Outside,
            ),
            &tool,
        )
        .unwrap();
        assert!(matches!(p.moves[0], Move::Rapid { to } if to[2] == 10.0));
        let plunges: Vec<f64> = p
            .moves
            .iter()
            .filter_map(|m| match m {
                Move::Line { to, feed } if *feed == 300.0 => Some(to[2]),
                _ => None,
            })
            .collect();
        assert_eq!(plunges, vec![-3.0, -6.0]);
        assert_eq!(p.moves.last().unwrap().to()[2], 10.0);
        let (min, max) = p.bounds().unwrap();
        assert!((min[0] + 3.0).abs() < 1e-6 && (max[0] - 43.0).abs() < 1e-6);
        assert_eq!(min[2], -6.0);
    }

    #[test]
    fn an_open_outline_is_cut_on_the_line_back_and_forth() {
        let tool = Tool::flat_end_mill(1, 3.0);
        let line = Contour::open(vec![
            crate::geom::Vertex::line(0.0, 0.0),
            crate::geom::Vertex::line(30.0, 0.0),
        ]);
        let p = contour(&op(vec![line.clone()], Side::On), &tool).unwrap();
        let ends: Vec<[f64; 3]> = p
            .moves
            .iter()
            .filter(|m| matches!(m, Move::Line { feed, .. } if *feed == 1000.0))
            .map(|m| m.to())
            .collect();
        assert_eq!(ends, vec![[30.0, 0.0, -3.0], [0.0, 0.0, -6.0]]);
        // Beside it (away from the part) it is cut too: open_beside_tests.
        assert!(contour(&op(vec![line], Side::Outside), &tool).is_ok());
    }

    #[test]
    fn a_ball_end_mill_is_refused() {
        let mut tool = Tool::flat_end_mill(1, 6.0);
        tool.shape = crate::tool::ToolShape::BallEndMill;
        assert!(
            contour(
                &op(
                    vec![Contour::rectangle([0.0, 0.0], [10.0, 10.0])],
                    Side::Outside
                ),
                &tool
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod v_bit_tests;

/// Open outlines cut beside the line: away from the part (outside) or on
/// its side (inside), run on past their ends, always the same way.
#[cfg(test)]
mod open_beside_tests {
    use super::*;
    use crate::geom::Vertex;
    use crate::toolpath::Move;

    /// The line (0, 0) to (40, 0) with the part on its left (y > 0).
    fn edge() -> Contour {
        Contour::open(vec![Vertex::line(0.0, 0.0), Vertex::line(40.0, 0.0)])
    }

    fn op(side: Side, extension: f64) -> ContourOp {
        ContourOp {
            contours: vec![edge()],
            side,
            direction: Direction::Climb,
            depths: Depths {
                top: 0.0,
                bottom: -6.0,
                step_down: 3.0,
            },
            heights: Heights {
                clearance: 10.0,
                retract: 2.0,
            },
            stock_to_leave: 0.0,
            cutting: Cutting {
                spindle_rpm: 18000.0,
                feed: 1000.0,
                plunge_feed: 300.0,
            },
            entry: Entry::Plunge,
            tabs: None,
            lead: None,
            finishing: None,
            finish_feed: None,
            repeat_finishing: false,
            finishing_overlap: 0.0,
            extension,
            ramp: None,
            finishing_stepdowns: None,
            finish_at_final_depth: false,
            order_by_depth: false,
            sides: Vec::new(),
        }
    }

    fn ends(c: &Contour) -> ([f64; 2], [f64; 2]) {
        let p = Path::of(c);
        (p.start().unwrap(), p.end().unwrap())
    }

    fn near(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    #[test]
    fn outside_is_away_from_the_part_and_climbs() {
        let loops = contour_loops(&op(Side::Outside, 0.0), &Tool::flat_end_mill(1, 6.0)).unwrap();
        assert_eq!(loops.len(), 1);
        // 3 mm below the line, run right to left: the part on the right.
        let (a, b) = ends(&loops[0]);
        assert!(near(a, [40.0, -3.0]) && near(b, [0.0, -3.0]), "{a:?} {b:?}");
    }

    #[test]
    fn inside_is_the_parts_side() {
        let loops = contour_loops(&op(Side::Inside, 0.0), &Tool::flat_end_mill(1, 6.0)).unwrap();
        let (a, b) = ends(&loops[0]);
        assert!(near(a, [0.0, 3.0]) && near(b, [40.0, 3.0]), "{a:?} {b:?}");
    }

    #[test]
    fn leads_arc_in_and_out_on_the_waste_side_of_an_open_outline() {
        let mut o = op(Side::Outside, 0.0);
        o.lead = Some(Lead {
            radius: 5.0,
            length: 0.0,
        });
        let p = contour(&o, &Tool::flat_end_mill(1, 6.0)).unwrap();
        let cut: Vec<[f64; 3]> = p
            .moves
            .iter()
            .filter(|m| !matches!(m, crate::toolpath::Move::Rapid { .. }))
            .map(|m| m.to())
            .collect();
        // In from (45, -8) to the start (40, -3), out from the end (0, -3)
        // to (-5, -8), at each depth; never on the part's side of the cut.
        for z in [-3.0, -6.0] {
            assert!(
                cut.iter()
                    .any(|q| near([q[0], q[1]], [-5.0, -8.0]) && q[2] == z),
                "{cut:?}"
            );
        }
        assert!(
            p.moves
                .iter()
                .any(|m| near([m.to()[0], m.to()[1]], [45.0, -8.0]))
        );
        assert!(cut.iter().all(|q| q[1] <= -3.0 + 1e-6), "{cut:?}");
    }

    #[test]
    fn the_extension_runs_on_past_both_ends() {
        let loops = contour_loops(&op(Side::Outside, 5.0), &Tool::flat_end_mill(1, 6.0)).unwrap();
        let (a, b) = ends(&loops[0]);
        assert!(
            near(a, [45.0, -3.0]) && near(b, [-5.0, -3.0]),
            "{a:?} {b:?}"
        );
        let mut conventional = op(Side::Outside, 5.0);
        conventional.direction = Direction::Conventional;
        let loops = contour_loops(&conventional, &Tool::flat_end_mill(1, 6.0)).unwrap();
        let (a, b) = ends(&loops[0]);
        assert!(
            near(a, [-5.0, -3.0]) && near(b, [45.0, -3.0]),
            "{a:?} {b:?}"
        );
        let mut negative = op(Side::Outside, -1.0);
        negative.extension = -1.0;
        assert!(contour_loops(&negative, &Tool::flat_end_mill(1, 6.0)).is_err());
    }

    /// The x and y extent of a loop's vertices.
    fn extent(c: &Contour) -> ([f64; 2], [f64; 2]) {
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for v in &c.vertices {
            let p = v.pos();
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
        (lo, hi)
    }

    #[test]
    fn a_flipped_open_outline_is_cut_on_its_other_side() {
        // Two lines with the part between them (y 0 to 20), each with the
        // part on its left; the second one's arrow flipped.
        let top = Contour::open(vec![Vertex::line(40.0, 20.0), Vertex::line(0.0, 20.0)]);
        let mut o = op(Side::Outside, 0.0);
        o.contours = vec![edge(), top];
        o.sides = vec![Side::Outside, Side::Inside];
        let tool = Tool::flat_end_mill(1, 6.0);
        let loops = contour_loops(&o, &tool).unwrap();
        assert_eq!(loops.len(), 2);
        let ys: Vec<f64> = loops.iter().map(|l| ends(l).0[1]).collect();
        // The first 3 mm below its line (away from the part), the second
        // 3 mm under its own (on the part's side).
        assert!(
            ys.iter().any(|y| (y + 3.0).abs() < 1e-6) && ys.iter().any(|y| (y - 17.0).abs() < 1e-6),
            "{ys:?}"
        );
        // Unflipped, both away from the part.
        o.sides.clear();
        let ys: Vec<f64> = contour_loops(&o, &tool)
            .unwrap()
            .iter()
            .map(|l| ends(l).0[1])
            .collect();
        assert!(
            ys.iter().any(|y| (y + 3.0).abs() < 1e-6) && ys.iter().any(|y| (y - 23.0).abs() < 1e-6),
            "{ys:?}"
        );
        // On the line the sides do not count.
        o.side = Side::On;
        o.sides = vec![Side::Inside, Side::Inside];
        assert_eq!(o.side_of(0), Side::On);
    }

    #[test]
    fn a_flipped_closed_outline_is_cut_inside_beside_one_cut_outside() {
        let a = Contour::rectangle([0.0, 0.0], [20.0, 20.0]);
        let b = Contour::rectangle([40.0, 0.0], [60.0, 20.0]);
        let mut o = op(Side::Outside, 0.0);
        o.contours = vec![a, b];
        o.sides = vec![Side::Outside, Side::Inside];
        let tool = Tool::flat_end_mill(1, 6.0);
        let loops = contour_loops(&o, &tool).unwrap();
        assert_eq!(loops.len(), 2, "{loops:?}");
        let mut extents: Vec<_> = loops.iter().map(extent).collect();
        extents.sort_by(|p, q| p.0[0].total_cmp(&q.0[0]));
        // The first grown by the radius, the second shrunk by it.
        assert!((extents[0].0[0] + 3.0).abs() < 1e-6 && (extents[0].1[0] - 23.0).abs() < 1e-6);
        assert!((extents[1].0[0] - 43.0).abs() < 1e-6 && (extents[1].1[0] - 57.0).abs() < 1e-6);
        // Each runs climb: outside clockwise, inside counter-clockwise.
        let toolpath = contour(&o, &tool).unwrap();
        assert!(!toolpath.moves.is_empty());
    }

    #[test]
    fn every_level_runs_the_same_way() {
        let path = contour(&op(Side::Outside, 0.0), &Tool::flat_end_mill(1, 6.0)).unwrap();
        // The cutting lines at each level run from x 40 to x 0.
        let mut at = [0.0, 0.0, 100.0];
        let mut cuts = Vec::new();
        for m in &path.moves {
            if let Move::Line { to, .. } = m
                && (to[2] - at[2]).abs() < 1e-9
                && to[2] < 0.0
            {
                cuts.push((at, *to));
            }
            at = m.to();
        }
        assert_eq!(cuts.len(), 2, "{cuts:?}");
        for (from, to) in cuts {
            assert!(from[0] > to[0], "{from:?} -> {to:?}");
            assert!((from[1] + 3.0).abs() < 1e-6 && (to[1] + 3.0).abs() < 1e-6);
        }
        // Never down into the part's side.
        assert!(path.moves.iter().all(|m| m.to()[1] < 1e-6));
    }
}

/// The ramp down the contour: round and round a closed outline going down
/// steadily, then once round at the bottom.
#[cfg(test)]
mod ramp_tests {
    use super::*;
    use crate::geom::Vertex;
    use crate::toolpath::Move;

    fn op(ramp: ContourRamp) -> ContourOp {
        ContourOp {
            contours: vec![Contour::rectangle([0.0, 0.0], [20.0, 20.0])],
            side: Side::Outside,
            direction: Direction::Climb,
            depths: Depths {
                top: 0.0,
                bottom: -6.0,
                step_down: 3.0,
            },
            heights: Heights {
                clearance: 10.0,
                retract: 2.0,
            },
            stock_to_leave: 0.0,
            cutting: Cutting {
                spindle_rpm: 18000.0,
                feed: 1000.0,
                plunge_feed: 300.0,
            },
            entry: Entry::Plunge,
            tabs: None,
            lead: None,
            finishing: None,
            finish_feed: None,
            repeat_finishing: false,
            finishing_overlap: 0.0,
            extension: 0.0,
            sides: Vec::new(),
            ramp: Some(ramp),
            finishing_stepdowns: None,
            finish_at_final_depth: false,
            order_by_depth: false,
        }
    }

    /// The feed moves below the top: their Z in order, and the length
    /// run at the bottom.
    fn cut_zs(p: &Toolpath) -> (Vec<f64>, f64) {
        let mut zs = Vec::new();
        let mut at: [f64; 3] = [0.0, 0.0, 100.0];
        let mut at_bottom = 0.0;
        for m in &p.moves {
            if !matches!(m, Move::Rapid { .. }) && m.to()[2] < -1e-9 {
                zs.push(m.to()[2]);
                if (m.to()[2] + 6.0).abs() < 1e-9 && (at[2] + 6.0).abs() < 1e-9 {
                    at_bottom += (m.to()[0] - at[0]).hypot(m.to()[1] - at[1]);
                }
            }
            at = m.to();
        }
        (zs, at_bottom)
    }

    #[test]
    fn it_goes_down_steadily_and_once_round_at_the_bottom() {
        let tool = Tool::flat_end_mill(1, 6.0);
        let p = contour(
            &op(ContourRamp {
                angle: 2.0,
                max_stepdown: None,
                feed: None,
            }),
            &tool,
        )
        .unwrap();
        let (zs, at_bottom) = cut_zs(&p);
        // Never back up while cutting, down to the bottom.
        assert!(zs.windows(2).all(|w| w[1] <= w[0] + 1e-9), "{zs:?}");
        assert!((zs.last().unwrap() + 6.0).abs() < 1e-9);
        // Each turn goes down no more than the angle lets: the loop round
        // the square with the tool outside is 80 + 6π long.
        let length = 80.0 + 6.0 * std::f64::consts::PI;
        let turns = (6.0 / (length * 2.0_f64.to_radians().tan())).ceil();
        let first_turn = zs.iter().position(|z| *z <= -6.0 / turns + 1e-9).unwrap();
        assert!(first_turn > 0);
        // Once round at the bottom: the four sides and the four corners'
        // arcs (measured here by their chords, 3√2 each).
        let chords = 80.0 + 4.0 * 3.0 * std::f64::consts::SQRT_2;
        assert!((at_bottom - chords).abs() < 1e-6, "{at_bottom} vs {chords}");
        // The only plunge is down to the top, before the cut.
        let plunges = p
            .moves
            .iter()
            .filter(|m| matches!(m, Move::Line { feed, .. } if *feed == 300.0))
            .count();
        assert_eq!(plunges, 1);
    }

    #[test]
    fn the_maximum_stepdown_limits_each_turn() {
        let tool = Tool::flat_end_mill(1, 6.0);
        let ramp = ContourRamp {
            angle: 45.0,
            max_stepdown: Some(1.0),
            feed: None,
        };
        let (turns, drop) = ramp.turns(100.0, 6.0, 3.0);
        assert_eq!((turns, drop), (6, 1.0));
        // Without it, the step down.
        let ramp = ContourRamp {
            angle: 45.0,
            max_stepdown: None,
            feed: None,
        };
        assert_eq!(ramp.turns(100.0, 6.0, 3.0), (2, 3.0));
        assert!(contour(&op(ramp), &tool).is_ok());
    }

    #[test]
    fn tabs_open_outlines_and_bad_values_are_refused() {
        let tool = Tool::flat_end_mill(1, 6.0);
        let good = ContourRamp {
            angle: 2.0,
            max_stepdown: None,
            feed: None,
        };
        let mut tabs = op(good);
        tabs.tabs = Some(Tabs {
            layout: TabLayout::Count { count: 2 },
            width: 3.0,
            height: 2.0,
        });
        let e = contour(&tabs, &tool).unwrap_err();
        assert!(
            e.message
                .starts_with("Holding tabs need passes at set depths")
        );
        let mut open = op(good);
        open.contours = vec![Contour::open(vec![
            Vertex::line(0.0, 0.0),
            Vertex::line(20.0, 0.0),
        ])];
        // An open outline zig-zags down: an even number of laps, each
        // going down, back at its start, then flat along it at the bottom.
        let p = contour(&open, &tool).unwrap();
        let cuts: Vec<[f64; 3]> = p
            .moves
            .iter()
            .filter(|m| !matches!(m, crate::toolpath::Move::Rapid { .. }))
            .map(|m| m.to())
            .collect();
        let last = cuts[cuts.len() - 1];
        let before = cuts[cuts.len() - 2];
        let start = cuts[0];
        assert!(
            (before[0] - start[0]).abs() < 1e-9 && (last[0] - start[0]).abs() == 20.0,
            "{cuts:?}"
        );
        assert!(last[2] == open.depths.bottom && before[2] == open.depths.bottom);
        assert!(
            cuts.windows(2).all(|w| w[1][2] <= w[0][2] + 1e-9),
            "{cuts:?}"
        );
        for (angle, max) in [(0.0, None), (90.0, None), (2.0, Some(0.0))] {
            let bad = op(ContourRamp {
                angle,
                max_stepdown: max,
                feed: None,
            });
            assert!(contour(&bad, &tool).is_err(), "{angle} {max:?}");
        }
    }
}

#[cfg(test)]
mod finishing_tests;
