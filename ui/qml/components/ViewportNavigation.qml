import QtQuick

// Presentation-only gestures. Consumers own/clamp their viewport; no musical edits.
Item {
    id: root
    property bool horizontalZoomEnabled: true
    property bool verticalZoomEnabled: false
    property bool navigationEnabled: true
    signal panRequested(real dx, real dy)
    signal zoomRequested(real steps, real x)
    signal verticalZoomRequested(real steps, real y)
    signal navigated
    property point lastPan: Qt.point(0, 0)
    readonly property bool panning: middlePan.pressed
    function wheel(event, horizontal) {
        if (!root.navigationEnabled) {
            event.accepted = false;
            return;
        }
        // One owner for diagonal events: the vertical handler processes both
        // axes whenever Y is present; the horizontal handler handles X-only.
        if (horizontal && (event.angleDelta.y !== 0 || event.pixelDelta.y !== 0))
            return;
        let angle = horizontal ? event.angleDelta.x : event.angleDelta.y;
        let pixel = horizontal ? event.pixelDelta.x : event.pixelDelta.y;
        if (angle === 0 && pixel === 0) {
            event.accepted = false;
            return;
        }
        let steps = angle !== 0 ? angle / 120 : pixel / 40;
        if ((event.modifiers & Qt.ControlModifier) && horizontalZoomEnabled) {
            navigated();
            zoomRequested(steps, event.x);
        } else if ((event.modifiers & Qt.AltModifier) && verticalZoomEnabled) {
            navigated();
            verticalZoomRequested(steps, event.y);
        } else if (event.modifiers === Qt.NoModifier || event.modifiers === Qt.ShiftModifier) {
            navigated();
            let distance = pixel !== 0 ? -pixel : -angle / 120 * 48;
            let xDistance = event.pixelDelta.x !== 0 ? -event.pixelDelta.x : -event.angleDelta.x / 120 * 48;
            panRequested(event.modifiers & Qt.ShiftModifier ? distance : xDistance, !horizontal && !(event.modifiers & Qt.ShiftModifier) ? distance : 0);
        } else {
            event.accepted = false;
            return;
        }
        event.accepted = true;
    }
    WheelHandler {
        target: null
        blocking: false
        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
        onWheel: function (event) {
            root.wheel(event, false);
        }
    }
    WheelHandler {
        target: null
        blocking: false
        orientation: Qt.Horizontal
        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
        onWheel: function (event) {
            root.wheel(event, true);
        }
    }
    MouseArea {
        id: middlePan
        anchors.fill: parent
        enabled: root.navigationEnabled
        acceptedButtons: Qt.MiddleButton
        preventStealing: true
        scrollGestureEnabled: false
        cursorShape: pressed ? Qt.ClosedHandCursor : Qt.ArrowCursor
        onPressed: function (mouse) {
            root.lastPan = Qt.point(mouse.x, mouse.y);
            root.navigated();
        }
        onPositionChanged: function (mouse) {
            if (!pressed)
                return;
            root.panRequested(root.lastPan.x - mouse.x, root.lastPan.y - mouse.y);
            root.lastPan = Qt.point(mouse.x, mouse.y);
        }
    }
}
