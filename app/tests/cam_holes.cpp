// SPDX-License-Identifier: MIT
// Hole Selection on Drill in the app (H1b, cam/CamHoles.hpp): the Drill
// panel's line about the holes a drilling drills, from cam_holes.
#include "UnitTests.hpp"
#include "cam/CamHoles.hpp"

#include <cstdio>

#include <QJsonArray>
#include <QJsonObject>
#include <QString>

namespace {

int failures = 0;

void check(bool condition, const char* expression, int line) {
  if (!condition) {
    std::fprintf(stderr, "cam_holes.cpp:%d: check failed: %s\n", line, expression);
    ++failures;
  }
}

#define CHECK(expr) check((expr), #expr, __LINE__)

namespace cam = mitcad::cam;

QJsonObject answer(const QJsonArray& picked, const QJsonArray& added) {
  QJsonArray holes;
  for (double d : {4.0, 5.0, 5.0, 6.0}) {
    holes.append(QJsonObject{{QStringLiteral("diameter"), d}});
  }
  return QJsonObject{{QStringLiteral("holes"), holes},
                     {QStringLiteral("drilled"),
                      QJsonObject{{QStringLiteral("picked"), picked}, {QStringLiteral("added"), added}}}};
}

} // namespace

int camHolesTests() {
  const auto mm = [](double d) { return QString::number(d); };
  CHECK(cam::holeSelectionWords(answer({1}, {2}), mm) == QStringLiteral("2 holes: 1 picked, 1 found, Ø5"));
  CHECK(cam::holeSelectionWords(answer({}, {0, 1, 2, 3}), mm) ==
        QStringLiteral("4 holes found: Ø4, Ø5 and Ø6"));
  CHECK(cam::holeSelectionWords(answer({}, {3}), mm) == QStringLiteral("1 hole found: Ø6"));
  CHECK(cam::holeSelectionWords(answer({1}, {}), mm) == QStringLiteral("No more holes found: 1 picked, Ø5"));
  CHECK(cam::holeSelectionWords(answer({}, {}), mm) == QStringLiteral("No holes found"));
  // Inches as the design shows them.
  const auto inch = [](double d) { return QString::number(d / 25.4, 'f', 3); };
  CHECK(cam::holeSelectionWords(answer({}, {3}), inch) == QStringLiteral("1 hole found: Ø0.236"));
  QJsonObject refused{{QStringLiteral("drilled"), QJsonObject{{QStringLiteral("error"), QStringLiteral("Pick one.")}}}};
  CHECK(cam::holeSelectionWords(refused, mm) == QStringLiteral("Pick one."));
  return failures;
}
MITCAD_UNIT_TEST(camHolesTests);
