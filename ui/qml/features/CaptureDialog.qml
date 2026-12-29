import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "captureDialog"
    title: "Prise audio et monitoring"
    modal: true
    width: Math.min(640, parent.width - 40)
    height: Math.min(620, parent.height - 60)
    required property var state
    required property var tokens
    property string leftPort: ""
    property string rightPort: ""
    property string trackId: ""
    property string capturedGeneration: ""
    property var ports: []
    property var targets: []
    property string portsKey: ""
    property string targetsKey: ""
    // Shared presentation for this panel and the transport; no device clock is
    // substituted for the fixed sample rate of the current/last recording.
    readonly property string capturedDuration: formatDuration(state.captured || 0, state.sampleRate || 0)
    readonly property string recordingStatus: statusForCapture(state)
    readonly property string recordingDestination: destinationForCapture(state)
    readonly property bool synchronizing: Number(state.pendingDurableFrames || 0) > 0
    function formatDuration(frames, sampleRate) {
        let count = Number(frames), rate = Number(sampleRate);
        if (!Number.isFinite(count) || count < 0 || !Number.isFinite(rate) || rate <= 0)
            return "—";
        let milliseconds = Math.floor(count * 1000 / rate);
        let hours = Math.floor(milliseconds / 3600000);
        let minutes = Math.floor(milliseconds / 60000) % 60;
        let seconds = Math.floor(milliseconds / 1000) % 60;
        function padded(value, digits) {
            return String(value).padStart(digits, "0");
        }
        return (hours > 0 ? padded(hours, 2) + ":" : "") + padded(minutes, 2) + ":" + padded(seconds, 2) + "." + padded(milliseconds % 1000, 3);
    }
    function statusForCapture(viewState) {
        if (viewState.publishing === true)
            return "Publication de la prise…";
        if (viewState.active !== true)
            return "Prise prête à préparer";
        if (viewState.ending === true)
            return "Finalisation de la prise…";
        if (viewState.recordingPhase === "Counting")
            return "Décompte…";
        if (viewState.recordingPhase === "Waiting")
            return "Pré-roll / attente…";
        return Number(viewState.captured || 0) > 0 ? "● Capture en cours" : "Armement en attente…";
    }
    function destinationForCapture(viewState) {
        let destination = viewState.targetTrack;
        return destination ? "Piste : " + String(destination.name || destination.id) : "Aucune destination active";
    }
    signal command(string id, string payload)
    onOpened: {
        capturedGeneration = String(state.generation);
    }
    onStateChanged: {
        if (opened && capturedGeneration !== "" && capturedGeneration !== String(state.generation)) {
            trackId = "";
            close();
        }
        let p = JSON.stringify(state.ports || []), t = JSON.stringify(state.targets || []);
        if (p !== portsKey) {
            portsKey = p;
            ports = (state.ports || []).map(name => ({
                        name: name
                    }));
        }
        if (t !== targetsKey) {
            targetsKey = t;
            targets = state.targets || [];
        }
    }
    function numeric(field) {
        if (field.text.trim() === "" || !field.acceptableInput)
            return null;
        let value = Number(field.text.trim().replace(",", "."));
        return Number.isFinite(value) ? value : null;
    }
    readonly property bool validPreparation: !prepared.checked || ((state.looping || numeric(recordBeat) !== null) && (!punch.checked || (state.looping ? numeric(punchStart) !== null && numeric(punchEnd) !== null && numeric(punchEnd) > numeric(punchStart) : numeric(endBeat) !== null && numeric(endBeat) > numeric(recordBeat))))
    function payload(includePreparation) {
        if (includePreparation && !validPreparation)
            return "";
        return JSON.stringify({
            generation: capturedGeneration,
            track: trackId,
            left: leftPort,
            right: channel.currentIndex === 2 ? rightPort : null,
            channels: ["MonoLeft", "MonoRight", "Stereo"][channel.currentIndex],
            preparation: includePreparation && prepared.checked ? {
                lead: ["none", "countIn", "preRoll"][lead.currentIndex],
                bars: lead.currentIndex === 0 ? 0 : bars.value,
                recordBeat: root.state.looping ? Number(root.state.loopStartBeat || 0) : numeric(recordBeat),
                endBeat: !root.state.looping && punch.checked ? numeric(endBeat) : null,
                punch: root.state.looping && punch.checked ? {
                    startBeat: numeric(punchStart),
                    endBeat: numeric(punchEnd)
                } : null
            } : null
        });
    }
    readonly property bool chosen: trackId !== "" && (state.targets || []).some(t => t.id === trackId) && (state.ports || []).indexOf(leftPort) >= 0 && (channel.currentIndex !== 2 || (state.ports || []).indexOf(rightPort) >= 0)
    // Recording actions stay reachable while configuration/details scroll.
    footer: Item {
        implicitHeight: 46
        RowLayout {
            anchors.fill: parent
            anchors.margins: 8
            spacing: 8
            Ui.Button {
                objectName: "capturePlay"
                text: root.state.playing ? "Pause" : "Lire"
                enabled: root.state.audioReady === true
                onClicked: root.command("transport.toggle", "")
                Accessible.name: "Lire ou mettre en pause avant la capture"
            }
            Ui.Button {
                objectName: "captureStart"
                text: prepared.checked ? "Armer et démarrer" : "Enregistrer"
                enabled: root.chosen && root.validPreparation && (prepared.checked ? (root.state.canArm === true && (lead.currentIndex === 0 || !root.state.playing)) : root.state.canRecord === true)
                onClicked: root.command("capture.start", root.payload(true))
                Accessible.description: root.state.looping ? "Enregistrer chaque passage de la boucle comme une prise" : "Enregistrer une prise brute pendant la lecture"
            }
            Ui.Button {
                objectName: "captureStop"
                text: "Terminer la prise"
                enabled: root.state.active === true && root.state.ending !== true
                onClicked: root.command("capture.stop", "")
                Accessible.name: "Terminer la prise et conserver les frames valides"
            }
            Item {
                Layout.fillWidth: true
            }
            Ui.Button {
                objectName: "captureClose"
                text: "Fermer"
                onClicked: root.close()
                Accessible.name: "Fermer le panneau de prise audio"
                Accessible.description: "La capture et le monitoring conservent leur état"
            }
        }
    }
    contentItem: Ui.ScrollView {
        id: details
        clip: true
        contentWidth: availableWidth
        ColumnLayout {
            width: details.availableWidth
            spacing: 8
            RowLayout {
                Layout.fillWidth: true
                Label {
                    objectName: "captureStatus"
                    Layout.fillWidth: true
                    textFormat: Text.PlainText
                    text: root.recordingStatus
                    color: root.state.active && !root.state.ending ? root.tokens.danger : root.tokens.text
                    Accessible.name: text
                }
                Label {
                    objectName: "captureDuration"
                    textFormat: Text.PlainText
                    text: root.capturedDuration
                    font.bold: true
                    Accessible.name: "Durée capturée " + text
                }
            }
            Label {
                objectName: "captureDestination"
                visible: root.state.targetTrack !== null && root.state.targetTrack !== undefined
                Layout.fillWidth: true
                textFormat: Text.PlainText
                elide: Text.ElideRight
                text: root.recordingDestination
                Accessible.name: text
            }
            Label {
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                text: "La prise conserve l’entrée brute. Le monitoring passe par les inserts, le fader et la sortie de la piste. Sélectionner un clip ne change aucune entrée."
                Accessible.name: text
            }
            RowLayout {
                Layout.fillWidth: true
                Ui.ComboBox {
                    id: channel
                    objectName: "captureChannels"
                    model: ["Mono — port gauche", "Mono — port droit", "Stéréo — deux ports"]
                    enabled: root.state.canConfigure === true
                    Accessible.name: "Canaux de capture"
                    Layout.fillWidth: true
                }
                Ui.Button {
                    objectName: "captureDiscover"
                    text: "Actualiser entrées"
                    onClicked: root.command("capture.discover", "")
                }
            }
            Ui.ComboBox {
                id: left
                objectName: "captureLeft"
                Layout.fillWidth: true
                model: root.ports
                textRole: "name"
                currentIndex: -1
                enabled: root.state.canConfigure === true
                displayText: root.leftPort || "Choisir le port audio JACK"
                Accessible.name: "Source audio gauche ou mono, nom de port JACK"
                contentItem: Label {
                    text: left.displayText
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: root.tokens.text
                }
                onActivated: root.leftPort = root.ports[currentIndex].name
            }
            Ui.ComboBox {
                id: right
                objectName: "captureRight"
                Layout.fillWidth: true
                model: root.ports
                textRole: "name"
                currentIndex: -1
                visible: channel.currentIndex === 2
                enabled: root.state.canConfigure === true
                displayText: root.rightPort || "Choisir le port audio droit"
                Accessible.name: "Source audio droite, nom de port JACK"
                contentItem: Label {
                    text: right.displayText
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: root.tokens.text
                }
                onActivated: root.rightPort = root.ports[currentIndex].name
            }
            Ui.ComboBox {
                id: target
                objectName: "captureTarget"
                Layout.fillWidth: true
                model: root.targets
                textRole: "name"
                valueRole: "id"
                currentIndex: -1
                enabled: root.state.canConfigure === true
                displayText: {
                    let t = (root.state.targets || []).find(t => t.id === root.trackId);
                    return t ? t.name : "Choisir une piste Audio";
                }
                Accessible.name: "Destination explicite de la prise et du monitoring"
                contentItem: Label {
                    text: target.displayText
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: root.tokens.text
                }
                onActivated: root.trackId = currentValue
            }
            RowLayout {
                Ui.Button {
                    objectName: "captureMonitor"
                    text: "Monitorer"
                    enabled: root.chosen && root.state.canConfigure === true
                    onClicked: root.command("capture.monitor", root.payload())
                    Accessible.description: "Publier le trajet entrée brute vers inserts de la piste"
                }
                Ui.Button {
                    objectName: "captureDisable"
                    text: "Couper monitoring"
                    enabled: root.state.canDisableMonitor === true
                    onClicked: root.command("capture.disable", "")
                }
                Label {
                    textFormat: Text.PlainText
                    text: root.state.monitor ? "Route publiée → piste " + root.state.monitor.track : "Monitoring désactivé"
                }
            }
            Ui.CheckBox {
                id: prepared
                objectName: "capturePrepared"
                text: "Préparer et démarrer la prise"
                enabled: root.state.canConfigure === true
                Accessible.description: "Armement atomique : point d’entrée, décompte ou pré-roll, puis capture"
            }
            ColumnLayout {
                visible: prepared.checked
                Layout.fillWidth: true
                RowLayout {
                    Label {
                        text: "Préparation"
                    }
                    Ui.ComboBox {
                        id: lead
                        objectName: "captureLead"
                        model: ["Sans préparation", "Décompte", "Pré-roll"]
                        enabled: root.state.canConfigure === true
                        Accessible.name: "Décompte silencieux musicalement ou lecture avant la prise"
                    }
                    SpinBox {
                        id: bars
                        objectName: "captureLeadBars"
                        from: 1
                        to: 4
                        value: 1
                        editable: true
                        enabled: lead.currentIndex !== 0 && root.state.canConfigure === true
                        Accessible.name: "Mesures de préparation, une à quatre"
                    }
                }
                RowLayout {
                    Label {
                        text: root.state.looping ? "Entrée : début de boucle" : "Entrée (temps depuis 0)"
                    }
                    Ui.TextField {
                        id: recordBeat
                        objectName: "captureRecordBeat"
                        text: "0"
                        Layout.preferredWidth: 100
                        visible: !root.state.looping
                        enabled: root.state.canConfigure === true
                        validator: DoubleValidator {
                            bottom: 0
                            top: 100000
                            decimals: 6
                            locale: "fr_FR"
                        }
                        inputMethodHints: Qt.ImhFormattedNumbersOnly
                        Accessible.name: "Point d’entrée en temps, zéro est le début du projet"
                    }
                    Ui.CheckBox {
                        id: punch
                        objectName: "capturePunch"
                        text: "Punch"
                        enabled: root.state.canConfigure === true
                        Accessible.name: "Limiter la prise ou sélectionner une plage dans les passages de boucle"
                    }
                    Label {
                        text: "Sortie"
                        visible: punch.checked && !root.state.looping
                    }
                    Ui.TextField {
                        inputMethodHints: Qt.ImhFormattedNumbersOnly
                        id: endBeat
                        objectName: "captureEndBeat"
                        text: "4"
                        Layout.preferredWidth: 100
                        visible: punch.checked && !root.state.looping
                        enabled: root.state.canConfigure === true
                        validator: DoubleValidator {
                            bottom: 0
                            top: 100000
                            decimals: 6
                            locale: "fr_FR"
                        }
                        Accessible.name: "Point de sortie de capture exclusif en temps"
                    }
                }
                RowLayout {
                    visible: punch.checked && root.state.looping
                    Label {
                        text: "Punch dans la boucle (temps depuis son début)"
                    }
                    Ui.TextField {
                        inputMethodHints: Qt.ImhFormattedNumbersOnly
                        id: punchStart
                        objectName: "capturePunchStart"
                        text: "0"
                        Layout.preferredWidth: 75
                        enabled: root.state.canConfigure === true
                        validator: DoubleValidator {
                            bottom: 0
                            top: 100000
                            decimals: 6
                            locale: "fr_FR"
                        }
                        Accessible.name: "Début du punch relatif à la boucle"
                    }
                    Ui.TextField {
                        inputMethodHints: Qt.ImhFormattedNumbersOnly
                        id: punchEnd
                        objectName: "capturePunchEnd"
                        text: "1"
                        Layout.preferredWidth: 75
                        enabled: root.state.canConfigure === true
                        validator: DoubleValidator {
                            bottom: 0
                            top: 100000
                            decimals: 6
                            locale: "fr_FR"
                        }
                        Accessible.name: "Fin exclusive du punch relatif à la boucle"
                    }
                }
                Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    text: lead.currentIndex === 1 ? "Avant l’armement, mettre en pause. Pendant le décompte, le transport reste au point d’entrée et le clic n’est pas enregistré." : lead.currentIndex === 2 ? "Avant l’armement, mettre en pause. Le pré-roll joue l’arrangement avant l’entrée ; la capture attend le point prévu." : "Le démarrage et la prise sont appliqués ensemble au bloc audio."
                    Accessible.name: text
                }
                Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    visible: punch.checked && root.state.looping
                    text: "Tous les passages bruts restent conservés. Le comp initial utilise le punch, modifiable dans les prises."
                    Accessible.name: text
                }
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                visible: prepared.checked && !root.validPreparation
                text: "Renseigner des bornes numériques valides : la fin doit suivre le début."
                Accessible.name: text
            }
            RowLayout {
                Layout.fillWidth: true
                Ui.Button {
                    objectName: "captureLoop"
                    text: root.state.looping ? "Boucle active" : "Activer boucle"
                    enabled: root.state.audioReady === true
                    onClicked: root.command("transport.loop", "")
                    Accessible.name: "Activer ou désactiver la boucle de transport"
                    Accessible.description: "Modifier la boucle pendant la capture termine la prise avant le changement"
                }
                Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    text: root.state.looping ? "Chaque passage devient une prise. Les passages incomplets sont conservés ; la dernière prise complète est choisie au départ." : prepared.checked && punch.checked ? "Punch linéaire : la prise s’arrête à la sortie prévue ; l’arrangement continue de jouer." : "Une prise audio continue sera placée sur la piste choisie."
                    Accessible.name: text
                }
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: 12
                Label {
                    objectName: "captureCapturedFrames"
                    text: "Capturées : " + (root.state.captured || 0)
                    Accessible.name: "Frames " + text
                }
                Label {
                    objectName: "captureWrittenFrames"
                    text: "Écrites : " + (root.state.written || 0)
                    Accessible.name: "Frames " + text
                }
                Label {
                    objectName: "captureDurableFrames"
                    text: "Durables : " + (root.state.durable || 0)
                    Accessible.name: "Frames " + text
                }
            }
            Label {
                objectName: "captureSynchronization"
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                text: "À écrire : " + (root.state.queuedFrames || 0) + " frames · À synchroniser : " + (root.state.pendingDurableFrames || 0) + " frames · Lots confirmés : " + (root.state.committedBatches || 0)
                color: root.synchronizing ? root.tokens.amber : root.tokens.muted
                Accessible.name: text
            }
            Label {
                objectName: "captureSampleRate"
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                text: (root.state.sampleRate > 0 ? "Fréquence de la prise : " + root.state.sampleRate + " Hz. " : "") + "Les frames durables concernent la prise brute ; sauvegarder le projet confirme son édition."
                color: root.tokens.muted
                Accessible.name: text
            }
            Label {
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                text: root.state.detail || "Aucune entrée connectée. Actualiser après activation de JACK/PipeWire."
                Accessible.name: text
            }
            Label {
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                visible: root.state.lastTerminal !== null && root.state.lastTerminal !== undefined
                text: {
                    let t = root.state.lastTerminal;
                    if (!t)
                        return "";
                    return "Dernière prise : arrêt " + t.reason + ", " + t.durableFrames + " frames durables. " + (t.firstMissingEngineFrame !== null ? (t.reason === "InputLost" ? "Entrée perdue constatée à la frame moteur " : "Première frame manquante du moteur ") + t.firstMissingEngineFrame + " ; " + (t.lostFrames === null ? "plage exacte inconnue." : t.lostFrames + " frames manquantes.") : "Aucune plage manquante déclarée.");
                }
                Accessible.name: text
            }
            Label {
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: root.tokens.muted
                text: "La route publiée n’est pas une mesure de latence. Maximum 64 passages, 1 h ou 512 Mio décodés stéréo (environ 23 min à 48 kHz). Le tempo reste fixe jusqu’à la publication ; modifier la boucle, pause ou seek termine la prise."
            }
        }
    }
}
