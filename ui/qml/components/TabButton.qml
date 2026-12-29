import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.TabButton {
    id: control
    Keys.onReturnPressed: event => { if (!event.isAutoRepeat) control.click(); }
    Keys.onEnterPressed: event => { if (!event.isAutoRepeat) control.click(); }
    implicitHeight: 34
    implicitWidth: Math.max(62, contentItem.implicitWidth + 22)
    padding: 5
    contentItem: Text {
        text: control.text
        textFormat: Text.PlainText
        font: control.font
        color: control.checked ? control.palette.highlight : control.palette.placeholderText
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }
    background: Rectangle {
        color: control.hovered ? control.palette.button : control.checked ? control.palette.light : control.palette.window
        border.color: control.visualFocus ? control.palette.highlight : "transparent"
        border.width: 1
        radius: 3
        Rectangle {
            anchors.bottom: parent.bottom
            width: parent.width
            height: 2
            color: control.palette.highlight
            visible: control.checked
        }
    }
}
