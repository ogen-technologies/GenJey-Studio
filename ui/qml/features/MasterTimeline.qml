pragma ComponentBehavior: Bound
import QtQuick

// A and B share one frame clock and one full-scale amplitude axis. Only the
// transport owns the actual cursor and loop. Dragging edits a local draft.
Rectangle {
    id: root
    objectName: "masterTimeline"
    required property var tokens
    required property var report
    required property bool original
    required property real position
    required property real anchor
    required property bool playing
    required property bool looping
    required property real loopStart
    required property real loopEnd
    signal seek(real frame)
    signal loopRequested(real first, real end)

    readonly property real frames: Number(report?.frames) || 0
    readonly property real rate: Number(report?.rate) || 48000
    readonly property real minSpan: Math.ceil(rate / 10)
    readonly property bool available: enabled && frames >= minSpan && report.previewFrames > 0
    readonly property color mixColor: "#c5b0ff"
    readonly property color ink: original ? mixColor : tokens.accent
    readonly property int rulerHeight: 22
    implicitHeight: 110
    clip: true
    color: tokens.well
    radius: tokens.radius
    activeFocusOnTab: available
    Accessible.role: Accessible.Slider
    Accessible.name: "Position de préécoute du " + (original ? "mix" : "master")
    Accessible.description: clock(position) + " sur " + clock(frames)
        + (looping ? ". Boucle de " + clock(loopStart) + " à " + clock(loopEnd) : "")
        + ". Flèches gauche et droite pour avancer ou reculer de cinq secondes, Maj pour une seconde. Début et Fin. I et O pour délimiter la boucle."
    Accessible.onIncreaseAction: moveBy(5)
    Accessible.onDecreaseAction: moveBy(-5)

    function xAt(frame: real): real {
        return Math.round(Math.max(0, Math.min(1, frame / Math.max(1, frames))) * width);
    }
    function frameAt(x: real): real {
        return Math.round(Math.max(0, Math.min(1, x / Math.max(1, width))) * frames);
    }
    function clock(frame, decimals = 2) {
        const unit = Math.pow(10, decimals);
        const ticks = Math.round(Math.max(0, frame) * unit / rate);
        const seconds = Math.floor(ticks / unit);
        return Math.floor(seconds / 60) + ":" + String(seconds % 60).padStart(2, "0")
            + (decimals ? "," + String(ticks % unit).padStart(decimals, "0") : "");
    }
    function moveBy(seconds: real) {
        if (!available)
            return;
        const next = position + seconds * rate;
        seek(next >= frames ? Math.max(position, frames - rate) : Math.max(0, next));
    }
    function handles(event) {
        if (event.key === Qt.Key_Escape)
            return pointer.tracking;
        return available && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))
            && [Qt.Key_Left, Qt.Key_Right, Qt.Key_Home, Qt.Key_End, Qt.Key_I, Qt.Key_O].includes(event.key);
    }
    Keys.onShortcutOverride: event => { if (handles(event)) event.accepted = true; }
    Keys.onPressed: event => {
        if (!handles(event))
            return;
        event.accepted = true;
        pointer.cancel();
        if (event.key === Qt.Key_Escape)
            return;
        if (event.key === Qt.Key_Home)
            seek(0);
        else if (event.key === Qt.Key_End)
            seek(Math.max(0, frames - rate));
        else if (event.key === Qt.Key_I) {
            const start = Math.min(position, frames - minSpan);
            loopRequested(start, looping && loopEnd >= start + minSpan ? loopEnd : frames);
        } else if (event.key === Qt.Key_O) {
            const end = Math.max(position, minSpan);
            loopRequested(looping && loopStart <= end - minSpan ? loopStart : 0, end);
        } else {
            moveBy((event.key === Qt.Key_Left ? -1 : 1) * (event.modifiers & Qt.ShiftModifier ? 1 : 5));
        }
    }
    onReportChanged: pointer.cancel()
    onWidthChanged: pointer.cancel()
    onActiveFocusChanged: if (!activeFocus) pointer.cancel()
    onVisibleChanged: if (!visible) pointer.cancel()
    onAvailableChanged: if (!available) pointer.cancel()

    Rectangle {
        id: ruler
        width: parent.width
        height: root.rulerHeight
        color: root.tokens.ruler
        readonly property real interval: {
            const minimum = root.frames / root.rate * 76 / Math.max(1, width);
            return [0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 20, 30, 60, 120, 180, 300, 600, 900, 1800]
                .find(n => n >= minimum) || 3600;
        }
        Repeater {
            // The frame count, rate and layout can change in different
            // binding turns. Never create more ticks than the view can show.
            model: Math.max(0, Math.min(Math.ceil(ruler.width / 76), 64,
                Math.ceil(root.frames / root.rate / ruler.interval)))
            delegate: Item {
                id: division
                required property int index
                readonly property real frame: index * ruler.interval * root.rate
                x: root.xAt(frame)
                Rectangle {
                    y: root.rulerHeight - 4
                    width: 1
                    height: root.height - y
                    color: root.tokens.grid
                }
                Text {
                    x: 5
                    y: 3
                    visible: division.x + width + 10 < duration.x
                    text: root.clock(division.frame, ruler.interval < 0.1 ? 2 : ruler.interval < 1 ? 1 : 0)
                    font.pixelSize: 11
                    font.features: ({ "tnum": 1 })
                    color: root.tokens.muted
                    Accessible.ignored: true
                }
            }
        }
        Text {
            id: duration
            x: parent.width - width - 6
            y: 3
            text: root.clock(root.frames, 2)
            font.pixelSize: 11
            font.features: ({ "tnum": 1 })
            color: root.tokens.muted
            Accessible.ignored: true
        }
    }

    // One cached column per pixel. Peak reduction preserves isolated attacks.
    // The alternate signal remains visible where its envelope exceeds this one.
    Canvas {
        id: signalPlot
        readonly property var peaks: root.report?.waveform || []
        readonly property bool original: root.original
        y: root.rulerHeight
        width: parent.width
        height: Math.max(0, parent.height - y)
        onPeaksChanged: requestPaint()
        onOriginalChanged: requestPaint()
        onWidthChanged: requestPaint()
        onHeightChanged: requestPaint()
        onVisibleChanged: if (visible) requestPaint()
        onPaint: {
            const ctx = getContext("2d");
            if (!ctx || width <= 0 || height <= 0)
                return;
            ctx.clearRect(0, 0, width, height);
            const center = Math.floor(height / 2);
            const amp = Math.max(1, center - 4);
            ctx.fillStyle = root.tokens.border;
            ctx.fillRect(0, center, width, 1);
            const count = peaks.length;
            const columns = Math.ceil(width);
            for (let layer = 0; layer < 2; ++layer) {
                const channel = original ? 1 - layer : layer;
                ctx.fillStyle = layer ? root.ink : Qt.alpha(original ? root.tokens.accent : root.mixColor, 0.32);
                for (let x = 0; x < columns; ++x) {
                    const last = Math.ceil((x + 1) * count / columns);
                    let peak = 0;
                    for (let i = Math.floor(x * count / columns); i < last; ++i)
                        peak = Math.max(peak, peaks[i][channel]);
                    if (peak > 0) {
                        const h = Math.max(1, Math.round(Math.min(1, peak) * amp));
                        ctx.fillRect(x, center - h, 1, 2 * h + 1);
                    }
                }
            }
        }
    }

    Rectangle {
        id: selection
        visible: pointer.dragging || root.looping
        x: root.xAt(pointer.dragging ? pointer.first : root.loopStart)
        y: root.rulerHeight - 3
        width: Math.max(1, root.xAt(pointer.dragging ? pointer.last : root.loopEnd) - x)
        height: parent.height - y
        color: Qt.alpha(root.tokens.amber, 0.14)
        Rectangle { width: parent.width; height: 3; color: root.tokens.amber }
        Repeater {
            model: 2
            delegate: Rectangle {
                id: bound
                required property int index
                x: index ? selection.width - width : 0
                height: selection.height
                width: 2
                color: root.tokens.amber
                Rectangle {
                    width: 9
                    height: 12
                    radius: 2
                    x: bound.index ? bound.width - width : 0
                    color: root.tokens.amber
                }
            }
        }
    }

    // Keep the start point visible while the playhead advances.
    Rectangle {
        visible: root.playing
        x: Math.min(root.width - width, root.xAt(root.anchor))
        y: root.rulerHeight
        width: 2
        height: root.height - y
        color: Qt.alpha(root.tokens.text, 0.6)
    }
    Rectangle {
        objectName: "masterTimelineHead"
        x: Math.min(root.width - width, Math.max(0, root.xAt(root.position) - 2))
        y: root.rulerHeight - 2
        width: 4
        height: root.height - y
        color: Qt.alpha(root.tokens.background, 0.75)
        Rectangle { x: 1; width: 2; height: parent.height; color: root.tokens.text }
        Rectangle { x: -2; y: -3; width: 8; height: 8; rotation: 45; color: root.tokens.text }
    }
    Rectangle {
        visible: pointer.containsMouse && !pointer.tracking
        x: Math.round(pointer.mouseX)
        y: root.rulerHeight
        width: 1
        height: root.height - y
        color: Qt.alpha(root.tokens.text, 0.72)
    }
    Rectangle {
        visible: pointer.containsMouse || pointer.tracking
        width: readout.implicitWidth + 16
        height: root.rulerHeight - 2
        x: Math.max(1, Math.min(root.width - width - 1, Math.round(pointer.mouseX - width / 2)))
        y: 1
        radius: 3
        color: pointer.dragging ? root.tokens.amber : root.tokens.surface
        Text {
            id: readout
            anchors.centerIn: parent
            color: pointer.dragging ? root.tokens.background : root.tokens.text
            font.pixelSize: 12
            font.features: ({ "tnum": 1 })
            text: pointer.dragging ? root.clock(pointer.first) + " – " + root.clock(pointer.last)
                                   + "   ·   " + root.clock(pointer.last - pointer.first)
                                  : root.clock(root.frameAt(pointer.mouseX), 3)
            Accessible.ignored: true
        }
    }
    Rectangle {
        anchors.fill: parent
        color: "transparent"
        radius: root.radius
        border.color: root.activeFocus ? root.ink : root.tokens.border
    }
    MouseArea {
        id: pointer
        anchors.fill: parent
        enabled: root.available
        hoverEnabled: true
        preventStealing: true
        scrollGestureEnabled: false
        cursorShape: (tracking ? edge : hit(mouseX, mouseY)) ? Qt.SizeHorCursor : Qt.PointingHandCursor
        property bool tracking: false
        property bool dragging: false
        property int edge: 0
        property real originX: 0
        property real first: 0
        property real last: 0

        function hit(x: real, y: real): int {
            if (!root.looping || y > root.rulerHeight + 20)
                return 0;
            const left = Math.abs(x - root.xAt(root.loopStart));
            const right = Math.abs(x - root.xAt(root.loopEnd));
            return Math.min(left, right) > 12 ? 0 : left < right ? -1 : 1;
        }
        function cancel() {
            tracking = false;
            dragging = false;
        }
        function updateDraft(x: real) {
            if (!dragging && Math.abs(x - originX) < 4)
                return;
            dragging = true;
            const span = root.minSpan;
            if (edge) {
                // Use the unbounded pointer delta so an off-centre grip can
                // still reach both ends, even when dragged out of the view.
                const delta = Math.round((x - originX) * root.frames / Math.max(1, width));
                if (edge < 0)
                    first = Math.max(0, Math.min(last - span, root.loopStart + delta));
                else
                    last = Math.min(root.frames, Math.max(first + span, root.loopEnd + delta));
            } else if (x < originX) {
                last = Math.max(span, root.frameAt(originX));
                first = Math.min(root.frameAt(x), last - span);
            } else {
                first = Math.min(root.frameAt(originX), root.frames - span);
                last = Math.max(root.frameAt(x), first + span);
            }
        }
        onPressed: mouse => {
            root.forceActiveFocus(Qt.MouseFocusReason);
            tracking = true;
            edge = hit(mouse.x, mouse.y);
            originX = mouse.x;
            first = root.loopStart;
            last = root.loopEnd;
        }
        onPositionChanged: mouse => {
            if (tracking)
                updateDraft(mouse.x);
        }
        onReleased: mouse => {
            if (!tracking)
                return;
            updateDraft(mouse.x);
            if (dragging)
                root.loopRequested(first, last);
            else
                root.seek(Math.min(root.frames - 1, root.frameAt(mouse.x)));
            cancel();
        }
        onCanceled: cancel()
    }
}
