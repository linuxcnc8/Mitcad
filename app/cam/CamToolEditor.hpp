// SPDX-License-Identifier: MIT
#pragma once

// The Edit Tool dialog of Tool Library… (CamToolLibraryDialog; docs/cam.md
// "Standard tool libraries and tool cribs") for milling tools, in tabs:
//
// - **Cutter**: the kind and the values of each kind (corner radius, point
//   or tip angle, tip diameter, a tap's pitch and tap drill, a thread
//   mill's pitch, a counterbore's pilot, a boring head's range…), the
//   name, diameter, flute length and flutes; the tool's picture beside it,
//   drawn again as values change, and what the model refuses said there.
// - **Shaft**: the shank diameter and a neck.
// - **Holder**: the holder and the stick-out.
// - **Cutting Data**: spindle speed, feed and plunge feed (all or none).
// - **Info**: tool material, vendor, part number and notes.
// - **Machine** (a crib's tool): its number.
//
// A crib entry's own values are marked, and Library Value puts the
// library tool's value back in a field (saved, it is the library's again).
// Lathe tools and router bits keep Machines and Tools…' dialog.

#include <functional>
#include <optional>

#include <QJsonObject>
#include <QJsonValue>
#include <QList>
#include <QPointF>
#include <QString>
#include <QStringList>
#include <QWidget>

class QPaintEvent;

namespace mitcad {

// A milling tool's picture: its revolved outline from the tip up (the
// `profile` of `cam_tool_shape`), mirrored about the axis, the flutes
// shaded.
class CamToolPicture : public QWidget {
public:
  explicit CamToolPicture(QWidget* parent = nullptr);
  void setProfile(QList<QPointF> profile, double fluteLength);

protected:
  void paintEvent(QPaintEvent* event) override;

private:
  QList<QPointF> m_profile;
  double m_flute = 0.0;
};

struct CamToolEditorOptions {
  QString title;          // "New Tool", "Edit Tool"
  bool numbered = false;  // a crib's tool: the Machine tab with its number
  int number = 1;
  QList<int> taken;       // the numbers of the crib's other tools
  QStringList own;        // the fields a crib entry keeps as its own
  QJsonObject libraryTool; // its library tool as stored, for Library Value
  std::function<QJsonValue(const QJsonObject&)> query; // the model's
};

// Whether the dialog edits tools of `kind` (milling kinds, not router bits
// or lathe tools).
bool camToolEditorTakes(const QString& kind);

// `tool` as stored (empty: a new flat end mill) edited; the tool as
// `cam_tool_put` takes it, checked by the model (`cam_tool_shape`); none
// when cancelled.
std::optional<QJsonObject> editCamTool(QWidget* parent, const QJsonObject& tool, const CamToolEditorOptions& options);

} // namespace mitcad
