// SPDX-License-Identifier: MIT
// Simulate's player for milling setups (cam/CamPlayback.hpp): the
// timeline of `cam_timeline` read, a time turned into the moves done and
// the share of the move in flight, what goes on between the operations,
// the transport's jumps, the readouts' and the log's words.
#include "UnitTests.hpp"
#include "cam/CamPlayback.hpp"

#include <cmath>
#include <cstdio>

#include <QJsonArray>
#include <QJsonObject>

namespace {

int failures = 0;

void check(bool condition, const char* expression, int line) {
  if (!condition) {
    std::fprintf(stderr, "cam_player.cpp:%d: check failed: %s\n", line, expression);
    ++failures;
  }
}

#define CHECK(expr) check((expr), #expr, __LINE__)

using mitcad::cam::PlayerPlace;
using mitcad::cam::PlayerTimeline;

bool near(double a, double b) { return std::abs(a - b) < 1e-9; }

QJsonArray move(double start, double duration, const char* kind, double feed, double x, double y, double z) {
  return {start, duration, QString::fromLatin1(kind), feed, x, y, z};
}

// T1 loaded and spun up (0 to 2 s); Contour 1: a link of 0.1 s, a plunge
// of 1.4 s, a line of 6 s (2 to 9.5 s); the retract (9.5 to 9.66), T2's
// change (by hand) and spin-up (to 11.66); Drill 1: a link of 0.1 s and a
// plunge of 1 s (to 12.76); the retract at the end (to 12.91).
QJsonObject timelineJson(bool machine) {
  QJsonObject contour{{QStringLiteral("id"), 2},
                      {QStringLiteral("name"), QStringLiteral("Contour 1")},
                      {QStringLiteral("tool"), QJsonObject{{QStringLiteral("number"), 1},
                                                           {QStringLiteral("name"), QStringLiteral("6 mm end mill")}}},
                      {QStringLiteral("spindle_rpm"), 9000},
                      {QStringLiteral("start"), 2.0},
                      {QStringLiteral("moves"), QJsonArray{move(2.0, 0.1, "rapid", 6000, 0, 0, 5),
                                                           move(2.1, 1.4, "plunge", 300, 0, 0, -2),
                                                           move(3.5, 6.0, "line", 600, 60, 0, -2)}}};
  QJsonObject drill{{QStringLiteral("id"), 3},
                    {QStringLiteral("name"), QStringLiteral("Drill 1")},
                    {QStringLiteral("tool"), QJsonObject{{QStringLiteral("number"), 2},
                                                         {QStringLiteral("name"), QStringLiteral("5 mm drill")}}},
                    {QStringLiteral("spindle_rpm"), 3000},
                    {QStringLiteral("start"), 11.66},
                    {QStringLiteral("moves"), QJsonArray{move(11.66, 0.1, "rapid", 6000, 100, 0, 5),
                                                         move(11.76, 1.0, "plunge", 300, 100, 0, 0)}}};
  QJsonArray events{
      QJsonObject{{QStringLiteral("kind"), QStringLiteral("tool_change")}, {QStringLiteral("start"), 0.0},
                  {QStringLiteral("duration"), 0.0}, {QStringLiteral("tool"), 1},
                  {QStringLiteral("name"), QStringLiteral("6 mm end mill")}, {QStringLiteral("change"), QStringLiteral("controller")}},
      QJsonObject{{QStringLiteral("kind"), QStringLiteral("spin_up")}, {QStringLiteral("start"), 0.0},
                  {QStringLiteral("duration"), 2.0}, {QStringLiteral("rpm"), 9000}},
      QJsonObject{{QStringLiteral("kind"), QStringLiteral("retract")}, {QStringLiteral("start"), 9.5},
                  {QStringLiteral("duration"), 0.16}, {QStringLiteral("z"), 15.0}},
      QJsonObject{{QStringLiteral("kind"), QStringLiteral("tool_change")}, {QStringLiteral("start"), 9.66},
                  {QStringLiteral("duration"), 0.0}, {QStringLiteral("tool"), 2},
                  {QStringLiteral("name"), QStringLiteral("5 mm drill")}, {QStringLiteral("change"), QStringLiteral("manual")}},
      QJsonObject{{QStringLiteral("kind"), QStringLiteral("spin_up")}, {QStringLiteral("start"), 9.66},
                  {QStringLiteral("duration"), 2.0}, {QStringLiteral("rpm"), 3000}},
      QJsonObject{{QStringLiteral("kind"), QStringLiteral("retract")}, {QStringLiteral("start"), 12.76},
                  {QStringLiteral("duration"), 0.15}, {QStringLiteral("z"), 15.0}}};
  QJsonObject out{{QStringLiteral("total"), 12.91},
                  {QStringLiteral("tool_changes"), 2},
                  {QStringLiteral("operator_stops"), 1},
                  {QStringLiteral("operations"), QJsonArray{contour, drill}},
                  {QStringLiteral("events"), events}};
  out.insert(QStringLiteral("machine_origin"), machine ? QJsonValue(QJsonArray{200.0, 100.0, -50.0}) : QJsonValue());
  return out;
}

void readTests() {
  const PlayerTimeline t = PlayerTimeline::of(timelineJson(true));
  CHECK(t.moves.size() == 5);
  CHECK(t.operations.size() == 2);
  CHECK(t.operations.at(1).first == 3);
  CHECK(near(t.operations.at(0).end, 9.5));
  CHECK(t.events.size() == 6);
  CHECK(t.machineOrigin.has_value());
  CHECK(!PlayerTimeline::of(timelineJson(false)).machineOrigin.has_value());
}

void placeTests() {
  const PlayerTimeline t = PlayerTimeline::of(timelineJson(true));
  // Spinning up before the first move: nothing done, Contour 1 next.
  PlayerPlace p = t.at(1.0);
  CHECK(p.done == 0 && p.move < 0 && p.operation == 0);
  CHECK(p.event == 1);
  // Half the plunge.
  p = t.at(2.8);
  CHECK(p.done == 1 && p.move == 1 && near(p.fraction, 0.5));
  // A quarter of the line.
  p = t.at(5.0);
  CHECK(p.done == 2 && near(p.fraction, 0.25));
  // The retract: Contour 1 done, Drill 1 next.
  p = t.at(9.6);
  CHECK(p.done == 3 && p.move < 0 && p.operation == 1 && p.event == 2);
  // The spin-up after the change by hand.
  p = t.at(10.0);
  CHECK(p.event == 4);
  // The end, and past it.
  p = t.at(12.91);
  CHECK(p.done == 5 && p.atEnd);
  p = t.at(99.0);
  CHECK(near(p.time, 12.91) && p.atEnd);
  // A last retract taking no time ends at the end: the end, no event.
  QJsonObject json = timelineJson(true);
  QJsonArray events = json.value(QStringLiteral("events")).toArray();
  QJsonObject last = events.last().toObject();
  last.insert(QStringLiteral("duration"), 0.0);
  events.replace(events.size() - 1, last);
  json.insert(QStringLiteral("events"), events);
  json.insert(QStringLiteral("total"), 12.76);
  const PlayerTimeline ending = PlayerTimeline::of(json);
  p = ending.at(12.76);
  CHECK(p.atEnd && p.event == -1);
  CHECK(mitcad::cam::readout(ending, p, {100.0, 0.0, 0.0}).action == QStringLiteral("End"));
  p = t.at(-1.0);
  CHECK(near(p.time, 0.0) && p.done == 0);
}

void jumpTests() {
  const PlayerTimeline t = PlayerTimeline::of(timelineJson(true));
  CHECK(near(t.nextMove(0.0), 2.0));
  CHECK(near(t.nextMove(2.0), 2.1));
  CHECK(near(t.nextMove(12.0), 12.91));
  CHECK(near(t.previousMove(5.0), 3.5));
  CHECK(near(t.previousMove(3.5), 2.1));
  CHECK(near(t.previousMove(1.0), 0.0));
  CHECK(near(t.nextOperation(3.0), 11.66));
  CHECK(near(t.nextOperation(11.66), 12.91));
  CHECK(near(t.previousOperation(12.0), 11.66));
  CHECK(near(t.previousOperation(11.66), 2.0));
  CHECK(near(t.nextToolChange(0.0), 9.66));
  CHECK(near(t.previousToolChange(12.0), 9.66));
  CHECK(near(t.previousToolChange(9.66), 0.0));
}

void wordsTests() {
  CHECK(mitcad::cam::timeText(0.0) == QStringLiteral("0:00.0"));
  CHECK(mitcad::cam::timeText(65.37) == QStringLiteral("1:05.3"));
  CHECK(mitcad::cam::timeText(3725.0) == QStringLiteral("1:02:05"));
  const PlayerTimeline t = PlayerTimeline::of(timelineJson(true));
  auto r = mitcad::cam::readout(t, t.at(5.0), {15.0, 0.0, -2.0});
  CHECK(r.time == QStringLiteral("0:05.0 / 0:12.9 + 2 tool change(s)"));
  CHECK(r.work == QStringLiteral("X 15.000  Y 0.000  Z -2.000"));
  CHECK(r.machine == QStringLiteral("X 215.000  Y 100.000  Z -52.000"));
  CHECK(r.feed == QStringLiteral("F 600 mm/min"));
  CHECK(r.spindle.startsWith(QStringLiteral("S 9")));
  CHECK(r.tool == QStringLiteral("T1 6 mm end mill"));
  CHECK(r.operation == QStringLiteral("Contour 1, move 3 of 3"));
  CHECK(r.action == QStringLiteral("Feed"));
  // The change by hand: the new tool, no spindle.
  r = mitcad::cam::readout(t, t.at(9.66), {60.0, 0.0, 15.0});
  CHECK(r.tool == QStringLiteral("T2 5 mm drill"));
  CHECK(r.spindle == QStringLiteral("—"));
  CHECK(r.action.startsWith(QStringLiteral("Tool change (by hand")));
  // Without the work zero's machine position: not known.
  const PlayerTimeline loose = PlayerTimeline::of(timelineJson(false));
  CHECK(mitcad::cam::readout(loose, loose.at(5.0), {0.0, 0.0, 0.0}).machine == QStringLiteral("—"));
  CHECK(mitcad::cam::readout(t, t.at(12.91), {100.0, 0.0, 15.0}).action == QStringLiteral("End"));
  CHECK(mitcad::cam::playerLog(t, t.at(5.0)) == QStringLiteral("CAM player at 5.0 s of 12.9: Contour 1, move 3 of 3"));
  CHECK(mitcad::cam::playerLog(t, t.at(9.6)) == QStringLiteral("CAM player at 9.6 s of 12.9: Drill 1, before move 1"));
  CHECK(mitcad::cam::playerLog(t, t.at(12.91)) == QStringLiteral("CAM player at 12.9 s of 12.9: end"));
  CHECK(mitcad::cam::playerLog(t, t.at(12.8)) ==
        QStringLiteral("CAM player at 12.8 s of 12.9: Drill 1, after its last move"));
}

} // namespace

int camPlayerTests() {
  failures = 0;
  readTests();
  placeTests();
  jumpTests();
  wordsTests();
  return failures;
}
MITCAD_UNIT_TEST(camPlayerTests);
