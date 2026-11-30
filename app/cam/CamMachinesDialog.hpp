// SPDX-License-Identifier: MIT
#pragma once

// Machines and Tools… of the CNC group (mitcad#1013, app/COMMANDS.md "The
// CNC group"): the design's machines with their tool libraries (owner
// 12.11.2026: a tool library per machine in the user's settings, with a
// copy in the project). A machine is added, edited and deleted; its tools
// are added, edited and deleted (number, name, shape, diameters, shank
// diameter, flute length, stick-out, holder, speeds and feeds); a machine
// is imported from the user's or the project's machine library and saved
// back to either. New Machine… makes a milling machine or a lathe
// (mitcad#2230); a lathe's Edit Machine… shows its turret and chuck and its
// travel and keep-out zones in the lathe's axes. The lathe's tools have
// their own fields and kinds (turning, boring, grooving, parting,
// threading), with the turret station as the number. Every change is
// one model command and undo step (`cam_machine_put`, `cam_tool_put`, …).
// The window reads the design again after each.
//
// Library… opens the same window on the user's or the project's machine
// library (`Host::library`), modelled on Fusion's tool library: its
// machines and tools edited in place, their files written (no undo), with
// Duplicate and Add to Design. Import Fusion Tools… (both windows) adds a
// Fusion tool library's milling tools to a milling machine in one step.
//
// The tool table (Fusion's tool library again): searched and filtered by
// shape, sorted by any column, its columns chosen and remembered; several
// tools selected at once are copied (the clipboard, also as a table a
// spreadsheet takes), pasted, duplicated, copied or moved to another
// machine (of the design or a library, or dragged onto one in the list),
// renumbered, edited together and deleted, each one model command (one
// undo step in a design, one new version in a library). Tools and whole
// machines are written to files (MitCad's own, CSV for a spreadsheet) and
// read back.

#include <functional>
#include <optional>

#include <QList>

#include <QDialog>
#include <QJsonArray>
#include <QJsonObject>
#include <QJsonValue>
#include <QString>

class QComboBox;
class QLabel;
class QLineEdit;
class QListWidget;
class QMenu;
class QPushButton;
class QTreeWidget;

namespace mitcad {

class CamMachinesDialog : public QDialog {
  Q_OBJECT

public:
  // What the window works through: the model's queries (throwing when
  // refused), its commands (false when refused, `lastError` then says why
  // in words), the project's folder (empty outside a project) and lengths
  // in the design's unit for the tool table.
  struct Host {
    std::function<QJsonValue(const QJsonObject& query)> query;
    std::function<bool(const QJsonObject& command, QJsonObject* result)> run;
    std::function<QString()> lastError;
    std::function<QString(double millimetres)> lengthText;
    QString projectFolder;
    // Empty: the design's machines. `user` or `project`: that machine
    // library, edited in place (`cam_library_put`, …).
    QString library;
  };

  CamMachinesDialog(Host host, QWidget* parent = nullptr);
  ~CamMachinesDialog() override;

  // Reads the design's machines again, keeping the one selected.
  void refresh();
  // Selects a machine by its id (none when it is not there).
  void selectMachine(const QString& id);

protected:
  bool eventFilter(QObject* watched, QEvent* event) override;

private:
  // Where tools can go (Copy to Machine, Move to Machine): this window's
  // machines, the design's, or a library's, each through its own host.
  struct Place {
    QString label;
    Host host;
    bool same = false; // this window's own
  };

  QString currentMachine() const;
  QJsonObject machineJson(const QString& id) const;
  int currentTool() const;
  void showMachine();
  void newMachine();
  void editMachine();
  // A machine's keep-out zones, or (`sub`, mitcad#2392) the zones moving
  // with a lathe's sub-spindle, their Z from its jaws' face. On a lathe
  // with a Y axis (`latheY`, asked as each zone is shown or edited,
  // mitcad#2412) their Y too, both ends empty: not limited in Y.
  QWidget* machineZonesPage(QDialog* dialog, QJsonArray& zones, bool lathe, bool sub = false,
                            std::function<bool()> latheY = {});
  std::optional<QJsonObject> askZone(QDialog* parent, QJsonObject zone, bool lathe, bool sub = false,
                                     bool latheY = false);
  void deleteMachine();
  void importMachine();
  void saveMachine(const QString& library);
  // Library…: the window on a machine library; the design read again after.
  void openLibrary(const QString& library);
  // In a library window: a copy of the machine under a new id, and the
  // machine copied into the design (`cam_machine_from_library`).
  void duplicateMachine();
  void addToDesign();
  // A Fusion tool library's milling tools (`cam_fusion_tools`) added to
  // the machine in one `cam_machine_put`.
  void importFusionTools();
  bool inLibrary() const { return !m_host.library.isEmpty(); }
  void addTool();
  void editTool();
  void deleteTool();

  // The tool table.
  // The selected tools' numbers in the table's order (rows the search
  // hides left out); `all`: every tool shown when none is selected.
  QList<int> selectedTools(bool all = false) const;
  // The machine's tools as stored (millimetres), and those of `numbers`.
  QJsonArray toolsOf(const QJsonObject& machine) const;
  QJsonArray toolsOf(const QJsonObject& machine, const QList<int>& numbers) const;
  void filterTools();
  void updateToolButtons();
  void fillToolMenu(QMenu* menu, bool context);
  void showHeaderMenu(const QPoint& at);
  void saveTable() const;
  void copyTools();
  void pasteTools();
  void duplicateTools();
  void renumberTools();
  void editTools(); // several tools' common values at once
  // Copies (`move`: moves) the selected tools to another machine.
  void transferTools(const Place& place, const QString& machine, bool move);
  // Adds `tools` to the machine `id` of `place` in one `cam_machine_put`:
  // each keeps its number when free there, the next free one otherwise;
  // tools the machine cannot take are left out. Says what changed when
  // something was renumbered or left out (`what`: "Pasted"…). The numbers
  // the tools have there; none when nothing was added.
  // `from`: the numbers the added tools had where they came from.
  std::optional<QList<int>> addTools(const Place& place, const QString& id, const QJsonArray& tools,
                                     const QString& what, bool tellRenumbered = true, QList<int>* from = nullptr);
  // In a design: whether the operations using any of `numbers` on the
  // machine shown may be left as they are (asked, saying which), for a
  // change that takes those tools away (`what`: "Delete"…).
  bool operationsAllow(const QList<int>& numbers, const QString& question);
  // The machine's tools replaced in one `cam_machine_put`.
  bool putTools(const QString& id, const QJsonArray& tools, const QString& what, const QString& action);
  QList<Place> places() const;
  void exportTools(bool csv);
  void exportMachine();
  void importTools();
  void importMachineFile();
  // A model command; on refusal a warning with `what` ("Could not …") and
  // the model's reason, logged "CAM machines: <log> refused: <reason>".
  bool run(const QJsonObject& command, const QString& what, const QString& action, QJsonObject* result = nullptr);
  // An expression of a length (or, with `angle`, an angle) in millimetres
  // (degrees), evaluated by the design; none when it is not one.
  bool evaluate(const QString& text, const QString& kind, double* value) const;

  // The window's host: in a library window, the library's (libraryHost in
  // the .cpp), `m_design` the design's.
  Host m_host;
  Host m_design;
  QJsonArray m_machines; // the `cam_machines` query's
  QJsonArray m_dialects; // the `cam_dialects` query's
  QListWidget* m_list = nullptr;
  QLabel* m_summary = nullptr;
  QTreeWidget* m_tools = nullptr;
  QPushButton* m_editMachine = nullptr;
  QPushButton* m_deleteMachine = nullptr;
  QPushButton* m_saveMachine = nullptr;
  QPushButton* m_duplicateMachine = nullptr;
  QPushButton* m_addToDesign = nullptr;
  QPushButton* m_addTool = nullptr;
  QPushButton* m_editTool = nullptr;
  QPushButton* m_deleteTool = nullptr;
  QPushButton* m_moreTools = nullptr;
  QPushButton* m_import = nullptr;
  QPushButton* m_export = nullptr;
  QLineEdit* m_search = nullptr;
  QComboBox* m_shapeFilter = nullptr;
  QLabel* m_count = nullptr;
  QLabel* m_status = nullptr; // what the last tool command did
  QString m_shown;       // the machine the table shows
  QList<int> m_select;   // the tools to select when the table is next filled
  QString m_tableKind;   // "mill" or "lathe": the columns shown
  bool m_tableRestored = false; // the columns as the user left them
  // Sets the table's headings for `kind`, its columns restored once.
  void setTableKind(const QString& kind, const QStringList& labels);
  QString m_logged; // the last "CAM machines dialog: …" line
};

} // namespace mitcad
