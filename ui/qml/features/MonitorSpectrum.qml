pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls

Rectangle {
    id: graph
    required property var tokens
    required property var bands
    required property var peaks
    required property string idleHint
    color: tokens.well
    border.color: tokens.grid
    radius: 5
    readonly property bool measured: !!bands && bands.length === 100
    readonly property int index: Math.round(Math.max(0, Math.min(99, pointer.point.position.x / Math.max(1, area.width) * 100 - 0.5)))
    readonly property int frequency: Math.round(20 * Math.pow(1000, (index + 0.5) / 100))
    readonly property string probe: pointer.hovered && measured && peaks?.length === 100
        ? frequency + " Hz    " + bands[index].toFixed(1) + " dBFS     Max. " + peaks[index].toFixed(1)
        : ""
    function xFor(hz) {
        return Math.log(hz / 20) / Math.log(1000) * area.width;
    }
    function yFor(db) {
        return -Math.max(-90, Math.min(0, db)) / 90 * area.height;
    }
    onBandsChanged: trace.requestPaint()
    onPeaksChanged: trace.requestPaint()
    Item {
        id: area
        anchors.fill: parent
        anchors.margins: 16
        anchors.leftMargin: 41
        anchors.rightMargin: 24
        anchors.bottomMargin: 27
        Repeater {
            model: [0, -18, -36, -54, -72, -90]
            delegate: Rectangle {
                required property int modelData
                width: area.width
                height: 1
                color: graph.tokens.grid
                y: Math.round(graph.yFor(modelData))
                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.right: parent.left
                    anchors.rightMargin: 9
                    text: parent.modelData
                    color: graph.tokens.muted
                    font.pixelSize: 11
                }
            }
        }
        Repeater {
            model: [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000]
            delegate: Rectangle {
                required property int modelData
                x: Math.round(graph.xFor(modelData))
                color: graph.tokens.grid
                width: 1
                height: area.height
                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    anchors.top: parent.bottom
                    anchors.topMargin: 5
                    color: graph.tokens.muted
                    font.pixelSize: 11
                    text: parent.modelData >= 1000 ? parent.modelData / 1000 + "k" : parent.modelData
                }
            }
        }
        Canvas {
            id: trace
            objectName: "masterSpectrum"
            anchors.fill: parent
            visible: graph.measured
            onVisibleChanged: if (visible) requestPaint()
            onPaint: {
                const c = getContext("2d");
                c.clearRect(0, 0, width, height);
                if (!graph.measured)
                    return;
                const line = function (values) {
                    c.beginPath();
                    c.moveTo(0, graph.yFor(values[0]));
                    for (let i = 0; i < 100; ++i)
                        c.lineTo(width * (i + 0.5) / 100, graph.yFor(values[i]));
                    c.lineTo(width, graph.yFor(values[99]));
                };
                if (graph.peaks && graph.peaks.length === 100) {
                    line(graph.peaks);
                    c.lineWidth = 1.25;
                    c.strokeStyle = graph.tokens.amber;
                    c.stroke();
                }
                line(graph.bands);
                c.lineWidth = 2;
                c.strokeStyle = graph.tokens.accent;
                c.stroke();
                c.lineTo(width, height);
                c.lineTo(0, height);
                c.closePath();
                const fill = c.createLinearGradient(0, 0, 0, height);
                fill.addColorStop(0, Qt.alpha(graph.tokens.accent, 0.62));
                fill.addColorStop(1, Qt.alpha(graph.tokens.accent, 0.025));
                c.fillStyle = fill;
                c.fill();
            }
        }
        Label {
            visible: !graph.measured
            anchors.centerIn: parent
            text: graph.idleHint
            color: graph.tokens.text
            font.pixelSize: 14
        }
        HoverHandler {
            id: pointer
            cursorShape: graph.measured ? Qt.CrossCursor : Qt.ArrowCursor
        }
        Rectangle {
            visible: pointer.hovered && graph.measured
            x: Math.round(area.width * (graph.index + 0.5) / 100)
            height: area.height
            width: 1
            color: graph.tokens.muted
            Rectangle {
                width: 9
                height: 9
                x: -4
                radius: 5
                color: graph.tokens.accent
                border.color: graph.tokens.background
                y: graph.measured ? graph.yFor(graph.bands[graph.index]) - 4 : 0
            }
        }
    }
}
