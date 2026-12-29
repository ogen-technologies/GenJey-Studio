pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.ComboBox {
    id: control
    property var optionLabels: null
    property bool openOnReturn: false
    Keys.onPressed: event => {
        if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && !popup.visible && !event.isAutoRepeat) {
            openOnReturn = true;
            event.accepted = true;
        }
    }
    Keys.onReleased: event => {
        if (openOnReturn && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && !event.isAutoRepeat) {
            openOnReturn = false;
            event.accepted = true;
            popup.open();
        }
    }
    delegate: Basic.ItemDelegate {
        id: entry
        required property int index
        objectName: control.objectName ? control.objectName + "Option_" + index : ""
        text: control.optionLabels?.[index] ?? control.textAt(index)
        Basic.ToolTip.visible: hovered && optionText.truncated
        Basic.ToolTip.text: text
        Basic.ToolTip.delay: 450
        width: control.popup.availableWidth
        implicitHeight: 32
        leftPadding: 12
        rightPadding: 14
        highlighted: control.highlightedIndex === index
        Accessible.name: text
        contentItem: Text {
            id: optionText
            text: entry.text
            textFormat: Text.PlainText
            elide: Text.ElideRight
            font: control.font
            verticalAlignment: Text.AlignVCenter
            color: control.currentIndex === entry.index ? control.palette.highlight : control.palette.text
        }
        background: Rectangle {
            radius: 4
            color: entry.highlighted ? Qt.alpha(control.palette.highlight, 0.13) : "transparent"
            Rectangle {
                visible: entry.index === control.currentIndex
                width: 3
                height: 14
                radius: 1
                anchors.verticalCenter: parent.verticalCenter
                color: control.palette.highlight
            }
        }
    }
    popup: Basic.Popup {
        y: control.height + 4
        width: Math.max(control.width, 145)
        padding: 5
        margins: 8
        implicitHeight: Math.min(contentItem.implicitHeight + 10, 378)
        contentItem: ListView {
            clip: true
            implicitHeight: contentHeight
            model: control.popup.visible ? control.delegateModel : null
            currentIndex: control.highlightedIndex
            boundsBehavior: Flickable.StopAtBounds
            Basic.ScrollBar.vertical: ScrollBar {}
        }
        background: Rectangle {
            color: control.palette.window
            border.color: Qt.lighter(control.palette.mid, 1.25)
            radius: 6
        }
    }
    opacity: enabled ? 1 : 0.52
    wheelEnabled: false
    implicitHeight: 30
    implicitWidth: 116
    leftPadding: 9
    rightPadding: 24
    hoverEnabled: true
    background: Rectangle {
        radius: 4
        color: control.palette.base
        border.width: 1
        border.color: control.activeFocus ? control.palette.highlight : control.palette.mid
    }
    contentItem: Text {
        text: control.displayText
        textFormat: Text.PlainText
        font: control.font
        color: control.palette.text
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }
    indicator: Icon {
        name: "chevronDown"
        width: 14
        height: 14
        color: control.palette.placeholderText
        x: control.width - width - 7
        anchors.verticalCenter: parent.verticalCenter
    }
}
