import QtQuick
import QtQuick.Controls.Basic as Basic

Basic.Dial {
    id: control
    wheelEnabled: false
    implicitWidth: 34
    implicitHeight: 34
    background: Rectangle {
        width: control.width
        height: control.height
        radius: width / 2
        color: control.palette.base
        border.width: 2
        border.color: control.activeFocus ? control.palette.highlight : control.palette.mid
        Canvas {
            id: dialFace
            anchors.fill: parent
            anchors.margins: 4
            onPaint: {
                let ctx = getContext("2d");
                ctx.clearRect(0, 0, width, height);
                let a = (-140 + control.position * 280 - 90) * Math.PI / 180;
                let r = Math.min(width, height) * 0.4;
                ctx.strokeStyle = control.palette.highlight;
                ctx.lineWidth = 2;
                ctx.lineCap = "round";
                ctx.beginPath();
                ctx.moveTo(width / 2 + Math.cos(a) * r * 0.4, height / 2 + Math.sin(a) * r * 0.4);
                ctx.lineTo(width / 2 + Math.cos(a) * r, height / 2 + Math.sin(a) * r);
                ctx.stroke();
            }
            Connections {
                target: control
                function onPositionChanged() {
                    dialFace.requestPaint();
                }
                function onPaletteChanged() {
                    dialFace.requestPaint();
                }
            }
        }
    }
    handle: Item {}
}
