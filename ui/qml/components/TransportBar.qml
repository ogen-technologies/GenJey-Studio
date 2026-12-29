pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "." as Ui

Rectangle {
    id: root
    required property var tokens
    required property var mixGestures
    property var project: ({})
    property var sessionState
    property var meters: null
    property var capture: ({})
    property var midi: ({})
    property var selectedTrack: null
    property bool browserShown: true
    property bool editorShown: true
    property bool mixerShown: false
    property bool mono: false
    property bool observing: false
    readonly property bool narrow: width < 1270
    readonly property bool compact: width < 1400
    readonly property bool showLabels: width >= 1590
    readonly property int buttonSize: narrow ? 32 : compact ? 34 : 38
    readonly property bool playing: !!(sessionState && sessionState.playing)
    readonly property bool exporting: !!(sessionState && sessionState.export_active)
    property var gainGesture: null
    property bool gainCancelled: false
    property bool gainKeyboard: false
    readonly property string engineStatus: sessionState ? String(sessionState.engine_status || "") : ""
    readonly property bool noOutput: /aucune sortie active|aucune sortie connectée|sans périphérique/i.test(engineStatus)
    readonly property bool audioActive: capture.audioReady === true && !noOutput && engineStatus.startsWith("JACK ")
    readonly property string audioSummary: {
        if (!engineStatus)
            return "Moteur en attente";
        if (engineStatus.includes("aucune sortie connectée"))
            return "Sortie non connectée";
        if (noOutput)
            return "Sans sortie audio";
        return audioActive ? "Audio actif" : "État audio…";
    }
    function gainContext() {
        return selectedTrack ? {
            track: String(selectedTrack.id),
            session: String(project.session),
            revision: String(project.revision),
            initial: selectedTrack.gain,
            token: mixGestures.begin(selectedTrack, "Gain", selectedTrack.gain)
        } : null;
    }
    function commitGain(context, pointerGesture) {
        // Ignore the subpixel rounding of a handle click. Keyboard edits retain
        // their exact step; dragging must travel at least one logical pixel.
        let minimum = pointerGesture ? (trackLevel.to - trackLevel.from) / Math.max(1, trackLevel.availableWidth - trackLevel.handle.width) : 0.0000001;
        if (!context)
            return;
        const next = trackLevel.value;
        if (selectedTrack && context.track === String(selectedTrack.id) && context.session === String(project.session)
                && context.revision === String(project.revision) && Math.abs(next - context.initial) > minimum)
            mixGestures.commit(context.token, next, () => root.command("track.gain", context.track, next, 0));
        else
            mixGestures.cancel(context.token);
    }
    function restoreGain() {
        trackLevel.value = Qt.binding(function () {
            return root.selectedTrack ? root.selectedTrack.gain : 1;
        });
    }
    function cancelGain() {
        if (gainGesture)
            mixGestures.cancel(gainGesture.token);
        gainGesture = null;
        gainCancelled = true;
        restoreGain();
    }
    Connections {
        target: root.mixGestures
        function onAborted(key) {
            if (root.gainGesture && root.gainGesture.token === key)
                root.cancelGain();
        }
    }
    onSelectedTrackChanged: if (gainGesture && (!selectedTrack || gainGesture.track !== String(selectedTrack.id)))
        cancelGain()
    onProjectChanged: if (gainGesture && (gainGesture.revision !== String(project.revision) || gainGesture.session !== String(project.session)))
        cancelGain()

    signal action(string command)
    signal exportMenuRequested(Item anchor)
    signal command(string id, string target, real first, real second)
    signal editorRequested
    signal mixerRequested
    signal browserRequested
    signal diagnosticRequested
    implicitHeight: 64
    color: root.tokens.panel
    Ui.MeterHistory {
        id: masterHistory
        master: true
        meters: root.meters
    }
    function bbt(beat) {
        let s = String(project.signature || "4/4").split("/");
        let unit = 4 / Number(s[1]);
        let bar = Number(s[0]) * unit;
        let p = Math.max(0, beat);
        const measure = Math.floor(p / bar) + 1;
        const pulse = Math.floor((p % bar) / unit) + 1;
        const tick = Math.floor((p % unit) / unit * 960) + 1;
        return String(measure).padStart(3, "0") + "." + String(pulse).padStart(2, "0") + "." + String(tick).padStart(3, "0");
    }
    component TransportButton: Ui.IconButton {
        implicitWidth: root.buttonSize
        implicitHeight: implicitWidth
        horizontalPadding: (implicitWidth - 20) / 2
        padding: horizontalPadding
        quiet: true
        iconColor: highlighted ? root.tokens.accent : root.tokens.text
        ToolTip.visible: hovered
        ToolTip.delay: 400
        ToolTip.text: Accessible.name
    }

    component PanelButton: Ui.Button {
        id: panelButton
        required property string symbol
        quiet: true
        implicitWidth: root.showLabels ? 97 : root.buttonSize
        implicitHeight: root.buttonSize
        horizontalPadding: 5
        Accessible.checkable: true
        Accessible.checked: highlighted
        ToolTip.visible: hovered
        ToolTip.delay: 400
        ToolTip.text: Accessible.name
        contentItem: Row {
            spacing: 6
            leftPadding: (width - 18 - (title.visible ? title.implicitWidth + spacing : 0)) / 2
            Ui.Icon {
                anchors.verticalCenter: parent.verticalCenter
                name: panelButton.symbol
                color: panelButton.highlighted ? root.tokens.accent : root.tokens.text
            }
            Text {
                id: title
                anchors.verticalCenter: parent.verticalCenter
                visible: root.showLabels
                text: panelButton.text
                font.pixelSize: 13
                color: panelButton.highlighted ? root.tokens.accent : root.tokens.text
                Accessible.ignored: true
            }
        }
    }

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: root.narrow ? 6 : root.compact ? 10 : 14
        anchors.rightMargin: anchors.leftMargin
        anchors.topMargin: 6
        anchors.bottomMargin: 6
        spacing: root.narrow ? 4 : root.compact ? 7 : root.showLabels ? 14 : 10

        TransportButton {
            objectName: "toggleBrowser"
            iconName: "folder"
            highlighted: root.browserShown
            onClicked: root.browserRequested()
            Accessible.name: root.browserShown ? "Masquer le navigateur" : "Afficher le navigateur"
            Accessible.checkable: true
            Accessible.checked: highlighted
        }

        Row {
            spacing: root.compact ? 2 : 4
            TransportButton {
                anchors.verticalCenter: parent.verticalCenter
                iconName: "back"
                onClicked: root.action("transport.stop")
                Accessible.name: "Arrêter et revenir au début"
                ToolTip.text: "Retour au début · Début"
            }
            TransportButton {
                objectName: "playButton"
                iconName: root.playing ? "pause" : "play"
                implicitWidth: root.compact ? 42 : 46
                padding: (implicitWidth - 26) / 2
                horizontalPadding: padding
                quiet: false
                accent: true
                iconColor: root.tokens.well
                onClicked: root.action("transport.toggle")
                Accessible.name: root.playing ? "Mettre en pause" : "Lire au curseur"
                ToolTip.text: Accessible.name + "\nEspace · Lecture ou arrêt avec retour au départ"
            }
            TransportButton {
                anchors.verticalCenter: parent.verticalCenter
                iconName: "stop"
                onClicked: root.action("transport.stop")
                Accessible.name: "Arrêter la lecture et revenir au début"
            }
            TransportButton {
                anchors.verticalCenter: parent.verticalCenter
                objectName: "captureButton"
                iconName: "record"
                iconColor: highlighted ? root.tokens.well : root.tokens.danger
                highlighted: root.capture.active === true
                accent: highlighted
                palette.highlight: root.tokens.danger
                onClicked: root.action("capture.panel")
                Accessible.name: highlighted ? "Prise en cours · ouvrir la capture" : "Choisir l’entrée et préparer l’enregistrement"
            }
        }

        Rectangle {
            Layout.fillHeight: true
            Layout.fillWidth: true
            Layout.minimumWidth: root.narrow ? 238 : 252
            Layout.preferredWidth: 276
            Layout.maximumWidth: 326
            radius: root.tokens.radius
            color: root.tokens.well

            RowLayout {
                anchors.fill: parent
                anchors.margins: 3
                anchors.leftMargin: 7
                spacing: root.narrow ? 3 : 6
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    spacing: 0
                    Text {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        horizontalAlignment: Text.AlignHCenter
                        text: root.bbt(root.sessionState ? root.sessionState.position : 0)
                        font.pixelSize: 21
                        font.weight: Font.DemiBold
                        font.features: ({ "tnum": 1 })
                        fontSizeMode: Text.HorizontalFit
                        minimumPixelSize: 12
                        color: root.tokens.accent
                        Accessible.name: "Position musicale " + text
                    }
                    Text {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        horizontalAlignment: Text.AlignHCenter
                        text: {
                            const position = root.sessionState ? root.sessionState.position : 0;
                            const ms = Math.round(Math.max(0, position) * 60000 / Number(root.project.tempo || 120));
                            return String(Math.floor(ms / 60000)).padStart(2, "0") + ":" + String(Math.floor(ms / 1000) % 60).padStart(2, "0") + "." + String(ms % 1000).padStart(3, "0");
                        }
                        font.pixelSize: 13
                        font.features: ({ "tnum": 1 })
                        color: root.tokens.muted
                        Accessible.name: "Position en minutes, secondes et millisecondes " + text
                    }
                }
                Rectangle {
                    implicitWidth: 1
                    implicitHeight: 34
                    color: root.tokens.border
                }
                ColumnLayout {
                    spacing: 0
                    Layout.preferredWidth: root.narrow ? 66 : 74
                    Ui.TextField {
                        id: tempo
                        objectName: "tempoField"
                        Layout.fillWidth: true
                        implicitHeight: 28
                        padding: 2
                        text: String(root.project.tempo || 120)
                        horizontalAlignment: Text.AlignHCenter
                        font.weight: Font.DemiBold
                        font.pixelSize: text.length > 5 ? 13 : 17
                        validator: RegularExpressionValidator {
                            regularExpression: /[0-9]{0,3}([.,][0-9]{0,3})?/
                        }
                        readonly property real bpm: Number(text.replace(",", "."))
                        readonly property bool inRange: bpm >= 20 && bpm <= 300
                        readonly property string editScope: String(root.project.session) + "/" + String(root.project.revision)
                        color: inRange ? root.tokens.text : root.tokens.danger
                        onEditScopeChanged: if (activeFocus)
                            restore()
                        function restore() {
                            text = Qt.binding(() => String(root.project.tempo || 120));
                        }
                        onEditingFinished: {
                            if (inRange && Math.abs(bpm - Number(root.project.tempo || 120)) > 0.000001)
                                root.command("transport.tempo", "", bpm, 0);
                            restore();
                        }
                        onAccepted: root.forceActiveFocus()
                        Keys.onEscapePressed: {
                            restore();
                            root.forceActiveFocus();
                        }
                        Accessible.name: "Tempo en BPM"
                        Accessible.description: "20 à 300 BPM · Entrée valide, Échap annule"
                        ToolTip.visible: hovered || (activeFocus && !inRange)
                        ToolTip.delay: 400
                        ToolTip.text: Accessible.description
                    }
                    Label {
                        Layout.alignment: Qt.AlignHCenter
                        text: "BPM"
                        font.pixelSize: 11
                        color: root.tokens.muted
                        Accessible.ignored: true
                    }
                }
                Ui.Button {
                    id: signature
                    objectName: "clockButton"
                    implicitWidth: root.narrow ? 50 : 56
                    Layout.fillHeight: true
                    quiet: true
                    padding: 2
                    horizontalPadding: 2
                    text: root.project.signature || "4/4"
                    onClicked: root.action("transport.meter")
                    Accessible.name: "Mesure " + text + " · modifier la métrique et le métronome"
                    ToolTip.visible: hovered
                    ToolTip.delay: 400
                    ToolTip.text: Accessible.name
                    contentItem: ColumnLayout {
                        spacing: 0
                        Text {
                            Layout.alignment: Qt.AlignHCenter
                            text: signature.text
                            font.pixelSize: 16
                            font.weight: Font.DemiBold
                            color: root.tokens.text
                            Accessible.ignored: true
                        }
                        Text {
                            Layout.alignment: Qt.AlignHCenter
                            text: "Mesure"
                            font.pixelSize: 11
                            color: root.tokens.muted
                            Accessible.ignored: true
                        }
                    }
                }
            }
        }

        Row {
            spacing: 2
            TransportButton {
                iconName: "loop"
                highlighted: !!(root.sessionState && root.sessionState.looping)
                onClicked: root.action("transport.loop")
                Accessible.name: highlighted ? "Désactiver la boucle du projet" : "Activer la boucle du projet"
                Accessible.checkable: true
                Accessible.checked: highlighted
            }
            TransportButton {
                iconName: "metronome"
                highlighted: !!(root.capture.clock && root.capture.clock.enabled)
                onClicked: root.action("transport.metronome")
                Accessible.name: "Configurer le métronome · " + (highlighted ? "actif" : "inactif")
            }
        }

        Ui.Button {
            objectName: "monitorButton"
            visible: root.width >= 1360
            text: root.mono ? "Mono" : root.showLabels ? "Écoute  F9" : "F9"
            horizontalPadding: 6
            highlighted: root.observing
            accent: root.mono
            Accessible.name: "Moniteur du master · spectre, sonie et écoute mono (F9)"
            ToolTip.visible: hovered
            ToolTip.text: Accessible.name
            onClicked: root.action("project.monitor")
        }
        Ui.StereoMeter {
            objectName: "masterMeter"
            tokens: root.tokens
            history: masterHistory
            channelName: "Master avant métronome"
            mono: root.mono
            ToolTip.text: channelName + " · F9 pour le spectre et l’écoute mono.\n" + Accessible.description + "\nCliquer pour remettre les crêtes à zéro."
            Layout.fillWidth: true
            Layout.preferredWidth: 180
            Layout.minimumWidth: root.narrow ? 106 : 116
            Layout.fillHeight: true
        }

        ColumnLayout {
            visible: !!root.selectedTrack
            Layout.fillWidth: true
            Layout.minimumWidth: root.narrow ? 108 : 110
            Layout.preferredWidth: 148
            Layout.maximumWidth: 218
            spacing: 0
            RowLayout {
                Layout.fillWidth: true
                spacing: 4
                Rectangle {
                    implicitWidth: 4
                    implicitHeight: 12
                    radius: 2
                    color: root.selectedTrack && root.selectedTrack.color || root.tokens.accent
                }
                Label {
                    id: trackName
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    text: root.selectedTrack ? root.selectedTrack.name : ""
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    font.pixelSize: 12
                    font.weight: Font.DemiBold
                    color: root.tokens.text
                    Accessible.ignored: true
                    HoverHandler {
                        id: nameHover
                    }
                }
                Label {
                    id: gainLabel
                    text: {
                        if (trackLevel.value <= 0)
                            return "−∞ dB";
                        const db = 20 * Math.log10(trackLevel.value);
                        return (db > 0.05 ? "+" : "") + db.toFixed(1) + " dB";
                    }
                    font.pixelSize: 11
                    font.features: ({ "tnum": 1 })
                    color: root.tokens.muted
                    Accessible.ignored: true
                }
            }
            Ui.Slider {
                id: trackLevel
                objectName: "trackLevel"
                enabled: !root.mixGestures.armed
                Layout.fillWidth: true
                from: 0
                to: 4
                stepSize: 0.01
                value: root.selectedTrack ? root.selectedTrack.gain : 1
                onPressedChanged: {
                    if (pressed) {
                        root.gainCancelled = false;
                        root.gainGesture = root.gainContext();
                        if (!root.gainGesture || !root.gainGesture.token)
                            root.cancelGain();
                    } else {
                        let g = root.gainGesture;
                        root.gainGesture = null;
                        if (!root.gainCancelled)
                            root.commitGain(g, !root.gainKeyboard);
                        root.gainKeyboard = false;
                        root.restoreGain();
                    }
                }
                // Escape ends the gesture before Qt releases the mouse grab.
                // Ignore any final movement and keep the canonical gain visible.
                onMoved: {
                    if (root.gainCancelled)
                        root.restoreGain();
                    else if (root.gainGesture) {
                        if (!root.mixGestures.update(root.gainGesture.token, value))
                            root.cancelGain();
                    } else if (!pressed)
                        root.commitGain(root.gainContext());
                }
                onActiveFocusChanged: if (!activeFocus && root.gainGesture) root.cancelGain()
                onVisibleChanged: if (!visible && root.gainGesture) root.cancelGain()
                Keys.onShortcutOverride: event => {
                    if (root.gainGesture && (event.key === Qt.Key_Escape || event.matches(StandardKey.Undo)))
                        event.accepted = true;
                }
                Keys.onPressed: function (event) {
                    if (root.gainGesture && event.matches(StandardKey.Undo)) {
                        root.cancelGain();
                        event.accepted = true;
                        return;
                    }
                    if ([Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down, Qt.Key_Home, Qt.Key_End].indexOf(event.key) >= 0) {
                        root.gainCancelled = false;
                        root.gainKeyboard = true;
                    }
                    event.accepted = false;
                }
                Keys.onEscapePressed: function (event) {
                    root.cancelGain();
                    event.accepted = true;
                }
                hoverEnabled: true
                Accessible.name: "Gain de la piste " + trackName.text + ", " + gainLabel.text
                Accessible.description: root.mixGestures.hint(root.selectedTrack, "Gain") + " · Flèches pour régler, Échap pour annuler"
                ToolTip.visible: hovered || pressed || (trackName.truncated && nameHover.hovered)
                ToolTip.delay: pressed ? 0 : 400
                ToolTip.text: Accessible.name + "\n" + Accessible.description
            }
        }

        Ui.Button {
            id: audioState
            objectName: "engineStatusButton"
            implicitWidth: root.narrow ? 56 : root.compact ? 138 : 158
            implicitHeight: 44
            padding: 3
            horizontalPadding: 3
            quiet: true
            text: root.audioSummary
            onClicked: root.diagnosticRequested()
            ToolTip.visible: hovered
            ToolTip.delay: 400
            ToolTip.text: root.engineStatus || text
            Accessible.name: text + " · ouvrir le diagnostic audio"
            Accessible.description: ToolTip.text
            contentItem: ColumnLayout {
                spacing: 1
                RowLayout {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.fillWidth: false
                    Layout.maximumWidth: audioState.availableWidth
                    spacing: 5
                    Rectangle {
                        implicitWidth: 7
                        implicitHeight: 7
                        radius: 4
                        color: root.audioActive ? root.tokens.success : root.noOutput ? root.tokens.amber : root.tokens.muted
                    }
                    Text {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        text: root.narrow ? "Audio" : audioState.text
                        color: root.tokens.text
                        font.pixelSize: 12
                        font.weight: Font.DemiBold
                        fontSizeMode: Text.HorizontalFit
                        minimumPixelSize: 10
                        Accessible.ignored: true
                    }
                }
                Text {
                    Layout.alignment: Qt.AlignHCenter
                    text: root.narrow ? (root.audioActive ? "Actif" : root.noOutput ? "Inactif" : "État") : "Diagnostic audio"
                    font.pixelSize: 11
                    color: root.tokens.muted
                    Accessible.ignored: true
                }
            }
        }

        Row {
            spacing: 2
            Ui.Button {
                objectName: "liveMidiButton"
                implicitWidth: root.narrow ? 44 : 48
                implicitHeight: root.buttonSize
                horizontalPadding: 3
                quiet: true
                text: "MIDI"
                highlighted: !!(root.midi.recording && root.midi.recording.active)
                onClicked: root.action("midi.live")
                Accessible.name: highlighted ? "Prise MIDI en cours · ouvrir le MIDI live" : "Configurer le MIDI live"
                ToolTip.visible: hovered
                ToolTip.delay: 400
                ToolTip.text: Accessible.name
            }
            PanelButton {
                text: "Éditeur"
                symbol: "editor"
                highlighted: root.editorShown
                onClicked: root.editorRequested()
                Accessible.name: highlighted ? "Masquer l’éditeur" : "Afficher l’éditeur"
            }
            PanelButton {
                objectName: "mixerButton"
                text: "Mixeur"
                symbol: "mixer"
                highlighted: root.mixerShown
                onClicked: root.mixerRequested()
                Accessible.name: root.mixerShown ? "Ramener Pistes et effets au premier plan (F8)" : "Ouvrir la fenêtre Pistes et effets (F8)"
            }
        }

        Ui.Button {
            objectName: "masteringButton"
            enabled: !root.exporting || !!root.sessionState.master_stage
            text: root.narrow ? "Master" : "Mastering"
            implicitWidth: root.narrow ? 58 : 84
            implicitHeight: 36
            horizontalPadding: 4
            highlighted: true
            onClicked: root.action("project.mastering")
            Accessible.name: "Mastering automatique · F7"
            ToolTip.visible: hovered || visualFocus
            ToolTip.text: Accessible.name
        }
        Row {
            spacing: 1
            enabled: !root.exporting
            Ui.Button {
                objectName: "exportButton"
                implicitWidth: root.narrow ? 79 : root.compact ? 83 : 97
                implicitHeight: 36
                horizontalPadding: 4
                font.weight: Font.DemiBold
                text: "Exporter"
                onClicked: root.action("project.exportConfigured")
                Accessible.name: "Exporter l’arrangement en WAV"
                ToolTip.visible: hovered
                ToolTip.delay: 400
                ToolTip.text: "Exporter en WAV · Ctrl+E"
            }
            TransportButton {
                id: exportMenuButton
                objectName: "exportMenuButton"
                iconName: "chevronDown"
                implicitWidth: 32
                implicitHeight: 36
                padding: 9
                horizontalPadding: 7
                quiet: false
                onClicked: root.exportMenuRequested(exportMenuButton)
                Accessible.name: "Autres options d’export · pistes séparées, copie autonome ou MIDI"
            }
        }
    }
}
