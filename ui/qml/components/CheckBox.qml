import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.CheckBox {
    id: control
    Keys.onReturnPressed: event => { if (!event.isAutoRepeat) control.click(); }
    Keys.onEnterPressed: event => { if (!event.isAutoRepeat) control.click(); }
    opacity: enabled ? 1 : 0.52
    implicitHeight: 26
    spacing: 7
    contentItem: Text {
        text: control.text
        textFormat: Text.PlainText
        font: control.font
        color: control.palette.text
        leftPadding: control.indicator.width + control.spacing
        verticalAlignment: Text.AlignVCenter
    }
    indicator: Rectangle {
        implicitWidth: 16
        implicitHeight: 16
        y: Math.round((control.height - height) / 2)
        radius: 4
        color: control.checked ? control.palette.highlight : control.palette.base
        border.color: control.activeFocus ? control.palette.highlight : control.palette.mid
        border.width: 1
        Text {
            anchors.centerIn: parent
            text: "✓"
            visible: control.checked
            font.pixelSize: 12
            color: control.palette.highlightedText
        }
    }
}
