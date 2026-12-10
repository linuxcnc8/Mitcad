// SPDX-License-Identifier: MIT
#pragma once

// Edit Machine's Table page (FX1, docs/cam.md "The machine's table"): the
// table of a milling machine or a router, as the machine file keeps it.

#include <functional>

#include <QJsonObject>
#include <QString>
#include <QWidget>

class QCheckBox;
class QComboBox;
class QFormLayout;
class QLineEdit;
class QSpinBox;

namespace mitcad {

class CamMachineTablePage : public QWidget {
public:
  // Evaluates a typed length in the document's units; false: not one.
  using Length = std::function<bool(const QString& typed, double* value)>;

  // `table` as the machine keeps it (empty: none).
  explicit CamMachineTablePage(const QJsonObject& table);

  // The table as entered into `table` (empty: none); false with what is
  // wrong in `problem`.
  bool read(const Length& length, QJsonObject* table, QString* problem) const;

private:
  void showRows();

  QFormLayout* m_form = nullptr;
  QComboBox* m_kind = nullptr;
  QLineEdit* m_size[3] = {};
  QSpinBox* m_slots = nullptr;
  QLineEdit* m_slotPitch = nullptr;
  QLineEdit* m_slotWidth = nullptr;
  QLineEdit* m_holePitch = nullptr;
  QLineEdit* m_first[2] = {};
  QLineEdit* m_hole = nullptr;
  QCheckBox* m_counterbored = nullptr;
  QLineEdit* m_counterbore[2] = {};
  QCheckBox* m_placed = nullptr;
  QLineEdit* m_position[3] = {};
};

} // namespace mitcad
