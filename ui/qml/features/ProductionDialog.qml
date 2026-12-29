pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "productionDialog"
    required property var project
    required property var tokens
    required property string status
    required property bool busy
    required property real progress
    required property int mixRate
    required property bool playing
    required property var previewState
    required property var launcher
    required property real missingFrames
    required property string automationPhase
    property bool submitted: false
    property bool previewRequested: false
    readonly property bool previewing: previewState.stage === "mixPreview"
    readonly property bool canPreview: !busy && !playing && !previewState.stage && !rangeIssue && !stale
    readonly property string previewKey: [mixRate, outputRate, firstBeat, lastBeat, explicitRange, naturalTail, releaseSeconds, stems, stale].join("|")
    readonly property string listeningWarning: {
        if (portable)
            return "";
        if (launcher.fresh && launcher.engineRevision && String(launcher.engineRevision) !== capturedRevision)
            return "L’écoute utilise encore la révision " + launcher.engineRevision + ". Le WAV reprendra les placements et effets de la révision " + capturedRevision + ".";
        if (launcher.available && (launcher.tracks || []).some(t => t.authority === "Launcher" || t.authority === "LauncherSilent"))
            return "Le lanceur commande des pistes. Le WAV suit l’arrangement. Enregistrez votre performance pour inclure ces lancements.";
        if (automationPhase === "active" || automationPhase === "ending")
            return "Passe d’automation en cours. Seules les courbes déjà appliquées seront exportées.";
        if (missingFrames > 0)
            return "La lecture a manqué des données audio. L’export attend chaque bloc. Vérifiez le raccord en préécoute.";
        return "";
    }
    property real loopStart: 0
    property real loopLength: 0
    property bool portable: false
    readonly property bool stems: !portable && separate.checked
    readonly property int stemCount: (project.tracks || []).filter(t => t.directOutput).length
    property string capturedSession: ""
    property string capturedRevision: ""
    property string destination: ""
    readonly property bool stale: capturedSession !== String(project.session || "") || capturedRevision !== String(project.revision || "")

    // Persist only the mix format. Never carry a filename or a time range into
    // another session. Stems have their own mandatory Float32 encoding.
    readonly property var rates: {
        const choices = [44100, 48000, 88200, 96000, 176400, 192000];
        if (!choices.includes(mixRate))
            choices.push(mixRate);
        if (!choices.includes(outputRate))
            choices.push(outputRate);
        return choices;
    }
    readonly property var encodings: ["Pcm16", "Pcm24", "Float32"]
    property int outputRate: 48000
    property int mixEncoding: 1
    property bool mixDither: false
    readonly property int outputEncoding: stems ? 2 : mixEncoding
    readonly property int outputBits: [16, 24, 32][outputEncoding]
    readonly property bool outputDither: outputEncoding !== 2 && mixDither
    readonly property bool peakCeiling: !portable && !stems && ceiling.checked
    readonly property var quality: ({rate: outputRate, encoding: encodings[mixEncoding], dither: mixDither})
    readonly property var presets: [
        {id: "CD", name: "CD audio", rate: 44100, encoding: 0, dither: true},
        {id: "Studio", name: "Studio", rate: 48000, encoding: 1, dither: false},
        {id: "HD", name: "Haute résolution", rate: 96000, encoding: 1, dither: false},
        {id: "Float", name: "Réf. d’écoute", rate: mixRate, encoding: 2, dither: false}
    ]
    readonly property bool explicitRange: !portable && windowRange.checked
    readonly property bool naturalTail: !explicitRange && tailMode.currentIndex === 0
    readonly property real firstBeat: explicitRange ? number(startBeat.text) : 0
    readonly property real lastBeat: explicitRange ? number(endBeat.text) : Number(project.end || 0)
    readonly property real releaseSeconds: explicitRange || naturalTail ? 0 : number(tailSeconds.text)
    readonly property string outputPath: path.text.trim()
    readonly property string fileName: outputPath.split("/").pop()
    readonly property bool appendSuffix: !portable && !stems && !!fileName && !fileName.includes(".")
    readonly property string rangeIssue: {
        if (stale)
            return "Le projet a changé. Rechargez la révision pour continuer.";
        if (stems && !stemCount)
            return "Aucune piste ou bus actif ne rejoint le master.";
        if (!portable) {
            if (explicitRange && (!Number.isFinite(firstBeat) || !Number.isFinite(lastBeat) || firstBeat < 0 || lastBeat > 32000 || firstBeat >= lastBeat))
                return "Indiquez un début puis une fin entre 0 et 32 000 temps.";
            if (explicitRange && estimatedFrames < 1)
                return "La plage choisie dure moins d’une trame audio.";
            if (explicitRange && beatToFrames(lastBeat) > 3660 * outputRate + 2)
                return "La fin dépasse la durée maximale de 1 h et 1 min.";
            if (!Number.isFinite(releaseSeconds) || releaseSeconds < 0 || releaseSeconds > 60)
                return "La résonance doit durer entre 0 et 60 secondes.";
            if (estimatedFileBytes - 8 > 4294967295)
                return "Ce WAV dépasse la limite RIFF de 4 Gio. Réduisez la fréquence, la résolution ou la plage.";
        }
        return "";
    }
    readonly property string validationMessage: {
        if (rangeIssue)
            return rangeIssue;
        if (!outputPath)
            return portable || stems ? "Choisissez un nouveau dossier." : "Choisissez un nouveau fichier WAV.";
        if (!portable && !stems && !appendSuffix && !/^.+\.wav$/i.test(fileName))
            return "Donnez au fichier un nom se terminant par .wav.";
        return "";
    }
    readonly property bool valid: !busy && validationMessage === ""
    // Mirror BeatTime (960,000 ticks/beat) and the stereo RIFF headers.
    // DSP release and final disk admission are computed by the render worker.
    function beatToFrames(beat) {
        return Math.round(Math.round(beat * 960000) * outputRate * 60 / (960000 * project.tempo));
    }
    readonly property real estimatedFrames: {
        if (portable || stale || !project.tempo)
            return 0;
        const frames = beatToFrames(lastBeat) - beatToFrames(firstBeat) + Math.round(releaseSeconds * outputRate);
        return Number.isFinite(frames) && frames > 0 && lastBeat <= 32000 && releaseSeconds <= 60 ? frames : 0;
    }
    readonly property real estimatedFileBytes: estimatedFrames ? estimatedFrames * outputBits / 4 + (outputBits === 16 ? 44 : 68) : 0
    readonly property real estimatedBytes: estimatedFileBytes * (stems ? stemCount : 1)
    function durationLabel(frames) {
        const centis = Math.round(frames * 100 / outputRate);
        return Math.floor(centis / 6000) + ":" + String(Math.floor(centis / 100) % 60).padStart(2, "0") + "," + String(centis % 100).padStart(2, "0");
    }
    function rateLabel(hz) {
        return String(hz / 1000).replace(".", ",") + " kHz";
    }
    function number(value) {
        const text = String(value).trim();
        return /^[0-9]+([.,][0-9]+)?$/.test(text) ? Number(text.replace(",", ".")) : NaN;
    }
    function restoreQuality(format) {
        if (!format || !rates.includes(format.rate) || !encodings.includes(format.encoding))
            return;
        setQuality(format.rate, encodings.indexOf(format.encoding), format.dither === true);
    }
    function setQuality(hz, encodingIndex, dithered) {
        outputRate = hz;
        mixEncoding = encodingIndex;
        mixDither = encodingIndex !== 2 && dithered;
    }
    function reload() {
        const newSession = capturedSession !== String(project.session || "");
        if (newSession) {
            submitted = false;
            windowRange.checked = false;
            startBeat.text = "0";
            endBeat.text = String(Math.max(1, project.end || 1));
            destination = "";
            path.text = "";
        } else if (!windowRange.checked) {
            endBeat.text = String(Math.max(1, project.end || 1));
        }
        capturedSession = String(project.session || "");
        capturedRevision = String(project.revision || "");
    }
    function openForCopy() {
        portable = true;
        destination = "";
        open();
    }
    function openForExport(asStems) {
        portable = false;
        separate.checked = asStems === true;
        destination = "";
        open();
    }
    function stopPreview() {
        if (previewing)
            command("sync.stop", "", 0, 0);
    }
    function submit() {
        sendOutput(false);
    }
    readonly property bool hasPlayer: !portable && !stems
    function togglePreview(returnToStart) {
        if (playing)
            command(returnToStart ? "transport.space" : "transport.toggle", "", 0, 0);
        else if (previewing) {
            stopPreview();
            previewRequested = false;
        } else if (canPreview && hasPlayer) {
            sendOutput(true);
        }
    }
    function sendOutput(preview) {
        if (preview ? (!canPreview || portable || stems) : !valid)
            return;
        if (!preview)
            stopPreview();
        const payload = {session: capturedSession, revision: capturedRevision};
        if (portable)
            payload.destination = outputPath;
        else {
            payload.output = outputPath + (appendSuffix ? ".wav" : "");
            payload.stems = stems;
            payload.sample_rate = outputRate;
            payload.encoding = encodings[outputEncoding];
            payload.dither = outputDither;
            payload.peak_ceiling = peakCeiling;
            payload.start = explicitRange ? firstBeat : null;
            payload.end = explicitRange ? lastBeat : null;
            payload.tail_seconds = explicitRange || naturalTail ? null : releaseSeconds;
        }
        previewRequested = preview;
        submitted = !preview;
        command(preview ? "project.previewMix" : portable ? "project.portableCopy" : "project.exportConfigured", JSON.stringify(payload), 0, 0);
    }
    signal command(string id, string target, real first, real second)
    signal choosePath(bool directory)
    onDestinationChanged: path.text = destination
    onPreviewKeyChanged: {
        if (visible && previewing)
            stopPreview();
        previewRequested = false;
    }
    onClosed: stopPreview()
    onOpened: {
        submitted = false;
        previewRequested = false;
        ceiling.checked = false;
        reload();
        path.text = destination;
        scroll.contentItem.contentY = 0;
    }
    modal: true
    title: portable ? "Copie autonome" : stems ? "Exporter les pistes en WAV" : "Exporter en WAV"
    width: Math.min(714, parent.width - 40)
    height: Math.min(portable ? 334 : 618, parent.height - 44)
    padding: 18
    topPadding: 8
    background: Rectangle {
        color: root.tokens.panel
        radius: 8
        border.color: root.tokens.border
    }
    header: RowLayout {
        Label {
            Layout.leftMargin: 18
            Layout.fillWidth: true
            Layout.preferredHeight: 50
            text: root.title
            font.pixelSize: 19
            font.weight: Font.DemiBold
            verticalAlignment: Text.AlignVCenter
        }
        Ui.CheckBox {
            id: separate
            objectName: "productionStems"
            Layout.rightMargin: 18
            visible: !root.portable
            enabled: !root.busy
            text: "Pistes séparées  ·  " + root.stemCount + " WAV"
            Accessible.description: "Une sortie par piste ou bus actif relié au master. Retours communs séparés."
            onCheckedChanged: {
                root.destination = "";
                path.text = "";
            }
        }
    }

    contentItem: ColumnLayout {
        spacing: 9
        Ui.ScrollView {
            id: scroll
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: availableWidth
            ColumnLayout {
                width: scroll.availableWidth
                enabled: !root.busy
                spacing: 8
                Label {
                    Layout.fillWidth: true
                    color: root.tokens.muted
                    wrapMode: Text.Wrap
                    text: root.portable ? "Conservez les médias et les réglages dans un nouveau dossier. Le projet original reste ouvert. Les caches et l’historique sont exclus."
                        : root.stems ? "Un WAV stéréo par sortie active du master, avec effets et automation. Les bus regroupent leurs sources. Les retours sont séparés. Le fichier stems.json indique les noms."
                        : "Arrangement stéréo avec effets, bus et automation. Le métronome et le lanceur sont exclus."
                }
                Label {
                    objectName: "productionMixClock"
                    visible: !root.portable
                    Layout.fillWidth: true
                    color: root.tokens.accent
                    font.weight: Font.DemiBold
                    wrapMode: Text.Wrap
                    text: "Mix à " + root.rateLabel(root.mixRate) + (root.mixRate === root.outputRate
                        ? "  ·  WAV à la fréquence du moteur"
                        : "  →  WAV à " + root.rateLabel(root.outputRate) + "  ·  Conversion après les effets")
                }
                Label {
                    visible: !!root.listeningWarning
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    color: root.tokens.amber
                    text: root.listeningWarning
                    textFormat: Text.PlainText
                }
                RowLayout {
                    visible: !root.portable && !root.stems
                    Layout.fillWidth: true
                    spacing: 6
                    Repeater {
                        model: root.presets
                        delegate: Ui.Button {
                            id: preset
                            required property var modelData
                            objectName: "wavPreset" + modelData.id
                            Layout.fillWidth: true
                            Layout.preferredWidth: 150
                            implicitHeight: 54
                            highlighted: root.outputRate === modelData.rate && root.outputEncoding === modelData.encoding && root.outputDither === modelData.dither
                                && (modelData.id !== "Float" || !root.peakCeiling)
                            Accessible.name: modelData.name + " · " + formatLabel.text + (modelData.dither ? " avec dither TPDF" : "")
                            Accessible.checkable: true
                            Accessible.checked: highlighted
                            contentItem: Column {
                                spacing: 3
                                Label {
                                    text: preset.modelData.name
                                    font.weight: Font.DemiBold
                                    color: preset.highlighted ? root.tokens.accent : root.tokens.text
                                }
                                Label {
                                    id: formatLabel
                                    font.pixelSize: 12
                                    color: root.tokens.muted
                                    text: root.rateLabel(preset.modelData.rate) + " · " + ["16 bits", "24 bits", "32 bits flottants"][preset.modelData.encoding]
                                }
                            }
                            onClicked: {
                                root.setQuality(modelData.rate, modelData.encoding, modelData.dither);
                                if (modelData.id === "Float")
                                    ceiling.checked = false;
                            }
                        }
                    }
                }
                GridLayout {
                    visible: !root.portable
                    Layout.fillWidth: true
                    columns: 3
                    columnSpacing: 14
                    rowSpacing: 5
                    Label { text: "Fréquence d’échantillonnage" }
                    Label { text: "Résolution" }
                    Label { text: "Quantification" }
                    Ui.ComboBox {
                        id: rate
                        objectName: "productionRate"
                        Layout.fillWidth: true
                        model: root.rates.map(hz => root.rateLabel(hz))
                        currentIndex: root.rates.indexOf(root.outputRate)
                        onActivated: index => root.outputRate = root.rates[index]
                        Accessible.name: "Fréquence du WAV exporté"
                    }
                    Ui.ComboBox {
                        id: encoding
                        objectName: "productionEncoding"
                        Layout.fillWidth: true
                        enabled: !root.stems
                        model: ["PCM 16 bits", "PCM 24 bits", "32 bits flottants"]
                        currentIndex: root.outputEncoding
                        onActivated: index => root.setQuality(root.outputRate, index, root.mixDither)
                        Accessible.name: "Résolution du WAV"
                    }
                    Ui.CheckBox {
                        id: dither
                        objectName: "productionDither"
                        Layout.fillWidth: true
                        enabled: root.outputEncoding !== 2
                        checked: root.outputDither
                        onToggled: root.mixDither = checked
                        text: "Dither TPDF"
                        Accessible.description: "Ajoute un bruit très faible pour réduire la distorsion de quantification en PCM."
                        ToolTip.visible: hovered || visualFocus
                        ToolTip.text: Accessible.description
                    }
                }
                Label {
                    visible: !root.portable
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    color: root.tokens.muted
                    text: root.peakCeiling ? "Deux passes. Réduit le gain du mix seulement si sa crête d’échantillon dépasse −1 dBFS."
                        : root.outputEncoding === 2 ? "Le flottant préserve les niveaux au-dessus de 0 dBFS pour le post-traitement. Dither désactivé."
                        : "Le PCM écrête au-dessus de 0 dBFS. " + (root.outputBits === 16 ? "Le dither est conseillé lors du passage final en 16 bits." : "Le 24 bits convient au mix final. Aucune normalisation automatique.")
                }
                Ui.CheckBox {
                    id: ceiling
                    objectName: "productionPeakCeiling"
                    visible: !root.portable && !root.stems
                    text: "Plafonner la crête à −1 dBFS  ·  2 passes"
                    Accessible.description: "Atténuation constante avant quantification sur tout le mix ou la plage choisie. Aucun gain ajouté."
                    ToolTip.visible: hovered || visualFocus
                    ToolTip.text: Accessible.description
                }
                Rectangle {
                    Layout.fillWidth: true
                    visible: !root.portable
                    implicitHeight: 1
                    color: root.tokens.border
                }
                RowLayout {
                    visible: !root.portable
                    Layout.fillWidth: true
                    spacing: 10
                    Ui.CheckBox {
                        id: windowRange
                        objectName: "productionWindow"
                        text: "Plage précise"
                        Accessible.description: "Exporter une partie du mix complet, en temps depuis zéro."
                    }
                    Item { Layout.fillWidth: true }
                    RowLayout {
                        visible: root.explicitRange
                        Label { text: "Début" }
                        Ui.TextField {
                            inputMethodHints: Qt.ImhFormattedNumbersOnly
                            id: startBeat
                            objectName: "productionStart"
                            Layout.preferredWidth: 96
                            maximumLength: 32
                            validator: RegularExpressionValidator { regularExpression: /^[0-9]*([.,][0-9]*)?$/ }
                            Accessible.name: "Début de la plage en temps depuis zéro"
                        }
                        Label { text: "Fin exclue" }
                        Ui.TextField {
                            inputMethodHints: Qt.ImhFormattedNumbersOnly
                            id: endBeat
                            objectName: "productionEnd"
                            Layout.preferredWidth: 96
                            maximumLength: 32
                            validator: RegularExpressionValidator { regularExpression: /^[0-9]*([.,][0-9]*)?$/ }
                            Accessible.name: "Fin exclusive de la plage en temps"
                        }
                        Label { text: "temps" }
                        Ui.Button {
                            objectName: "productionUseLoop"
                            visible: root.loopLength > 0
                            text: "Boucle"
                            onClicked: {
                                startBeat.text = String(root.loopStart);
                                endBeat.text = String(root.loopStart + root.loopLength);
                            }
                            Accessible.name: "Utiliser les limites de la boucle"
                        }
                    }
                    RowLayout {
                        visible: !root.explicitRange
                        Label { text: "Résonance finale" }
                        Ui.ComboBox {
                            id: tailMode
                            objectName: "productionTailMode"
                            Layout.preferredWidth: 182
                            model: ["Naturelle", "Durée fixe"]
                            Accessible.name: "Résonance après le dernier clip"
                        }
                        Ui.TextField {
                            inputMethodHints: Qt.ImhFormattedNumbersOnly
                            id: tailSeconds
                            objectName: "productionTail"
                            text: "2"
                            enabled: tailMode.currentIndex === 1
                            Layout.preferredWidth: 70
                            maximumLength: 32
                            validator: RegularExpressionValidator { regularExpression: /^[0-9]*([.,][0-9]*)?$/ }
                            Accessible.name: "Durée de résonance entre zéro et soixante secondes"
                        }
                        Label { text: "s" }
                    }
                }
                Label {
                    visible: !root.portable
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    color: root.tokens.muted
                    text: root.explicitRange ? "Temps comptés depuis zéro. Les effets déjà engagés avant le début de la plage sont conservés."
                        : root.naturalTail ? "Le rendu conserve les résonances après le dernier clip, jusqu’à 60 s avec Reverb 2 et 10 s pour les effets classiques."
                        : "Ajoutez de 0 à 60 secondes après le dernier clip. Une valeur de 0 coupe les effets à sa fin."
                }
                Label {
                    text: root.portable || root.stems ? "Nouveau dossier" : "Fichier de destination"
                    font.weight: Font.DemiBold
                }
                RowLayout {
                    Layout.fillWidth: true
                    Ui.TextField {
                        id: path
                        objectName: "productionPath"
                        Layout.fillWidth: true
                        selectByMouse: true
                        onTextChanged: root.submitted = false
                        placeholderText: root.stems ? "/dossier/existant/Pistes" : root.portable ? "/dossier/existant/Ma copie" : "/dossier/existant/Mon mix.wav"
                        Accessible.name: root.stems ? "Chemin du nouveau dossier des pistes séparées" : root.portable ? "Chemin complet du nouveau dossier autonome" : "Chemin complet du nouveau WAV"
                    }
                    Ui.Button {
                        text: "Parcourir…"
                        onClicked: root.choosePath(root.portable || root.stems)
                    }
                }
                Label {
                    Layout.fillWidth: true
                    color: root.tokens.muted
                    wrapMode: Text.Wrap
                    text: root.portable ? "La copie vérifie chaque média et crée un nouveau dossier sans écraser les fichiers existants."
                        : root.appendSuffix ? "Le fichier portera le nom « " + root.fileName + ".wav »."
                        : root.stems ? "Choisissez le dossier parent. GenJey Studio créera un sous-dossier pour les WAV."
                        : "Choisissez un nouveau nom. Aucun fichier existant ne sera remplacé."
                    textFormat: Text.PlainText
                }
            }
        }
        Rectangle {
            visible: !root.portable
            Layout.fillWidth: true
            implicitHeight: 38
            color: root.tokens.well
            radius: root.tokens.radius
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 12
                anchors.rightMargin: 12
                Label {
                    font.weight: Font.DemiBold
                    color: root.tokens.accent
                    text: root.rateLabel(root.outputRate) + "  ·  " + encoding.currentText + (root.outputDither ? "  ·  TPDF" : "") + (root.peakCeiling ? "  ·  −1 dBFS" : "")
                }
                Label {
                    objectName: "productionEstimate"
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignRight
                    elide: Text.ElideRight
                    text: root.estimatedBytes > 0 ? root.durationLabel(root.estimatedFrames) + "  ·  ≈ " + (root.estimatedBytes / 1048576).toLocaleString(Qt.locale("fr_FR"), "f", 2) + " Mio" + (root.naturalTail ? " hors résonance" : "") : "Durée à déterminer"
                    Accessible.name: text
                }
            }
        }
        Label {
            objectName: "productionValidation"
            visible: root.validationMessage !== "" && !root.busy
            Layout.fillWidth: true
            color: root.stale || root.outputPath ? root.tokens.amber : root.tokens.muted
            wrapMode: Text.Wrap
            text: root.validationMessage
            Accessible.name: text
        }
        ProgressBar {
            Layout.fillWidth: true
            visible: root.busy
            value: root.progress
            Accessible.name: "Avancement du rendu ou de la copie"
        }
        Label {
            visible: root.previewRequested && !root.busy
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            color: root.previewState.error ? root.tokens.amber : root.tokens.muted
            textFormat: Text.PlainText
            text: root.previewing ? "Préécoute en boucle autour du curseur · jusqu’à 8 s, avant plafond et encodage. Le calcul repart du début du projet."
                : root.previewState.stage === "stopping" ? "Arrêt de la préécoute…"
                : root.previewState.error || root.status
        }
        Label {
            objectName: "productionStatus"
            Layout.fillWidth: true
            visible: root.busy || (root.submitted && !root.validationMessage)
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: root.status
            maximumLineCount: 2
            elide: Text.ElideRight
            Accessible.name: text
            HoverHandler { id: statusHover }
            ToolTip.visible: statusHover.hovered
            ToolTip.text: text
        }
        RowLayout {
            Layout.fillWidth: true
            Ui.Button {
                objectName: "productionClose"
                text: "Fermer"
                onClicked: root.close()
            }
            Ui.Button {
                objectName: "productionPreview"
                visible: !root.portable && !root.stems && !root.busy
                enabled: root.previewing || root.playing || root.canPreview
                text: root.previewing ? "Arrêter la préécoute" : root.playing ? "Mettre en pause pour écouter" : "Écouter au curseur"
                Accessible.description: "Préécouter le mix avec les résonances antérieures dans la plage choisie, avant plafond et encodage. Mettez la lecture en pause pour comparer."
                ToolTip.visible: hovered || visualFocus
                ToolTip.text: Accessible.description
                onClicked: root.togglePreview(false)
            }
            Item { Layout.fillWidth: true }
            Ui.Button {
                objectName: "productionReload"
                text: "Recharger la révision"
                visible: root.stale
                enabled: !root.busy
                onClicked: root.reload()
            }
            Ui.Button {
                objectName: "productionCancel"
                text: "Annuler l’opération"
                visible: root.busy
                onClicked: root.command("project.cancelExport", "", 0, 0)
            }
            Ui.Button {
                objectName: "productionApply"
                text: root.portable ? "Créer la copie autonome" : root.stems ? "Exporter les pistes" : "Exporter le WAV"
                accent: true
                enabled: root.valid
                onClicked: root.submit()
            }
        }
    }
}
