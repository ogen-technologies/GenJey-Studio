import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.MenuSeparator {
    id: root
    implicitHeight: 9
    // A closed popup hides all its children. Keep their geometry ready for opening.
    property bool shown: true
    visible: shown
    height: shown ? implicitHeight : 0
    padding: 4
    contentItem: Rectangle {
        implicitHeight: 1
        color: root.palette.mid
    }
}
