import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.Slider {
    id: control
    wheelEnabled: false
    implicitWidth: 116
    implicitHeight: 26
    background: Rectangle {
        x: control.leftPadding
        y: control.topPadding + (control.availableHeight - height) / 2
        width: control.availableWidth
        height: 4
        radius: 2
        color: control.palette.mid
        Rectangle {
            width: control.visualPosition * parent.width
            height: parent.height
            radius: 2
            color: control.palette.highlight
        }
    }
    handle: Rectangle {
        x: control.leftPadding + control.visualPosition * (control.availableWidth - width)
        y: control.topPadding + (control.availableHeight - height) / 2
        implicitWidth: 14
        implicitHeight: 14
        radius: 7
        color: control.palette.highlight
        border.color: control.activeFocus ? control.palette.text : control.palette.mid
        border.width: 1
    }
}
