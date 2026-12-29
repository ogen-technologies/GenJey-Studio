pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "syncDialog"
    title: "Synchroniser deux morceaux"
    modal: true
    anchors.centerIn: parent
    width: Math.min(780, parent.width - 64)
    height: Math.min(538, parent.height - 52)
    required property var project
    required property var tokens
    required property var state
    required property var controller
    function dispatch(command, target, value = 0) {
        return controller.dispatch_checked(command, target, value, 0) ? "" : controller.status;
    }
    signal transitionAccepted(string first, string second)
    readonly property var choices: (project.tracks || []).reduce((acc, t) => acc.concat(t.clips), []).filter(c => c.sourceKind === "Audio" && !c.reverse)
    property string captured: ""
    property string feedback: ""
    readonly property string contextKey: String(project.session) + "/" + String(project.revision)
    readonly property bool busy: !!state.stage
    readonly property real bar: Number(String(project.signature || "4/4").split("/")[0]) * 4 / Number(String(project.signature || "4/4").split("/")[1])
    readonly property real targetTempo: a.bpm / ((a.clip?.stretchPpm || 1000000) / 1000000)
    readonly property real seconds: lengthChoice.currentIndex === 3 ? numeric(duration.text) : [4, 8, 16][lengthChoice.currentIndex] * bar * 60 / targetTempo
    readonly property real ratio: b.bpm / targetTempo
    readonly property string problem: {
        if (!a.clip || !b.clip || a.clip.id === b.clip.id)
            return "Choisissez deux clips audio distincts, lus à l’endroit.";
        if (![a.bpm, b.bpm].every(n => n >= 20 && n <= 300) || ![a.cue, b.cue].every(n => Number.isFinite(n) && n >= 0 && n <= 3600))
            return "Indiquez les BPM et la position du premier temps pour chaque titre.";
        if (ratio < 0.8 || ratio > 1.25)
            return "Durée hors de la plage de 80 à 125 %. Vérifiez les tempos ou essayez ×2 et ÷2.";
        if (!Number.isFinite(numeric(offset.text)) || !Number.isFinite(seconds) || seconds <= 0 || seconds >= Math.min(a.clip.length, b.clip.length * ratio * 1000000 / b.clip.stretchPpm) * 60 / project.tempo)
            return "Choisissez une transition plus courte que les deux extraits et un décalage valide.";
        return "";
    }
    function numeric(value) {
        return value.trim() ? Number(value.replace(",", ".")) : NaN;
    }
    function selectionProblem(incoming, preferred) {
        if (!choices.some(c => c.id === incoming))
            return "Choisissez un titre entrant audio simple, lu à l’endroit.";
        if (preferred && (incoming === preferred || !choices.some(c => c.id === preferred)))
            return "Choisissez une référence audio simple distincte, lue à l’endroit.";
        if (choices.length < 2)
            return "Ajoutez un second clip audio simple, lu à l’endroit.";
        return "";
    }
    function openFor(incoming, preferred) {
        if (selectionProblem(incoming, preferred))
            return;
        captured = contextKey;
        b.choose(choices.findIndex(c => c.id === incoming));
        a.choose(choices.findIndex(c => preferred ? c.id === preferred : c.id !== incoming));
        feedback = "";
        offset.text = "0";
        lengthChoice.currentIndex = 0;
        open();
        if (!busy && (!a.remembered || !b.remembered))
            perform("sync.analyse");
    }
    function togglePreview() {
        if (state.stage === "preview")
            dispatch("sync.stop", "");
        else if (!busy && !problem)
            perform("sync.preview");
    }
    function perform(operation) {
        if (captured !== contextKey || !a.clip || !b.clip || a.clip.id === b.clip.id || (operation !== "sync.analyse" && problem))
            return;
        feedback = "";
        const data = {
            session: String(project.session),
            revision: String(project.revision),
            first: a.clip.id,
            second: b.clip.id,
            firstBpm: a.bpm || 0,
            secondBpm: b.bpm || 0,
            firstCue: a.cue || 0,
            secondCue: b.cue || 0,
            seconds: Number.isFinite(seconds) ? seconds : 0,
            offsetMs: numeric(offset.text) || 0,
            power: power.checked
        };
        const error = dispatch(operation, JSON.stringify(data));
        if (error)
            feedback = error;
        else if (operation === "sync.apply") {
            close();
            transitionAccepted(data.first, data.second);
        }
    }
    onContextKeyChanged: if (visible && captured !== contextKey)
        close()
    onClosed: if (busy)
        dispatch("sync.stop", "")
    onStateChanged: {
        if (!visible || !state)
            return;
        if (state.error)
            feedback = state.error;
        if (state.first && state.second) {
            a.result(state.first);
            b.result(state.second);
            feedback = state.first.error || state.second.error ? "Analyse incomplète. Vérifiez ou saisissez les BPM et premiers temps avant de continuer." : "Vérifiez les temps proposés à l’oreille. Le calage suppose un tempo constant.";
        }
    }
    component Source: Rectangle {
        id: source
        required property string caption
        required property string keyName
        readonly property var clip: root.choices[choice.currentIndex] || null
        readonly property bool remembered: !!clip?.sourceBpm && Number.isFinite(clip.cueSeconds)
        readonly property real bpm: root.numeric(tempo.text)
        readonly property real cue: root.numeric(cueTime.text)
        property string note: ""
        Layout.fillWidth: true
        Layout.preferredHeight: 208
        Layout.preferredWidth: 350
        color: root.tokens.panelRaised
        radius: 5
        border.color: root.tokens.border
        function choose(index) {
            choice.currentIndex = index;
            tempo.text = clip?.sourceBpm ? String(clip.sourceBpm) : "";
            cueTime.text = Number.isFinite(clip?.cueSeconds) ? clip.cueSeconds.toFixed(7) : "";
            note = remembered ? "Repère mémorisé" : Number.isFinite(clip?.cueBeat) && !Number.isFinite(clip.cueSeconds) ? "Repère hors extrait. Analysez ou saisissez un temps." : "Analysez ou saisissez les valeurs.";
        }
        function result(info) {
            if (info.error) {
                note = info.error;
                return;
            }
            if (!clip?.sourceBpm)
                tempo.text = info.bpm.toFixed(3);
            if (!Number.isFinite(clip?.cueSeconds))
                cueTime.text = info.cue.toFixed(7);
            note = remembered ? "Repère mémorisé conservé" : "Estimation · confiance " + Math.round(100 * info.confidence) + " %";
        }
        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 12
            spacing: 6
            Label {
                text: source.caption
                font.bold: true
                color: root.tokens.accent
            }
            Ui.ComboBox {
                id: choice
                objectName: "syncClip" + source.keyName
                Layout.fillWidth: true
                model: root.choices.map(c => (c.trackIndex + 1) + "  ·  #" + c.id + "  ·  " + c.displayName)
                Accessible.name: source.caption
                onActivated: index => source.choose(index)
            }
            RowLayout {
                Label {
                    text: "Tempo d’origine"
                    Layout.fillWidth: true
                }
                Ui.TextField {
                    inputMethodHints: Qt.ImhFormattedNumbersOnly
                    id: tempo
                    objectName: "syncBpm" + source.keyName
                    Layout.preferredWidth: 82
                    maximumLength: 8
                    Accessible.name: source.caption + " en BPM"
                }
                Ui.Button {
                    text: "÷2"
                    implicitWidth: 36
                    enabled: Number.isFinite(source.bpm)
                    onClicked: tempo.text = (source.bpm / 2).toFixed(3)
                    Accessible.name: "Diviser le tempo par deux"
                }
                Ui.Button {
                    text: "×2"
                    implicitWidth: 36
                    enabled: Number.isFinite(source.bpm)
                    onClicked: tempo.text = (source.bpm * 2).toFixed(3)
                    Accessible.name: "Doubler le tempo"
                }
            }
            RowLayout {
                Label {
                    text: "Premier temps (s)"
                    Layout.fillWidth: true
                }
                Ui.TextField {
                    inputMethodHints: Qt.ImhFormattedNumbersOnly
                    id: cueTime
                    objectName: "syncCue" + source.keyName
                    Layout.preferredWidth: 110
                    maximumLength: 12
                    Accessible.name: source.caption + " · premier temps depuis le début de l’extrait source en secondes"
                }
            }
            Label {
                Layout.fillWidth: true
                text: source.note
                font.pixelSize: 12
                color: root.tokens.muted
                elide: Text.ElideRight
            }
        }
    }
    contentItem: ColumnLayout {
        spacing: 10
        RowLayout {
            Layout.fillWidth: true
            enabled: !root.busy
            Source {
                id: a
                caption: "A   /   Référence"
                keyName: "A"
            }
            Source {
                id: b
                caption: "B   /   Titre entrant"
                keyName: "B"
            }
        }
        RowLayout {
            Layout.fillWidth: true
            enabled: !root.busy
            Label {
                text: "Durée visée"
            }
            Ui.ComboBox {
                id: lengthChoice
                objectName: "syncLength"
                model: ["4 mesures", "8 mesures", "16 mesures", "Secondes"]
                implicitWidth: 134
                Accessible.name: "Durée de la transition"
            }
            Ui.TextField {
                inputMethodHints: Qt.ImhFormattedNumbersOnly
                id: duration
                objectName: "syncSeconds"
                visible: lengthChoice.currentIndex === 3
                text: "4"
                Layout.preferredWidth: 64
                Accessible.name: "Durée en secondes"
            }
            Item {
                Layout.fillWidth: true
            }
            Label {
                text: "Décalage B (ms)"
            }
            Ui.TextField {
                inputMethodHints: Qt.ImhFormattedNumbersOnly
                id: offset
                objectName: "syncOffset"
                text: "0"
                Layout.preferredWidth: 76
                Accessible.name: "Décalage fin du titre entrant en millisecondes"
            }
            Ui.CheckBox {
                id: power
                text: "Puissance constante"
                checked: true
            }
        }
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: 64
            radius: 4
            color: root.tokens.well
            Label {
                anchors.fill: parent
                anchors.margins: 10
                verticalAlignment: Text.AlignVCenter
                wrapMode: Text.Wrap
                color: root.problem ? root.tokens.amber : root.tokens.text
                text: root.problem || ("B à " + root.targetTempo.toFixed(2) + " BPM   ·   durée " + (100 * root.ratio).toFixed(2) + " %   ·   hauteur conservée\nPremier temps aligné à la mesure la plus proche de " + root.seconds.toFixed(2) + " s de chevauchement.")
            }
        }
        Label {
            Layout.fillWidth: true
            Layout.fillHeight: true
            wrapMode: Text.Wrap
            verticalAlignment: Text.AlignVCenter
            color: root.tokens.muted
            textFormat: Text.PlainText
            text: root.state.stage === "analyse" ? "Analyse rythmique locale des deux extraits…" : root.state.stage === "stopping" ? "Arrêt en cours…" : root.state.stage === "preview" ? "Préparation et écoute en boucle sur la sortie PipeWire par défaut. Le projet reste intact." : root.feedback || "L’écoute utilise la sortie PipeWire par défaut. Les originaux restent intacts."
        }
        RowLayout {
            Ui.Button {
                objectName: "syncAnalyse"
                text: "Analyser"
                enabled: !root.busy && !!a.clip && !!b.clip && a.clip.id !== b.clip.id
                onClicked: root.perform("sync.analyse")
            }
            Ui.Button {
                objectName: "syncPreview"
                text: root.busy ? "Arrêter" : "Écouter la boucle"
                enabled: root.busy || !root.problem
                onClicked: root.busy ? root.dispatch("sync.stop", "") : root.perform("sync.preview")
            }
            Item {
                Layout.fillWidth: true
            }
            Ui.Button {
                text: "Annuler"
                onClicked: root.reject()
            }
            Ui.Button {
                objectName: "syncApply"
                text: "Appliquer"
                accent: true
                enabled: !root.problem && root.state.stage !== "analyse"
                onClicked: root.perform("sync.apply")
            }
        }
    }
}
