import QtQuick

Button {
    id: control
    property string iconName: "menu"
    property color iconColor: palette.buttonText
    padding: 5
    horizontalPadding: 5
    implicitWidth: 36
    implicitHeight: 36
    contentItem: Item {
        implicitWidth: 18
        implicitHeight: 18
        Icon {
            anchors.centerIn: parent
            width: Math.min(20, parent.width, parent.height)
            height: width
            name: control.iconName
            color: control.iconColor
        }
    }
}
