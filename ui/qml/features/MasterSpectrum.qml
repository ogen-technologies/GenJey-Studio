pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Rectangle {
    id: graph
    required property var tokens
    required property var measurement
    property var comparison: null
    property string description: "Énergie par bande"
    readonly property var labels: ["< 60", "60–120", "120–250", "250–500", "500–1k", "1–2,5k", "2,5–6k", "6–12k", "> 12k"]
    readonly property color originalColor: "#bca4ff"
    color: tokens.well
    radius: 5
    function power(item, index) {
        return 10 * Math.log10(Math.max(1e-8, Number(item?.bands?.[index] || 0)));
    }
    function energy(item, index) {
        return (100 * Number(item?.bands?.[index] || 0)).toLocaleString(Qt.locale("fr_FR"), "f", 1) + " %";
    }
    Accessible.role: Accessible.Graphic
    Accessible.name: description + ". " + labels.map((x, i) => x + " Hz, " + energy(measurement,i)
        + (comparison ? " puis " + energy(comparison,i) : "")).join(". ")
    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 12
        spacing: 6
        RowLayout {
            Layout.fillWidth: true
            Label {
                text: graph.description
                font.weight: Font.DemiBold
                Layout.fillWidth: true
                elide: Text.ElideRight
            }
            Label { text: "●  Mix"; color: graph.originalColor; visible: !!graph.comparison }
            Label { text: "●  Master"; color: graph.tokens.accent; visible: !!graph.comparison }
        }
        Item {
            Layout.fillHeight: true
            Layout.fillWidth: true
            Layout.topMargin: 7
            Layout.bottomMargin: 22
            Repeater {
                model: 4
                delegate: Item {
                    required property int index
                    width: parent.width
                    y: parent.height * index / 3
                    height: 1
                    Label {
                        anchors.verticalCenter: parent.verticalCenter
                        text: index === 0 ? "0 dB" : "−" + (20 * index)
                        font.pixelSize: 10
                        color: graph.tokens.muted
                    }
                    Rectangle { x: 30; width: parent.width - 30; height: 1; color: graph.tokens.border }
                }
            }
            Row {
                id: bars
                anchors.fill: parent
                anchors.leftMargin: 32
                Repeater {
                    model: graph.labels
                    delegate: Item {
                        id: band
                        required property string modelData
                        required property int index
                        height: bars.height
                        width: bars.width / 9
                        readonly property real barWidth: Math.max(4, width * (graph.comparison ? 0.32 : 0.62))
                        function barHeight(item) {
                            return height * Math.max(0, Math.min(1,1 + graph.power(item, index) / 60));
                        }
                        Rectangle {
                            anchors.bottom: parent.bottom
                            x: parent.width / 2 - width - 1
                            visible: !!graph.comparison
                            width: band.barWidth
                            height: band.barHeight(graph.measurement)
                            color: graph.originalColor
                            opacity: 0.78
                            radius: 2
                        }
                        Rectangle {
                            anchors.bottom: parent.bottom
                            x: graph.comparison ? parent.width / 2 + 1 : (parent.width-width) / 2
                            width: band.barWidth
                            height: band.barHeight(graph.comparison || graph.measurement)
                            color: graph.tokens.accent
                            radius: 2
                        }
                        Label {
                            y: parent.height + 5
                            anchors.horizontalCenter: parent.horizontalCenter
                            font.pixelSize: 10
                            color: hover.hovered ? graph.tokens.text : graph.tokens.muted
                            text: band.modelData
                        }
                        HoverHandler { id: hover }
                        ToolTip.visible: hover.hovered
                        ToolTip.delay: 180
                        ToolTip.text: band.modelData + " Hz · " + graph.energy(graph.measurement,band.index)
                              + (graph.comparison ? " → " + graph.energy(graph.comparison,band.index) : "")
                    }
                }
            }
        }
    }
}
