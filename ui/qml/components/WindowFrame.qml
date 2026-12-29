pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Window

// Let the compositor constrain the window to the screen and handle snapping.
Item {
    id: frame
    required property Window host
    visible: host.visibility === Window.Windowed
    readonly property int edge: 5
    readonly property int corner: 10

    Repeater {
        model: [Qt.LeftEdge, Qt.TopEdge, Qt.RightEdge, Qt.BottomEdge,
            Qt.TopEdge | Qt.LeftEdge, Qt.TopEdge | Qt.RightEdge,
            Qt.BottomEdge | Qt.LeftEdge, Qt.BottomEdge | Qt.RightEdge]

        delegate: MouseArea {
            required property int modelData
            required property int index
            objectName: "windowResize_" + index
            readonly property bool side: !!(modelData & (Qt.LeftEdge | Qt.RightEdge))
            readonly property bool topBottom: !!(modelData & (Qt.TopEdge | Qt.BottomEdge))
            readonly property bool diagonal: side && topBottom
            width: diagonal ? frame.corner : side ? frame.edge : frame.width - 2 * frame.corner
            height: diagonal ? frame.corner : topBottom ? frame.edge : frame.height - 2 * frame.corner
            x: !side ? frame.corner : modelData & Qt.RightEdge ? frame.width - width : 0
            y: !topBottom ? frame.corner : modelData & Qt.BottomEdge ? frame.height - height : 0
            cursorShape: !diagonal ? (side ? Qt.SizeHorCursor : Qt.SizeVerCursor)
                : (index === 4 || index === 7) ? Qt.SizeFDiagCursor : Qt.SizeBDiagCursor
            acceptedButtons: Qt.LeftButton
            onPressed: function (event) {
                event.accepted = frame.host.startSystemResize(modelData);
            }
        }
    }
}
