import QtQuick

Item {
    id: handle
    required property var tokens
    required property string label
    required property int extent
    property bool horizontalBar: false
    property bool reverse: false
    signal resizeTo(int pixels)
    signal restore()
    activeFocusOnTab: true
    implicitWidth: 8
    implicitHeight: 8
    Accessible.role: Accessible.Grip
    Accessible.name: label
    Accessible.description: "Glisser ou utiliser les flèches. Double-clic ou touche Début pour réinitialiser."
    Keys.onShortcutOverride: function (event) {
        if (event.key === Qt.Key_Home)
            event.accepted = true;
    }
    Keys.onPressed: function (event) {
        const decrease = horizontalBar ? Qt.Key_Up : Qt.Key_Left;
        const increase = horizontalBar ? Qt.Key_Down : Qt.Key_Right;
        if (event.key === Qt.Key_Home)
            restore();
        else if (event.key === decrease || event.key === increase)
            resizeTo(extent + (reverse ? -1 : 1) * (event.key === decrease ? -8 : 8));
        else
            return;
        event.accepted = true;
    }
    Rectangle {
        anchors.centerIn: parent
        width: handle.horizontalBar ? (handle.activeFocus || area.containsMouse ? parent.width : 46) : 2
        height: handle.horizontalBar ? 2 : (handle.activeFocus || area.containsMouse ? parent.height : 46)
        radius: 1
        color: handle.activeFocus || area.containsMouse || area.pressed ? handle.tokens.accent : handle.tokens.border
    }
    MouseArea {
        id: area
        anchors.fill: parent
        cursorShape: handle.horizontalBar ? Qt.SplitVCursor : Qt.SplitHCursor
        hoverEnabled: true
        preventStealing: true
        property int original
        property real origin
        function position(mouse) {
            const point = mapToItem(null, mouse.x, mouse.y);
            return handle.horizontalBar ? point.y : point.x;
        }
        onPressed: function (mouse) {
            original = handle.extent;
            origin = position(mouse);
        }
        onPositionChanged: function (mouse) {
            if (pressed)
                handle.resizeTo(Math.round(original + (position(mouse) - origin) * (handle.reverse ? -1 : 1)));
        }
        onDoubleClicked: handle.restore()
    }
}
