// SPDX-License-Identifier: MIT
#pragma once

// Simulate's player for milling setups (app/COMMANDS.md "The CNC group",
// docs/cam.md "Simulation playback"): the setup's timeline (`cam_timeline`)
// read once, a time on it turned into the place of the program (the moves
// done and the share of the move in flight, which `cam_playback` cuts),
// what happens then (the move or what the post writes between the
// operations), the places the transport jumps to, and the readouts' words.
// Plain Qt Core and arithmetic: no widgets, no model.

#include <optional>
#include <vector>

#include <QJsonObject>
#include <QString>

#include "CamToolpaths.hpp"

namespace mitcad::cam {

// A move of the program on the timeline (`cam_timeline`'s moves).
struct TimedMove {
  double start = 0.0;
  double duration = 0.0;
  int operation = 0; // index into PlayerTimeline::operations
  int move = 0;      // in its operation
  QString kind;      // rapid, line, plunge, arc
  double feed = 0.0; // mm/min
  Point3 to{0.0, 0.0, 0.0};
};

struct TimedOperation {
  int id = 0;
  QString name;
  int tool = 0;
  QString toolName;
  double spindleRpm = 0.0;
  double start = 0.0; // its first move
  double end = 0.0;   // its last move's end
  int first = 0;      // its first move's index in the program
  int moves = 0;
};

// What the post writes between the moves: retract, tool_change, spin_up,
// park.
struct TimedEvent {
  QString kind;
  double start = 0.0;
  double duration = 0.0;
  int tool = 0;
  QString name;   // a tool change's tool
  QString change; // manual, controller, program
  double rpm = 0.0;
  double z = 0.0; // a retract's height
};

// The place a time is at.
struct PlayerPlace {
  double time = 0.0;
  int done = 0;          // moves of the program done
  double fraction = 0.0; // of the next one
  int operation = -1;    // the operation of the move in flight or next; -1 none
  int move = -1;         // the move in flight in its operation; -1 between moves
  int event = -1;        // the event going on; -1 none
  bool atEnd = false;
};

struct PlayerTimeline {
  double total = 0.0;
  int toolChanges = 0;
  int operatorStops = 0;
  std::optional<Point3> machineOrigin;
  std::vector<TimedOperation> operations;
  std::vector<TimedMove> moves;
  std::vector<TimedEvent> events;

  static PlayerTimeline of(const QJsonObject& timeline);
  bool empty() const { return moves.empty(); }

  PlayerPlace at(double time) const;
  // Where the transport jumps from `time` (the next is the end, the
  // previous the start when there is none).
  double nextMove(double time) const;
  double previousMove(double time) const;
  double nextOperation(double time) const;
  double previousOperation(double time) const;
  double nextToolChange(double time) const;
  double previousToolChange(double time) const;
};

// "1:05.3", "1:02:05": a time of the timeline.
QString timeText(double seconds);

// The readouts' words at a place, the tip in work coordinates.
struct PlayerReadout {
  QString time;      // "1:05.3 / 12:40.0 + 3 tool changes"
  QString work;      // "X 12.000  Y -3.500  Z 2.000"
  QString machine;   // the same in machine coordinates; "—" not known
  QString feed;      // "F 800 mm/min", "Rapid 6,000 mm/min", "—"
  QString spindle;   // "S 9,000 rpm", "—"
  QString tool;      // "T3 6 mm end mill"
  QString operation; // "Pocket 1, move 12 of 40"
  QString action;    // "Feed", "Plunge", "Tool change (by hand)", "End"…
};
PlayerReadout readout(const PlayerTimeline& timeline, const PlayerPlace& place, const Point3& tip);

// "CAM player at 12.3 s of 45.6: Pocket 1, move 12 of 40", for the UI
// tests.
QString playerLog(const PlayerTimeline& timeline, const PlayerPlace& place);

} // namespace mitcad::cam
