pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Ui.StudioWindow {
    id: root
    objectName: "masterMonitor"
    required property var controller
    required property var tokens
    required property string scope
    signal spaceRequested()
    title: "Moniteur du master · GenJey Studio"
    designTokens: tokens
    transientParent: null
    visible: false
    width: 764
    height: 518
    minimumWidth: 612
    minimumHeight: 434

    readonly property bool observing: visible && visibility !== Window.Minimized
    readonly property bool playing: !!controller && controller.playing
    property bool mono: false
    property bool frozen: false
    property bool connected: false
    property var latest: null
    property var maxima: []
    property var view: null
    property var envelope: []
    readonly property bool hasMomentary: Number.isFinite(view?.momentary)
    readonly property bool warningPeak: Number.isFinite(view?.truePeak) && view.truePeak >= 0
    readonly property bool warningPhase: Number.isFinite(view?.correlation) && view.correlation < -0.15
    readonly property string advice: {
        if (warningPeak)
            return "Crête estimée à 0 dBTP ou plus. Réduisez le gain avant l’export.";
        if (warningPhase)
            return "Risque d’annulation. Comparez l’écoute en mono et en stéréo.";
        if (mono)
            return "Écoute mono uniquement. Les mesures et le rendu restent stéréo.";
        if (frozen && playing)
            return "Affichage figé. Les mesures continuent en arrière-plan.";
        if (!playing && view)
            return "Fin de lecture. Les dernières mesures restent affichées.";
        if (playing && !connected)
            return "En attente du moteur audio. Vérifiez la sortie dans Diagnostic audio.";
        return "Master avant métronome. Survolez le spectre pour lire une bande.";
    }
    function routeSpace() {
        spaceRequested();
    }
    function number(value, digits) {
        return Number.isFinite(value) ? value.toFixed(digits).replace("-", "−") : "—";
    }
    function clear() {
        frozen = false;
        view = null;
        latest = null;
        envelope = [];
        maxima = [];
    }
    function showLatest() {
        envelope = maxima;
        view = latest;
    }
    function refresh(reset) {
        if (!controller)
            return;
        if (!observing || !playing)
            mono = false;
        const data = controller.monitor_master(observing, reset, mono);
        if (reset)
            clear();
        if (data === "idle") {
            connected = false;
            if (playing && observing)
                clear();
            return;
        }
        connected = playing && observing;
        if (data === "start") {
            clear();
            return;
        }
        if (!data)
            return;
        const fresh = JSON.parse(data);
        if (fresh.restart && latest)
            clear();
        latest = fresh;
        if (fresh.bands)
            maxima = fresh.bands.map((v, i) => Math.max(v, maxima[i] ?? -90));
        if (!frozen)
            showLatest();
    }
    onObservingChanged: {
        if (!observing) {
            mono = false;
            connected = false;
        }
        refresh(true);
    }
    onScopeChanged: if (observing) {
        mono = false;
        refresh(true);
    }
    onPlayingChanged: if (observing) refresh(playing)
    Timer {
        interval: 45
        running: root.observing && root.playing
        repeat: true
        onTriggered: root.refresh(false)
    }
    Shortcut {
        sequences: ["Escape", "F9"]
        autoRepeat: false
        onActivated: root.close()
    }

    component Reading: ColumnLayout {
        required property string caption
        required property var value
        property color tint: root.tokens.text
        spacing: 3
        Layout.fillWidth: true
        Layout.preferredWidth: 150
        Layout.minimumWidth: 0
        Layout.fillHeight: false
        Label {
            text: parent.caption
            font.pixelSize: 12
            color: root.tokens.muted
        }
        Label {
            text: root.number(parent.value, 1)
            font.features: ({"tnum": 1})
            font.pixelSize: root.height < 475 ? 23 : 29
            font.weight: Font.DemiBold
            color: parent.tint
            Accessible.name: parent.caption + " " + text
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: 46
            color: root.tokens.panelRaised
            MouseArea {
                anchors.fill: parent
                cursorShape: Qt.SizeAllCursor
                onPositionChanged: if (pressed) root.startSystemMove()
                onDoubleClicked: root.toggleMaximized()
            }
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 15
                anchors.rightMargin: 8
                spacing: 5
                Ui.Icon {
                    name: "wave"
                    color: root.tokens.accent
                }
                Label {
                    text: "Moniteur du master"
                    color: root.tokens.text
                    font.pixelSize: 15
                    font.weight: Font.DemiBold
                }
                Label {
                    Layout.leftMargin: 10
                    Layout.fillWidth: true
                    color: root.frozen ? root.tokens.amber : root.connected ? root.tokens.accent : root.tokens.muted
                    text: (root.frozen ? "Figé" : root.connected ? "En direct" : root.playing ? "En attente" : "Arrêt")
                        + (root.view ? "   ·   " + root.view.rate / 1000 + " kHz" : "")
                    font.pixelSize: 12
                }
                TrackAction {
                    glyph: root.playing ? "stop" : "play"
                    highlighted: root.playing
                    ink: root.tokens.accent
                    hint: root.playing ? "Arrêter et revenir au point de départ (Espace)" : "Lire depuis le curseur (Espace)"
                    onInvoke: root.routeSpace()
                }
                TrackAction {
                    glyph: "windowMinimize"
                    hint: "Réduire et rétablir l’écoute stéréo"
                    onInvoke: root.showMinimized()
                }
                TrackAction {
                    glyph: root.visibility === Window.Maximized ? "windowRestore" : "windowMaximize"
                    hint: root.visibility === Window.Maximized ? "Restaurer la taille" : "Agrandir"
                    onInvoke: root.toggleMaximized()
                }
                TrackAction {
                    objectName: "monitorClose"
                    glyph: "windowClose"
                    hint: "Fermer le moniteur (Échap)"
                    ink: hovered ? root.tokens.danger : root.tokens.text
                    onInvoke: root.close()
                }
            }
        }
        ColumnLayout {
            Layout.fillHeight: true
            Layout.fillWidth: true
            Layout.margins: root.height < 475 ? 10 : 16
            spacing: root.height < 475 ? 7 : 12
            RowLayout {
                Layout.fillWidth: true
                Layout.leftMargin: 6
                Reading {
                    caption: "400 ms · LUFS"
                    value: root.view?.momentary
                    tint: root.tokens.accent
                }
                Reading {
                    caption: "3 s · LUFS"
                    value: root.view?.shortTerm
                }
                Reading {
                    caption: "Crête · dBFS"
                    value: root.view?.peak
                    tint: Number.isFinite(value) && value >= 0 ? root.tokens.danger : root.tokens.text
                }
                Reading {
                    caption: "Crête estimée · dBTP"
                    value: root.view?.truePeak
                    tint: root.warningPeak ? root.tokens.danger : root.tokens.amber
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Label {
                    text: "Spectre  ·  Hz / dBFS"
                    color: root.tokens.text
                    font.weight: Font.DemiBold
                }
                Item { Layout.fillWidth: true }
                Label {
                    visible: plot.probe !== ""
                    text: plot.probe
                    font.features: ({"tnum": 1})
                    color: root.tokens.accent
                }
                Label {
                    visible: !plot.probe
                    text: "━  Signal     "
                    color: root.tokens.accent
                }
                Label {
                    visible: !plot.probe
                    text: "━  Maximum"
                    color: root.tokens.amber
                }
            }
            MonitorSpectrum {
                id: plot
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumHeight: 120
                tokens: root.tokens
                bands: root.view?.bands
                peaks: root.envelope
                idleHint: root.playing ? "En attente du signal audio…" : "Espace pour écouter et mesurer le mix"
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: 10
                Label {
                    text: "Corrélation   " + root.number(root.view?.correlation, 2)
                    color: root.warningPhase ? root.tokens.danger : root.tokens.text
                    Layout.preferredWidth: 130
                    font.features: ({"tnum": 1})
                }
                Label { text: "−1"; color: root.tokens.muted }
                Rectangle {
                    Layout.fillWidth: true
                    implicitHeight: 6
                    color: root.tokens.surface
                    radius: 3
                    Rectangle {
                        width: parent.width / 2
                        height: parent.height
                        color: Qt.alpha(root.tokens.danger, 0.45)
                        radius: 3
                    }
                    Rectangle {
                        anchors.centerIn: parent
                        color: root.tokens.muted
                        width: 1
                        height: 12
                    }
                    Rectangle {
                        visible: Number.isFinite(root.view?.correlation)
                        x: (parent.width - width) * (1 + (root.view?.correlation ?? 0)) / 2
                        anchors.verticalCenter: parent.verticalCenter
                        width: 7
                        height: 16
                        radius: 2
                        color: root.warningPhase ? root.tokens.danger : root.tokens.accent
                    }
                }
                Label { text: "+1"; color: root.tokens.muted }
                Label {
                    Layout.preferredWidth: 155
                    horizontalAlignment: Text.AlignRight
                    text: "Écart mono   " + root.number(root.view?.monoDelta, 1) + " dB"
                    font.features: ({"tnum": 1})
                    color: root.warningPhase ? root.tokens.danger : root.tokens.text
                }
            }
            Label {
                text: root.advice
                color: root.warningPeak || root.warningPhase ? root.tokens.danger : root.mono ? root.tokens.amber : root.tokens.muted
                font.pixelSize: 12
            }
            RowLayout {
                Layout.fillWidth: true
                Ui.Button {
                    objectName: "monitorMono"
                    text: root.mono ? "Revenir en stéréo" : "Écouter en mono"
                    enabled: root.connected
                    accent: root.mono
                    Accessible.checkable: true
                    Accessible.checked: root.mono
                    ToolTip.delay: 600
                    ToolTip.visible: hovered && !root.mono
                    ToolTip.text: "Écoute seule · aucun changement du mix ou du WAV"
                    onClicked: {
                        root.mono = !root.mono;
                        root.refresh(false);
                    }
                }
                Label {
                    Layout.fillWidth: true
                    Layout.leftMargin: 6
                    color: root.mono ? root.tokens.amber : root.tokens.muted
                    text: root.mono ? "MONO" : "STÉRÉO"
                    font.pixelSize: 11
                    font.bold: true
                }
                Ui.Button {
                    objectName: "monitorHold"
                    text: root.frozen ? (root.playing ? "Suivre le signal" : "Dernier relevé") : "Figer la vue"
                    enabled: root.frozen || (root.connected && root.view !== null)
                    highlighted: root.frozen
                    onClicked: {
                        root.frozen = !root.frozen;
                        if (!root.frozen)
                            root.showLatest();
                    }
                }
                Ui.Button {
                    objectName: "monitorReset"
                    text: "Remise à zéro"
                    enabled: root.view !== null
                    onClicked: root.refresh(true)
                }
            }
        }
    }
}
