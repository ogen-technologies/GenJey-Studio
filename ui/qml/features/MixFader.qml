pragma ComponentBehavior: Bound
import QtQuick

MixAdjustment {
    id: fader
    orientation: Qt.Vertical
    // Cubic taper gives more physical travel near unity and reaches true zero.
    from: 0
    to: 1
    stepSize: 0.002
    padding: 0
    topPadding: 2
    bottomPadding: 2
    background: Item {
        anchors.fill: parent
        Rectangle {
            x: 12
            y: fader.topPadding + 5
            width: 4
            height: fader.availableHeight - 10
            radius: 2
            color: fader.desk.tokens.border
        }
        Repeater {
            model: [12, 6, 0, -6, -12, -24, -48]
            delegate: Rectangle {
                id: notch
                required property int modelData
                readonly property real fraction: Math.pow(Math.pow(10, modelData / 20) / 4, 1 / 3)
                readonly property bool marked: modelData === 0 || modelData === 12 || modelData === -24 || (fader.height >= 146 && (modelData === -12 || modelData === -48))
                x: 19
                y: Math.round(fader.topPadding + 6 + (1 - fraction) * (fader.availableHeight - 12))
                height: 1
                width: modelData === 0 ? 7 : 4
                color: modelData === 0 ? fader.desk.tokens.accent : fader.desk.tokens.muted
                Text {
                    visible: notch.marked && fader.width >= 46
                    x: 10
                    anchors.verticalCenter: parent.verticalCenter
                    font.pixelSize: 10
                    color: notch.modelData === 0 ? fader.desk.tokens.accent : fader.desk.tokens.muted
                    text: (notch.modelData > 0 ? "+" : "") + notch.modelData
                    Accessible.ignored: true
                }
            }
        }
    }
    handle: Rectangle {
        x: 1
        y: fader.topPadding + fader.visualPosition * (fader.availableHeight - height)
        width: 26
        height: 17
        radius: 3
        color: fader.writing ? fader.desk.tokens.amber : fader.pressed ? fader.desk.tokens.accent : fader.desk.tokens.text
        border.width: fader.activeFocus ? 2 : 1
        border.color: fader.activeFocus ? fader.desk.tokens.accent : fader.desk.tokens.border
        Rectangle {
            anchors.centerIn: parent
            width: 20
            height: 2
            color: fader.desk.tokens.well
        }
        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            y: 3
            width: 14
            height: 1
            color: Qt.alpha(fader.desk.tokens.well, 0.35)
        }
    }
}
