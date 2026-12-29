pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "liveMidiDialog"
    title: "MIDI · ports et prises"
    modal: true
    width: Math.min(780, parent ? parent.width - 40 : 780)
    height: Math.min(580, parent ? parent.height - 42 : 580)
    palette.window: tokens.panel
    palette.base: tokens.background
    palette.button: tokens.surface
    palette.buttonText: tokens.text
    palette.text: tokens.text
    palette.windowText: tokens.text
    palette.placeholderText: tokens.muted
    palette.highlight: tokens.accent
    palette.highlightedText: tokens.background
    palette.mid: tokens.border
    standardButtons: Dialog.Close
    onOpened: {
        standardButton(Dialog.Close).text = "Fermer";
        if (recording.review)
            tabs.currentIndex = 2;
    }
    required property var state
    required property var tokens
    property string status: ""
    property string chosenSource: ""
    property string chosenTarget: ""
    property string chosenDestination: ""
    property string outputTrack: ""
    readonly property var recording: state.recording || ({})
    readonly property var output: state.output || ({})
    readonly property bool reviewing: recording.review === true
    readonly property bool activeInput: state.phase === "Active" && chosenTarget === state.target && chosenSource === state.source && channels.currentIndex === (state.channel || 0)
    readonly property var passes: recording.passes || []
    readonly property var channelNames: Array.from({length: 16}, (_, i) => "Canal " + (i + 1))
    property int selectedPass: -1
    property var ports: []
    property var destinations: []
    property var targetOptions: []
    property string portsKey: ""
    property string destinationsKey: ""
    property string targetsKey: ""
    onReviewingChanged: {
        selectedPass = -1;
        if (reviewing && tabs)
            tabs.currentIndex = 2;
    }
    onStateChanged: {
        // Transport counters change frequently. Keep native port models
        // stable while a user is navigating an open list.
        let nextPorts = JSON.stringify(state.ports || []);
        let nextTargets = JSON.stringify(state.targets || []);
        let nextDestinations = JSON.stringify((state.output || {}).ports || []);
        if (nextPorts !== portsKey) {
            portsKey = nextPorts;
            ports = state.ports || [];
        }
        if (nextTargets !== targetsKey) {
            targetsKey = nextTargets;
            targetOptions = state.targets || [];
        }
        if (nextDestinations !== destinationsKey) {
            destinationsKey = nextDestinations;
            destinations = (state.output || {}).ports || [];
        }
    }
    signal command(string id, string target, real first, real second)
    function activateChosen() {
        let source = chosenSource.split(":");
        if (source.length !== 2 || chosenTarget === "")
            return;
        let suffix = channels.currentIndex > 0 ? "#" + channels.currentIndex : "";
        command("midi.activate", chosenTarget + suffix, Number(source[0]), Number(source[1]));
    }
    function number(text) {
        return text.trim() === "" ? NaN : Number(text.trim().replace(",", "."));
    }
    function startRecording() {
        let measures = [0, 1, 2, 4][countIn.currentIndex];
        let request = {target: chosenTarget, countIn: measures};
        if (punch.checked) {
            request.punchStart = number(punchStart.text);
            request.punchEnd = number(punchEnd.text);
        }
        let advanced = punch.checked || measures !== 0 || recording.loopActive || preview.checked;
        command("midi.record_start", advanced ? JSON.stringify(request) : chosenTarget, 0, 0);
    }
    function nameFor(target) {
        let item = targetOptions.find(t => t.id === target);
        return item ? item.name : "—";
    }

    component Choice: Ui.ComboBox {
        id: choice
        required property string chosen
        required property string hint
        property bool port: false
        Layout.fillWidth: true
        Layout.minimumWidth: 100
        textRole: "name"
        valueRole: "id"
        currentIndex: -1
        function label(entry) {
            return entry.name + (port ? " · " + entry.id : "");
        }
        displayText: {
            if (chosen === "")
                return hint;
            let entry = (model || []).find(p => p.id === chosen);
            return entry ? label(entry) : "Choix indisponible, sélectionner à nouveau";
        }
        Accessible.name: hint
        optionLabels: (model || []).map(entry => choice.label(entry))
    }
    component Detail: Label {
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        textFormat: Text.PlainText
        wrapMode: Text.Wrap
        color: root.tokens.muted
        Accessible.name: text
    }
    contentItem: ColumnLayout {
        spacing: 8
        RowLayout {
            Layout.fillWidth: true
            TabBar {
                id: tabs
                Layout.fillWidth: true
                Ui.TabButton { text: "Entrée et prise"; objectName: "midiInputTab" }
                Ui.TabButton { text: "Sortie"; objectName: "midiOutputTab" }
                Ui.TabButton { text: root.reviewing ? "Passes •" : "Passes"; objectName: "midiTakesTab" }
            }
            Ui.Button {
                objectName: "liveMidiDiscover"
                text: "Actualiser"
                onClicked: root.command("midi.discover", "", 0, 0)
                Accessible.name: "Actualiser les ports MIDI ALSA d’entrée et de sortie"
            }
            Ui.Button {
                objectName: "liveMidiPanic"
                text: "Panique"
                onClicked: root.command("midi.panic", "", 0, 0)
                Accessible.name: "Couper les voix et désactiver les deux ports MIDI"
                ToolTip.visible: hovered
                ToolTip.text: Accessible.name + " · Ctrl+Alt+P"
            }
        }
        Detail {
            text: "Ajoutez un synthétiseur, un sampler ou une batterie pour choisir une piste instrument."
            color: root.tokens.amber
            visible: !root.targetOptions.length
        }
        StackLayout {
            currentIndex: tabs.currentIndex
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 120
            Ui.ScrollView {
                id: details
                objectName: "liveMidiDetails"
                clip: true
                contentWidth: availableWidth
                ColumnLayout {
                    width: details.availableWidth
                    spacing: 7
                    Detail {
                        text: "Monitoring · notes, contrôleurs et pédale CC64"
                        color: root.tokens.accent
                        font.bold: true
                    }
                    RowLayout {
                        Choice {
                            objectName: "liveMidiSources"
                            model: root.ports
                            port: true
                            chosen: root.chosenSource
                            hint: "Choisir une source ALSA"
                            onActivated: root.chosenSource = currentValue
                        }
                        Ui.ComboBox {
                            id: channels
                            objectName: "liveMidiInChannel"
                            model: ["Tous les canaux"].concat(root.channelNames)
                            Layout.preferredWidth: 152
                            Accessible.name: "Canal de réception"
                        }
                    }
                    RowLayout {
                        Choice {
                            objectName: "liveMidiTargets"
                            model: root.targetOptions
                            chosen: root.chosenTarget
                            hint: "Choisir une piste instrument"
                            onActivated: root.chosenTarget = currentValue
                        }
                        Ui.Button {
                            objectName: "liveMidiActivate"
                            text: "Activer le monitoring"
                            enabled: !root.recording.busy && root.state.canActivate === true && root.ports.some(p => p.id === root.chosenSource) && root.targetOptions.some(t => t.id === root.chosenTarget)
                            onClicked: root.activateChosen()
                            Accessible.description: "Souscrire la source choisie et attendre la confirmation du moteur audio"
                        }
                        Ui.Button {
                            objectName: "liveMidiDisable"
                            text: "Couper l’entrée"
                            onClicked: root.command("midi.disable", "", 0, 0)
                        }
                    }
                    Detail {
                        text: root.state.detail || (root.state.phase === "Active" ? "Monitoring actif" : "Aucune entrée active")
                        color: root.state.phase === "Active" ? root.tokens.accent : root.tokens.text
                    }
                    Detail {
                        objectName: "liveMidiMonitoringDescription"
                        Layout.maximumWidth: details.availableWidth
                        text: (root.state.source || "Aucune source") + " · " + (root.state.channel ? "canal " + root.state.channel : "tous canaux") + " → " + (root.state.targetName || "aucune destination") + "  ·  " + (root.state.received || 0) + " événements reçus  ·  " + (root.state.controllers || 0) + " CC" + (root.state.lastCc ? "  ·  CC" + root.state.lastCc.controller + " = " + root.state.lastCc.value + " (canal " + root.state.lastCc.channel + ")" : "") + "\nLa sélection d’un clip ne change pas la piste de monitoring."
                    }
                    Detail {
                        visible: root.state.canActivate !== true
                        text: root.state.activationReason || "Le monitoring attend une sortie audio active et le projet adopté par le moteur."
                    }
                    Rectangle { Layout.fillWidth: true; height: 1; color: root.tokens.border }
                    Detail {
                        text: "Prise MIDI · " + (root.recording.loopActive ? "boucle du transport, une passe par tour" : "depuis la position du transport")
                        color: root.tokens.accent
                        font.bold: true
                    }
                    RowLayout {
                        enabled: !root.recording.busy
                        Label { text: "Décompte" }
                        Ui.ComboBox {
                            id: countIn
                            objectName: "midiCountIn"
                            model: ["Aucun", "1 mesure", "2 mesures", "4 mesures"]
                            Accessible.name: "Décompte avant enregistrement"
                        }
                        CheckBox {
                            id: punch
                            objectName: "midiPunch"
                            text: "Punch"
                            Accessible.name: "Ne retenir que la plage de beats indiquée"
                        }
                        Ui.TextField {
                            id: punchStart
                            objectName: "midiPunchStart"
                            enabled: punch.checked
                            text: "0"
                            Accessible.name: "Début du punch en beats absolus"
                        }
                        Label { text: "à" }
                        Ui.TextField {
                            id: punchEnd
                            objectName: "midiPunchEnd"
                            enabled: punch.checked
                            text: "4"
                            Accessible.name: "Fin du punch en beats absolus"
                        }
                        Label { text: "beats" }
                    }
                    RowLayout {
                        Ui.Button {
                            id: record
                            objectName: "midiRecordingStart"
                            text: "Enregistrer le MIDI"
                            readonly property bool validPunch: !punch.checked || (root.number(punchStart.text) >= 0 && root.number(punchEnd.text) > root.number(punchStart.text) && root.number(punchEnd.text) <= 32000)
                            enabled: root.recording.canArm === true && root.activeInput && validPunch && !root.recording.busy
                            onClicked: root.startRecording()
                            Accessible.description: "Armer au prochain bloc et démarrer la lecture depuis la position courante"
                        }
                        Ui.Button {
                            objectName: "midiRecordingStop"
                            text: "Terminer la prise"
                            enabled: root.recording.active === true
                            onClicked: root.command("midi.record_stop", "", 0, 0)
                        }
                        CheckBox {
                            id: preview
                            objectName: "midiReviewLinear"
                            text: "Valider avant import"
                            enabled: !root.recording.busy && !root.recording.loopActive && !punch.checked && countIn.currentIndex === 0
                        }
                    }
                    Detail {
                        text: !record.validPunch ? "Saisissez une plage de punch croissante en beats du projet." : (punch.checked || countIn.currentIndex !== 0 || root.recording.loopActive || preview.checked) ? "Choisissez une passe dans l’onglet Passes après la prise." : "La prise crée un motif indépendant à l’arrêt. Relâchez les touches avant l’armement."
                    }
                    Detail {
                        objectName: "midiRecordingDetail"
                        text: root.recording.detail || "Aucune prise MIDI"
                        color: root.tokens.text
                    }
                    Detail {
                        text: (root.recording.capturedBlocks || "0") + " blocs capturés · journal écrit " + (root.recording.writtenSequence || "0") + " · journal durable " + (root.recording.durableSequence || "0")
                    }
                }
            }
            ColumnLayout {
                spacing: 10
                Detail {
                    text: "Sortie du séquenceur vers un appareil MIDI"
                    color: root.tokens.accent
                    font.bold: true
                }
                Detail {
                    text: "Seule la piste choisie envoie ses notes et ses contrôleurs sur ce canal. Le jeu reçu au clavier reste dans le monitoring."
                }
                Choice {
                    objectName: "midiOutputTracks"
                    model: root.targetOptions
                    chosen: root.outputTrack
                    hint: "Piste instrument à envoyer"
                    onActivated: root.outputTrack = currentValue
                }
                RowLayout {
                    Choice {
                        objectName: "midiOutputPorts"
                        model: root.destinations
                        port: true
                        chosen: root.chosenDestination
                        hint: "Destination ALSA"
                        onActivated: root.chosenDestination = currentValue
                    }
                    Ui.ComboBox {
                        id: outChannel
                        objectName: "midiOutputChannel"
                        model: root.channelNames
                        currentIndex: -1
                        displayText: currentIndex < 0 ? "Choisir le canal" : currentText
                        Layout.preferredWidth: 165
                        Accessible.name: "Canal d’émission"
                    }
                }
                RowLayout {
                    Ui.Button {
                        objectName: "midiOutputActivate"
                        text: "Connecter la sortie"
                        enabled: root.output.canActivate === true && outChannel.currentIndex >= 0 && root.destinations.some(p => p.id === root.chosenDestination) && root.targetOptions.some(t => t.id === root.outputTrack)
                        onClicked: {
                            let dest = root.destinations.find(p => p.id === root.chosenDestination);
                            if (dest)
                                root.command("midi.output.activate", root.outputTrack + "#" + (outChannel.currentIndex + 1), dest.client, dest.port);
                        }
                    }
                    Ui.Button {
                        objectName: "midiOutputDisable"
                        text: "Couper la sortie"
                        onClicked: root.command("midi.output.disable", "", 0, 0)
                    }
                }
                Detail {
                    objectName: "midiOutputDetail"
                    text: root.output.detail || (root.output.phase === "Active" ? "Sortie MIDI active" : "Aucune sortie MIDI active")
                    color: root.output.phase === "Active" ? root.tokens.accent : root.tokens.text
                }
                Detail {
                    visible: root.output.phase === "Active"
                    text: root.nameFor(root.output.target) + " → " + (root.output.destination || "—") + " · canal " + (root.output.channel || "—") + " · " + (root.output.sent || 0) + " messages envoyés"
                }
                Detail {
                    visible: root.output.discoveryComplete === true && !root.destinations.length
                    text: "Aucune destination disponible. Connectez l’appareil puis actualisez les ports."
                }
                Item { Layout.fillHeight: true }
            }
            ColumnLayout {
                spacing: 8
                Detail {
                    text: root.reviewing ? "Choisissez la passe à importer en une opération annulable." : "Journal de la prise MIDI"
                    color: root.tokens.accent
                    font.bold: true
                }
                Detail {
                    text: root.recording.detail || "Vous pouvez rouvrir le dossier d’une prise réalisée sur cette piste."
                    color: root.tokens.text
                }
                ListView {
                    objectName: "midiRecordingPasses"
                    visible: root.reviewing
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.minimumHeight: 64
                    clip: true
                    model: root.passes
                    ScrollBar.vertical: Ui.ScrollBar {}
                    delegate: ItemDelegate {
                        required property var modelData
                        width: ListView.view.width - 16
                        highlighted: root.selectedPass === modelData.index
                        text: "Passe " + modelData.number + "  ·  " + Number(modelData.start).toFixed(3) + " à " + Number(modelData.end).toFixed(3) + " beats  ·  " + modelData.notes + (modelData.notes === 1 ? " note  ·  " : " notes  ·  ") + modelData.controllers + " CC" + (modelData.partial ? "  ·  partielle" : "")
                        onClicked: root.selectedPass = modelData.index
                        Keys.onReturnPressed: root.selectedPass = modelData.index
                        Accessible.name: text
                    }
                }
                RowLayout {
                    visible: root.reviewing
                    Ui.Button {
                        text: "Importer cette passe"
                        objectName: "midiApplyPass"
                        accent: true
                        enabled: root.passes.some(p => p.index === root.selectedPass)
                        onClicked: root.command("midi.record_apply", String(root.selectedPass), 0, 0)
                    }
                    Ui.Button {
                        text: "Écarter la prise"
                        objectName: "midiDiscardPass"
                        onClicked: root.command("midi.record_discard", "", 0, 0)
                    }
                }
                Detail {
                    text: root.recording.journal ? "Dernière prise · " + root.recording.journal : "Saisissez le nom du dossier midi-… du projet."
                    maximumLineCount: 3
                    elide: Text.ElideMiddle
                }
                RowLayout {
                    enabled: !root.recording.busy && !root.reviewing
                    Ui.TextField {
                        id: journal
                        objectName: "midiJournalPath"
                        Layout.fillWidth: true
                        placeholderText: root.recording.journal || "Dossier de prise midi-…"
                        Accessible.name: "Journal de prise MIDI à récupérer"
                    }
                    Ui.Button {
                        text: root.recording.recovering ? "Lecture…" : "Récupérer"
                        objectName: "midiRecoverPass"
                        enabled: journal.text.trim() !== "" || !!root.recording.journal
                        onClicked: root.command("midi.record_recover", journal.text.trim() || root.recording.journal, 0, 0)
                    }
                }
                Item { visible: !root.reviewing; Layout.fillHeight: true }
            }
        }
        Detail {
            text: root.status
            visible: text.length > 0
            maximumLineCount: 2
            elide: Text.ElideRight
            ToolTip.visible: statusHover.hovered && truncated
            ToolTip.text: text
            HoverHandler { id: statusHover }
        }
    }
}
