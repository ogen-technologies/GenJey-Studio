pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls as QQC
import QtQuick.Layouts

// Static transfer for equal, sustained input and detector levels. Only the
// optional detector and reduction readouts come from the running processor.
Rectangle {
    id: root
    objectName: "compressorGraph"
    required property var tokens
    required property var program
    property color accent: tokens.accent
    property bool bypassed: false
    property bool editable: true
    property string contextKey: ""
    property bool compact: false
    property real detectorDb: NaN
    property real reductionDb: NaN
    property string sidechainName: ""
    signal commit(var next)
    signal hint(string message)
    signal previewThreshold(real value)
    signal cancelPreview()

    implicitWidth: compact ? 510 : 860
    implicitHeight: compact ? 165 : 232
    radius: tokens.radius
    color: tokens.well
    border.color: tokens.grid
    readonly property bool small: compact || width < 660 || height < 190
    readonly property bool valid: program?.kind === "Compressor"
    readonly property bool writable: valid && visible && enabled && editable
    readonly property bool metered: !bypassed && Number.isFinite(reductionDb) && reductionDb >= 0
    readonly property bool detecting: !bypassed && Number.isFinite(detectorDb)
    readonly property color ink: bypassed ? tokens.muted : accent
    readonly property color ratioInk: bypassed ? tokens.muted : tokens.amber
    readonly property real threshold: field === "threshold_db" ? draft : valid ? program.threshold_db : -18
    readonly property real ratio: field === "ratio" ? draft : valid ? program.ratio : 4
    readonly property real makeup: valid ? program.makeup_db : 0
    readonly property real mix: valid ? program.mix : 1
    readonly property real topDb: Math.max(6, Math.ceil(makeup / 6) * 6)
    property real probe: -6
    readonly property real attenuation: reduction(probe)
    // A test level may be much louder than a real detector or external key.
    // Keep a one-click correction modest. The manual knob still reaches 24 dB.
    readonly property real quickLimit: 6
    readonly property real suggested: Math.min(quickLimit, Math.round(attenuation * 10) / 10)
    readonly property real meterValue: metered ? reductionDb : attenuation
    readonly property bool editing: field !== ""
    property string field: ""
    property string captured: ""
    property real original: 0
    property real draft: 0
    property real travel: 0
    property bool previewed: false

    function decimal(v) {
        return (Math.abs(v) < 0.05 ? "0,0" : v.toFixed(1).replace(".", ",").replace("-", "−"));
    }
    function signed(v) { return (v >= 0.05 ? "+" : "") + decimal(v); }
    function reduction(v) { return Math.max(0, v - threshold) * (1 - 1 / ratio); }
    function output(v) {
        // compressor.rs sums the two paths in amplitude, before conversion to dB.
        const wet = Math.pow(10, (makeup - reduction(v)) / 20);
        return v + 20 * Math.log10(1 - mix + mix * wet);
    }
    function limit(fieldName, value) {
        return fieldName === "ratio" ? Math.max(1, Math.min(20, value)) : Math.max(-60, Math.min(0, value));
    }
    function begin(key) {
        if (editing || !writable)
            return false;
        captured = contextKey;
        original = Number(program[key]);
        draft = original;
        travel = original;
        field = key;
        return true;
    }
    function adjust(value) {
        if (!editing || !Number.isFinite(value))
            return;
        travel = limit(field, value);
        const next = Math.round(travel * 10) / 10;
        if (draft === next)
            return;
        draft = next;
        if (field === "threshold_db") {
            previewed = true;
            previewThreshold(next);
        }
    }
    function cancel() {
        const stop = previewed;
        previewed = false;
        field = "";
        if (stop)
            cancelPreview();
    }
    function finish() {
        if (!editing)
            return;
        if (!writable || captured !== contextKey || Math.fround(draft) === Math.fround(original)) {
            cancel();
            return;
        }
        const next = Object.assign({}, program);
        next[field] = draft;
        previewed = false;
        field = "";
        commit(next);
    }
    onWritableChanged: if (!writable) cancel()
    onContextKeyChanged: cancel()
    onBypassedChanged: cancel()
    onWidthChanged: cancel()
    onHeightChanged: cancel()
    Connections {
        target: root.Window.window
        function onActiveChanged() { if (!root.Window.active) root.cancel(); }
    }

    component Caption: Text {
        color: root.tokens.muted
        font.pixelSize: root.small ? 11 : 12
        textFormat: Text.PlainText
        elide: Text.ElideRight
        verticalAlignment: Text.AlignVCenter
    }
    component Grip: MouseArea {
        id: grip
        required property string parameter
        required property color ink
        readonly property bool isRatio: parameter === "ratio"
        readonly property bool selected: root.field === parameter
        readonly property string title: isRatio ? "Ratio" : "Seuil"
        readonly property string readout: isRatio ? root.decimal(root.ratio) + "∶1" : root.decimal(root.threshold) + " dB"
        property point previous
        property int pressedKey: 0
        width: 24
        height: 24
        enabled: root.writable
        activeFocusOnTab: true
        preventStealing: true
        hoverEnabled: true
        cursorShape: isRatio ? Qt.SizeVerCursor : Qt.SizeHorCursor
        Accessible.role: Accessible.Slider
        Accessible.name: title + " " + readout
        Accessible.description: "Réglez avec les flèches. Maj affine le geste. Échap annule."
        Accessible.onIncreaseAction: changeBy(0.1)
        Accessible.onDecreaseAction: changeBy(-0.1)
        QQC.ToolTip.delay: 450
        QQC.ToolTip.visible: containsMouse && !root.editing
        QQC.ToolTip.text: title + " · " + (isRatio ? "Glisser vers le bas pour comprimer davantage." : "Glisser vers la gauche pour abaisser le seuil.") + "\nMaj affine le geste. Échap annule."
        function changeBy(step) {
            if (root.begin(parameter)) {
                root.adjust(root.original + step);
                root.finish();
            }
        }
        function move(mouse) {
            if (!selected || pressedKey)
                return;
            // These handles move with the curve. Use a stationary coordinate system.
            const pos = mapToItem(plot, mouse.x, mouse.y);
            const distance = isRatio ? pos.y - previous.y : pos.x - previous.x;
            previous = pos;
            if (!distance)
                return;
            const delta = distance / (mouse.modifiers & Qt.ShiftModifier ? 6 : 1);
            root.adjust(isRatio ? root.travel * Math.exp(delta * Math.log(20) / 120)
                                : root.travel + delta * 60 / Math.max(1, plot.width));
        }
        onPressed: mouse => {
            forceActiveFocus(Qt.MouseFocusReason);
            if (!root.begin(parameter)) {
                mouse.accepted = false;
                return;
            }
            pressedKey = 0;
            previous = mapToItem(plot, mouse.x, mouse.y);
        }
        onPositionChanged: mouse => { if (pressed) move(mouse); }
        onReleased: mouse => {
            if (selected && !pressedKey) {
                move(mouse);
                root.finish();
            }
        }
        onCanceled: if (selected) root.cancel()
        onActiveFocusChanged: if (!activeFocus && selected) root.cancel()
        function handles(event) {
            if (event.key === Qt.Key_Escape || event.matches(StandardKey.Undo))
                return selected;
            return !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))
                && [Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down, Qt.Key_Home].includes(event.key);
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
            if (pressed || (!selected && (event.isAutoRepeat || !root.begin(parameter))))
                return;
            pressedKey = event.key;
            const up = event.key === Qt.Key_Right || event.key === Qt.Key_Up;
            const step = event.modifiers & Qt.ShiftModifier ? 0.1 : isRatio ? 0.5 : 1;
            root.adjust(event.key === Qt.Key_Home ? (isRatio ? 4 : -18) : root.draft + (up ? step : -step));
        }
        Keys.onReleased: event => {
            if (pressedKey === event.key && selected) {
                event.accepted = true;
                if (!event.isAutoRepeat) {
                    pressedKey = 0;
                    root.finish();
                }
            }
        }
        Rectangle {
            anchors.centerIn: parent
            width: parent.width
            height: width
            radius: width / 2
            color: Qt.alpha(grip.ink, grip.selected || grip.containsMouse ? 0.32 : 0.12)
            border.color: grip.activeFocus ? grip.ink : "transparent"
            Rectangle {
                anchors.centerIn: parent
                width: grip.selected || grip.containsMouse ? 16 : 14
                height: width
                radius: grip.isRatio ? 3 : width / 2
                color: grip.ink
                border.color: root.tokens.well
                Text {
                    anchors.centerIn: parent
                    text: grip.isRatio ? "↕" : "↔"
                    font.pixelSize: 12
                    font.bold: true
                    color: root.tokens.well
                }
            }
        }
    }

    Item {
        id: panel
        anchors { left: parent.left; right: summary.left; top: parent.top; bottom: parent.bottom }
        RowLayout {
            anchors { left: parent.left; right: parent.right; top: parent.top; margins: root.small ? 7 : 10 }
            spacing: root.small ? 10 : 18
            Caption {
                color: root.ink
                font.weight: Font.DemiBold
                text: "↔  Seuil  " + knee.readout
            }
            Caption {
                color: root.ratioInk
                font.weight: Font.DemiBold
                text: "↕  Ratio  " + slope.readout
            }
            Caption {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                horizontalAlignment: Text.AlignRight
                text: root.bypassed ? "Bypass" : !root.mix ? "Mix à zéro" : root.small ? "dB"
                    : root.sidechainName ? "Sidechain · " + root.sidechainName : "Entrée → Sortie  ·  dB"
            }
        }
        Item {
            id: plot
            objectName: "compressorPlot"
            anchors {
                left: parent.left; leftMargin: root.small ? 31 : 39
                right: parent.right; rightMargin: 36
                top: parent.top; topMargin: root.small ? 33 : 42
                bottom: parent.bottom; bottomMargin: root.small ? 24 : 30
            }
            function px(v) { return width * (1 + v / 60); }
            function py(v) { return height * (root.topDb - v) / (60 + root.topDb); }
            Rectangle {
                width: plot.width
                height: plot.py(0)
                color: Qt.alpha(root.tokens.danger, 0.05)
            }
            Repeater {
                model: [-60, -48, -36, -24, -12, 0, 12, 24]
                delegate: Item {
                    id: grid
                    required property int modelData
                    readonly property real level: modelData
                    Rectangle {
                        x: Math.round(plot.px(grid.level))
                        width: 1
                        height: plot.height
                        visible: grid.level <= 0
                        color: root.tokens.grid
                        Caption {
                            anchors.top: parent.bottom
                            anchors.topMargin: 5
                            anchors.horizontalCenter: parent.horizontalCenter
                            text: grid.level.toString().replace("-", "−")
                        }
                    }
                    Rectangle {
                        y: Math.round(plot.py(grid.level))
                        height: 1
                        width: plot.width
                        visible: grid.level <= root.topDb
                        color: grid.level === 0 ? root.tokens.border : root.tokens.grid
                        Caption {
                            anchors.right: parent.left
                            anchors.rightMargin: 6
                            anchors.verticalCenter: parent.verticalCenter
                            visible: plot.height > 114 || grid.level % 24 === 0 || grid.level === -60
                            text: (grid.level > 0 ? "+" : "") + grid.level.toString().replace("-", "−")
                        }
                    }
                }
            }
            Canvas {
                id: transfer
                anchors.fill: parent
                readonly property real threshold: root.threshold
                readonly property real ratio: root.ratio
                readonly property real makeup: root.makeup
                readonly property real mix: root.mix
                readonly property color ink: root.ink
                onThresholdChanged: requestPaint()
                onRatioChanged: requestPaint()
                onMakeupChanged: requestPaint()
                onMixChanged: requestPaint()
                onInkChanged: requestPaint()
                onPaint: {
                    if (width <= 0 || height <= 0)
                        return;
                    const c = getContext("2d");
                    c.clearRect(0, 0, width, height);
                    c.strokeStyle = root.tokens.muted;
                    c.lineWidth = 1;
                    c.beginPath();
                    for (let x = 0; x < width; x += 8) {
                        c.moveTo(x, plot.py(60 * x / width - 60));
                        c.lineTo(x + 4, plot.py(60 * (x + 4) / width - 60));
                    }
                    c.stroke();
                    c.beginPath();
                    c.moveTo(0, plot.py(root.output(-60)));
                    c.lineTo(plot.px(threshold), plot.py(root.output(threshold)));
                    // Above threshold, dry/wet blending bends the line in dB.
                    const n = mix === 0 || mix === 1 ? 1 : 96;
                    for (let i = 1; i <= n; ++i) {
                        const level = threshold * (1 - i / n);
                        c.lineTo(plot.px(level), plot.py(root.output(level)));
                    }
                    c.strokeStyle = ink;
                    c.lineWidth = 2.5;
                    c.stroke();
                    c.lineTo(width, height);
                    c.lineTo(0, height);
                    c.closePath();
                    const fade = c.createLinearGradient(0, 0, 0, height);
                    fade.addColorStop(0, Qt.alpha(ink, 0.22));
                    fade.addColorStop(1, Qt.alpha(ink, 0.01));
                    c.fillStyle = fade;
                    c.fill();
                }
            }
            Rectangle {
                x: plot.px(root.threshold)
                width: 1
                height: plot.height
                color: Qt.alpha(root.ink, 0.65)
            }
            Rectangle {
                visible: root.detecting && root.detectorDb >= -60
                x: visible ? plot.px(Math.min(0, root.detectorDb)) - 1 : 0
                width: 2
                height: plot.height
                color: Qt.alpha(root.tokens.amber, 0.7)
            }
            Rectangle {
                x: plot.px(root.probe)
                y: plot.py(root.output(root.probe))
                width: 1
                height: plot.height - y
                color: root.tokens.muted
                Rectangle {
                    anchors.horizontalCenter: parent.horizontalCenter
                    y: -4
                    width: 9
                    height: width
                    radius: width / 2
                    color: root.tokens.text
                    border.color: root.tokens.well
                }
            }
            MouseArea {
                id: testPoint
                anchors.fill: parent
                objectName: "compressorProbe"
                preventStealing: true
                hoverEnabled: true
                activeFocusOnTab: true
                cursorShape: Qt.CrossCursor
                Accessible.role: Accessible.Slider
                Accessible.name: "Entrée d’essai " + root.decimal(root.probe) + " dB"
                Accessible.onIncreaseAction: setValue(root.probe + 1)
                Accessible.onDecreaseAction: setValue(root.probe - 1)
                QQC.ToolTip.visible: containsMouse && !pressed && !root.editing
                QQC.ToolTip.delay: 600
                QQC.ToolTip.text: "Cliquez pour tester un niveau constant. Le signal et le détecteur reçoivent le même niveau simulé."
                function setValue(value) { root.probe = root.limit("probe", Math.round(value * 10) / 10); }
                function point(x) { setValue(x * 60 / Math.max(1, width) - 60); }
                onPressed: mouse => {
                    forceActiveFocus(Qt.MouseFocusReason);
                    point(mouse.x);
                }
                onPositionChanged: mouse => { if (pressed) point(mouse.x); }
                function arrow(event) {
                    return !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))
                        && (event.key === Qt.Key_Left || event.key === Qt.Key_Right);
                }
                Keys.onShortcutOverride: event => { if (arrow(event)) event.accepted = true; }
                Keys.onPressed: event => {
                    if (!arrow(event))
                        return;
                    event.accepted = true;
                    const step = event.modifiers & Qt.ShiftModifier ? 0.1 : 1;
                    setValue(root.probe + (event.key === Qt.Key_Right ? step : -step));
                }
                Rectangle {
                    anchors.fill: parent
                    visible: testPoint.activeFocus
                    color: "transparent"
                    border.color: root.tokens.muted
                }
            }
        }
        Grip {
            id: knee
            objectName: "compressorThreshold"
            parameter: "threshold_db"
            ink: root.ink
            x: plot.x + plot.px(root.threshold) - width / 2
            y: plot.y + plot.py(root.output(root.threshold)) - height / 2
        }
        Rectangle {
            id: extension
            x: plot.x + plot.width
            y: plot.y + plot.py(root.output(0))
            width: Math.max(0, 24 - (plot.width - plot.px(root.threshold)))
            height: 1
            color: root.ratioInk
        }
        Grip {
            id: slope
            objectName: "compressorRatio"
            parameter: "ratio"
            ink: root.ratioInk
            x: extension.x + extension.width - width / 2
            y: extension.y - height / 2
        }
    }
    ColumnLayout {
        id: summary
        anchors { top: parent.top; bottom: parent.bottom; right: parent.right; margins: root.small ? 8 : 13 }
        width: root.small ? 143 : 212
        spacing: root.small ? 2 : 5
        Caption {
            Layout.fillWidth: true
            font.weight: Font.DemiBold
            text: root.metered ? "Réduction en direct" : "Réduction simulée"
        }
        Caption {
            Layout.fillWidth: true
            font.pixelSize: root.small ? 20 : 26
            font.weight: Font.DemiBold
            text: root.signed(-root.meterValue) + " dB"
            color: root.ratioInk
        }
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 6
            color: root.tokens.surface
            radius: 2
            Rectangle {
                anchors.right: parent.right
                height: parent.height
                radius: 2
                width: parent.width * Math.min(1, root.meterValue / 24)
                color: root.ratioInk
            }
        }
        Caption {
            Layout.fillWidth: true
            visible: root.detecting || !root.small
            text: root.detecting ? "Détecteur  " + root.signed(root.detectorDb) + " dB"
                : root.sidechainName ? "Sidechain · " + root.sidechainName : "Avant gain et mix"
        }
        Item { Layout.fillHeight: true }
        Caption {
            Layout.fillWidth: true
            text: root.small ? "Essai  ·  entrée → sortie" : "Essai  ·  cliquez dans la courbe"
        }
        Caption {
            Layout.fillWidth: true
            font.pixelSize: root.small ? 12 : 14
            font.weight: Font.DemiBold
            color: root.output(root.probe) > 0.01 ? root.tokens.danger : root.tokens.text
            text: root.decimal(root.probe) + " → " + root.signed(root.output(root.probe)) + " dB"
        }
        Button {
            id: compensate
            objectName: "compressorMakeup"
            Layout.fillWidth: true
            Layout.topMargin: root.small ? 1 : 4
            Layout.preferredHeight: root.small ? 26 : 31
            property var capturedKey: null
            font.pixelSize: root.small ? 11 : 12
            horizontalPadding: 4
            enabled: root.writable && !root.editing && root.mix > 0 && Math.fround(root.suggested) !== Math.fround(root.makeup)
            text: "Gain → " + root.signed(root.suggested) + " dB" + (root.attenuation > root.quickLimit ? " max." : "")
            Accessible.name: "Régler le gain de compensation à " + root.signed(root.suggested) + " dB"
            QQC.ToolTip.visible: hovered || visualFocus
            QQC.ToolTip.text: "Compensation du point d’essai limitée à +6 dB en un clic. Le potentiomètre Gain permet un réglage manuel jusqu’à +24 dB. Vérifiez les crêtes."
            onPressed: capturedKey = root.contextKey
            onCanceled: capturedKey = null
            onClicked: {
                if (enabled && capturedKey === root.contextKey) {
                    const value = root.suggested;
                    root.commit(Object.assign({}, root.program, {makeup_db: value}));
                    if (Math.fround(root.makeup) === Math.fround(value))
                        root.hint(root.attenuation > root.quickLimit ? "Compensation rapide limitée à +6 dB. Vérifiez les crêtes."
                                                      : "Gain aligné sur le point d’essai. Vérifiez le niveau des crêtes.");
                }
                capturedKey = null;
            }
        }
    }
}
