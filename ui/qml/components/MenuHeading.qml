pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.MenuItem {
    id: root
    property string glyph: ""
    property string detail: ""
    property color tint: palette.highlight
    readonly property color ink: (0.213 * tint.r + 0.715 * tint.g + 0.072 * tint.b) < 0.56
        ? Qt.tint(tint, Qt.alpha(palette.text, 0.62)) : tint
    enabled: false
    implicitWidth: 200
    implicitHeight: detail ? 51 : 34
    horizontalPadding: 9
    padding: 0
    indicator: null
    arrow: null
    Accessible.name: text + " " + detail
    background: Rectangle {
        color: Qt.alpha(root.tint, 0.055)
        radius: 5
    }
    contentItem: Item {
        Icon {
            width: 17
            height: 17
            anchors.verticalCenter: parent.verticalCenter
            visible: !!root.glyph
            name: root.glyph
            color: root.ink
        }
        Column {
            x: root.glyph ? 26 : 0
            width: parent.width - x
            anchors.verticalCenter: parent.verticalCenter
            spacing: 2
            Text {
                width: parent.width
                color: root.ink
                text: root.text
                textFormat: Text.PlainText
                elide: Text.ElideRight
                font.pixelSize: 13
                font.weight: Font.DemiBold
            }
            Text {
                width: parent.width
                visible: !!root.detail
                color: root.palette.placeholderText
                textFormat: Text.PlainText
                text: root.detail
                elide: Text.ElideRight
                font.pixelSize: 11
            }
        }
    }
}
