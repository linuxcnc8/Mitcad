// SPDX-License-Identifier: MIT
#include "CamHoles.hpp"

#include <algorithm>
#include <cmath>
#include <vector>

#include <QCoreApplication>
#include <QJsonArray>
#include <QStringList>

namespace mitcad::cam {
namespace {

QString tr(const char* text) { return QCoreApplication::translate("CamHoles", text); }

} // namespace

QString holeSelectionWords(const QJsonObject& answer, const std::function<QString(double)>& length) {
  const QJsonObject drilled = answer.value(QStringLiteral("drilled")).toObject();
  if (drilled.contains(QStringLiteral("error"))) {
    return drilled.value(QStringLiteral("error")).toString();
  }
  const QJsonArray holes = answer.value(QStringLiteral("holes")).toArray();
  const QJsonArray picked = drilled.value(QStringLiteral("picked")).toArray();
  const QJsonArray added = drilled.value(QStringLiteral("added")).toArray();
  // The diameters drilled, each once, smallest first.
  std::vector<double> diameters;
  for (const QJsonArray& ids : {picked, added}) {
    for (const auto& id : ids) {
      const double d = holes.at(id.toInt()).toObject().value(QStringLiteral("diameter")).toDouble();
      if (std::none_of(diameters.begin(), diameters.end(), [d](double e) { return std::abs(e - d) < 1e-3; })) {
        diameters.push_back(d);
      }
    }
  }
  std::sort(diameters.begin(), diameters.end());
  QStringList sizes;
  for (double d : diameters) {
    sizes << QStringLiteral("Ø%1").arg(length(d));
  }
  QString list = sizes.join(QStringLiteral(", "));
  if (sizes.size() > 1) {
    list = QStringList(sizes.mid(0, sizes.size() - 1)).join(QStringLiteral(", ")) + tr(" and ") + sizes.last();
  }
  const int total = int(picked.size() + added.size());
  if (total == 0) {
    return tr("No holes found");
  }
  if (added.isEmpty()) {
    return tr("No more holes found: %1 picked, %2").arg(picked.size()).arg(list);
  }
  const QString count = total == 1 ? tr("1 hole") : tr("%1 holes").arg(total);
  if (picked.isEmpty()) {
    return tr("%1 found: %2").arg(count, list);
  }
  return tr("%1: %2 picked, %3 found, %4").arg(count).arg(picked.size()).arg(added.size()).arg(list);
}

} // namespace mitcad::cam
