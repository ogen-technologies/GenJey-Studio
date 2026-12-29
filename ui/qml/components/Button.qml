import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.Button {
    id: control
    Keys.onReturnPressed: event => { if (!event.isAutoRepeat) control.click(); }
    Keys.onEnterPressed: event => { if (!event.isAutoRepeat) control.click(); }
    property bool accent: false
    property bool quiet: false
    implicitHeight: Math.max(32, contentItem.implicitHeight + 12)
    implicitWidth: Math.max(32, contentItem.implicitWidth + 22)
    padding: 6
    horizontalPadding: 10
    hoverEnabled: true
    Basic.ToolTip.delay: 500
    opacity: enabled ? 1 : 0.45
    activeFocusOnTab: true
    contentItem: Text {
        text: control.text
        textFormat: Text.PlainText
        font: control.font
        color: control.accent ? control.palette.highlightedText : control.palette.buttonText
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }
    background: Rectangle {
        radius: 4
        readonly property bool selected: control.checked || control.highlighted
        color: control.accent ? (control.down ? Qt.darker(control.palette.highlight, 1.2) : control.hovered ? Qt.lighter(control.palette.highlight, 1.12) : control.palette.highlight)
            : control.down ? control.palette.dark
            : selected ? Qt.tint(control.palette.button, Qt.alpha(control.palette.highlight, control.hovered ? 0.26 : 0.16))
            : control.hovered ? Qt.lighter(control.palette.button, 1.3)
            : control.quiet || control.flat ? "transparent" : control.palette.button
        border.width: control.visualFocus ? 2 : 1
        border.color: control.visualFocus ? (control.accent ? control.palette.text : control.palette.highlight)
            : selected && !control.accent ? Qt.alpha(control.palette.highlight, 0.55) : "transparent"
    }
}
