import QtQuick

Canvas {
    id: root
    required property var waveStyle
    property var source: null
    property var windowData: null
    property var peaks: []
    onSourceChanged: requestPaint()
    onWindowDataChanged: requestPaint()
    Connections {
        target: root.waveStyle
        function onInvalidated() { root.requestPaint(); }
    }
    property color waveColor: "#22c3e6"
    property color backgroundColor: "#10191f"
    property color gridColor: "#26353f"
    property real viewStart: 0
    property real viewLength: 1
    property real selectionStart: -1
    property real selectionEnd: -1
    property bool drawGrid: true
    onPeaksChanged: requestPaint()
    onWaveColorChanged: requestPaint()
    onBackgroundColorChanged: requestPaint()
    onGridColorChanged: requestPaint()
    onViewStartChanged: requestPaint()
    onViewLengthChanged: requestPaint()
    onSelectionStartChanged: requestPaint()
    onSelectionEndChanged: requestPaint()
    onWidthChanged: requestPaint()
    onHeightChanged: requestPaint()
    Accessible.role: Accessible.Graphic
    Accessible.name: "Forme d’onde réelle, aperçu agrégé"
    onPaint: {
        let c = getContext("2d");
        c.clearRect(0, 0, width, height);
        c.fillStyle = backgroundColor;
        c.fillRect(0, 0, width, height);
        if (drawGrid) {
            c.strokeStyle = gridColor;
            c.lineWidth = 1;
            for (let i = 0; i <= 8; i++) {
                let x = Math.round(i * width / 8) + 0.5;
                c.beginPath();
                c.moveTo(x, 0);
                c.lineTo(x, height);
                c.stroke();
            }
        }
        c.strokeStyle = gridColor;
        c.beginPath();
        c.moveTo(0, height / 2 + 0.5);
        c.lineTo(width, height / 2 + 0.5);
        c.stroke();
        if (selectionStart >= 0 && selectionEnd > selectionStart) {
            c.fillStyle = Qt.rgba(waveColor.r, waveColor.g, waveColor.b, 0.14);
            c.fillRect((selectionStart - viewStart) / viewLength * width, 0, (selectionEnd - selectionStart) / viewLength * width, height);
        }
        if (peaks.length || windowData)
            waveStyle.draw(c, waveColor, source || {waveform: peaks}, windowData, -viewStart / viewLength * width, width / viewLength, 0, height, 0, width);
    }
}
