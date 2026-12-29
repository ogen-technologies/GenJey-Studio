import QtQuick
import QtQuick.Controls
import QtQuick.Controls.Basic as Basic
import "." as Ui

Basic.ScrollView {
    id: control
    clip: true
    contentWidth: availableWidth
    rightPadding: ScrollBar.vertical.visible ? ScrollBar.vertical.width : 0
    wheelEnabled: true
    ScrollBar.horizontal: Ui.ScrollBar {
        objectName: "horizontalScrollHandle"
        parent: control
        x: control.leftPadding
        y: control.height - height
        width: control.availableWidth
        active: control.ScrollBar.vertical.active
        policy: Basic.ScrollBar.AlwaysOff
    }
    ScrollBar.vertical: Ui.ScrollBar {
        objectName: "verticalScrollHandle"
        parent: control
        x: control.mirrored ? 0 : control.width - width
        y: control.topPadding
        height: control.availableHeight
        active: control.ScrollBar.horizontal.active
        policy: Basic.ScrollBar.AsNeeded
    }
    // Qt disables mouse flicking by default; enable dragging on free form space.
    Binding {
        target: control.contentItem
        property: "interactive"
        value: true
        when: control.contentItem !== null && control.contentItem.interactive !== undefined
    }
}
