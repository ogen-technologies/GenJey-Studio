pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

// The selection and return point belong to this player, never to the project.
// The playback head comes from the PCM worker, including across jumps and wraps.
ColumnLayout {
    id: root
    required property var tokens
    required property var report
    required property var preview
    required property bool ready
    required property bool compact
    required property bool arrangementPlaying
    required property bool shortcutsEnabled
    required property var controller
    signal stopRequested()
    signal stopArrangement()
    readonly property bool available: ready && report.previewFrames > 0
    readonly property bool playing: preview.stage === "masterPreview"
    readonly property real position: playing && Number.isFinite(preview.frame) ? preview.frame : anchor
    readonly property bool shortcuts: shortcutsEnabled && available
        && !(Window.window?.activeFocusItem instanceof TextInput)
        && !(Window.window?.activeFocusItem instanceof TextEdit)
    readonly property color mixColor: "#c5b0ff"
    readonly property color ink: original ? mixColor : tokens.accent
    property bool original: false
    property bool listening: false
    property real anchor: 0
    property bool looping: false
    property real loopStart: 0
    property real loopEnd: 0
    property var pendingCue: null
    spacing: compact ? 6 : 8

    function focusTimeline() {
        if (available)
            timeline.forceActiveFocus(Qt.ShortcutFocusReason);
    }
    // Keep a selected passage on the same musical instant when changing
    // mastering profile or WAV rate. A different edit or project starts fresh.
    function rememberLocation() {
        if (report.id)
            pendingCue = {session:report.session, revision:report.revision, rate:report.rate,
                          anchor, loopStart, loopEnd, looping};
    }
    function resetLocation() {
        const cue = pendingCue;
        if (report.id && cue && cue.session === report.session && cue.revision === report.revision) {
            const scale = report.rate / cue.rate;
            const minSpan = Math.ceil(report.rate / 10);
            loopStart = Math.min(report.frames - minSpan, Math.round(cue.loopStart * scale));
            loopEnd = Math.min(report.frames, Math.max(loopStart + minSpan, Math.round(cue.loopEnd * scale)));
            looping = cue.looping;
            anchor = Math.min((looping ? loopEnd : report.frames) - 1, Math.round(cue.anchor * scale));
        } else {
            anchor = report.start >= report.frames - 1 ? 0 : (report.start || 0);
            loopStart = 0;
            loopEnd = report.frames || 0;
            looping = false;
        }
        if (report.id)
            pendingCue = null;
        listening = false;
        original = false;
        timeEntry.clear();
    }
    onReportChanged: resetLocation()
    function range(frame, repeat, first, end) {
        return {frame, looping:repeat, loopStart:first, loopEnd:end};
    }
    function moveTo(frame, repeat, first, end) {
        if (!available)
            return;
        const at = Math.max(0, Math.min(report.frames - 1, Math.round(frame)));
        if (playing && !controller.send("seek",range(at, repeat, first, end)))
            return;
        anchor = at;
        loopStart = first;
        loopEnd = end;
        looping = repeat;
    }
    function seek(frame) {
        moveTo(frame, looping && frame >= loopStart && frame < loopEnd, loopStart, loopEnd);
    }
    function toggleLoop() {
        if (looping) {
            if (!playing || controller.send("seek",{looping:false}))
                looping = false;
        } else {
            const inside = position >= loopStart && position < loopEnd;
            if (inside && playing && anchor >= loopStart && anchor < loopEnd)
                looping = controller.send("seek",{looping:true, loopStart, loopEnd});
            else
                moveTo(inside ? position : loopStart, true, loopStart, loopEnd);
        }
    }
    function compare(isOriginal) {
        if (!playing || controller.send("select",{original:isOriginal, matched:match.checked}))
            original = isOriginal;
    }
    function stop() {
        if (playing)
            stopRequested();
        listening = false;
    }
    function toggle() {
        if (arrangementPlaying) {
            stopArrangement();
        } else if (playing) {
            stop();
        } else if (available && !preview.stage) {
            listening = controller.send("listen",Object.assign(range(anchor, looping, loopStart, loopEnd),
                {original, matched:match.checked}));
        }
    }
    Shortcut { sequence: "A"; enabled: root.shortcuts; autoRepeat: false; onActivated: root.compare(true) }
    Shortcut { sequence: "B"; enabled: root.shortcuts; autoRepeat: false; onActivated: root.compare(false) }
    Shortcut { sequence: "L"; enabled: root.shortcuts; autoRepeat: false; onActivated: root.toggleLoop() }

    RowLayout {
        Layout.fillWidth: true
        spacing: 10
        Label {
            text: "Préécoute"
            color: root.tokens.text
            font.weight: Font.DemiBold
        }
        Label {
            Layout.fillWidth: true
            color: root.looping ? root.tokens.amber : root.tokens.muted
            font.pixelSize: 12
            elide: Text.ElideRight
            text: root.looping
                ? "Boucle   " + timeline.clock(root.loopStart) + "  –  " + timeline.clock(root.loopEnd)
                    + "     ·     " + timeline.clock(root.loopEnd - root.loopStart) + "     ·     Glissez les poignées pour ajuster"
                : "Cliquez pour vous déplacer   ·   Glissez pour boucler un passage"
        }
        Label {
            font.pixelSize: 12
            color: root.tokens.muted
            text: (timeline.activeFocus ? "←  →   5 s      Maj   1 s      I / O   Bornes      " : "")
                + "Espace   Lecture / arrêt"
        }
    }

    MasterTimeline {
        id: timeline
        Layout.fillWidth: true
        Layout.preferredHeight: root.compact ? 90 : 130
        Layout.minimumHeight: 82
        enabled: root.available
        opacity: enabled ? 1 : 0.52
        tokens: root.tokens
        report: root.report
        original: root.original
        position: root.position
        anchor: root.anchor
        playing: root.playing
        looping: root.looping
        loopStart: root.loopStart
        loopEnd: root.loopEnd
        onSeek: frame => root.seek(frame)
        onLoopRequested: (first, end) => root.moveTo(first, true, first, end)
    }

    component TransportButton: Ui.Button {
        id: control
        required property string glyph
        required property string help
        property color ink: accent ? palette.highlightedText : palette.buttonText
        Accessible.name: help
        ToolTip.visible: hovered
        ToolTip.text: help
        contentItem: Row {
            spacing: 6
            Ui.Icon { width: 18; height: 18; anchors.verticalCenter: parent.verticalCenter; name: control.glyph; color: control.ink }
            Label { anchors.verticalCenter: parent.verticalCenter; text: control.text; color: control.ink; font.weight: Font.DemiBold }
        }
    }
    component VersionButton: Ui.Button {
        id: choice
        required property bool mix
        enabled: root.available
        font.weight: Font.DemiBold
        highlighted: root.original === mix
        Accessible.checkable: true
        Accessible.checked: highlighted
        palette.highlight: mix ? root.mixColor : root.tokens.accent
        palette.buttonText: highlighted ? (mix ? root.mixColor : root.tokens.accent) : root.tokens.text
        ToolTip.visible: hovered
        ToolTip.text: mix ? "A  ·  Écouter le mix d’origine" : "B  ·  Écouter le master traité"
        onClicked: root.compare(mix)
    }
    RowLayout {
        Layout.fillWidth: true
        spacing: 6
        Ui.IconButton {
            objectName: "masterRewind"
            iconName: "back"
            enabled: root.available
            implicitHeight: 32
            Accessible.name: "Revenir au début du morceau"
            ToolTip.visible: hovered
            ToolTip.text: "Début du morceau"
            onClicked: root.seek(0)
        }
        TransportButton {
            objectName: "masterPlay"
            readonly property bool stopping: root.playing || root.arrangementPlaying
            text: stopping ? "Arrêter" : "Écouter"
            glyph: stopping ? "stop" : "play"
            help: root.arrangementPlaying ? "Arrêter l’arrangement avant la comparaison"
                : stopping ? "Espace  ·  Arrêter et revenir au point de départ" : "Espace  ·  Lire depuis le curseur"
            accent: true
            Layout.preferredWidth: 105
            enabled: stopping || (root.available && !root.preview.stage)
            onClicked: root.toggle()
        }
        Ui.Button {
            objectName: "masterBack"
            text: "−5 s"
            enabled: root.available
            Accessible.name: "Reculer de cinq secondes"
            onClicked: timeline.moveBy(-5)
        }
        Ui.Button {
            objectName: "masterForward"
            text: "+5 s"
            enabled: root.available
            Accessible.name: "Avancer de cinq secondes"
            onClicked: timeline.moveBy(5)
        }
        Ui.TextField {
            id: timeEntry
            objectName: "masterTime"
            Layout.leftMargin: 3
            Layout.preferredWidth: 102
            Layout.preferredHeight: 32
            enabled: root.available
            horizontalAlignment: Text.AlignHCenter
            inputMethodHints: Qt.ImhFormattedNumbersOnly
            font.features: ({ "tnum": 1 })
            font.weight: Font.DemiBold
            font.pixelSize: 15
            placeholderText: timeline.clock(root.position,3)
            placeholderTextColor: root.ink
            maximumLength: 12
            Accessible.name: "Position de préécoute"
            Accessible.description: "Saisissez les minutes et secondes ou un nombre de secondes. Entrée pour vous déplacer."
            readonly property bool editingError: activeFocus && text.length > 0 && !Number.isFinite(parsed)
            readonly property real parsed: {
                const value = text.trim().replace(",",".");
                if (!/^(?:\d{1,2}:[0-5]?\d|\d{1,4})(?:\.\d{1,3})?$/.test(value))
                    return NaN;
                const fields = value.split(":");
                const seconds = Number(fields.pop()) + 60 * Number(fields[0] || 0);
                const frame = Math.round(seconds * timeline.rate);
                if (frame >= timeline.frames && frame <= timeline.frames + timeline.rate / 2000)
                    return Math.max(0, timeline.frames - timeline.rate);
                return frame < timeline.frames ? frame : NaN;
            }
            color: editingError ? root.tokens.danger : root.ink
            hoverEnabled: true
            ToolTip.visible: editingError || hovered
            ToolTip.text: editingError ? "Position attendue entre 0 et " + timeline.clock(timeline.frames,3)
                : "Aller à un instant   ·   1:30,250 ou 90,25 s   ·   Entrée"
            onActiveFocusChanged: {
                if (activeFocus) {
                    text = timeline.clock(root.position,3);
                    selectAll();
                } else {
                    clear();
                }
            }
            Keys.onEscapePressed: root.focusTimeline()
            onAccepted: {
                if (Number.isFinite(parsed)) {
                    root.seek(parsed);
                    root.focusTimeline();
                } else {
                    selectAll();
                }
            }
        }
        Label {
            text: "/  " + timeline.clock(timeline.frames,2)
            font.features: ({ "tnum": 1 })
            color: root.tokens.muted
        }
        TransportButton {
            objectName: "masterLoop"
            text: "Boucle"
            glyph: "loop"
            Layout.leftMargin: 8
            enabled: root.available
            highlighted: root.looping
            Accessible.checkable: true
            Accessible.checked: root.looping
            palette.highlight: root.tokens.amber
            ink: root.looping ? root.tokens.amber : root.tokens.text
            help: root.looping ? "L  ·  Quitter la boucle et poursuivre la lecture"
                : "L  ·  Répéter la sélection ou le morceau entier"
            onClicked: root.toggleLoop()
        }
        Item { Layout.fillWidth: true }
        RowLayout {
            spacing: 2
            VersionButton { objectName: "masterOriginal"; text: "A   Mix d’origine"; mix: true }
            VersionButton { objectName: "masterProcessed"; text: "B   Master"; mix: false }
        }
        Ui.CheckBox {
            id: match
            objectName: "masterMatch"
            Layout.leftMargin: 8
            text: "Volume comparable"
            enabled: root.available
            checked: true
            Accessible.description: "Égalise le niveau RMS des deux versions sur le morceau entier, uniquement pendant la préécoute."
            hoverEnabled: true
            ToolTip.visible: hovered
            ToolTip.text: Accessible.description
            onClicked: root.compare(root.original)
        }
    }
}
