// Tasker.md in der Omarchy-Leiste: offene Aufgaben als Zahl, der Tagesplan im Panel.
// Die Daten kommen von `tasker-md today --json`. Das Widget ändert nichts im Vault.

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Commons as Commons
import qs.Ui
import "Model.js" as Model

Panel {
  id: root
  moduleName: "md.tasker.today"
  ipcTarget: "md.tasker.today"

  readonly property color foreground: bar ? bar.foreground : Commons.Color.foreground
  readonly property color urgent: bar ? bar.urgent : Commons.Color.urgent
  readonly property color dim: Qt.darker(foreground, 1.55)
  readonly property string fontFamily: bar ? bar.fontFamily : Style.font.family
  readonly property int maxRows: 8

  property var plan: null
  property string errorKey: ""
  property date now: new Date()
  // -1 = noch keine Taste gedrückt, sonst der markierte Knopf
  property int cursor: -1

  // Nach Mitternacht gilt der Plan von gestern nicht mehr, bis der neue geladen ist
  readonly property var current: plan && plan.today === Model.dayKey(now) ? plan : null
  readonly property string nowTime: Model.timeKey(now)
  readonly property var nextItem: current ? Model.next(current.agenda, nowTime) : null
  readonly property int openCount: current ? current.open : 0
  readonly property int overdueCount: current ? current.overdue : 0
  readonly property string counts: {
    if (!current) return strings.t("loading")
    var parts = [strings.tn("open", openCount).arg(Commons.I18n.formatNumber(openCount))]
    if (overdueCount > 0) parts.push(strings.tn("overdue", overdueCount).arg(Commons.I18n.formatNumber(overdueCount)))
    return parts.join(" · ")
  }
  // Für den Tooltip, bewusst ohne Titel aus Vault und Kalender
  readonly property string summary: {
    if (errorKey !== "") return strings.t(errorKey)
    return nextItem ? counts + " · " + strings.t("next").arg(Model.timeRange(nextItem)) : counts
  }

  function refresh() {
    now = new Date()
    if (loader.running) return
    loader.command = Model.command(String(setting("scope", "all")))
    loader.running = true
  }

  function finished(exitCode, output) {
    var parsed = exitCode === 0 ? Model.parse(output) : null
    errorKey = parsed ? "" : Model.errorKey(exitCode)
    // Lieber nichts zeigen als veraltete Zahlen
    plan = parsed
  }

  function launch(args) {
    Quickshell.execDetached(["uwsm-app", "--", "tasker-md"].concat(args))
    close()
  }

  function activate(index) {
    if (index === 0) launch(["--quick"])
    else if (index === 1) launch([])
  }

  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  onOpenedChanged: if (opened) {
    cursor = -1
    refresh()
  }

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }

  Timer {
    interval: Math.max(15, Math.min(3600, parseInt(root.setting("refreshIntervalSec", 60), 10) || 60)) * 1000
    running: true
    repeat: true
    triggeredOnStart: true
    onTriggered: root.refresh()
  }

  Process {
    id: loader
    running: false
    stdout: StdioCollector { id: output; waitForEnd: true }
    onExited: function(exitCode) { root.finished(exitCode, String(output.text || "")) }
  }

  TextMetrics {
    id: countMetrics
    font.family: button.fontFamily
    font.pixelSize: button.fontSize
    text: button.labelText
  }

  BarIconButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: "\u{f0134}"
    labelText: !vertical && root.openCount > 0 ? Commons.I18n.formatNumber(root.openCount) : ""
    slotSize: Style.bar.iconSlot + (labelText !== "" ? Math.ceil(countMetrics.advanceWidth) + Style.space(4) : 0)
    active: root.overdueCount > 0
    dimmed: root.errorKey !== ""
    tooltipText: root.summary
    onPressed: function(mouseButton) {
      if (mouseButton === Qt.RightButton) root.refresh()
      else if (mouseButton === Qt.MiddleButton) root.launch(["--quick"])
      else root.toggle()
    }
  }

  KeyboardPanel {
    id: panel
    anchorItem: button
    owner: root
    bar: root.bar
    open: root.opened
    focusTarget: panel.loadedContent
    contentWidth: panel.fittedContentWidth(Style.space(380))
    contentHeight: panel.fittedContentHeight(panel.loadedContentHeight, Style.space(600))

    content: PanelKeyCatcher {
      anchors.fill: parent
      implicitHeight: column.implicitHeight
      onMoveRequested: function(dx, dy) {
        if (dx !== 0) root.cursor = root.cursor < 0 ? 0 : Math.max(0, Math.min(1, root.cursor + dx))
        else flick.contentY = Math.max(0, Math.min(flick.contentHeight - flick.height, flick.contentY + dy * Style.space(40)))
      }
      onActivateRequested: root.activate(root.cursor)
      onCloseRequested: root.close()
      onTabRequested: function(direction) { root.switchPanel(direction) }
      onTextKey: function(key) {
        if (key === "r" || key === "R") root.refresh()
        else if (key === "n" || key === "N") root.activate(0)
        else if (key === "o" || key === "O") root.activate(1)
      }

      Flickable {
        id: flick
        anchors.fill: parent
        contentWidth: width
        contentHeight: column.implicitHeight
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        interactive: contentHeight > height
        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

        Column {
          id: column
          width: flick.width
          spacing: Style.space(12)

          PanelHero {
            width: parent.width
            title: "Tasker.md"
            meta: root.errorKey === "" ? root.counts : ""
            foreground: root.foreground
            fontFamily: root.fontFamily
            iconComponent: Component {
              Text {
                textFormat: Text.PlainText
                text: "\u{f0134}"
                color: root.foreground
                font.family: root.fontFamily
                font.pixelSize: Style.font.display
              }
            }
          }

          // Oben, damit die Knöpfe auch bei vielen Aufgaben sichtbar bleiben
          Row {
            spacing: Style.space(8)

            Button {
              text: strings.t("action.add")
              bordered: true
              hasCursor: root.cursor === 0
              foreground: root.foreground
              fontFamily: root.fontFamily
              onClicked: root.activate(0)
            }
            Button {
              text: strings.t("action.open")
              bordered: true
              hasCursor: root.cursor === 1
              foreground: root.foreground
              fontFamily: root.fontFamily
              onClicked: root.activate(1)
            }
          }

          PanelSeparator { foreground: root.foreground }

          Label {
            visible: text !== ""
            text: root.errorKey !== "" ? strings.t(root.errorKey)
              : root.current && root.current.agenda.length === 0 && root.openCount === 0 ? strings.t("nothing") : ""
            color: root.errorKey !== "" ? root.urgent : root.dim
            wrapMode: Text.WordWrap
          }

          Section {
            title: strings.t("section.agenda")
            // Vergangenes weglassen, sonst verdeckt es an vollen Tagen den Rest
            items: root.current ? root.current.agenda.filter(function(a) { return !Model.isPast(a, root.nowTime) }) : []
            row: Component { AgendaRow {} }
          }
          Section { title: strings.t("section.inProgress"); items: root.current ? root.current.inProgress : [] }
          Section { title: strings.t("section.scheduled"); items: root.current ? root.current.scheduled : [] }
          Section { title: strings.t("section.due"); items: root.current ? root.current.due : [] }
          Section { title: strings.t("section.important"); items: root.current ? root.current.important : [] }
        }
      }
    }
  }

  component Label: Text {
    textFormat: Text.PlainText
    width: parent ? parent.width : implicitWidth
    color: root.foreground
    font.family: root.fontFamily
    font.pixelSize: Style.font.body
    elide: Text.ElideRight
  }

  component Section: Column {
    id: section
    property string title: ""
    property var items: []
    property Component row: Component { TaskRow {} }

    visible: items.length > 0
    width: parent ? parent.width : implicitWidth
    spacing: Style.space(6)

    PanelSectionHeader {
      text: section.title
      foreground: root.foreground
      fontFamily: root.fontFamily
    }

    Repeater {
      model: section.items.slice(0, root.maxRows)
      Loader {
        id: rowLoader
        required property var modelData
        width: section.width
        sourceComponent: section.row
        onLoaded: item.entry = Qt.binding(function() { return rowLoader.modelData })
      }
    }

    Label {
      readonly property int hidden: section.items.length - root.maxRows
      visible: hidden > 0
      text: visible ? strings.tn("more", hidden).arg(Commons.I18n.formatNumber(hidden)) : ""
      color: root.dim
      font.pixelSize: Style.font.caption
    }
  }

  component AgendaRow: RowLayout {
    property var entry: null
    spacing: Style.space(10)

    Label {
      Layout.preferredWidth: Style.space(96)
      text: !parent.entry ? "" : parent.entry.start ? Model.timeRange(parent.entry) : strings.t("allDay")
      color: root.dim
    }
    Label {
      Layout.fillWidth: true
      text: parent.entry ? parent.entry.title : ""
      font.bold: parent.entry !== null && parent.entry === root.nextItem
    }
  }

  component TaskRow: ColumnLayout {
    id: taskRow
    property var entry: null
    spacing: Style.space(1)

    Label {
      Layout.fillWidth: true
      text: taskRow.entry ? taskRow.entry.title : ""
      opacity: taskRow.entry && taskRow.entry.blocked ? 0.6 : 1
    }
    Label {
      Layout.fillWidth: true
      text: {
        if (!taskRow.entry) return ""
        var due = taskRow.entry.due
        if (!due) return taskRow.entry.note
        // Als Ortszeit lesen: "2026-11-13" allein wäre UTC und könnte einen Tag daneben liegen
        var day = new Date(due + "T00:00:00")
        return taskRow.entry.note + " · " + day.toLocaleDateString(Qt.locale(Commons.I18n.formatLocale), Locale.ShortFormat)
      }
      color: taskRow.entry && taskRow.entry.overdue ? root.urgent : root.dim
      font.pixelSize: Style.font.caption
    }
  }
}
