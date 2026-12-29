pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

// Both panels edit the same two durations. Keep drafts local until Enter or
// Apply, quantize only to the project tick and dispatch the pair atomically.
RowLayout {
    id: root
    required property var tokens
    required property var detail
    required property real tempo
    property int controlHeight: 30
    property int fieldWidth: 66
    property bool inspector: false
    property bool compact: false
    property bool tight: false
    property bool milliseconds: false
    readonly property real msPerBeat: 60000 / Math.max(1, tempo || 120)
    readonly property real scale: milliseconds ? msPerBeat : 1
    readonly property string unit: milliseconds ? "millisecondes" : "noires"
    readonly property string scope: detail ? [detail.session, detail.revision, detail.id].join(":") : ""
    readonly property real limit: detail ? Math.round(detail.length * 960000) : 0
    readonly property real startTicks: ticks(startValue.text)
    readonly property real endTicks: ticks(endValue.text)
    readonly property bool valid: !!detail && startTicks >= 0 && endTicks >= 0 && startTicks + endTicks <= limit
    readonly property bool changed: valid && (startTicks !== Math.round(detail.fadeIn * 960000)
                                             || endTicks !== Math.round(detail.fadeOut * 960000))
    readonly property string hint: !detail ? "Sélectionnez un clip audio."
        : !(startTicks >= 0 && endTicks >= 0) ? "Saisissez deux durées positives ou nulles."
        : !valid ? "La somme des fondus dépasse la durée du clip."
        : "Entrée pour appliquer les deux fondus. Échap pour rétablir."
    signal commit(real fadeIn, real fadeOut)
    spacing: compact ? 2 : 4
    enabled: !!detail

    function ticks(text) {
        const input = text.trim().replace(",", ".");
        const value = Number(input);
        const count = Math.round(value * 960000 / scale);
        return input && Number.isSafeInteger(count) && value >= 0 ? count : NaN;
    }
    function format(beat) {
        // Four decimals in ms cover even the finest tick at 300 BPM.
        return (beat * scale).toFixed(milliseconds ? 4 : 7).replace(/0+$/, "").replace(/\.$/, "");
    }
    function restore() {
        startValue.text = format(detail ? detail.fadeIn : 0);
        endValue.text = format(detail ? detail.fadeOut : 0);
    }
    function switchUnits() {
        const first = startTicks, second = endTicks;
        if (!(first >= 0 && second >= 0))
            return;
        milliseconds = !milliseconds;
        startValue.text = format(first / 960000);
        endValue.text = format(second / 960000);
    }
    function apply() {
        if (enabled && changed)
            commit(startTicks / 960000, endTicks / 960000);
    }
    function fitsPreset(ms) {
        return !!detail && Math.round(ms * 960000 / msPerBeat) * 2 <= limit;
    }
    function preset(ms) {
        if (!enabled || !fitsPreset(ms))
            return;
        startValue.text = endValue.text = format(ms / msPerBeat);
        apply();
    }
    onScopeChanged: if (startValue && endValue) restore()
    onMsPerBeatChanged: if (milliseconds && startValue && endValue) restore()
    Component.onCompleted: restore()

    component DurationField: Ui.TextField {
        required property string title
        required property real count
        implicitHeight: root.controlHeight
        Layout.fillWidth: root.inspector
        Layout.preferredWidth: root.fieldWidth
        autoScroll: activeFocus
        Layout.minimumWidth: 32
        font.pixelSize: 12
        leftPadding: 3
        rightPadding: 3
        topPadding: 2
        bottomPadding: 2
        horizontalAlignment: contentWidth > width - leftPadding - rightPadding ? TextInput.AlignLeft : TextInput.AlignHCenter
        inputMethodHints: Qt.ImhFormattedNumbersOnly
        color: root.valid || !root.detail ? root.tokens.text : root.tokens.danger
        onAccepted: root.apply()
        Keys.onEscapePressed: {
            root.restore();
            selectAll();
        }
        Accessible.name: title + " du clip en " + root.unit
        Accessible.description: root.hint
        ToolTip.visible: hovered || (activeFocus && !root.valid)
        ToolTip.delay: 450
        ToolTip.text: Accessible.name + (count >= 0 ? " · " + text : "") + "\n" + root.hint
    }
    Ui.Button {
        objectName: root.inspector ? "inspectorFadeUnits" : "audioFadeUnits"
        text: root.milliseconds ? "ms" : "Noires"
        implicitWidth: 48
        implicitHeight: root.controlHeight
        padding: 2
        horizontalPadding: 2
        font.pixelSize: 12
        checked: root.milliseconds
        enabled: root.startTicks >= 0 && root.endTicks >= 0
        onClicked: root.switchUnits()
        Accessible.name: "Fondus en " + root.unit + " · Passer en " + (root.milliseconds ? "noires" : "millisecondes")
        ToolTip.visible: hovered || visualFocus
        ToolTip.text: Accessible.name
    }
    Label {
        visible: !root.tight
        text: root.inspector || root.compact ? "↗" : "Entrée"
        color: root.tokens.muted
        font.pixelSize: 12
        Accessible.ignored: true
    }
    DurationField {
        id: startValue
        objectName: root.inspector ? "inspectorFadeIn" : "fadeIn"
        title: "Fondu d’entrée"
        count: root.startTicks
    }
    Label {
        visible: !root.tight
        text: root.inspector || root.compact ? "↘" : "Sortie"
        color: root.tokens.muted
        font.pixelSize: 12
        Accessible.ignored: true
    }
    DurationField {
        id: endValue
        objectName: root.inspector ? "inspectorFadeOut" : "fadeOut"
        title: "Fondu de sortie"
        count: root.endTicks
    }
    Ui.IconButton {
        objectName: root.inspector ? "inspectorFadeApply" : "applyClipFades"
        property string pressKey: ""
        iconName: "check"
        implicitWidth: 26
        implicitHeight: root.controlHeight
        enabled: root.changed
        accent: enabled
        onPressed: pressKey = root.scope
        onClicked: if (pressKey === root.scope)
            root.apply()
        Accessible.name: "Appliquer les deux fondus du clip"
        ToolTip.visible: hovered || visualFocus
        ToolTip.text: Accessible.name
    }
}
