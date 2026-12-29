pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.MenuItem {
    id: root
    property string glyph: ""
    property string keyHint: ""
    property string detail: ""
    property bool danger: false
    readonly property bool hot: enabled && (highlighted || hovered || down)
    readonly property color ink: !enabled ? palette.placeholderText : danger ? "#ff969e" : palette.text
    readonly property color tint: danger ? "#ff969e" : palette.highlight
    hoverEnabled: true
    implicitHeight: detail ? 47 : 32
    implicitWidth: Math.max(168, contentItem.implicitWidth + horizontalPadding * 2)
    // A closed popup hides all its children. Keep their geometry ready for opening.
    property bool shown: true
    visible: shown
    height: shown ? implicitHeight : 0
    padding: 0
    horizontalPadding: 9
    indicator: null
    arrow: null
    Accessible.name: text
    Accessible.description: detail + (keyHint ? " " + keyHint : "")
    Basic.ToolTip.visible: hovered && (label.truncated || caption.truncated)
    Basic.ToolTip.text: text + (detail ? "\n" + detail : "")
    Basic.ToolTip.delay: 500
    background: Rectangle {
        radius: 5
        color: !root.hot ? "transparent" : Qt.alpha(root.tint, root.down ? 0.22 : 0.115)
        border.color: root.visualFocus ? Qt.alpha(root.tint, 0.6) : "transparent"
    }
    contentItem: Item {
        implicitWidth: 28 + Math.max(label.implicitWidth, caption.implicitWidth) + end.width + 12
        opacity: root.enabled ? 1 : 0.6
        Icon {
            width: 16
            height: width
            visible: root.checked || !!root.glyph
            name: root.checked ? "check" : root.glyph
            anchors.verticalCenter: parent.verticalCenter
            color: root.hot || root.checked || root.danger ? root.tint : root.palette.placeholderText
        }
        Column {
            anchors.left: parent.left
            anchors.leftMargin: 26
            anchors.right: end.left
            anchors.rightMargin: 9
            anchors.verticalCenter: parent.verticalCenter
            spacing: 2
            Text {
                id: label
                width: parent.width
                text: root.text
                textFormat: Text.PlainText
                elide: Text.ElideRight
                font: root.font
                color: root.ink
            }
            Text {
                id: caption
                visible: !!root.detail
                width: parent.width
                text: root.detail
                elide: Text.ElideRight
                textFormat: Text.PlainText
                font.pixelSize: 11
                color: root.palette.placeholderText
            }
        }
        Row {
            id: end
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: 5
            Text {
                visible: !!root.keyHint
                text: root.keyHint
                textFormat: Text.PlainText
                color: root.hot ? root.tint : root.palette.placeholderText
                font.pixelSize: 11
                font.weight: Font.Medium
            }
            Icon {
                visible: !!root.subMenu
                width: 14
                height: 14
                name: "right"
                color: root.hot ? root.tint : root.palette.placeholderText
            }
        }
    }
}
