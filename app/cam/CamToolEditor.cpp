// SPDX-License-Identifier: MIT
// Tool Library…'s Edit Tool (CamToolEditor.hpp).
#include "CamToolEditor.hpp"
#include "CamMachinesDialog.hpp"
#include "CamMachinesShared.hpp"

#include <algorithm>
#include <exception>
#include <map>
#include <memory>
#include <utility>

#include <QCheckBox>
#include <QComboBox>
#include <QDialog>
#include <QDialogButtonBox>
#include <QFormLayout>
#include <QHBoxLayout>
#include <QJsonArray>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QPainter>
#include <QPen>
#include <QPolygonF>
#include <QPushButton>
#include <QSpinBox>
#include <QTabWidget>
#include <QTimer>
#include <QToolButton>
#include <QVBoxLayout>
#include <QtLogging>

#include "../framework/Dialogs.hpp"
#include "../framework/ModelMessages.hpp"
#include "../framework/UserText.hpp"

namespace mitcad {

using namespace cammachines;

// ---------------------------------------------------------------------------
// The picture

CamToolPicture::CamToolPicture(QWidget* parent) : QWidget(parent) {
  setObjectName(QStringLiteral("camToolPicture"));
  setMinimumSize(150, 170);
}

void CamToolPicture::setProfile(QList<QPointF> profile, double fluteLength) {
  m_profile = std::move(profile);
  m_flute = fluteLength;
  update();
}

void CamToolPicture::paintEvent(QPaintEvent* /*event*/) {
  QPainter painter(this);
  painter.setRenderHint(QPainter::Antialiasing);
  double radius = 0.0;
  double height = 0.0;
  for (const QPointF& point : m_profile) {
    radius = std::max(radius, point.x());
    height = std::max(height, point.y());
  }
  if (m_profile.size() < 2 || radius <= 0.0 || height <= 0.0) {
    painter.setPen(palette().color(QPalette::PlaceholderText));
    painter.drawText(rect(), Qt::AlignCenter | Qt::TextWordWrap, CamMachinesDialog::tr("No picture"));
    return;
  }
  const double margin = 10.0;
  const double scale = std::min((width() - 2 * margin) / (2 * radius), (this->height() - 2 * margin) / height);
  const double axis = width() / 2.0;
  const double tip = this->height() - margin - ((this->height() - 2 * margin) - height * scale) / 2.0;
  QPolygonF outline;
  for (const QPointF& point : m_profile) {
    outline << QPointF(axis + point.x() * scale, tip - point.y() * scale);
  }
  for (auto it = m_profile.crbegin(); it != m_profile.crend(); ++it) {
    outline << QPointF(axis - it->x() * scale, tip - it->y() * scale);
  }
  painter.setPen(QPen(palette().color(QPalette::Text), 1.2));
  painter.setBrush(palette().color(QPalette::Mid));
  painter.drawPolygon(outline);
  if (m_flute > 0.0) {
    painter.save();
    painter.setClipRect(QRectF(0, tip - m_flute * scale, width(), m_flute * scale + margin));
    QColor flutes = palette().color(QPalette::Highlight);
    flutes.setAlpha(120);
    painter.setBrush(flutes);
    painter.drawPolygon(outline);
    painter.restore();
  }
}

// ---------------------------------------------------------------------------
// The dialog

namespace {

QString tr(const char* text) { return CamMachinesDialog::tr(text); }

const QStringList& editorKinds() {
  static const QStringList kinds = {
      QStringLiteral("flat"),        QStringLiteral("ball"),          QStringLiteral("bull"),
      QStringLiteral("face_mill"),   QStringLiteral("slot_mill"),     QStringLiteral("lollipop"),
      QStringLiteral("dovetail_mill"), QStringLiteral("tapered"),     QStringLiteral("chamfer"),
      QStringLiteral("engraver"),    QStringLiteral("countersink"),   QStringLiteral("spot_drill"),
      QStringLiteral("drill"),       QStringLiteral("reamer"),        QStringLiteral("tap"),
      QStringLiteral("thread_mill"), QStringLiteral("counterbore"),   QStringLiteral("boring_head"),
      QStringLiteral("probe")};
  return kinds;
}

// A kind's own value: its key in the shape, a length or an angle (or a
// tick, or the tapered tip), required or with a default shown greyed.
struct KindField {
  const char* key;
  const char* label;
  enum Type { Length, Angle, Tick, Tip } type;
  bool required;
  const char* placeholder;
};

const std::map<QString, QList<KindField>>& kindFields() {
  static const std::map<QString, QList<KindField>> fields = {
      {QStringLiteral("bull"),
       {{"corner_radius", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Corner Radius"), KindField::Length, true, ""}}},
      {QStringLiteral("face_mill"),
       {{"corner_radius", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Corner Radius"), KindField::Length, false, "0 mm"}}},
      {QStringLiteral("slot_mill"),
       {{"corner_radius", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Corner Radius"), KindField::Length, false, "0 mm"}}},
      {QStringLiteral("drill"),
       {{"point_angle", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Point Angle"), KindField::Angle, false, "118"}}},
      {QStringLiteral("spot_drill"),
       {{"point_angle", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Point Angle"), KindField::Angle, false, "90"}}},
      {QStringLiteral("chamfer"),
       {{"angle", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Included Angle"), KindField::Angle, false, "90"},
        {"tip_diameter", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Tip Diameter"), KindField::Length, false, "0 mm"}}},
      {QStringLiteral("engraver"),
       {{"angle", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Included Angle"), KindField::Angle, false, "30"},
        {"tip_diameter", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Tip Diameter"), KindField::Length, false, "0 mm"}}},
      {QStringLiteral("countersink"),
       {{"angle", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Included Angle"), KindField::Angle, false, "90"},
        {"tip_diameter", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Tip Diameter"), KindField::Length, false, "0 mm"}}},
      {QStringLiteral("tapered"),
       {{"taper_angle", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Taper Angle per Side"), KindField::Angle, false, "3"},
        {"tip", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Tip"), KindField::Tip, false, ""},
        {"tip_diameter", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Tip Diameter"), KindField::Length, false, "0 mm"}}},
      {QStringLiteral("dovetail_mill"),
       {{"angle", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Dovetail Angle"), KindField::Angle, false, "60"}}},
      {QStringLiteral("tap"),
       {{"pitch", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Pitch"), KindField::Length, true, ""},
        {"tap_drill", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Tap Drill"), KindField::Length, false, ""},
        {"left_hand", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Left Hand"), KindField::Tick, false, ""},
        {"forming", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Forming (No Flutes)"), KindField::Tick, false, ""}}},
      {QStringLiteral("thread_mill"),
       {{"angle", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Thread Angle"), KindField::Angle, false, "60"},
        {"pitch", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Pitch"), KindField::Length, false,
         QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Empty: single form, any pitch")}}},
      {QStringLiteral("counterbore"),
       {{"pilot_diameter", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Pilot Diameter"), KindField::Length, true, ""},
        {"pilot_length", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Pilot Length"), KindField::Length, true, ""}}},
      {QStringLiteral("boring_head"),
       {{"min_diameter", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Smallest Bore"), KindField::Length, true, ""},
        {"max_diameter", QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Largest Bore"), KindField::Length, true, ""}}},
  };
  return fields;
}

QString lengthText(const QJsonValue& value) {
  return value.isDouble() ? plain(value.toDouble()) + QStringLiteral(" mm") : value.toString();
}

QString numberText(const QJsonValue& value) { return value.isDouble() ? plain(value.toDouble()) : value.toString(); }

QLineEdit* edit(const char* name, const QString& placeholder = QString(), const QString& tip = QString()) {
  auto* e = new QLineEdit;
  e->setObjectName(QString::fromLatin1(name));
  e->setPlaceholderText(placeholder);
  e->setToolTip(tip);
  return e;
}

} // namespace

bool camToolEditorTakes(const QString& kind) { return editorKinds().contains(kind); }

std::optional<QJsonObject> editCamTool(QWidget* parent, const QJsonObject& tool, const CamToolEditorOptions& options) {
  QDialog dialog(parent);
  dialog.setObjectName(QStringLiteral("camToolEditor"));
  dialog.setWindowTitle(options.title);
  dialog.resize(760, 520);
  auto* layout = new QVBoxLayout(&dialog);

  // A crib entry's own values, and the library's put back.
  auto* ownRow = new QHBoxLayout;
  auto* ownLabel = new QLabel;
  ownLabel->setObjectName(QStringLiteral("camToolEditorOwn"));
  ownLabel->setWordWrap(true);
  auto* libraryValue = new QToolButton;
  libraryValue->setObjectName(QStringLiteral("camToolEditorLibraryValue"));
  libraryValue->setText(tr("Library Value"));
  libraryValue->setToolTip(tr("Puts the library tool's value back in a field; saved, it follows the library again"));
  libraryValue->setPopupMode(QToolButton::InstantPopup);
  auto* libraryMenu = new QMenu(libraryValue);
  libraryValue->setMenu(libraryMenu);
  ownRow->addWidget(ownLabel, 1);
  ownRow->addWidget(libraryValue);
  layout->addLayout(ownRow);

  auto* middle = new QHBoxLayout;
  auto* tabs = new QTabWidget;
  tabs->setObjectName(QStringLiteral("camToolEditorTabs"));
  middle->addWidget(tabs, 1);
  auto* picture = new CamToolPicture;
  middle->addWidget(picture);
  layout->addLayout(middle, 1);
  auto* message = new QLabel;
  message->setObjectName(QStringLiteral("camToolEditorMessage"));
  message->setWordWrap(true);
  layout->addWidget(message);

  // Cutter.
  auto* cutterPage = new QWidget;
  auto* cutter = new QFormLayout(cutterPage);
  auto* kind = new QComboBox;
  kind->setObjectName(QStringLiteral("camToolEditorKind"));
  for (const QString& k : editorKinds()) {
    kind->addItem(shapeName(k), k);
  }
  auto* name = edit("camToolEditorName", tr("Empty: from the kind and size"));
  auto* diameter = edit("camToolEditorDiameter", QString(), tr("The cutting diameter; a tapered mill's at the top of its flutes"));
  auto* fluteLength = edit("camToolEditorFluteLength", tr("Empty: 3 × the diameter"));
  auto* flutes = new QSpinBox;
  flutes->setObjectName(QStringLiteral("camToolEditorFlutes"));
  flutes->setRange(1, 40);
  flutes->setValue(2);
  cutter->addRow(tr("Kind"), kind);
  cutter->addRow(tr("Name"), name);
  cutter->addRow(tr("Diameter"), diameter);
  cutter->addRow(tr("Flute Length"), fluteLength);
  cutter->addRow(tr("Flutes"), flutes);
  // The kinds' own values: one field per key, shown for the kinds that
  // have it.
  std::map<QString, QWidget*> kindWidgets;
  std::map<QString, QLabel*> kindLabels;
  // In the order they read best in (a tapered mill's angle before its tip).
  static const char* const order[] = {"corner_radius", "point_angle",  "angle",          "taper_angle",
                                      "tip",           "tip_diameter", "pitch",          "tap_drill",
                                      "left_hand",     "forming",      "pilot_diameter", "pilot_length",
                                      "min_diameter",  "max_diameter"};
  for (const char* wanted : order) {
    for (const auto& [k, list] : kindFields()) {
      for (const KindField& f : list) {
        const QString key = QString::fromLatin1(f.key);
        if (key != QLatin1String(wanted) || kindWidgets.count(key) != 0) {
          continue;
        }
      QWidget* w = nullptr;
      if (f.type == KindField::Tick) {
        auto* box = new QCheckBox;
        w = box;
      } else if (f.type == KindField::Tip) {
        auto* box = new QComboBox;
        box->addItem(tr("Flat"), QStringLiteral("flat"));
        box->addItem(tr("Ball"), QStringLiteral("ball"));
        w = box;
      } else {
        w = new QLineEdit;
      }
      w->setObjectName(QStringLiteral("camToolEditor_%1").arg(key));
        auto* label = new QLabel;
        cutter->addRow(label, w);
        kindWidgets[key] = w;
        kindLabels[key] = label;
      }
    }
  }
  tabs->addTab(cutterPage, tr("Cutter"));

  // Shaft.
  auto* shaftPage = new QWidget;
  auto* shaft = new QFormLayout(shaftPage);
  auto* shank = edit("camToolEditorShank", tr("Empty: the diameter"));
  auto* hasNeck = new QCheckBox(tr("A narrower neck above the flutes"));
  hasNeck->setObjectName(QStringLiteral("camToolEditorHasNeck"));
  auto* neckDiameter = edit("camToolEditorNeckDiameter");
  auto* neckLength = edit("camToolEditorNeckLength");
  shaft->addRow(tr("Shank Diameter"), shank);
  shaft->addRow(tr("Neck"), hasNeck);
  shaft->addRow(tr("Neck Diameter"), neckDiameter);
  shaft->addRow(tr("Neck Length"), neckLength);
  tabs->addTab(shaftPage, tr("Shaft"));

  // Holder.
  auto* holderPage = new QWidget;
  auto* holderForm = new QFormLayout(holderPage);
  auto* holder = edit("camToolEditorHolder", tr("For example ER32, BT40 shell mill arbor"));
  auto* stickOut = edit("camToolEditorStickOut", tr("Empty: the flute length and 10 mm"),
                        tr("How far the tool reaches out of its holder"));
  holderForm->addRow(tr("Holder"), holder);
  holderForm->addRow(tr("Stick-Out"), stickOut);
  tabs->addTab(holderPage, tr("Holder"));

  // Cutting data.
  auto* cuttingPage = new QWidget;
  auto* cuttingForm = new QFormLayout(cuttingPage);
  auto* rpm = edit("camToolEditorRpm", QString(), tr("Spindle speed, revolutions per minute"));
  auto* feed = edit("camToolEditorFeed", QString(), tr("Cutting feed, mm/min"));
  auto* plunge = edit("camToolEditorPlunge", QString(), tr("Plunge feed, mm/min"));
  cuttingForm->addRow(tr("Spindle Speed (rpm)"), rpm);
  cuttingForm->addRow(tr("Feed (mm/min)"), feed);
  cuttingForm->addRow(tr("Plunge Feed (mm/min)"), plunge);
  auto* cuttingNote = new QLabel(tr("All three or none. Values for each work material and a calculator come later."));
  cuttingNote->setWordWrap(true);
  cuttingForm->addRow(cuttingNote);
  tabs->addTab(cuttingPage, tr("Cutting Data"));

  // Info.
  auto* infoPage = new QWidget;
  auto* info = new QFormLayout(infoPage);
  auto* material = new QComboBox;
  material->setObjectName(QStringLiteral("camToolEditorMaterial"));
  material->addItem(tr("Not given"), QString());
  material->addItem(tr("HSS"), QStringLiteral("hss"));
  material->addItem(tr("Cobalt"), QStringLiteral("cobalt"));
  material->addItem(tr("Carbide"), QStringLiteral("carbide"));
  material->addItem(tr("Insert"), QStringLiteral("insert"));
  auto* vendor = edit("camToolEditorVendor");
  auto* part = edit("camToolEditorPart");
  auto* notes = edit("camToolEditorNotes");
  info->addRow(tr("Tool Material"), material);
  info->addRow(tr("Vendor"), vendor);
  info->addRow(tr("Part Number"), part);
  info->addRow(tr("Notes"), notes);
  tabs->addTab(infoPage, tr("Info"));

  // Machine: a crib's tool number.
  auto* number = new QSpinBox;
  number->setObjectName(QStringLiteral("camToolEditorNumber"));
  number->setRange(1, 999);
  number->setValue(options.number);
  if (options.numbered) {
    auto* machinePage = new QWidget;
    auto* machine = new QFormLayout(machinePage);
    machine->addRow(tr("Number"), number);
    tabs->addTab(machinePage, tr("Machine"));
  }

  // Shows the rows of the kind chosen, with its defaults greyed.
  const auto showKind = [&] {
    const QString now = kind->currentData().toString();
    const auto found = kindFields().find(now);
    for (auto& [key, w] : kindWidgets) {
      bool shown = false;
      if (found != kindFields().end()) {
        for (const KindField& f : found->second) {
          if (key == QLatin1String(f.key)) {
            shown = true;
            kindLabels[key]->setText(CamMachinesDialog::tr(f.label));
            if (auto* line = qobject_cast<QLineEdit*>(w)) {
              line->setPlaceholderText(f.required ? tr("Needed") : CamMachinesDialog::tr(f.placeholder));
            }
          }
        }
      }
      cutter->setRowVisible(w, shown);
    }
    const bool fluted = now != QStringLiteral("probe");
    cutter->setRowVisible(flutes, fluted);
  };

  // A field filled from a tool's value (as stored): the tool's at the
  // start, the library tool's for Library Value.
  const auto fill = [&](const QString& field, const QJsonValue& value) {
    if (field == QStringLiteral("name")) {
      name->setText(value.toString());
    } else if (field == QStringLiteral("shape")) {
      const QJsonObject shape = value.toObject();
      const int index = kind->findData(text(shape, "kind"));
      kind->setCurrentIndex(std::max(0, index));
      for (auto& [key, w] : kindWidgets) {
        const QJsonValue v = shape.value(key);
        if (auto* box = qobject_cast<QCheckBox*>(w)) {
          box->setChecked(v.toBool());
        } else if (auto* combo = qobject_cast<QComboBox*>(w)) {
          combo->setCurrentIndex(std::max(0, combo->findData(v.toString(QStringLiteral("flat")))));
        } else if (auto* line = qobject_cast<QLineEdit*>(w)) {
          const bool angle = key.contains(QStringLiteral("angle"));
          line->setText(v.isUndefined() || v.isNull() ? QString() : (angle ? numberText(v) : lengthText(v)));
        }
      }
      showKind();
    } else if (field == QStringLiteral("diameter")) {
      diameter->setText(value.isUndefined() ? QString() : lengthText(value));
    } else if (field == QStringLiteral("shank_diameter")) {
      shank->setText(value.isUndefined() ? QString() : lengthText(value));
    } else if (field == QStringLiteral("flute_length")) {
      fluteLength->setText(value.isUndefined() ? QString() : lengthText(value));
    } else if (field == QStringLiteral("length")) {
      stickOut->setText(value.isUndefined() ? QString() : lengthText(value));
    } else if (field == QStringLiteral("flutes")) {
      flutes->setValue(value.toInt(2));
    } else if (field == QStringLiteral("neck")) {
      const QJsonObject neck = value.toObject();
      hasNeck->setChecked(!neck.isEmpty());
      neckDiameter->setText(neck.isEmpty() ? QString() : lengthText(neck.value(QStringLiteral("diameter"))));
      neckLength->setText(neck.isEmpty() ? QString() : lengthText(neck.value(QStringLiteral("length"))));
    } else if (field == QStringLiteral("tool_material")) {
      material->setCurrentIndex(std::max(0, material->findData(value.toString())));
    } else if (field == QStringLiteral("catalog")) {
      const QJsonObject catalog = value.toObject();
      vendor->setText(text(catalog, "vendor"));
      part->setText(text(catalog, "part_number"));
      notes->setText(text(catalog, "notes"));
    } else if (field == QStringLiteral("holder")) {
      holder->setText(value.toString());
    } else if (field == QStringLiteral("cutting")) {
      const QJsonObject cutting = value.toObject();
      rpm->setText(cutting.isEmpty() ? QString() : numberText(cutting.value(QStringLiteral("spindle_rpm"))));
      feed->setText(cutting.isEmpty() ? QString() : numberText(cutting.value(QStringLiteral("feed"))));
      plunge->setText(cutting.isEmpty() ? QString() : numberText(cutting.value(QStringLiteral("plunge_feed"))));
    }
  };
  static const QStringList fields = {QStringLiteral("shape"),  QStringLiteral("name"),           QStringLiteral("diameter"),
                                     QStringLiteral("flute_length"), QStringLiteral("flutes"),   QStringLiteral("shank_diameter"),
                                     QStringLiteral("neck"),   QStringLiteral("holder"),         QStringLiteral("length"),
                                     QStringLiteral("cutting"), QStringLiteral("tool_material"), QStringLiteral("catalog")};
  if (tool.isEmpty()) {
    showKind();
    diameter->setText(QStringLiteral("6 mm"));
  } else {
    for (const QString& field : fields) {
      fill(field, tool.value(field));
    }
  }

  // The tool as `cam_tool_put` takes it; empty with `why` when it cannot
  // be (a missing value).
  QString why;
  const auto build = [&]() -> QJsonObject {
    why.clear();
    const QString now = kind->currentData().toString();
    QJsonObject shape{{QStringLiteral("kind"), now}};
    const auto found = kindFields().find(now);
    if (found != kindFields().end()) {
      for (const KindField& f : found->second) {
        QWidget* w = kindWidgets[QString::fromLatin1(f.key)];
        if (auto* box = qobject_cast<QCheckBox*>(w)) {
          if (box->isChecked()) {
            shape.insert(QLatin1String(f.key), true);
          }
        } else if (auto* combo = qobject_cast<QComboBox*>(w)) {
          shape.insert(QLatin1String(f.key), combo->currentData().toString());
        } else if (auto* line = qobject_cast<QLineEdit*>(w)) {
          const QString typed = line->text().trimmed();
          if (!typed.isEmpty()) {
            shape.insert(QLatin1String(f.key), typed);
          } else if (f.required) {
            why = tr("Give the %1.").arg(CamMachinesDialog::tr(f.label).toLower());
          }
        }
      }
    }
    QJsonObject out{{QStringLiteral("number"), options.numbered ? number->value() : 1},
                    {QStringLiteral("shape"), shape},
                    {QStringLiteral("diameter"), diameter->text().trimmed()}};
    if (diameter->text().trimmed().isEmpty()) {
      why = tr("Give the diameter.");
    }
    if (now != QStringLiteral("probe")) {
      out.insert(QStringLiteral("flutes"), flutes->value());
    }
    const auto put = [&out](const char* key, const QLineEdit* e) {
      if (!e->text().trimmed().isEmpty()) {
        out.insert(QLatin1String(key), e->text().trimmed());
      }
    };
    put("name", name);
    put("flute_length", fluteLength);
    put("shank_diameter", shank);
    put("length", stickOut);
    put("holder", holder);
    if (hasNeck->isChecked()) {
      if (neckDiameter->text().trimmed().isEmpty() || neckLength->text().trimmed().isEmpty()) {
        why = tr("Give the neck's diameter and length, or no neck.");
      }
      out.insert(QStringLiteral("neck"), QJsonObject{{QStringLiteral("diameter"), neckDiameter->text().trimmed()},
                                                     {QStringLiteral("length"), neckLength->text().trimmed()}});
    }
    const int cuttingGiven = (rpm->text().trimmed().isEmpty() ? 0 : 1) + (feed->text().trimmed().isEmpty() ? 0 : 1) +
                             (plunge->text().trimmed().isEmpty() ? 0 : 1);
    if (cuttingGiven == 3) {
      bool ok = false;
      const double speed = rpm->text().trimmed().toDouble(&ok);
      out.insert(QStringLiteral("cutting"),
                 QJsonObject{{QStringLiteral("spindle_rpm"), ok ? QJsonValue(speed) : QJsonValue(rpm->text().trimmed())},
                             {QStringLiteral("feed"), feed->text().trimmed()},
                             {QStringLiteral("plunge_feed"), plunge->text().trimmed()}});
    } else if (cuttingGiven > 0) {
      why = tr("Give the spindle speed, the feed and the plunge feed, or none of them.");
    }
    if (!material->currentData().toString().isEmpty()) {
      out.insert(QStringLiteral("tool_material"), material->currentData().toString());
    }
    QJsonObject catalog;
    if (!vendor->text().trimmed().isEmpty()) {
      catalog.insert(QStringLiteral("vendor"), vendor->text().trimmed());
    }
    if (!part->text().trimmed().isEmpty()) {
      catalog.insert(QStringLiteral("part_number"), part->text().trimmed());
    }
    if (!notes->text().trimmed().isEmpty()) {
      catalog.insert(QStringLiteral("notes"), notes->text().trimmed());
    }
    if (!catalog.isEmpty()) {
      out.insert(QStringLiteral("catalog"), catalog);
    }
    // A live tool's mount on a lathe stays as it is.
    if (tool.contains(QStringLiteral("mount"))) {
      out.insert(QStringLiteral("mount"), tool.value(QStringLiteral("mount")));
    }
    return out;
  };

  // The tool as the model would keep it: its picture, or why it is
  // refused.
  const auto check = [&](const QJsonObject& built, QString* refusal) -> QJsonObject {
    if (!why.isEmpty()) {
      *refusal = why;
      return {};
    }
    try {
      return options.query({{QStringLiteral("query"), QStringLiteral("cam_tool_shape")}, {QStringLiteral("tool"), built}})
          .toObject();
    } catch (const std::exception& e) {
      *refusal = modelMessage(userText(QString::fromUtf8(e.what())));
      return {};
    }
  };
  auto* redraw = new QTimer(&dialog);
  redraw->setSingleShot(true);
  redraw->setInterval(250);
  QObject::connect(redraw, &QTimer::timeout, &dialog, [&] {
    QString refusal;
    const QJsonObject shaped = check(build(), &refusal);
    QList<QPointF> profile;
    for (const QJsonValue& point : shaped.value(QStringLiteral("profile")).toArray()) {
      profile << QPointF(point.toArray().at(0).toDouble(), point.toArray().at(1).toDouble());
    }
    picture->setProfile(profile, numberOf(shaped.value(QStringLiteral("tool")).toObject(), "flute_length"));
    message->setText(refusal);
  });
  const auto changed = [redraw] { redraw->start(); };
  for (QLineEdit* line : dialog.findChildren<QLineEdit*>()) {
    QObject::connect(line, &QLineEdit::textChanged, &dialog, changed);
  }
  for (QComboBox* combo : dialog.findChildren<QComboBox*>()) {
    QObject::connect(combo, &QComboBox::currentIndexChanged, &dialog, changed);
  }
  for (QCheckBox* box : dialog.findChildren<QCheckBox*>()) {
    QObject::connect(box, &QCheckBox::toggled, &dialog, changed);
  }
  QObject::connect(flutes, &QSpinBox::valueChanged, &dialog, changed);
  QObject::connect(kind, &QComboBox::currentIndexChanged, &dialog, showKind);
  QObject::connect(hasNeck, &QCheckBox::toggled, &dialog, [&](bool on) {
    neckDiameter->setEnabled(on);
    neckLength->setEnabled(on);
  });
  neckDiameter->setEnabled(hasNeck->isChecked());
  neckLength->setEnabled(hasNeck->isChecked());

  // Own values: said at the top, and the library's put back from the menu.
  const auto ownLabelOf = [](const QString& field) {
    static const std::map<QString, const char*> labels = {
        {QStringLiteral("name"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Name")},
        {QStringLiteral("shape"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Kind and its values")},
        {QStringLiteral("diameter"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Diameter")},
        {QStringLiteral("shank_diameter"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Shank Diameter")},
        {QStringLiteral("flute_length"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Flute Length")},
        {QStringLiteral("flutes"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Flutes")},
        {QStringLiteral("neck"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Neck")},
        {QStringLiteral("tool_material"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Tool Material")},
        {QStringLiteral("catalog"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Vendor and Part Number")},
        {QStringLiteral("holder"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Holder")},
        {QStringLiteral("length"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Stick-Out")},
        {QStringLiteral("cutting"), QT_TRANSLATE_NOOP("mitcad::CamMachinesDialog", "Cutting Data")}};
    const auto it = labels.find(field);
    return it == labels.end() ? field : CamMachinesDialog::tr(it->second);
  };
  QStringList ownNames;
  for (const QString& field : options.own) {
    ownNames << ownLabelOf(field);
    if (!options.libraryTool.isEmpty()) {
      libraryMenu->addAction(ownLabelOf(field), &dialog, [&fill, &options, field, &changed] {
        fill(field, options.libraryTool.value(field));
        qInfo().noquote() << QStringLiteral("CAM tool editor: library value for %1").arg(field);
        changed();
      });
    }
  }
  ownLabel->setText(ownNames.isEmpty()
                        ? QString()
                        : tr("Its own values, kept when the crib is updated from its library: %1.")
                              .arg(ownNames.join(QStringLiteral(", "))));
  ownLabel->setVisible(!ownNames.isEmpty());
  libraryValue->setVisible(!ownNames.isEmpty() && !options.libraryTool.isEmpty());

  auto* buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel);
  layout->addWidget(buttons);
  QJsonObject result;
  QObject::connect(buttons, &QDialogButtonBox::rejected, &dialog, &QDialog::reject);
  QObject::connect(buttons, &QDialogButtonBox::accepted, &dialog, [&] {
    if (options.numbered && options.taken.contains(number->value())) {
      message->setText(tr("Another tool has the number %1.").arg(number->value()));
      tabs->setCurrentIndex(tabs->count() - 1);
      return;
    }
    const QJsonObject built = build();
    QString refusal;
    check(built, &refusal);
    if (!refusal.isEmpty()) {
      message->setText(refusal);
      qInfo().noquote() << QStringLiteral("CAM tool editor refused: %1").arg(refusal);
      return;
    }
    result = built;
    dialog.accept();
  });
  changed();
  qInfo().noquote() << QStringLiteral("CAM tool editor opened: %1 %2")
                           .arg(options.title, kind->currentData().toString());
  prepareModal(&dialog);
  if (execDialog(&dialog) != QDialog::Accepted) {
    return std::nullopt;
  }
  return result;
}

} // namespace mitcad
