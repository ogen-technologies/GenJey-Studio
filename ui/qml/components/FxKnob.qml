pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC

// The session owns value. A gesture only changes the draft and submits one
// number in the effect's native units, even if the display uses percentages.
FocusScope {
    id: root
    required property var tokens
    required property var valueTools
    property color accent: tokens.accent
    property string label: ""
    property string hint: ""
    property string unit: ""
    property real value: 0
    property real from: 0
    property real to: 1
    property real stepSize: 0.01
    property real defaultValue: from
    property int decimals: 2
    property bool logarithmic: false
    property bool bipolar: false
    property real scaleFactor: 1
    signal preview(real next)
    signal committed(real next)
    signal cancelled()
    readonly property bool editing: gesture !== ""
    implicitWidth: 104
    implicitHeight: 132
    opacity: enabled ? 1 : 0.46

    property string gesture: ""
    property real original: 0
    property real draft: 0
    property real travel: 0
    readonly property real shown: editing ? draft : value
    readonly property bool logScale: logarithmic && from > 0 && to > from
    readonly property real step: stepSize > 0 ? stepSize : (to - from) / 100
    readonly property string suffix: unit ? " " + unit : ""
    readonly property string readout: format(shown) + suffix
    readonly property string rangeHint: "De " + format(from) + " à " + format(to) + suffix
    readonly property bool usable: enabled && visible && to > from && scaleFactor > 0 && Number.isFinite(value)

    function format(v) {
        return valueTools.formatValue(v, scaleFactor, decimals);
    }
    function position(v) {
        if (to <= from || v <= from)
            return 0;
        if (v >= to)
            return 1;
        return logScale ? Math.log(v / from) / Math.log(to / from) : (v - from) / (to - from);
    }
    function snapped(v) {
        if (v >= to || v <= from)
            return Math.max(from, Math.min(to, v));
        return Math.min(to, from + Math.round((v - from) / step) * step);
    }
    function begin(kind) {
        if (!usable)
            return false;
        if (gesture === kind)
            return true;
        if (editing)
            return false;
        original = value;
        draft = value;
        travel = position(value);
        gesture = kind;
        return true;
    }
    function adjust(v) {
        if (!editing || !Number.isFinite(v))
            return;
        const next = snapped(v);
        if (draft !== next) {
            draft = next;
            preview(next);
        }
    }
    function advance(increment) {
        // Keep sub-step movements so that high-resolution wheels and fine
        // movements do not stall at a rounding boundary.
        travel = Math.min(1, Math.max(0, travel + increment));
        adjust(logScale ? from * Math.pow(to / from, travel) : from + travel * (to - from));
    }
    function cancel() {
        if (!editing)
            return;
        wheelTimer.stop();
        gesture = "";
        if (entry.focus)
            dial.focus = true;
        cancelled();
    }
    function finish() {
        if (!editing)
            return;
        wheelTimer.stop();
        // Program values come back through the model as single-precision floats.
        // Qt may deliver focus loss before recomputing usable on disable.
        if (!enabled || !visible || !usable || original !== value || Math.fround(draft) === Math.fround(original)) {
            cancel();
            return;
        }
        const next = draft;
        gesture = "";
        committed(next);
    }
    function discrete(v) {
        if (gesture === "wheel")
            finish();
        if (begin("single")) {
            if (v === defaultValue) {
                draft = Math.max(from, Math.min(to, defaultValue));
                preview(draft);
            } else {
                adjust(v);
            }
            finish();
        }
    }
    onValueChanged: if (editing && original !== value) cancel()
    onUsableChanged: if (!usable) cancel()
    onFromChanged: cancel()
    onToChanged: cancel()
    onLabelChanged: cancel()
    onScaleFactorChanged: cancel()

    Timer {
        id: wheelTimer
        interval: 240
        onTriggered: if (root.gesture === "wheel") root.finish()
    }

    Text {
        anchors.top: parent.top
        width: parent.width
        height: 19
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
        textFormat: Text.PlainText
        text: root.label
        color: root.tokens.text
        font.pixelSize: 12
        font.weight: Font.DemiBold
        Accessible.ignored: true
    }

    Canvas {
        id: face
        anchors.horizontalCenter: parent.horizontalCenter
        y: 19 + (entry.y - 19 - height) / 2
        width: Math.max(0, Math.min(96, root.width, entry.y - 19))
        height: width
        readonly property real turn: root.position(root.shown)
        readonly property real origin: root.bipolar ? root.position(0) : 0
        readonly property color ink: root.accent
        readonly property bool highlighted: dial.activeFocus || dial.containsMouse || root.editing
        onTurnChanged: requestPaint()
        onOriginChanged: requestPaint()
        onInkChanged: requestPaint()
        onHighlightedChanged: requestPaint()
        onPaint: {
            const c = getContext("2d");
            const m = width / 2;
            if (m < 1)
                return;
            const start = -1.25 * Math.PI;
            const sweep = 1.5 * Math.PI;
            const mark = start + sweep * turn;
            const base = start + sweep * origin;
            c.clearRect(0, 0, width, height);
            c.lineCap = "round";
            for (let i = 0; i <= 16; ++i) {
                const angle = start + sweep * i / 16;
                const major = i % 4 === 0;
                c.strokeStyle = major ? root.tokens.muted : root.tokens.border;
                c.lineWidth = major ? 1.5 : 1;
                c.beginPath();
                c.moveTo(m + m * .88 * Math.cos(angle), m + m * .88 * Math.sin(angle));
                const r = m * (major ? .97 : .91);
                c.lineTo(m + r * Math.cos(angle), m + r * Math.sin(angle));
                c.stroke();
            }
            c.lineWidth = 3.5;
            c.strokeStyle = root.tokens.border;
            c.beginPath();
            c.arc(m, m, m * .76, start, start + sweep);
            c.stroke();
            c.strokeStyle = ink;
            c.beginPath();
            c.arc(m, m, m * .76, Math.min(base, mark), Math.max(base, mark));
            c.stroke();
            // The pointer turns, the light on the dial remains fixed.
            c.fillStyle = root.tokens.background;
            c.beginPath();
            c.arc(m, m + 2, m * .65, 0, 2 * Math.PI);
            c.fill();
            const surface = c.createLinearGradient(0, m * .38, 0, m * 1.62);
            surface.addColorStop(0, Qt.lighter(root.tokens.surface, 1.35));
            surface.addColorStop(1, root.tokens.panelRaised);
            c.fillStyle = surface;
            c.strokeStyle = highlighted ? ink : root.tokens.border;
            c.lineWidth = highlighted ? 1.7 : 1.1;
            c.beginPath();
            c.arc(m, m, m * .62, 0, 2 * Math.PI);
            c.fill();
            c.stroke();
            c.strokeStyle = ink;
            c.lineWidth = 3;
            c.beginPath();
            c.moveTo(m + m * .27 * Math.cos(mark), m + m * .27 * Math.sin(mark));
            c.lineTo(m + m * .52 * Math.cos(mark), m + m * .52 * Math.sin(mark));
            c.stroke();
        }
    }

    MouseArea {
        id: dial
        objectName: root.objectName + "_dial"
        width: parent.width
        height: entry.y
        focus: true
        activeFocusOnTab: true
        cursorShape: Qt.SizeVerCursor
        hoverEnabled: true
        preventStealing: true
        property real lastY
        property int pressedKey
        Accessible.role: Accessible.Dial
        Accessible.name: root.label + " " + root.readout
        Accessible.description: (root.hint ? root.hint + " " : "") + root.rangeHint + ". Flèches pour régler. Entrée pour saisir. Début pour réinitialiser."
        Accessible.onIncreaseAction: root.discrete(root.value + root.step)
        Accessible.onDecreaseAction: root.discrete(root.value - root.step)
        QQC.ToolTip.visible: containsMouse && !root.editing
        QQC.ToolTip.delay: 650
        QQC.ToolTip.text: root.label + " · " + root.rangeHint + (root.hint ? "\n" + root.hint : "") + "\nGlisser ou tourner la molette. Maj affine le réglage.\nDouble-clic pour rétablir " + root.format(root.defaultValue) + root.suffix + "."
        onPressed: function (mouse) {
            forceActiveFocus(Qt.MouseFocusReason);
            if (root.gesture === "wheel")
                root.finish();
            mouse.accepted = root.begin("drag");
            lastY = mouse.y;
        }
        onPositionChanged: function (mouse) {
            if (!pressed || root.gesture !== "drag")
                return;
            const delta = lastY - mouse.y;
            lastY = mouse.y;
            if (delta)
                root.advance(delta / (mouse.modifiers & Qt.ShiftModifier ? 1600 : 160));
        }
        onReleased: if (root.gesture === "drag") root.finish()
        onCanceled: if (root.gesture === "drag") root.cancel()
        onDoubleClicked: {
            if (root.gesture === "drag")
                root.cancel();
            root.discrete(root.defaultValue);
        }
        onWheel: function (wheel) {
            const delta = wheel.angleDelta.y ? wheel.angleDelta.y / 120 : wheel.pixelDelta.y / 40;
            if (!delta || (wheel.modifiers & (Qt.ControlModifier | Qt.AltModifier))) {
                wheel.accepted = false;
                return;
            }
            wheel.accepted = true;
            forceActiveFocus(Qt.MouseFocusReason);
            if (root.begin("wheel")) {
                wheelTimer.restart();
                const turn = wheel.modifiers & Qt.ShiftModifier ? .002 : .02;
                const next = root.position(root.draft + Math.sign(delta) * root.step);
                root.advance(delta * Math.max(turn, Math.abs(next - root.position(root.draft))));
            }
        }
        onActiveFocusChanged: {
            if (!activeFocus) {
                if (root.gesture === "wheel" || root.gesture === "key")
                    root.finish();
                else if (root.gesture === "drag")
                    root.cancel();
            }
        }
        function handles(event) {
            if (event.key === Qt.Key_Escape || event.matches(StandardKey.Undo))
                return root.editing;
            return !(event.modifiers & (Qt.AltModifier | Qt.ControlModifier | Qt.MetaModifier))
                && [Qt.Key_Left, Qt.Key_Down, Qt.Key_Right, Qt.Key_Up, Qt.Key_PageUp, Qt.Key_PageDown,
                    Qt.Key_Home, Qt.Key_Return, Qt.Key_Enter].includes(event.key);
        }
        Keys.onShortcutOverride: function (event) {
            if (handles(event))
                event.accepted = true;
        }
        Keys.onPressed: function (event) {
            if (!handles(event))
                return;
            event.accepted = true;
            if (event.key === Qt.Key_Escape || event.matches(StandardKey.Undo)) {
                root.cancel();
                return;
            }
            if (root.gesture === "wheel")
                root.finish();
            if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                if (!root.editing)
                    entry.forceActiveFocus(Qt.TabFocusReason);
                return;
            }
            if (event.key === Qt.Key_Home) {
                if (!event.isAutoRepeat)
                    root.discrete(root.defaultValue);
                return;
            }
            if (event.isAutoRepeat && root.gesture !== "key")
                return;
            if (!root.begin("key"))
                return;
            pressedKey = event.key;
            const up = [Qt.Key_Right, Qt.Key_Up, Qt.Key_PageUp].includes(event.key);
            const page = event.key === Qt.Key_PageUp || event.key === Qt.Key_PageDown;
            root.adjust(root.draft + (up ? 1 : -1) * (page ? 10 : 1) * root.step);
        }
        Keys.onReleased: function (event) {
            if (event.key === pressedKey && root.gesture === "key") {
                event.accepted = true;
                if (!event.isAutoRepeat)
                    root.finish();
            }
        }
    }

    TextField {
        id: entry
        objectName: root.objectName + "_entry"
        width: Math.min(96, parent.width - 4)
        height: 27
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        padding: 3
        horizontalAlignment: TextInput.AlignHCenter
        font.pixelSize: 12
        font.weight: Font.DemiBold
        activeFocusOnTab: false
        property bool invalid: false
        color: invalid ? root.tokens.danger : activeFocus ? root.tokens.text : root.accent
        background: Rectangle {
            radius: root.tokens.radius
            color: root.tokens.well
            border.color: entry.invalid ? root.tokens.danger : entry.activeFocus ? root.accent : entry.hovered ? root.tokens.border : "transparent"
        }
        text: activeFocus ? root.format(root.value) : root.readout
        Accessible.name: "Valeur de " + root.label + root.suffix
        Accessible.description: root.rangeHint
        QQC.ToolTip.visible: invalid && activeFocus
        QQC.ToolTip.text: root.rangeHint
        function updateDraft() {
            const number = root.valueTools.parseValue(text, root.unit, root.scaleFactor);
            invalid = !Number.isFinite(number) || number < root.from || number > root.to;
            if (invalid || root.gesture !== "text")
                return;
            const unchanged = text === root.format(root.original) || Math.fround(number) === Math.fround(root.original);
            const next = unchanged ? root.original : number;
            if (root.draft !== next) {
                root.draft = next;
                root.preview(next);
            }
        }
        onTextEdited: updateDraft()
        onActiveFocusChanged: {
            if (activeFocus) {
                invalid = false;
                if (root.begin("text"))
                    Qt.callLater(selectAll);
            } else if (root.gesture === "text") {
                if (invalid)
                    root.cancel();
                else
                    root.finish();
            }
            if (!activeFocus)
                invalid = false;
        }
        onAccepted: {
            updateDraft();
            if (invalid)
                selectAll();
            else
                dial.forceActiveFocus(Qt.OtherFocusReason);
        }
        Keys.onShortcutOverride: function (event) {
            if (event.key === Qt.Key_Escape)
                event.accepted = true;
        }
        Keys.onEscapePressed: root.cancel()
    }
}
