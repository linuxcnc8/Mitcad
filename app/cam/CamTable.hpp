// SPDX-License-Identifier: MIT
#pragma once

// The machine's table in Simulate (FX1, docs/cam.md "The machine's
// table"): the `cam_table` query's table as a lit solid with its holes'
// rings, in the design's coordinates. Plain Qt Core and arithmetic: no
// view, no model.

#include <vector>

#include <QJsonObject>
#include <QString>

#include "CamToolSolid.hpp"
#include "CamToolpaths.hpp"

namespace mitcad::cam {

struct TableSolid {
  SolidPart part;
  // The holes' rings: two points (x, y, z each) per segment.
  std::vector<float> lines;
  // "CAM table: grid_plate, under_stock, 280 hole(s), 12 triangles": the
  // log line.
  QString log;

  bool empty() const { return part.empty(); }
};

// The table of a `cam_table` answer (empty when the machine has none).
TableSolid tableSolid(const QJsonObject& answer, const WorkFrame& frame);

} // namespace mitcad::cam
