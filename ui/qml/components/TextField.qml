import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.TextField {
    id: control
    readonly property var host: Window.window
    function openCommands(at) {
        if (host && typeof host.showTextCommands === "function")
            host.showTextCommands(control, at);
    }
    TapHandler {
        acceptedButtons: Qt.RightButton
        onTapped: point => control.openCommands(point.position)
    }
    Keys.onMenuPressed: control.openCommands(Qt.point(0, height))
    opacity: enabled ? 1 : 0.52
    implicitHeight: 30
    implicitWidth: 86
    padding: 7
    selectByMouse: true
    color: palette.text
    placeholderTextColor: palette.placeholderText
    selectionColor: palette.highlight
    selectedTextColor: palette.highlightedText
    background: Rectangle {
        radius: 4
        color: control.palette.base
        border.width: 1
        border.color: control.activeFocus ? control.palette.highlight : control.palette.mid
    }
}
