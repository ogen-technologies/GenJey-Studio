pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.Menu {
    id: root
    property string glyph: ""
    property string detail: ""
    implicitWidth: 306
    padding: 6
    margins: 8
    overlap: 2
    popupType: Basic.Popup.Item
    delegate: MenuAction {
        readonly property var nested: subMenu
        objectName: nested?.objectName || ""
        glyph: nested?.glyph || ""
        detail: nested?.detail || ""
    }
    background: Item {
        Rectangle {
            anchors.fill: parent
            anchors.topMargin: 4
            anchors.bottomMargin: -5
            anchors.leftMargin: -1
            anchors.rightMargin: -1
            radius: 11
            color: "#44030912"
        }
        Rectangle {
            anchors.fill: parent
            radius: 9
            color: root.palette.window
            border.color: Qt.lighter(root.palette.mid, 1.21)
        }
    }
}
