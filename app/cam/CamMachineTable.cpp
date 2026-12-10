// SPDX-License-Identifier: MIT
#include "CamMachineTable.hpp"

#include <algorithm>

#include <QCheckBox>
#include <QComboBox>
#include <QFormLayout>
#include <QJsonArray>
#include <QLabel>
#include <QLineEdit>
#include <QSpinBox>

namespace mitcad {
namespace {

QString mm(double value) { return QString::number(value, 'g', 10) + QStringLiteral(" mm"); }

// A value of the kept table, or the one a new table starts with.
double kept(const QJsonValue& value, double fallback) { return value.isDouble() ? value.toDouble() : fallback; }

} // namespace

CamMachineTablePage::CamMachineTablePage(const QJsonObject& table) {
  setObjectName(QStringLiteral("camMachineTablePage"));
  m_form = new QFormLayout(this);
  const auto field = [this](const char* name, const QString& label, double value, const QString& tip = QString()) {
    auto* edit = new QLineEdit(mm(value));
    edit->setObjectName(QString::fromLatin1(name));
    edit->setToolTip(tip);
    m_form->addRow(label, edit);
    return edit;
  };
  const auto tick = [this](const char* name, const QString& label, bool on, const QString& tip) {
    auto* box = new QCheckBox(label);
    box->setObjectName(QString::fromLatin1(name));
    box->setChecked(on);
    box->setToolTip(tip);
    m_form->addRow(QString(), box);
    connect(box, &QCheckBox::toggled, this, [this] { showRows(); });
    return box;
  };
  m_kind = new QComboBox;
  m_kind->setObjectName(QStringLiteral("camMachineTableKind"));
  m_kind->addItem(tr("None"), QString());
  m_kind->addItem(tr("T-Slot Table"), QStringLiteral("t_slot"));
  m_kind->addItem(tr("Grid Plate"), QStringLiteral("grid_plate"));
  m_kind->addItem(tr("Flat Bed"), QStringLiteral("bed"));
  m_kind->setCurrentIndex(std::max(0, m_kind->findData(table.value(QStringLiteral("kind")).toString())));
  m_kind->setToolTip(tr("What Simulate draws under the stock; toolpaths are not checked against it"));
  m_form->addRow(tr("Table"), m_kind);
  connect(m_kind, &QComboBox::currentIndexChanged, this, [this] { showRows(); });
  const QJsonArray size = table.value(QStringLiteral("size")).toArray();
  m_size[0] = field("camMachineTableX", tr("Length X"), kept(size.at(0), 900.0));
  m_size[1] = field("camMachineTableY", tr("Width Y"), kept(size.at(1), 400.0));
  m_size[2] = field("camMachineTableZ", tr("Thickness"), kept(size.at(2), 60.0));
  const bool slotted = table.value(QStringLiteral("kind")).toString() == QStringLiteral("t_slot");
  const double pitch = kept(table.value(QStringLiteral("pitch")), 0.0);
  m_slots = new QSpinBox;
  m_slots->setObjectName(QStringLiteral("camMachineTableSlots"));
  m_slots->setRange(1, 100);
  m_slots->setValue(table.value(QStringLiteral("slots")).toInt(3));
  m_slots->setToolTip(tr("T-slots along X, in the middle of the table"));
  m_form->addRow(tr("Slots"), m_slots);
  m_slotPitch = field("camMachineTableSlotPitch", tr("Slot Spacing"), slotted ? pitch : 100.0,
                      tr("From the middle of one slot to the next"));
  m_slotWidth = field("camMachineTableSlotWidth", tr("Slot Width"), kept(table.value(QStringLiteral("width")), 16.0),
                      tr("The slot's opening at the top of the table"));
  m_holePitch = field("camMachineTableHolePitch", tr("Hole Spacing"), pitch > 0.0 && !slotted ? pitch : 50.0,
                      tr("From one hole to the next, along X and Y"));
  const QJsonArray first = table.value(QStringLiteral("first")).toArray();
  m_first[0] = field("camMachineTableFirstX", tr("First Hole X"), kept(first.at(0), 25.0),
                     tr("The first hole (A1) from the plate's front left corner"));
  m_first[1] = field("camMachineTableFirstY", tr("First Hole Y"), kept(first.at(1), 25.0),
                     tr("The first hole (A1) from the plate's front left corner"));
  m_hole = field("camMachineTableHole", tr("Hole Diameter"), kept(table.value(QStringLiteral("hole_diameter")), 12.0));
  const QJsonArray counterbore = table.value(QStringLiteral("counterbore")).toArray();
  m_counterbored = tick("camMachineTableCounterbored", tr("Counterbored holes"), !counterbore.isEmpty(),
                        tr("Each hole has a wider seat at the top, as for a dowel"));
  m_counterbore[0] = field("camMachineTableCounterbore", tr("Counterbore Diameter"), kept(counterbore.at(0), 14.0));
  m_counterbore[1] = field("camMachineTableCounterboreDepth", tr("Counterbore Depth"), kept(counterbore.at(1), 5.0));
  const QJsonArray position = table.value(QStringLiteral("position")).toArray();
  m_placed = tick("camMachineTablePlaced", tr("Position on the machine is known"), !position.isEmpty(),
                  tr("Off: Simulate draws the table centered under the stock"));
  const QString where = tr("Machine coordinates of the top's front left corner, read with no tool");
  m_position[0] = field("camMachineTablePositionX", tr("Corner X"), kept(position.at(0), 0.0), where);
  m_position[1] = field("camMachineTablePositionY", tr("Corner Y"), kept(position.at(1), 0.0), where);
  m_position[2] = field("camMachineTablePositionZ", tr("Corner Z"), kept(position.at(2), 0.0), where);
  showRows();
}

void CamMachineTablePage::showRows() {
  const QString kind = m_kind->currentData().toString();
  const bool any = !kind.isEmpty();
  const bool slotted = kind == QStringLiteral("t_slot");
  const bool grid = kind == QStringLiteral("grid_plate");
  for (QLineEdit* edit : m_size) {
    m_form->setRowVisible(edit, any);
  }
  m_form->setRowVisible(m_slots, slotted);
  m_form->setRowVisible(m_slotPitch, slotted);
  m_form->setRowVisible(m_slotWidth, slotted);
  for (QLineEdit* edit : {m_holePitch, m_first[0], m_first[1], m_hole}) {
    m_form->setRowVisible(edit, grid);
  }
  m_form->setRowVisible(m_counterbored, grid);
  for (QLineEdit* edit : m_counterbore) {
    m_form->setRowVisible(edit, grid && m_counterbored->isChecked());
  }
  m_form->setRowVisible(m_placed, any);
  for (QLineEdit* edit : m_position) {
    m_form->setRowVisible(edit, any && m_placed->isChecked());
  }
}

bool CamMachineTablePage::read(const Length& length, QJsonObject* table, QString* problem) const {
  *table = QJsonObject();
  const QString kind = m_kind->currentData().toString();
  if (kind.isEmpty()) {
    return true;
  }
  // A row's length: above zero, or any for a place.
  const auto value = [&](QLineEdit* edit, bool anywhere, QJsonArray* into) {
    double v = 0.0;
    if (!length(edit->text(), &v) || (!anywhere && v <= 0.0)) {
      const auto* label = qobject_cast<QLabel*>(m_form->labelForField(edit));
      const QString name = label != nullptr ? label->text() : QString();
      *problem = anywhere ? tr("%1: a length.").arg(name) : tr("%1: a length above zero.").arg(name);
      return false;
    }
    into->append(v);
    return true;
  };
  QJsonObject out{{QStringLiteral("kind"), kind}};
  QJsonArray size;
  for (QLineEdit* edit : m_size) {
    if (!value(edit, false, &size)) {
      return false;
    }
  }
  out.insert(QStringLiteral("size"), size);
  if (kind == QStringLiteral("t_slot")) {
    QJsonArray slot;
    if (!value(m_slotPitch, false, &slot) || !value(m_slotWidth, false, &slot)) {
      return false;
    }
    out.insert(QStringLiteral("slots"), m_slots->value());
    out.insert(QStringLiteral("pitch"), slot.at(0));
    out.insert(QStringLiteral("width"), slot.at(1));
  } else if (kind == QStringLiteral("grid_plate")) {
    QJsonArray holes;
    QJsonArray first;
    if (!value(m_holePitch, false, &holes) || !value(m_first[0], true, &first) || !value(m_first[1], true, &first) ||
        !value(m_hole, false, &holes)) {
      return false;
    }
    out.insert(QStringLiteral("pitch"), holes.at(0));
    out.insert(QStringLiteral("first"), first);
    out.insert(QStringLiteral("hole_diameter"), holes.at(1));
    if (m_counterbored->isChecked()) {
      QJsonArray counterbore;
      if (!value(m_counterbore[0], false, &counterbore) || !value(m_counterbore[1], false, &counterbore)) {
        return false;
      }
      out.insert(QStringLiteral("counterbore"), counterbore);
    }
  }
  if (m_placed->isChecked()) {
    QJsonArray position;
    for (QLineEdit* edit : m_position) {
      if (!value(edit, true, &position)) {
        return false;
      }
    }
    out.insert(QStringLiteral("position"), position);
  }
  *table = out;
  return true;
}

} // namespace mitcad
