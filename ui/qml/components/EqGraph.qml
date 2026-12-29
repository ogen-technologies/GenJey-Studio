pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC
import QtQuick.Layouts

// The numbered slots stay put when two frequencies cross. Only the draft
// changes during a gesture. A single validated program is sent on release.
FocusScope {
    id: root
    objectName: "eqGraph"
    required property var tokens
    required property var program
    property color accent: tokens.accent
    property bool bypassed: false
    property bool editable: true
    property bool compact: false
    property bool automated: false
    property string contextKey: ""
    property int sampleRate: 48000
    property var spectrum: null
    property int selected: 0
    signal commit(var next)
    signal hint(string message)
    signal previewBand(int slot, var point)
    signal cancelPreview()

    implicitHeight: compact ? 235 : 355
    implicitWidth: compact ? 500 : 820
    readonly property bool narrow: compact || width < 720
    readonly property bool usable: editable && enabled && visible && (program?.kind === "ParametricEq" || program?.kind === "MultiEq")
    readonly property var colors: ["#71d8ff", "#ffae85", "#b99aff", "#f6cf6a", "#65dfaa", "#fc91b1", "#a9c5ff"]
    readonly property var shapes: ["Bell", "LowShelf", "HighShelf", "HighPass", "LowPass", "Notch"]
    readonly property var labels: ["Cloche", "Plateau grave", "Plateau aigu", "Coupe-bas", "Coupe-haut", "Réjecteur"]
    readonly property var source: {
        if (program?.kind === "MultiEq" && program.bands?.length === 7)
            return program.bands;
        const p = program?.kind === "ParametricEq" ? formatting.eqBand(program.frequency_hz, program.gain_db, program.q) : null;
        return [p, null, null, null, null, null, null];
    }
    readonly property var bands: draft || source
    readonly property var band: bands[selected] || null
    readonly property color ink: colors[selected] || accent
    readonly property int vacancy: bands.findIndex(b => !b)
    readonly property string stamp: contextKey + "/" + JSON.stringify(program)
    readonly property bool editing: gesture !== ""
    readonly property bool firstGain: !!bands[0]?.enabled && hasGain(bands[0])
    readonly property real rate: sampleRate >= 8000 ? sampleRate : 48000
    readonly property var curves: bands.map(b => b?.enabled ? coefficients(b) : null)
    readonly property string guidance: {
        if (automated && !firstGain)
            return "Automation sans effet · activez le gain de la bande 1";
        if (automated)
            return "Le gain de la bande 1 suit l’automation";
        if (band && band.frequency_hz > rate * 0.45)
            return "Fréquence effective limitée à " + Math.round(rate * 0.45) + " Hz";
        const count = bands.filter(b => !!b).length;
        if (!count)
            return "EQ plat · Cliquez pour ajouter un point";
        if (narrow)
            return "Cliquez pour ajouter · molette pour Q · Suppr pour retirer";
        const slots = count + "/7 bandes";
        if (surface.containsMouse && !bypassed) {
            const hz = plot.xHz(surface.mouseX + surface.x);
            if (hz < rate / 2) {
                const w = 2 * Math.PI * hz / rate;
                const c = Math.cos(w), s = Math.sin(w);
                const gain = curves.reduce((p, k) => k ? p * power(k, c, s) : p, 1);
                const total = gain < 1e-10 ? "< −100" : (gain > 1.012 ? "+" : "") + fmt(10 * Math.log10(gain));
                return slots + "    ·    " + Math.round(hz) + " Hz    ·    Total " + total + " dB";
            }
        }
        return slots + "    ·    20 Hz – 20 kHz    ·    ±24 dB";
    }
    property var draft: null
    property string gesture: ""
    property string origin: ""
    property int priorSelection: 0
    property bool listening: false
    EffectPrograms { id: formatting }

    function hasGain(b) {
        return !!b && ["Bell", "LowShelf", "HighShelf"].includes(b.shape);
    }
    function clamp(v, min, max) {
        return Math.max(min, Math.min(max, v));
    }
    function fmt(v, digits = 1) {
        return String(Number(v.toFixed(digits))).replace(".", ",");
    }
    function summary(b, slot) {
        if (!b)
            return "Ajouter la bande " + (slot + 1);
        const gain = hasGain(b) ? "   " + (b.gain_db > 0 ? "+" : "") + fmt(b.gain_db) + " dB" : "";
        return (slot + 1) + "   " + fmt(b.frequency_hz) + " Hz" + gain + "   Q " + fmt(b.q, 3)
            + (b.enabled ? "" : "   OFF");
    }
    function nextProgram(slots) {
        const first = slots[0];
        if (program.kind === "ParametricEq" && first?.enabled && first.shape === "Bell" && !slots.slice(1).some(b => !!b))
            return {kind: "ParametricEq", frequency_hz: first.frequency_hz, gain_db: first.gain_db, q: first.q};
        return {kind: "MultiEq", bands: slots};
    }
    function begin(mode, index) {
        if (!usable || editing || index < 0 || index >= 7)
            return false;
        priorSelection = selected;
        selected = index;
        origin = stamp;
        gesture = mode;
        return true;
    }
    function replace(point) {
        if (!editing || origin !== stamp || !usable || formatting.sameValue(point, band))
            return;
        const copy = source.slice();
        copy[selected] = point;
        draft = copy;
        if (point?.enabled && gesture !== "action") {
            listening = true;
            previewBand(selected, point);
        }
    }
    function adjust(patch) {
        if (band)
            replace(Object.assign({}, band, patch));
    }
    function cancel(discard = true) {
        debounce.stop();
        if (discard && editing && !source[selected] && source[priorSelection])
            selected = priorSelection;
        gesture = "";
        draft = null;
        if (listening) {
            listening = false;
            cancelPreview();
        }
    }
    function finish() {
        if (!usable || !draft || origin !== stamp || formatting.sameValue(draft, source)) {
            cancel();
            return;
        }
        const next = nextProgram(draft);
        listening = false;
        cancel(false);
        commit(next);
    }
    function setBand(index) {
        if (gesture === "wheel")
            finish();
        if (!editing && source[index]) {
            selected = index;
            surface.forceActiveFocus(Qt.OtherFocusReason);
        }
    }
    function edit(patch) {
        if (band && begin("action", selected)) {
            if (patch)
                adjust(patch);
            else
                replace(null);
            finish();
        }
    }
    function add(index) {
        if (source[index] || !begin("add", index))
            return;
        const centers = [1000, 100, 300, 3000, 9000, 40, 15000];
        const free = f => !source.some(b => b && Math.abs(Math.log(b.frequency_hz / f)) < 0.2);
        const hz = free(centers[index]) ? centers[index] : centers.find(free) || centers[index];
        replace(formatting.eqBand(hz, 0, 0.707));
        finish();
        surface.forceActiveFocus(Qt.OtherFocusReason);
    }
    function resetBand() {
        edit({gain_db: 0, q: 0.707, shape: "Bell", enabled: true});
    }
    onStampChanged: {
        cancel();
        if (menu?.visible)
            menu.close();
        if (shape?.popup?.visible)
            shape.popup.close();
        if (!source[selected])
            selected = Math.max(0, source.findIndex(b => !!b));
    }
    onUsableChanged: if (!usable) cancel()
    onRateChanged: cancel()
    Timer {
        id: debounce
        interval: 240
        onTriggered: if (root.gesture === "wheel") root.finish()
    }

    // Same RBJ coefficients as the DSP, grouped to evaluate |H|² with a
    // single sine / cosine pair per frequency. Shelves use Q directly.
    function coefficients(b) {
        const w = 2 * Math.PI * Math.min(b.frequency_hz, 0.45 * rate) / rate;
        const c = Math.cos(w), alpha = Math.sin(w) / (2 * b.q);
        const a = Math.pow(10, b.gain_db / 40);
        if (b.shape === "Bell")
            return [2, -2*c, 2*alpha*a, 2, -2*c, 2*alpha/a];
        if (b.shape === "LowPass")
            return [1-c, 1-c, 0, 2, -2*c, 2*alpha];
        if (b.shape === "HighPass")
            return [1+c, -1-c, 0, 2, -2*c, 2*alpha];
        if (b.shape === "Notch")
            return [2, -2*c, 0, 2, -2*c, 2*alpha];
        const u = a + 1, v = (b.shape === "LowShelf" ? 1 : -1) * (a - 1);
        const beta = 2 * Math.sqrt(a) * alpha;
        return [a*(u-v*c), a*(v-u*c), a*beta, u+v*c, -(v+u*c), beta];
    }
    function power(k, c, s) {
        const n = k[0]*c+k[1], m = k[2]*s, d = k[3]*c+k[4], e = k[5]*s;
        return (n*n + m*m) / (d*d + e*e);
    }

    component BandAction: Button {
        id: command
        property string tooltip: text
        property string capture: ""
        readonly property string scope: root.stamp + "/" + root.selected
        signal invoke()
        implicitHeight: 30
        horizontalPadding: root.narrow ? 5 : 10
        font.pixelSize: 12
        Accessible.name: tooltip
        QQC.ToolTip.text: tooltip
        QQC.ToolTip.visible: hovered || visualFocus
        onPressed: capture = scope
        onCanceled: capture = ""
        onClicked: {
            if (capture === scope && root.usable)
                invoke();
            capture = "";
        }
    }

    RowLayout {
        id: header
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        height: 30
        spacing: root.narrow ? 4 : 6
        Repeater {
            model: 7
            delegate: BandAction {
                required property int index
                readonly property var point: root.bands[index]
                readonly property color tint: root.colors[index]
                objectName: "eqSlot_" + index
                implicitWidth: root.narrow ? 27 : 32
                enabled: root.usable
                text: String(index + 1)
                tooltip: (point ? "Bande " : "") + root.summary(point, index)
                font.weight: Font.Bold
                accent: !!point && root.selected === index
                palette.highlight: tint
                palette.highlightedText: root.tokens.background
                palette.button: point?.enabled ? Qt.tint(root.tokens.well, Qt.alpha(tint, 0.18)) : root.tokens.well
                palette.buttonText: point?.enabled ? tint : root.tokens.muted
                font.strikeout: !!point && !point.enabled
                Accessible.selected: accent
                onInvoke: point ? root.setBand(index) : root.add(index)
            }
        }
        BandAction {
            objectName: "eqAdd"
            enabled: root.usable && root.vacancy >= 0
            text: root.narrow ? "+ Point" : "+ Ajouter un point"
            tooltip: "Ajouter un point · Cliquez aussi directement dans la courbe"
            palette.buttonText: root.accent
            onInvoke: root.add(root.vacancy)
        }
        Text {
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            font.pixelSize: 12
            color: root.automated && !root.firstGain ? root.tokens.amber : root.tokens.muted
            text: root.guidance
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            visible: !root.narrow
        }
        Text {
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            visible: root.narrow
            text: root.automated ? (root.firstGain ? "Auto · 1" : "Auto · inactif") : root.width < 478 ? "" : "Molette · Q"
            color: root.automated && !root.firstGain ? root.tokens.amber : root.tokens.muted
            font.pixelSize: 11
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
            QQC.ToolTip.visible: checkHint.hovered
            QQC.ToolTip.text: root.guidance
            HoverHandler { id: checkHint }
        }
        BandAction {
            objectName: "eqActive"
            enabled: root.usable && !!root.band
            text: root.band?.enabled ? "ON" : "OFF"
            highlighted: !!root.band?.enabled
            palette.buttonText: root.band?.enabled ? root.accent : root.tokens.amber
            tooltip: (root.band?.enabled ? "Désactiver" : "Activer") + " la bande " + (root.selected + 1)
            Accessible.checkable: true
            Accessible.checked: highlighted
            onInvoke: root.edit({enabled: !root.band.enabled})
        }
        BandAction {
            objectName: "eqRemove"
            enabled: root.usable && !!root.band
            text: root.narrow ? "− Point" : "Retirer le point"
            palette.button: Qt.tint(root.tokens.well, Qt.alpha(root.tokens.danger, 0.16))
            palette.buttonText: root.tokens.danger
            tooltip: "Retirer la bande " + (root.selected + 1) + " · Suppr"
            onInvoke: root.edit(null)
        }
    }

    Rectangle {
        id: chart
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: header.bottom
        anchors.bottom: fields.top
        anchors.topMargin: root.narrow ? 5 : 8
        anchors.bottomMargin: anchors.topMargin
        color: root.tokens.well
        radius: root.tokens.radius
        border.color: surface.activeFocus ? root.accent : root.tokens.grid

        Item {
            id: plot
            objectName: "eqPlot"
            x: 41
            y: 16
            width: Math.max(1, chart.width - x - 24)
            height: Math.max(1, chart.height - y - 32)
            readonly property var ticks: width < 600
                ? [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000]
                : [20, 30, 50, 70, 100, 150, 200, 300, 500, 700, 1000, 1500, 2000, 3000, 5000, 7000, 10000, 15000, 20000]
            readonly property var dbTicks: height < 165 ? [-24,-12,0,12,24] : [-24,-18,-12,-6,0,6,12,18,24]
            function hzX(hz) { return width * Math.log10(hz / 20) / 3; }
            function dbY(db) { return height * (24 - root.clamp(db, -24, 24)) / 48; }
            function xHz(x) { return 20 * Math.pow(1000, root.clamp(x / width, 0, 1)); }
            function yDb(y) { return 24 - 48 * root.clamp(y / height, 0, 1); }
            function handleY(b) { return dbY(root.hasGain(b) ? b.gain_db : 0); }
            function hit(x, y) {
                let found = -1, distance = 15 * 15;
                for (let i = 0; i < root.bands.length; ++i) {
                    const b = root.bands[i];
                    if (!b)
                        continue;
                    const dx = hzX(b.frequency_hz) - x, dy = handleY(b) - y;
                    const d = dx*dx + dy*dy;
                    if (d < distance || (d === distance && i === root.selected)) {
                        distance = d;
                        found = i;
                    }
                }
                return found;
            }

            Repeater {
                model: plot.ticks
                delegate: Text {
                    required property real modelData
                    x: Math.round(plot.hzX(modelData) - width * 0.5)
                    y: plot.height + 14
                    text: modelData >= 1000 ? root.fmt(modelData / 1000) + "k" : modelData
                    font.pixelSize: 11
                    color: root.tokens.muted
                    Accessible.ignored: true
                }
            }
            Repeater {
                model: plot.dbTicks
                delegate: Text {
                    required property real modelData
                    x: -18 - width
                    y: Math.round(plot.dbY(modelData) - height * 0.5)
                    text: (modelData > 0 ? "+" : "") + modelData
                    font.pixelSize: 11
                    color: modelData ? root.tokens.muted : root.tokens.text
                    Accessible.ignored: true
                }
            }

            // The input bins are equally spaced on this logarithmic axis.
            // Audio frames repaint only this layer, never the filter response.
            Canvas {
                id: spectrumLayer
                objectName: "eqSpectrum"
                anchors.fill: parent
                readonly property color tint: "#89b9f5"
                readonly property real rate: root.rate
                readonly property var frame: root.spectrum
                property var bins: null
                visible: !!bins
                onFrameChanged: {
                    if (frame?.length !== 100) {
                        bins = null;
                        return;
                    }
                    // Follow transients immediately and soften the decay over a few frames.
                    const next = new Array(frame.length);
                    for (let i = 0; i < frame.length; ++i) {
                        const db = Number.isFinite(frame[i]) ? root.clamp(frame[i], -90, 0) : -90;
                        next[i] = bins && bins[i] > db ? 0.4 * bins[i] + 0.6 * db : db;
                    }
                    bins = next;
                    if (visible)
                        requestPaint();
                }
                onVisibleChanged: if (visible) requestPaint()
                onWidthChanged: if (visible) requestPaint()
                onHeightChanged: if (visible) requestPaint()
                onRateChanged: if (visible) requestPaint()
                onPaint: {
                    const c = getContext("2d");
                    c.clearRect(0, 0, width, height);
                    if (!visible || !bins)
                        return;
                    const end = Math.min(width, plot.hzX(rate / 2));
                    const step = width / bins.length;
                    const count = Math.floor(end / step + 0.5);
                    let previous = height;
                    c.beginPath();
                    for (let i = 0; i < count; ++i) {
                        const x = step * (i + 0.5);
                        const y = -bins[i] * height / 90;
                        if (!i) {
                            c.moveTo(0, y);
                            c.lineTo(x, y);
                        } else {
                            // Flat tangents preserve peaks without overshooting a bin.
                            const mid = i * step;
                            c.bezierCurveTo(mid, previous, mid, y, x, y);
                        }
                        previous = y;
                    }
                    c.lineTo(end, previous);
                    c.lineWidth = 1.15;
                    c.strokeStyle = Qt.alpha(tint, 0.64);
                    c.stroke();
                    c.lineTo(end, height);
                    c.lineTo(0, height);
                    c.closePath();
                    const fill = c.createLinearGradient(0, 0, 0, height);
                    fill.addColorStop(0, Qt.alpha(tint, 0.34));
                    fill.addColorStop(1, Qt.alpha(tint, 0.08));
                    c.fillStyle = fill;
                    c.fill();
                }
                Text {
                    x: {
                        // Keep the caption clear of handles reaching +24 dB.
                        let right = plot.width;
                        const high = root.bands.filter(b => b && plot.handleY(b) < 14);
                        high.sort((a, b) => b.frequency_hz - a.frequency_hz);
                        for (const b of high) {
                            const center = plot.hzX(b.frequency_hz);
                            if (center + 17 <= right - width)
                                break;
                            right = Math.floor(center - 17);
                        }
                        return right - width;
                    }
                    visible: x >= 0
                    y: -15
                    text: "Entrée    −90 à 0 dBFS"
                    font.pixelSize: 11
                    color: spectrumLayer.tint
                }
            }
            Canvas {
                id: response
                anchors.fill: parent
                readonly property var active: root.curves
                readonly property int selection: root.selected
                readonly property real rate: root.rate
                readonly property color ink: root.bypassed ? root.tokens.muted : root.accent
                onActiveChanged: requestPaint()
                onSelectionChanged: requestPaint()
                onRateChanged: requestPaint()
                onInkChanged: requestPaint()
                onWidthChanged: requestPaint()
                onHeightChanged: requestPaint()
                onPaint: {
                    const c = getContext("2d");
                    c.clearRect(0, 0, width, height);
                    c.lineWidth = 1;
                    c.strokeStyle = root.tokens.grid;
                    c.beginPath();
                    for (const f of plot.ticks) {
                        const x = Math.floor(plot.hzX(f)) + 0.5;
                        c.moveTo(x, 0);
                        c.lineTo(x, height);
                    }
                    for (const db of plot.dbTicks) {
                        const y = Math.floor(plot.dbY(db)) + 0.5;
                        c.moveTo(0, y);
                        c.lineTo(width, y);
                    }
                    c.stroke();
                    const zero = plot.dbY(0);
                    c.fillStyle = root.tokens.border;
                    c.fillRect(0, Math.floor(zero), width, 1);
                    const end = Math.min(width, plot.hzX(rate * 0.5));
                    const count = Math.ceil(end);
                    const curve = new Array(count + 1), isolated = new Array(count + 1);
                    for (let i = 0; i <= count; ++i) {
                        const w = 2 * Math.PI * plot.xHz(i) / rate;
                        const cos = Math.cos(w), sin = Math.sin(w);
                        let total = 1;
                        for (let n = 0; n < active.length; ++n) {
                            if (!active[n])
                                continue;
                            const p = root.power(active[n], cos, sin);
                            total *= p;
                            if (n === selection)
                                isolated[i] = plot.dbY(10 * Math.log10(p));
                        }
                        curve[i] = plot.dbY(10 * Math.log10(total));
                    }
                    if (active[selection]) {
                        c.strokeStyle = root.ink;
                        c.lineWidth = 1.4;
                        c.beginPath();
                        c.moveTo(0, isolated[0]);
                        for (let i = 1; i <= count; ++i)
                            c.lineTo(i, isolated[i]);
                        c.stroke();
                        c.lineTo(count, zero);
                        c.lineTo(0, zero);
                        c.closePath();
                        c.fillStyle = Qt.alpha(root.ink, 0.14);
                        c.fill();
                    }
                    c.beginPath();
                    c.moveTo(0, curve[0]);
                    for (let i = 1; i <= count; ++i)
                        c.lineTo(i, curve[i]);
                    c.strokeStyle = ink;
                    c.lineWidth = 2.4;
                    c.stroke();
                    if (end < width) {
                        c.fillStyle = Qt.alpha(root.tokens.background, 0.78);
                        c.fillRect(end, 0, width-end, height);
                    }
                }
            }
            Rectangle {
                visible: !!root.band
                x: root.band ? Math.round(plot.hzX(root.band.frequency_hz)) : 0
                height: plot.height
                width: 1
                color: Qt.alpha(root.ink, 0.46)
            }
            Repeater {
                model: 7
                delegate: Rectangle {
                    id: node
                    required property int index
                    readonly property var point: root.bands[index]
                    readonly property bool current: root.selected === index
                    readonly property bool hot: surface.hoverIndex === index
                    readonly property color tint: root.colors[index]
                    objectName: "eqNode_" + index
                    visible: !!point
                    width: current ? 24 : 21
                    height: width
                    radius: width / 2
                    z: current ? 2 : 1
                    x: point ? plot.hzX(point.frequency_hz) - radius : 0
                    y: point ? plot.handleY(point) - radius : 0
                    color: point?.enabled ? tint : root.tokens.well
                    border.color: point?.enabled ? root.tokens.background : tint
                    border.width: 2
                    Rectangle {
                        visible: node.current || node.hot
                        anchors.fill: parent
                        anchors.margins: -2
                        color: "transparent"
                        radius: width / 2
                        border.color: node.current ? node.tint : root.tokens.text
                        border.width: 1.5
                    }
                    Text {
                        anchors.centerIn: parent
                        text: node.index + 1
                        font.pixelSize: 12
                        font.bold: true
                        color: node.point?.enabled ? root.tokens.background : node.tint
                        font.strikeout: !!node.point && !node.point.enabled
                        Accessible.ignored: true
                    }
                }
            }
            MouseArea {
                id: surface
                anchors.fill: parent
                anchors.margins: -14
                z: 3
                objectName: "eqSurface"
                enabled: root.usable
                activeFocusOnTab: true
                hoverEnabled: true
                acceptedButtons: Qt.LeftButton | Qt.RightButton
                preventStealing: true
                property real lastX
                property real lastY
                property real dragX
                property real dragY
                property int heldKey: 0
                readonly property int hoverIndex: containsMouse ? plot.hit(mouseX+x, mouseY+y) : -1
                cursorShape: root.gesture === "drag" ? Qt.ClosedHandCursor : hoverIndex >= 0 ? Qt.OpenHandCursor
                    : root.vacancy >= 0 ? Qt.CrossCursor : Qt.ArrowCursor
                Accessible.role: Accessible.Graphic
                Accessible.name: "Réponse de l’égaliseur. " + (root.band ? root.summary(root.band, root.selected) : "Courbe plate")
                Accessible.description: "Clic pour ajouter une bande. Flèches pour régler fréquence et gain. Page suivante ou précédente pour Q. Suppr pour retirer."
                function move(px, py, fine) {
                    const speed = fine ? 0.1 : 1;
                    const dx = (px - lastX) * speed, dy = (py - lastY) * speed;
                    if (!dx && !dy)
                        return;
                    dragX = root.clamp(dragX + dx, 0, plot.width);
                    dragY = root.clamp(dragY + dy, 0, plot.height);
                    lastX = px;
                    lastY = py;
                    const patch = {};
                    const precision = fine ? 100 : 10;
                    if (dx)
                        patch.frequency_hz = Math.round(plot.xHz(dragX) * precision) / precision;
                    if (dy && root.hasGain(root.band)) {
                        const gain = plot.yDb(dragY);
                        patch.gain_db = !fine && Math.abs(gain) < 0.3 ? 0 : Math.round(gain * precision) / precision;
                    }
                    root.adjust(patch);
                }
                onPressed: mouse => {
                    forceActiveFocus(Qt.MouseFocusReason);
                    if (root.gesture === "wheel")
                        root.finish();
                    const px = mouse.x+x, py = mouse.y+y;
                    const hit = plot.hit(px, py);
                    if (mouse.button === Qt.RightButton) {
                        if (hit >= 0) {
                            root.setBand(hit);
                            menu.openBand();
                        }
                        return;
                    }
                    if (hit < 0 && !plot.contains(Qt.point(px, py)))
                        return;
                    if (hit < 0 && root.vacancy < 0) {
                        root.hint("Sept bandes utilisées. Retirez un point pour en ajouter un autre.");
                        return;
                    }
                    if (!root.begin("drag", hit < 0 ? root.vacancy : hit))
                        return;
                    lastX = px;
                    lastY = py;
                    if (hit < 0) {
                        dragX = px;
                        dragY = py;
                        const db = Math.abs(plot.yDb(py)) < 0.3 ? 0 : Math.round(plot.yDb(py) * 10) / 10;
                        root.replace(formatting.eqBand(Math.round(plot.xHz(px) * 10) / 10, db, 0.707));
                    } else {
                        dragX = plot.hzX(root.band.frequency_hz);
                        dragY = plot.handleY(root.band);
                    }
                }
                onPositionChanged: mouse => {
                    if (pressed && root.gesture === "drag")
                        move(mouse.x+x, mouse.y+y, mouse.modifiers & Qt.ShiftModifier);
                }
                onReleased: mouse => {
                    if (root.gesture !== "drag")
                        return;
                    if (lastX !== mouse.x+x || lastY !== mouse.y+y)
                        move(mouse.x+x, mouse.y+y, mouse.modifiers & Qt.ShiftModifier);
                    root.finish();
                }
                onCanceled: if (root.gesture === "drag") root.cancel()
                onWheel: wheel => {
                    const turns = wheel.angleDelta.y ? wheel.angleDelta.y / 120 : wheel.pixelDelta.y / 40;
                    const hit = plot.hit(wheel.x+x, wheel.y+y);
                    const index = hit < 0 ? root.selected : hit;
                    if (!turns || !root.bands[index] || (wheel.modifiers & (Qt.AltModifier | Qt.ControlModifier))) {
                        wheel.accepted = false;
                        return;
                    }
                    forceActiveFocus(Qt.MouseFocusReason);
                    if (root.gesture === "drag") {
                        changeQ(turns, wheel.modifiers & Qt.ShiftModifier);
                        return;
                    }
                    if (root.gesture === "wheel" && root.selected !== index)
                        root.finish();
                    if (root.gesture === "wheel" || root.begin("wheel", index)) {
                        changeQ(turns, wheel.modifiers & Qt.ShiftModifier);
                        debounce.restart();
                    }
                }
                function changeQ(turns, fine) {
                    const q = root.band.q * Math.pow(2, turns / (fine ? 60 : 6));
                    root.adjust({q: root.clamp(Math.round(q * 1000) / 1000, 0.1, 18)});
                }
                onActiveFocusChanged: if (!activeFocus) {
                    if (root.gesture === "wheel" || root.gesture === "key")
                        root.finish();
                    else if (root.gesture === "drag")
                        root.cancel();
                }
                function handles(event) {
                    if (event.key === Qt.Key_Escape || event.matches(StandardKey.Undo))
                        return root.editing;
                    if (event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))
                        return false;
                    return (event.key >= Qt.Key_1 && event.key <= Qt.Key_7)
                        || [Qt.Key_Plus, Qt.Key_Insert, Qt.Key_Delete, Qt.Key_Backspace, Qt.Key_Menu, Qt.Key_Home,
                            Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down, Qt.Key_PageUp, Qt.Key_PageDown].includes(event.key);
                }
                Keys.onShortcutOverride: event => { if (handles(event)) event.accepted = true; }
                Keys.onPressed: event => {
                    if (!handles(event))
                        return;
                    event.accepted = true;
                    if (event.key === Qt.Key_Escape || event.matches(StandardKey.Undo)) {
                        root.cancel();
                        return;
                    }
                    if (root.gesture === "wheel")
                        root.finish();
                    if (event.key >= Qt.Key_1 && event.key <= Qt.Key_7) {
                        const i = event.key - Qt.Key_1;
                        if (!event.isAutoRepeat)
                            root.bands[i] ? root.setBand(i) : root.add(i);
                        return;
                    }
                    if (event.key === Qt.Key_Plus || event.key === Qt.Key_Insert) {
                        if (!event.isAutoRepeat)
                            root.add(root.vacancy);
                        return;
                    }
                    if (!root.band)
                        return;
                    if (event.key === Qt.Key_Delete || event.key === Qt.Key_Backspace) {
                        if (!event.isAutoRepeat)
                            root.edit(null);
                        return;
                    }
                    if (event.key === Qt.Key_Home) {
                        if (!event.isAutoRepeat)
                            root.resetBand();
                        return;
                    }
                    if (event.key === Qt.Key_Menu) {
                        menu.openBand();
                        return;
                    }
                    if (root.gesture !== "key" && !root.begin("key", root.selected))
                        return;
                    heldKey = event.key;
                    const fine = event.modifiers & Qt.ShiftModifier;
                    const step = [Qt.Key_Right, Qt.Key_PageUp, Qt.Key_Up].includes(event.key) ? 1 : -1;
                    if (event.key === Qt.Key_PageUp || event.key === Qt.Key_PageDown)
                        changeQ(step, fine);
                    else if (event.key === Qt.Key_Left || event.key === Qt.Key_Right)
                        root.adjust({frequency_hz: root.clamp(root.band.frequency_hz * Math.pow(2, step / (fine ? 120 : 12)), 20, 20000)});
                    else if (root.hasGain(root.band))
                        root.adjust({gain_db: root.clamp(root.band.gain_db + step * (fine ? 0.1 : 0.5), -24, 24)});
                }
                Keys.onReleased: event => {
                    if (root.gesture === "key" && event.key === heldKey) {
                        event.accepted = true;
                        if (!event.isAutoRepeat)
                            root.finish();
                    }
                }
            }
            Rectangle {
                id: bubble
                z: 4
                readonly property int index: root.editing ? root.selected : surface.hoverIndex
                readonly property var point: root.bands[index]
                visible: !!point && (root.gesture === "drag" || root.gesture === "wheel" || root.gesture === "key" || (!root.editing && surface.hoverIndex >= 0))
                x: point ? root.clamp(plot.hzX(point.frequency_hz) - width / 2, 0, Math.max(0, plot.width-width)) : 0
                y: {
                    if (!point)
                        return 0;
                    const py = plot.handleY(point);
                    const below = py < height+20 || (py >= plot.height/2 && py+height+20 < plot.height);
                    return py + (below ? 19 : -height-19);
                }
                width: detail.implicitWidth + 18
                height: 24
                radius: 4
                color: root.tokens.background
                border.color: root.colors[index] || root.tokens.border
                Text {
                    id: detail
                    anchors.centerIn: parent
                    text: bubble.point ? root.summary(bubble.point, bubble.index) : ""
                    color: root.tokens.text
                    font.pixelSize: 12
                    font.weight: Font.DemiBold
                    Accessible.ignored: true
                }
            }
        }
    }


    StudioMenu {
        id: menu
        objectName: "eqContext"
        parent: plot
        implicitWidth: 236
        property string captured: ""
        readonly property bool valid: root.usable && captured === root.stamp + "/" + root.selected
        function openBand() {
            if (!root.band || root.editing)
                return;
            captured = root.stamp + "/" + root.selected;
            popup(plot.hzX(root.band.frequency_hz), plot.handleY(root.band));
        }
        MenuHeading {
            text: "Bande " + (root.selected + 1)
            tint: root.ink
            detail: root.band ? root.summary(root.band, root.selected) : ""
        }
        MenuAction {
            text: root.band?.enabled ? "Désactiver la bande" : "Activer la bande"
            enabled: menu.valid && !!root.band
            onTriggered: if (enabled) root.edit({enabled: !root.band.enabled})
        }
        MenuAction {
            text: "Réinitialiser la bande"
            keyHint: "Début"
            onTriggered: if (menu.valid) root.resetBand()
        }
        MenuDivider {}
        Instantiator {
            model: root.labels
            delegate: MenuAction {
                required property int index
                required property string modelData
                text: modelData
                checked: root.band?.shape === root.shapes[index]
                onTriggered: if (menu.valid) root.edit({shape: root.shapes[index]})
            }
            onObjectAdded: (index, object) => menu.insertItem(4 + index, object)
            onObjectRemoved: (index, object) => menu.removeItem(object)
        }
        MenuDivider {}
        MenuAction {
            text: "Retirer cette bande"
            keyHint: "Suppr"
            danger: true
            onTriggered: if (menu.valid) root.edit(null)
        }
    }

    component ValueInput: TextField {
        id: field
        required property string parameter
        required property string label
        required property string unit
        required property real minValue
        required property real maxValue
        required property real resetValue
        readonly property bool accepts: !!root.band && (parameter !== "gain_db" || root.hasGain(root.band))
        readonly property string range: label + " · " + root.fmt(minValue) + " à " + root.fmt(maxValue) + " " + unit
        readonly property string stamp: root.stamp + "/" + root.selected
        readonly property string valueText: accepts ? formatting.formatValue(root.band[parameter], 1, parameter === "q" ? 3 : 1) : "—"
        property bool invalid: false
        property string captured: ""
        property bool dirty: false
        enabled: root.usable && accepts
        Layout.fillWidth: true
        Layout.minimumWidth: 66
        Layout.preferredWidth: parameter === "frequency_hz" ? 118 : parameter === "q" ? 78 : 95
        padding: 5
        rightPadding: suffix.width + 13
        horizontalAlignment: TextInput.AlignHCenter
        font.pixelSize: 12
        font.weight: Font.DemiBold
        activeFocusOnTab: true
        color: invalid ? root.tokens.danger : activeFocus ? root.tokens.text : root.ink
        Accessible.name: label + " de la bande " + (root.selected + 1)
        Accessible.description: range + ". Début pour réinitialiser."
        QQC.ToolTip.visible: invalid || (hovered && !activeFocus)
        QQC.ToolTip.text: range + " · Début pour réinitialiser"
        Text {
            id: suffix
            anchors.right: parent.right
            anchors.rightMargin: 7
            anchors.verticalCenter: parent.verticalCenter
            color: root.tokens.muted
            font.pixelSize: 11
            text: field.unit
            Accessible.ignored: true
        }
        function restore() {
            dirty = false;
            invalid = false;
            text = valueText;
        }
        function updateDraft() {
            if (!activeFocus || captured !== stamp)
                return;
            if (!dirty && !root.begin("entry", root.selected))
                return;
            dirty = true;
            const value = formatting.parseValue(text, unit, 1);
            invalid = !Number.isFinite(value) || value < minValue || value > maxValue;
            if (!invalid && root.gesture === "entry") {
                const patch = {};
                patch[parameter] = value;
                root.adjust(patch);
            }
        }
        onStampChanged: {
            restore();
            if (activeFocus)
                captured = stamp;
        }
        onValueTextChanged: if (!dirty) text = valueText
        Component.onCompleted: restore()
        onTextEdited: updateDraft()
        onActiveFocusChanged: {
            if (activeFocus) {
                captured = stamp;
                Qt.callLater(selectAll);
            } else {
                if (dirty && root.gesture === "entry") {
                    if (invalid || captured !== stamp)
                        root.cancel();
                    else
                        root.finish();
                }
                restore();
            }
        }
        onAccepted: {
            updateDraft();
            if (invalid)
                selectAll();
            else
                surface.forceActiveFocus(Qt.OtherFocusReason);
        }
        Keys.onShortcutOverride: event => {
            if (event.key === Qt.Key_Escape || event.key === Qt.Key_Home)
                event.accepted = true;
        }
        Keys.onEscapePressed: {
            root.cancel();
            restore();
            surface.forceActiveFocus(Qt.OtherFocusReason);
        }
        Keys.onPressed: event => {
            if (event.key === Qt.Key_Home && !(event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier))) {
                event.accepted = true;
                root.cancel();
                restore();
                const patch = {};
                patch[parameter] = resetValue;
                root.edit(patch);
                surface.forceActiveFocus(Qt.OtherFocusReason);
            }
        }
    }

    RowLayout {
        id: fields
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: 30
        spacing: root.narrow ? 5 : 10
        Text {
            visible: !root.narrow
            color: root.bypassed ? root.tokens.muted : root.accent
            text: root.bypassed ? "Bypass" : "━ Total"
            font.pixelSize: 12
            font.weight: Font.DemiBold
        }
        Text {
            visible: !root.narrow
            color: root.ink
            text: root.band ? "Bande " + (root.selected + 1) : "EQ plat"
            font.weight: Font.DemiBold
            font.pixelSize: 13
        }
        ComboBox {
            id: shape
            objectName: "eqShape"
            property string captured: ""
            Layout.preferredWidth: root.narrow ? 120 : 150
            enabled: root.usable && !!root.band
            model: root.labels
            font.pixelSize: 12
            currentIndex: root.band ? root.shapes.indexOf(root.band.shape) : -1
            displayText: currentIndex < 0 ? "EQ plat" : currentText
            Accessible.name: "Forme de la bande " + (root.selected + 1)
            onPressedChanged: if (pressed) captured = root.stamp
            onActiveFocusChanged: if (!activeFocus && !popup.visible) captured = ""
            onActivated: index => {
                if (enabled && (!captured || captured === root.stamp))
                    root.edit({shape: root.shapes[index]});
                captured = "";
            }
        }
        Text {
            visible: !root.narrow
            color: root.tokens.muted
            font.pixelSize: 12
            text: "Fréquence"
        }
        ValueInput {
            objectName: "eqFrequency"
            parameter: "frequency_hz"
            label: "Fréquence"
            unit: "Hz"
            minValue: 20
            maxValue: 20000
            resetValue: 1000
        }
        Text {
            visible: !root.narrow
            color: root.tokens.muted
            font.pixelSize: 12
            text: "Gain"
        }
        ValueInput {
            objectName: "eqGain"
            parameter: "gain_db"
            label: "Gain"
            unit: "dB"
            minValue: -24
            maxValue: 24
            resetValue: 0
        }
        ValueInput {
            objectName: "eqQ"
            parameter: "q"
            label: "Facteur de qualité"
            unit: "Q"
            minValue: 0.1
            maxValue: 18
            resetValue: 0.707
        }
    }

}
