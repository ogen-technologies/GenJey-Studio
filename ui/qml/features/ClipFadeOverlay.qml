pragma ComponentBehavior: Bound
import QtQuick

// A small independent layer keeps gain ramps responsive while the source
// waveform (possibly thousands of points) stays cached during the gesture.
Item {
    id: root
    required property var tokens
    required property var detail
    required property real viewStart
    required property real span
    required property real fadeIn
    required property real fadeOut
    required property int activeEdge
    readonly property real length: detail ? detail.length : 0
    readonly property real entry: xAt(fadeIn)
    readonly property real exit: xAt(length - fadeOut)
    readonly property int handleWidth: 22
    readonly property int handleHeight: 18
    // Keep each grip under the pointer. When ramps meet, divide their hit
    // areas so both remain reachable, including at the first and last frame.
    readonly property real divider: Math.max(handleWidth, Math.min(width - handleWidth, Math.round((entry + exit) / 2)))
    clip: true
    visible: !!detail

    function xAt(beat) {
        return (beat - viewStart) * width / span;
    }
    function hit(x, y) {
        if (!enabled || !visible || y < height - handleHeight - 2 || y > height)
            return -1;
        if (left.visible && x >= left.x && x <= left.x + left.width)
            return 0;
        if (right.visible && x >= right.x && x <= right.x + right.width)
            return 1;
        return -1;
    }

    Canvas {
        id: ramps
        anchors.fill: parent
        visible: root.fadeIn > 0 || root.fadeOut > 0
        // Clip the math to the viewport *before* drawing. At sample zoom an
        // off-screen endpoint can be millions of pixels away.
        function ramp(ctx, first, last, outgoing, power) {
            const from = Math.max(0, first), to = Math.min(width, last);
            if (!(to > from))
                return;
            const steps = power ? 32 : 1;
            ctx.beginPath();
            for (let i = 0; i <= steps; ++i) {
                const x = from + (to - from) * i / steps;
                const fraction = (outgoing ? last - x : x - first) / (last - first);
                const level = power ? Math.sin(Math.PI * fraction / 2) : fraction;
                const y = 2 + (1 - level) * (height - 4);
                if (i === 0)
                    ctx.moveTo(x, y);
                else
                    ctx.lineTo(x, y);
            }
            ctx.stroke();
            ctx.lineTo(to, 0);
            ctx.lineTo(from, 0);
            ctx.closePath();
            ctx.fill();
            const endpoint = outgoing ? first : last;
            if (endpoint >= 0 && endpoint <= width) {
                ctx.fillStyle = Qt.alpha(root.tokens.amber, .56);
                ctx.fillRect(Math.floor(endpoint), 2, 1, height - 2);
            }
        }
        onVisibleChanged: if (visible) requestPaint()
        onPaint: {
            const ctx = getContext("2d");
            ctx.clearRect(0, 0, width, height);
            if (!root.detail)
                return;
            ctx.lineWidth = 1.8;
            ctx.strokeStyle = root.tokens.amber;
            ctx.fillStyle = Qt.alpha(root.tokens.amber, .13);
            ramp(ctx, root.xAt(0), root.entry, false, root.detail.powerIn);
            ctx.fillStyle = Qt.alpha(root.tokens.amber, .13);
            ramp(ctx, root.exit, root.xAt(root.length), true, root.detail.powerOut);
        }
    }
    onEntryChanged: ramps.requestPaint()
    onExitChanged: ramps.requestPaint()
    onDetailChanged: ramps.requestPaint()
    onSpanChanged: ramps.requestPaint()

    component Handle: Rectangle {
        required property int edge
        readonly property real at: edge === 0 ? root.entry : root.exit
        readonly property bool highlighted: edge === root.activeEdge
        visible: root.enabled && root.height >= 38 && at >= -0.5 && at <= root.width + 0.5
        width: root.handleWidth
        height: root.handleHeight
        y: root.height - height
        x: edge === 0 ? Math.max(0, Math.min(root.divider - width, Math.round(at)))
                      : Math.min(root.width - width, Math.max(root.divider, Math.round(at) - width))
        radius: 3
        color: highlighted ? root.tokens.amber : root.tokens.panelRaised
        border.color: root.tokens.amber
        Accessible.ignored: true
        Rectangle {
            anchors.centerIn: parent
            width: 13
            height: 2
            color: parent.highlighted ? root.tokens.well : root.tokens.amber
            rotation: parent.edge === 0 ? -40 : 40
            radius: 1
        }
    }
    Handle {
        id: left
        objectName: "audioFadeInHandle"
        edge: 0
    }
    Handle {
        id: right
        objectName: "audioFadeOutHandle"
        edge: 1
    }
}
