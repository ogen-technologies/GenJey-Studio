import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.ScrollBar {
    id: control
    padding: 2
    minimumSize: 0.08
    implicitWidth: 14
    implicitHeight: 14
    visible: policy === Basic.ScrollBar.AlwaysOn || (policy !== Basic.ScrollBar.AlwaysOff && size < 1)
    contentItem: Rectangle {
        implicitWidth: 10
        implicitHeight: 32
        radius: 5
        color: control.pressed ? control.palette.highlight : control.hovered ? control.palette.text : control.palette.mid
        opacity: control.size < 1 ? 1 : 0
    }
    background: Rectangle {
        color: control.palette.base
        opacity: control.size < 1 ? 0.65 : 0
        radius: 5
    }
}
