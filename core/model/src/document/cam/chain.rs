// SPDX-License-Identifier: MIT
//! The chain of an edge for a contour's picks (Fusion's closed chain): the
//! loop of edges round the face beside the edge that is level with the
//! setup's work plane, so that one right click on an edge picks a whole
//! outline (a slot, a hole, the part's outside).

use mitcad_vec3::{cross, norm, sub};
use serde_json::{Value, json};

use super::super::{Document, ModelError, invalid};
use crate::cam::outline::{self, WorkFrame};
use crate::cam::{CamInput, SetupRef};
use crate::features::OccurrencePath;
use crate::ids::BodyUid;
use crate::kernel::Kernel;
use crate::topo::{EdgeName, FaceBoundaryRef};

/// Ends closer than this join (mm), as the outlines' own chaining does.
const JOIN: f64 = 1e-3;

impl<K: Kernel> Document<K> {
    /// The `cam_edge_chain` query: `{"face", "edges"}`, the face beside
    /// `edge` that is level with `setup`'s work plane and the edges of its
    /// boundary loop that holds `edge`, in their order round the loop.
    pub fn cam_edge_chain_json(
        &self,
        setup: &SetupRef,
        body: BodyUid,
        edge: &EdgeName,
        occurrence: &OccurrencePath,
    ) -> Result<Value, ModelError> {
        const NO_LEVEL_FACE: &str =
            "The edge borders no face level with the work plane: pick its edges one by one.";
        let index = self.cam_setup_index(setup)?;
        let sf = self
            .cam_setup_frame(&self.state.cam.setups[index])
            .map_err(invalid)?;
        let shape = self
            .body_shape(body)
            .ok_or_else(|| invalid("The body is not in the design at the timeline marker."))?;
        let input = CamInput::Edges {
            body,
            edges: vec![edge.clone()],
            occurrence: occurrence.clone(),
        };
        let placement = self.cam_input_placement(&input).map_err(invalid)?;
        // The face beside the edge whose plane is across the work Z.
        let face = edge
            .faces()
            .iter()
            .find(|face| {
                self.kernel().face_plane(shape, face).is_ok_and(|plane| {
                    let normal = placement.apply_vector(plane.normal);
                    let length = norm(normal);
                    length > 1e-12 && norm(cross(normal, sf.frame.z)) <= 1e-6 * length
                })
            })
            .ok_or_else(|| invalid(NO_LEVEL_FACE))?;
        let boundary = self
            .kernel()
            .face_boundary(shape, face)
            .map_err(|_| invalid(NO_LEVEL_FACE))?;
        // Each boundary edge with its two ends.
        let ends: Vec<(Option<&EdgeName>, [f64; 3], [f64; 3])> = boundary
            .iter()
            .filter_map(|(name, curve)| {
                let piece = outline::piece_of_curve(curve)?;
                let segs = outline::work_segments(&piece, &WorkFrame::MODEL);
                let (first, last) = (segs.first()?, segs.last()?);
                let named = match name {
                    FaceBoundaryRef::Named(e) => Some(e),
                    FaceBoundaryRef::Profile { .. } => None,
                };
                Some((named, first.a, last.b))
            })
            .collect();
        let start = ends
            .iter()
            .position(|(name, _, _)| *name == Some(edge))
            .ok_or_else(|| invalid(NO_LEVEL_FACE))?;
        // Round the loop from the edge, end to end.
        let meets = |a: [f64; 3], b: [f64; 3]| norm(sub(a, b)) <= JOIN;
        let mut order = vec![start];
        let mut at = ends[start].2;
        while !meets(at, ends[start].1) {
            let Some((next, far)) = ends.iter().enumerate().find_map(|(i, (_, a, b))| {
                if order.contains(&i) {
                    None
                } else if meets(*a, at) {
                    Some((i, *b))
                } else if meets(*b, at) {
                    Some((i, *a))
                } else {
                    None
                }
            }) else {
                break;
            };
            order.push(next);
            at = far;
        }
        let edges: Vec<String> = order
            .iter()
            .filter_map(|&i| ends[i].0.map(ToString::to_string))
            .collect();
        Ok(json!({"face": face.to_string(), "edges": edges}))
    }
}
