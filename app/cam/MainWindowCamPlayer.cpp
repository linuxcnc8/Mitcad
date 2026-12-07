// SPDX-License-Identifier: MIT
// Simulate of a milling setup (docs/cam.md "Simulation playback",
// MainWindow.hpp playCam): the player dock over the setup's timeline, the
// stock at the player's time from the model's playback session, the tool
// where the time has it, the readouts. A lathe setup keeps Simulate's
// window (MainWindowCam.cpp, MainWindowCamStock.cpp).
//
// Messages a person sees say what is wrong in words; the log lines carry
// the numbers UI tests read.
#include "../MainWindow.hpp"
#include "../framework/Json.hpp"

#include <algorithm>
#include <cstddef>
#include <exception>
#include <utility>

#include <QJsonArray>
#include <QJsonObject>
#include <QJsonValue>
#include <QList>
#include <QtLogging>

#include "../framework/ModelMessages.hpp"
#include "../framework/ModelWorker.hpp"
#include "../framework/Theme.hpp"
#include "../framework/UserText.hpp"
#include "CamPlayback.hpp"
#include "CamPlayerDock.hpp"
#include "CamSimulateDialog.hpp"
#include "CamStock.hpp"
#include "CamToolpaths.hpp"

namespace mitcad {
namespace {

// The most nodes of the stock's grid, as Simulate's window takes.
constexpr int kPlayerNodes = 150000;

QJsonObject playbackRequest(int setup) {
  return {{QStringLiteral("query"), QStringLiteral("cam_playback")},
          {QStringLiteral("setup"), setup},
          {QStringLiteral("max_nodes"), kPlayerNodes}};
}

// Runs of nothing changed: `0, -n` over the whole grid.
bool unchanged(const QJsonArray& runs) {
  return runs.size() == 2 && runs.at(0).toInteger() == 0 && runs.at(1).toInteger() < 0;
}

int idOf(const QJsonObject& object) { return object.value(QStringLiteral("id")).toInt(); }

cam::Point3 pointOf(const QJsonValue& value) {
  const QJsonArray a = value.toArray();
  return {a.at(0).toDouble(), a.at(1).toDouble(), a.at(2).toDouble()};
}

} // namespace

void MainWindow::playCam(int setup, const QJsonObject& setupJson, const QJsonObject& toolpaths,
                         const cam::WorkFrame& frame) {
  const QString name = str(setupJson, "name");
  if (m_camSimulate != nullptr && m_camSimulate->isVisible()) {
    m_camSimulate->close();
  }
  // What failed, as Simulate's window says it; the tools' diameters.
  QString firstFailure;
  QJsonArray failurePlaces;
  QHash<int, double> diameters;
  for (const QJsonValue& entry : toolpaths.value(QStringLiteral("operations")).toArray()) {
    const QJsonObject op = entry.toObject();
    const QString error = str(op, "error");
    if (!error.isEmpty() && firstFailure.isEmpty()) {
      firstFailure = QStringLiteral("%1: %2").arg(str(op, "name"), modelMessage(userText(error)));
      failurePlaces = userPlaces(error);
    }
    if (!op.value(QStringLiteral("toolpath")).toObject().value(QStringLiteral("moves")).toArray().isEmpty()) {
      diameters.insert(idOf(op), op.value(QStringLiteral("tool")).toObject().value(QStringLiteral("diameter")).toDouble(6.0));
    }
  }
  if (diameters.isEmpty() || !frame.valid) {
    if (firstFailure.isEmpty()) {
      showHint(tr("No toolpath to play back: Generate computes them."));
    } else {
      showPlacedStatus(tr("Could not simulate any toolpaths. %1").arg(firstFailure), NoticeLevel::Warning,
                       failurePlaces);
    }
    qInfo().noquote() << QStringLiteral("CAM simulate %1: no toolpaths").arg(name);
    return;
  }
  if (!firstFailure.isEmpty()) {
    showPlacedStatus(tr("Could not simulate every toolpath. %1").arg(firstFailure), NoticeLevel::Warning,
                     failurePlaces);
  }
  // The timeline, then the model's playback session: the whole program cut
  // once, in a job that shows its progress and can be cancelled.
  cam::PlayerTimeline timeline;
  QJsonObject first;
  try {
    timeline = cam::PlayerTimeline::of(
        query({{QStringLiteral("query"), QStringLiteral("cam_timeline")}, {QStringLiteral("setup"), setup}}).toObject());
    QJsonObject request = playbackRequest(setup);
    request.insert(QStringLiteral("at"), QJsonObject{{QStringLiteral("done"), 0}});
    first = jobQuery(request, tr("Simulating %1").arg(name));
  } catch (const ComputationCancelled&) {
    qInfo().noquote() << QStringLiteral("CAM player %1: cancelled").arg(name);
    showHint(tr("Simulate was cancelled."));
    return;
  } catch (const std::exception& e) {
    showWarning(tr("Could not simulate %1: %2").arg(name, modelMessage(userText(QString::fromUtf8(e.what())))));
    return;
  }
  const int moves = first.value(QStringLiteral("moves")).toInt();
  CamPlayerStock stock;
  stock.setup = setup;
  stock.name = name;
  stock.grid = cam::StockGrid::of(first.value(QStringLiteral("grid")).toObject());
  stock.frame = frame;
  stock.session = static_cast<quint64>(first.value(QStringLiteral("session")).toInteger());
  stock.moves = moves;
  stock.diameters = std::move(diameters);
  stock.heights.assign(stock.grid.nodes(), 0.0f);
  if (timeline.empty() || moves != static_cast<int>(timeline.moves.size()) || !stock.grid.valid() ||
      !cam::applyRuns(first.value(QStringLiteral("heights")).toArray(), stock.heights)) {
    qWarning().noquote() << QStringLiteral("CAM player %1: the timeline and the stock do not fit (%2 and %3 moves)")
                                .arg(name)
                                .arg(timeline.moves.size())
                                .arg(moves);
    showWarning(tr("Could not simulate %1: its toolpaths changed while they were read.").arg(name));
    return;
  }
  const QJsonArray part = first.value(QStringLiteral("part")).toArray();
  if (!part.isEmpty()) {
    stock.part.assign(stock.grid.nodes(), 0.0f);
    if (!cam::applyRuns(part, stock.part)) {
      stock.part.clear();
    }
  }
  stock.remaining = first.value(QStringLiteral("remaining")).toObject();
  const QJsonObject keyframes = first.value(QStringLiteral("keyframes")).toObject();
  qInfo().noquote() << QStringLiteral("CAM player: %1, %2 operations, %3 moves, %4 s, %5 tool change(s)")
                           .arg(name)
                           .arg(timeline.operations.size())
                           .arg(moves)
                           .arg(QString::number(timeline.total, 'f', 1))
                           .arg(timeline.toolChanges);
  qInfo().noquote() << QStringLiteral("CAM stock: %1, %2 x %3 nodes, %4 keyframes %5 moves apart")
                           .arg(name)
                           .arg(stock.grid.nx)
                           .arg(stock.grid.ny)
                           .arg(keyframes.value(QStringLiteral("count")).toInt())
                           .arg(keyframes.value(QStringLiteral("interval")).toInt());
  // A rapid that cuts the stock is a fault of the program.
  const QJsonArray cuts = first.value(QStringLiteral("rapid_cuts")).toArray();
  for (const QJsonValue& cut : cuts) {
    qInfo().noquote() << QStringLiteral("CAM stock rapid cut: %1").arg(str(cut.toObject(), "message"));
  }
  if (!cuts.isEmpty()) {
    showWarning(tr("The simulation found a problem. %1")
                    .arg(modelMessage(userText(str(cuts.first().toObject(), "message")))));
  }
  clearCamStock();
  m_camPlayerStock = std::move(stock);
  m_camPlaybackAxis = frame.z;
  m_viewer->setCamStock(cam::stockMesh(m_camPlayerStock->grid, m_camPlayerStock->heights, frame));
  if (m_camPlayer == nullptr) {
    m_camPlayer = new CamPlayerDock(this);
    addDockWidget(Qt::BottomDockWidgetArea, m_camPlayer);
    connect(m_camPlayer.data(), &CamPlayerDock::timeChanged, this, [this](double seconds) { camPlayerAt(seconds); });
    connect(m_camPlayer.data(), &CamPlayerDock::closed, this, [this] {
      clearCamPlayer();
      qDebug().noquote() << QStringLiteral("CAM simulate closed");
      drawCamScene();
    });
  }
  m_camPlayer->show();
  m_camPlayer->raise();
  m_camPlayer->setTimeline(timeline, name);
  if (QWidget* body = m_camPlayer->widget()) {
    body->setFocus(Qt::OtherFocusReason);
  }
}

void MainWindow::camPlayerAt(double seconds) {
  if (m_camPlayer == nullptr || !m_camPlayerStock) {
    return;
  }
  CamPlayerStock& stock = *m_camPlayerStock;
  const cam::PlayerTimeline& timeline = m_camPlayer->timeline();
  const cam::PlayerPlace place = timeline.at(seconds);
  QJsonObject request = playbackRequest(stock.setup);
  request.insert(QStringLiteral("session"), static_cast<qint64>(stock.session));
  request.insert(QStringLiteral("at"),
                 QJsonObject{{QStringLiteral("done"), place.done}, {QStringLiteral("fraction"), place.fraction}});
  QJsonObject answer;
  try {
    answer = query(request).toObject();
  } catch (const std::exception& e) {
    qWarning().noquote() << QStringLiteral("CAM player %1: %2").arg(stock.name, QString::fromUtf8(e.what()));
    m_camPlayer->stop();
    return;
  }
  bool changed = true;
  if (answer.value(QStringLiteral("full")).toBool()) {
    // A new session: the design changed since Simulate began.
    if (answer.value(QStringLiteral("moves")).toInt() != stock.moves) {
      m_camPlayer->stop();
      showHint(tr("The toolpaths changed: Simulate again to play them."));
      return;
    }
    stock.session = static_cast<quint64>(answer.value(QStringLiteral("session")).toInteger());
    changed = cam::applyRuns(answer.value(QStringLiteral("heights")).toArray(), stock.heights);
  } else {
    const QJsonArray runs = answer.value(QStringLiteral("runs")).toArray();
    changed = !unchanged(runs);
    if (changed && !cam::applyRuns(runs, stock.heights)) {
      qWarning().noquote() << QStringLiteral("CAM player %1: the stock's changes do not fit the grid").arg(stock.name);
      m_camPlayer->stop();
      return;
    }
  }

  // The tip: the model's on a move and before one; between the
  // operations where the last move left it, up the retract.
  cam::Point3 tip = pointOf(answer.value(QStringLiteral("tip")));
  if (place.move < 0 && place.done > 0) {
    const cam::TimedEvent* event =
        place.event >= 0 ? &timeline.events.at(static_cast<std::size_t>(place.event)) : nullptr;
    const bool retract = event != nullptr && event->kind == QStringLiteral("retract");
    const bool atEnd = place.done >= stock.moves;
    if (retract || atEnd) {
      tip = timeline.moves.at(static_cast<std::size_t>(place.done - 1)).to;
      double safe = tip[2];
      for (const cam::TimedEvent& e : timeline.events) {
        if (e.kind == QStringLiteral("retract") && e.start <= place.time + 1e-6) {
          safe = e.z;
        }
      }
      if (retract && event->duration > 0.0) {
        const double f = std::clamp((place.time - event->start) / event->duration, 0.0, 1.0);
        tip[2] += (event->z - tip[2]) * f;
      } else if (atEnd) {
        tip[2] = std::max(tip[2], safe);
      }
    }
  }
  const int opIndex = place.operation;
  const cam::TimedOperation* op =
      opIndex >= 0 ? &timeline.operations.at(static_cast<std::size_t>(opIndex)) : nullptr;
  if (op != nullptr) {
    const double diameter = stock.diameters.value(op->id, 6.0);
    cam::ToolpathScene::Tool tool;
    tool.tip = stock.frame.toModel(tip);
    tool.axis = m_camPlaybackAxis;
    tool.diameter = diameter;
    tool.length = std::max(10.0, diameter * 3.0);
    m_camTool = tool;
    m_camCurrentOperation = op->id;
  }

  // The stock, at the end shaded by the material left over the part.
  const bool shaded = place.done >= stock.moves && !stock.part.empty() && !stock.remaining.isEmpty();
  if (changed || shaded != stock.shaded) {
    stock.shaded = shaded;
    const double tolerance = stock.remaining.value(QStringLiteral("tolerance")).toDouble(0.01);
    const double thickest = std::max({stock.remaining.value(QStringLiteral("max")).toDouble(),
                                      stock.remaining.value(QStringLiteral("beside")).toDouble(), 2.0 * tolerance});
    m_viewer->setCamStock(
        cam::stockMesh(stock.grid, stock.heights, stock.frame, shaded ? &stock.part : nullptr, tolerance, thickest));
    if (shaded && !stock.remainingLogged) {
      stock.remainingLogged = true;
      qInfo().noquote() << cam::remainingLog(stock.name, stock.remaining);
    }
    const bool dark = m_viewer->backgroundDark();
    const QList<QColor> legend{viewColor(ColorRole::CamStock, dark), viewColor(ColorRole::CamLeftThin, dark),
                               viewColor(ColorRole::CamLeftThick, dark), viewColor(ColorRole::CamGouge, dark)};
    m_camPlayer->setRemaining(shaded ? camRemainingText(stock.remaining) : QString(), legend);
  }
  m_camPlayer->setReadout(cam::readout(timeline, place, tip));
  qDebug().noquote() << cam::playerLog(timeline, place);
  drawCamScene();
}

void MainWindow::clearCamPlayer() {
  const bool shown = m_camPlayerStock.has_value();
  m_camPlayerStock.reset();
  m_camTool.reset();
  m_camCurrentOperation = 0;
  if (shown) {
    m_viewer->setCamStock(cam::StockMesh{});
  }
}

} // namespace mitcad
