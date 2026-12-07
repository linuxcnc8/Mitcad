// SPDX-License-Identifier: MIT
// The stock in Simulate (mitcad#1013, cam/CamStock.hpp): the grid read
// from the query, runs and their changes, the surface with its sides and
// shades by the material left, the snapshots' places along the playback
// and the log lines the UI tests read.
#include "UnitTests.hpp"
#include "cam/CamStock.hpp"

#include <cmath>
#include <cstdio>
#include <vector>

#include <QJsonArray>
#include <QJsonObject>

namespace {

int failures = 0;

void check(bool condition, const char* expression, int line) {
  if (!condition) {
    std::fprintf(stderr, "cam_stock.cpp:%d: check failed: %s\n", line, expression);
    ++failures;
  }
}

#define CHECK(expr) check((expr), #expr, __LINE__)

using mitcad::cam::StockGrid;

// A grid of 3 x 2 nodes 1 mm apart from (0, 0), the stock from -10 to 0.
QJsonObject gridJson() {
  return {{QStringLiteral("origin"), QJsonArray{0.0, 0.0}},
          {QStringLiteral("step"), QJsonArray{1.0, 1.0}},
          {QStringLiteral("nx"), 3},
          {QStringLiteral("ny"), 2},
          {QStringLiteral("bottom"), -10.0},
          {QStringLiteral("top"), 0.0}};
}

// The design's own axes at the model origin.
mitcad::cam::WorkFrame modelFrame() {
  return mitcad::cam::WorkFrame::of({{QStringLiteral("origin"), QJsonArray{0.0, 0.0, 0.0}},
                                     {QStringLiteral("x"), QJsonArray{1.0, 0.0, 0.0}},
                                     {QStringLiteral("y"), QJsonArray{0.0, 1.0, 0.0}},
                                     {QStringLiteral("z"), QJsonArray{0.0, 0.0, 1.0}}});
}

void gridTests() {
  const StockGrid grid = StockGrid::of(gridJson());
  CHECK(grid.valid());
  CHECK(grid.nodes() == 6);
  CHECK(grid.bottom == -10.0);
  CHECK(!StockGrid::of(QJsonObject{}).valid());
}

void runsTests() {
  std::vector<float> z(6, 0.0f);
  CHECK(mitcad::cam::applyRuns(QJsonArray{0, 2, -1250, 3, 0, 1}, z));
  CHECK(z[0] == 0.0f && z[2] == -1.25f && z[4] == -1.25f && z[5] == 0.0f);
  // Changes: two unchanged, one lowered, three unchanged.
  CHECK(mitcad::cam::applyRuns(QJsonArray{0, -2, -3000, 1, 0, -3}, z));
  CHECK(z[1] == 0.0f && z[2] == -3.0f && z[3] == -1.25f);
  CHECK(!mitcad::cam::applyRuns(QJsonArray{0, 5}, z));
  CHECK(!mitcad::cam::applyRuns(QJsonArray{0, 7}, z));
  CHECK(!mitcad::cam::applyRuns(QJsonArray{0}, z));
}

void meshTests() {
  const StockGrid grid = StockGrid::of(gridJson());
  const std::vector<float> flat(6, 0.0f);
  const mitcad::cam::StockMesh mesh = mitcad::cam::stockMesh(grid, flat, modelFrame());
  // Two cells of two triangles; six sides of two triangles (two along X
  // on each long edge, one along Y on each short edge).
  CHECK(mesh.triangleCount() == 4 + 2 * 6);
  CHECK(mesh.vertices() == 6 + 4 * 6);
  CHECK(!mesh.remaining);
  CHECK(mesh.points.size() == mesh.normals.size());
  CHECK(static_cast<int>(mesh.shades.size()) == mesh.vertices());
  // A flat top faces up.
  CHECK(std::abs(mesh.normals[2] - 1.0f) < 1e-6f);
  CHECK(mesh.log() == QStringLiteral("CAM stock overlay: 30 vertices, 16 triangles, plain"));
  // A stock cut through everywhere has nothing to draw.
  const std::vector<float> through(6, -10.0f);
  CHECK(mitcad::cam::stockMesh(grid, through, modelFrame()).empty());
  CHECK(mitcad::cam::stockMesh(grid, through, modelFrame()).log() == QStringLiteral("CAM stock overlay: none"));
  // Heights that do not fit the grid draw nothing.
  CHECK(mitcad::cam::stockMesh(grid, std::vector<float>(5, 0.0f), modelFrame()).empty());

  // Shaded by the material left over a part 1 mm under the top: the first
  // node 1 mm thick, the last cut 0.5 mm into it, the rest at the part.
  const std::vector<float> part(6, -1.0f);
  std::vector<float> cut(6, -1.0f);
  cut[0] = 0.0f;
  cut[5] = -1.5f;
  const mitcad::cam::StockMesh shaded = mitcad::cam::stockMesh(grid, cut, modelFrame(), &part, 0.01, 1.0);
  CHECK(shaded.remaining);
  CHECK(std::abs(shaded.shades[0] - 1.0f) < 1e-6f);
  CHECK(shaded.shades[5] == -1.0f);
  CHECK(shaded.shades[2] == 0.0f);
  CHECK(shaded.log().endsWith(QStringLiteral("by the material left")));
}

void frameTests() {
  CHECK(mitcad::cam::framePlaces(0, 10).empty());
  CHECK(mitcad::cam::framePlaces(3, 10) == (std::vector<int>{1, 2}));
  const std::vector<int> places = mitcad::cam::framePlaces(1001, 4);
  CHECK(places == (std::vector<int>{250, 500, 750, 1000}));
  CHECK(mitcad::cam::frameAt(places, 0) == -1);
  CHECK(mitcad::cam::frameAt(places, 250) == 0);
  CHECK(mitcad::cam::frameAt(places, 749) == 1);
  CHECK(mitcad::cam::frameAt(places, 1000) == 3);
}

// A grid of nx x ny nodes `step` apart, the stock from -10 to 0.
StockGrid squareGrid(int nx, int ny, double step) {
  return StockGrid::of({{QStringLiteral("origin"), QJsonArray{0.0, 0.0}},
                        {QStringLiteral("step"), QJsonArray{step, step}},
                        {QStringLiteral("nx"), nx},
                        {QStringLiteral("ny"), ny},
                        {QStringLiteral("bottom"), -10.0},
                        {QStringLiteral("top"), 0.0}});
}

// Sharp walls (S4c): a square boss 5 mm high on a floor, 0.5 mm grid.
void wallTests() {
  const int n = 20;
  const StockGrid grid = squareGrid(n, n, 0.5);
  std::vector<float> boss(grid.nodes(), -5.0f);
  for (int j = 5; j <= 14; ++j) {
    for (int i = 5; i <= 14; ++i) {
      boss[static_cast<std::size_t>(j * n + i)] = 0.0f;
    }
  }
  const mitcad::cam::StockMesh mesh = mitcad::cam::stockMesh(grid, boss, modelFrame());
  const auto normalZ = [&mesh](int v) { return mesh.normals[static_cast<std::size_t>(v) * 3 + 2]; };
  // The top at the wall's edge and the floor at its foot stay level: their
  // normals do not lean into the wall (the first vertices are the nodes').
  CHECK(std::abs(normalZ(10 * n + 5) - 1.0f) < 1e-6f);
  CHECK(std::abs(normalZ(10 * n + 4) - 1.0f) < 1e-6f);
  // The wall has vertices of its own, level, facing out: on the side at
  // X = 2.5 (i = 5) along -X.
  CHECK(mesh.vertices() > static_cast<int>(grid.nodes()) + 4 * 4 * (n - 1));
  bool facesOut = false;
  for (int v = static_cast<int>(grid.nodes()); v < mesh.vertices(); ++v) {
    const auto k = static_cast<std::size_t>(v) * 3;
    if (std::abs(mesh.points[k] - 2.5f) < 1e-6f && std::abs(mesh.points[k + 1] - 5.0f) < 1e-6f &&
        std::abs(mesh.normals[k] + 1.0f) < 1e-6f && std::abs(mesh.normals[k + 2]) < 1e-6f) {
      facesOut = true;
    }
  }
  CHECK(facesOut);
  // A gentle slope (a rise of half a step per step, 27 degrees) is no wall.
  std::vector<float> ramp(grid.nodes());
  for (int j = 0; j < n; ++j) {
    for (int i = 0; i < n; ++i) {
      ramp[static_cast<std::size_t>(j * n + i)] = static_cast<float>(-5.0 + 0.25 * i);
    }
  }
  const mitcad::cam::StockMesh slope = mitcad::cam::stockMesh(grid, ramp, modelFrame());
  CHECK(slope.vertices() == static_cast<int>(grid.nodes()) + 4 * 4 * (n - 1));
}

// Tiles (S4c): their surfaces add up to the whole one; a change draws again
// only the tiles it touches and those whose normals it turns.
void tileTests() {
  const StockGrid grid = squareGrid(300, 200, 0.5);
  const mitcad::cam::StockTiling tiling = mitcad::cam::StockTiling::of(grid, 128);
  // 299 x 199 cells, 128 a side: 3 x 2 tiles; 64 a side (the default): 5 x 4.
  CHECK(mitcad::cam::StockTiling::of(grid).count() == 20);
  CHECK(tiling.across == 3 && tiling.down == 2 && tiling.count() == 6);
  CHECK(mitcad::cam::StockTiling::of(StockGrid{}).count() == 0);
  std::vector<float> heights(grid.nodes(), 0.0f);
  for (std::size_t k = 0; k < heights.size(); k += 7) {
    heights[k] = -3.0f;
  }
  int vertices = 0;
  int triangles = 0;
  for (int t = 0; t < tiling.count(); ++t) {
    const mitcad::cam::StockMesh tile = mitcad::cam::stockTileMesh(grid, heights, modelFrame(), tiling, t);
    triangles += tile.triangleCount();
    vertices += tile.vertices();
  }
  const mitcad::cam::StockMesh whole = mitcad::cam::stockMesh(grid, heights, modelFrame());
  CHECK(triangles == whole.triangleCount());
  CHECK(vertices > whole.vertices()); // the tiles' edges' nodes are in both
  // Built side by side, the same tiles in the order asked; none asked: all.
  const std::vector<mitcad::cam::StockMesh> some =
      mitcad::cam::stockTileMeshes(grid, heights, modelFrame(), tiling, {4, 1});
  CHECK(some.size() == 2);
  CHECK(some[0].points == mitcad::cam::stockTileMesh(grid, heights, modelFrame(), tiling, 4).points);
  CHECK(some[1].triangles == mitcad::cam::stockTileMesh(grid, heights, modelFrame(), tiling, 1).triangles);
  CHECK(mitcad::cam::stockTileMeshes(grid, heights, modelFrame(), tiling, {}).size() == 6);
  // One node changed at (10, 10): the first tile only.
  const auto node = [](int i, int j) { return static_cast<qint64>(j) * 300 + i; };
  CHECK(mitcad::cam::changedTiles(QJsonArray{0, -node(10, 10), -1000, 1, 0, -(60000 - node(10, 10) - 1)}, tiling) ==
        (std::vector<int>{0}));
  // At (128, 10), beside the first tile's last cells: the first two.
  CHECK(mitcad::cam::changedTiles(QJsonArray{0, -node(128, 10), -1000, 1, 0, -(60000 - node(128, 10) - 1)}, tiling) ==
        (std::vector<int>{0, 1}));
  // Nothing changed: none.
  CHECK(mitcad::cam::changedTiles(QJsonArray{0, -60000}, tiling).empty());
}

void logTests() {
  CHECK(mitcad::cam::stockLog(QStringLiteral("Setup 1"), StockGrid::of(gridJson()), 60) ==
        QStringLiteral("CAM stock: Setup 1, 3 x 2 nodes, 60 snapshots"));
  const QJsonObject remaining{{QStringLiteral("max"), 0.5},
                              {QStringLiteral("mean"), 0.125},
                              {QStringLiteral("gouge"), 0.0},
                              {QStringLiteral("beside"), 0.0},
                              {QStringLiteral("thickest"), QJsonArray{QJsonObject{}, QJsonObject{}}}};
  CHECK(mitcad::cam::remainingLog(QStringLiteral("Setup 1"), remaining) ==
        QStringLiteral("CAM remaining material: Setup 1: max 0.5, mean 0.125, gouge 0, beside 0, 2 place(s)"));
}

} // namespace

int camStockTests() {
  failures = 0;
  gridTests();
  runsTests();
  meshTests();
  wallTests();
  tileTests();
  frameTests();
  logTests();
  return failures;
}
MITCAD_UNIT_TEST(camStockTests);
