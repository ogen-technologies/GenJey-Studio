pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "crossfadeDialog"
    title: "Enchaîner deux clips"
    modal: true
    anchors.centerIn: parent
    width: Math.min(610, parent.width - 40)
    height: candidates.length > 0 ? 494 : 346
    required property var tokens
    required property var project
    required property string selectedClip
    property bool fitAfter: true
    property bool loopAfter: false
    signal pairChosen(var payload)
    property var candidates: []
    property var earlier: []
    property var current: null
    property string errorMessage: ""
    readonly property var first: earlier[previous.currentIndex] || null
    readonly property real seconds: duration.text.trim() ? Number(duration.text.trim().replace(",", ".")) : NaN
    readonly property real beats: seconds * Number(project.tempo || 120) / 60
    readonly property string problem: {
        if (!first || !current)
            return "Ajoutez un autre clip audio pour créer une transition.";
        if (!Number.isFinite(seconds) || seconds < 0)
            return "Indiquez une durée positive ou nulle en secondes.";
        if (beats >= Math.min(first.length, current.length))
            return "La transition doit être plus courte que chacun des clips.";
        if (beats > 0 && (beats + first.fadeIn > first.length || beats + current.fadeOut > current.length))
            return "Réduisez la durée pour préserver les fondus extérieurs.";
        return "";
    }
    property string captured: ""
    readonly property string contextKey: String(project.session) + "/" + String(project.revision) + "/" + selectedClip
    onContextKeyChanged: if (visible && captured !== contextKey)
        close()
    function openFor(clip, preferred) {
        if (!clip || clip.context !== "Arrangement" || clip.kind !== "Audio")
            return;
        captured = contextKey;
        errorMessage = "";
        current = clip;
        let pairs = [];
        let choices = [];
        for (let track of project.tracks) {
            for (let other of track.clips) {
                if (other.id === clip.id || other.kind !== "Audio")
                    continue;
                choices.push({
                    id: other.id,
                    name: (other.trackIndex + 1) + " · " + other.displayName + "  (#" + other.id + ")",
                    start: other.start,
                    length: other.length,
                    fadeIn: other.fadeIn
                });
                let a = other.start < clip.start ? other : clip;
                let b = a === clip ? other : clip;
                let overlap = a.start + a.length - b.start;
                if (a.start >= b.start || overlap < 0.0000005 || overlap >= b.length - 0.0000005)
                    continue;
                pairs.push({
                    title: a.displayName + "  →  " + b.displayName,
                    info: "Piste " + (a.trackIndex + 1) + " → " + (b.trackIndex + 1) + "   ·   " + (overlap * 60 / project.tempo).toFixed(3) + " s   ·   " + overlap.toFixed(3) + " noires",
                    payload: {
                        session: String(project.session),
                        revision: String(project.revision),
                        first: String(a.id),
                        second: String(b.id)
                    }
                });
            }
        }
        let preferredIndex = choices.findIndex(c => String(c.id) === preferred);
        if (preferredIndex > 0)
            choices.unshift(choices.splice(preferredIndex, 1)[0]);
        earlier = choices;
        previous.currentIndex = choices.length ? 0 : -1;
        duration.text = choices.length ? String(Math.min(3, Math.floor(30 * Math.min(choices[0].length, clip.length) / project.tempo * 100) / 100)) : "0";
        candidates = pairs;
        open();
    }
    contentItem: ColumnLayout {
        spacing: 10
        Label {
            Layout.fillWidth: true
            elide: Text.ElideRight
            textFormat: Text.PlainText
            text: root.current ? "Placer « " + root.current.displayName + " » après un autre clip" : ""
            font.bold: true
        }
        Ui.CheckBox {
            id: power
            objectName: "crossfadePower"
            visible: root.earlier.length > 0
            text: "Puissance constante · pour deux morceaux différents"
            Accessible.description: "Remplace le fondu linéaire par deux courbes complémentaires. Surveillez la crête du master."
        }
        RowLayout {
            visible: root.earlier.length > 0
            Layout.fillWidth: true
            Ui.ComboBox {
                id: previous
                objectName: "crossfadePrevious"
                Layout.fillWidth: true
                textRole: "name"
                model: root.earlier
                Accessible.name: "Clip à lire en premier"
                onActivated: root.errorMessage = ""
            }
            Label {
                text: "Fondu (s)"
            }
            Ui.TextField {
                id: duration
                objectName: "crossfadeSeconds"
                maximumLength: 12
                Accessible.name: "Durée du fondu en secondes, zéro pour juxtaposer les clips"
                onTextChanged: root.errorMessage = ""
            }
            Ui.Button {
                objectName: "crossfadeSequence"
                text: "Enchaîner"
                accent: true
                enabled: !root.problem && root.captured === root.contextKey
                onClicked: root.pairChosen({
                    session: String(root.project.session),
                    revision: String(root.project.revision),
                    first: String(root.first.id),
                    second: String(root.current.id),
                    power: power.checked,
                    sequenceSeconds: root.seconds
                })
            }
        }
        Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            color: root.problem || root.errorMessage ? root.tokens.amber : root.tokens.muted
            text: root.errorMessage || root.problem || "Le clip sélectionné commencera à " + ((root.first.start + root.first.length - root.beats) * 60 / root.project.tempo).toFixed(3) + " s, sur sa piste actuelle. À 0 s de fondu, les clips se suivent sans chevauchement."
        }
        RowLayout {
            visible: root.earlier.length > 0
            Layout.fillWidth: true
            spacing: 20
            Ui.CheckBox {
                objectName: "crossfadeFit"
                text: "Cadrer la transition"
                checked: root.fitAfter
                onToggled: root.fitAfter = checked
                Accessible.description: "Agrandir la zone de transition dans l’arrangement après application."
            }
            Ui.CheckBox {
                objectName: "crossfadeLoop"
                text: "Boucler avec 2 s de chaque côté"
                checked: root.loopAfter
                onToggled: root.loopAfter = checked
                Accessible.description: "Après application, préparer une boucle incluant deux secondes avant et après la transition, dans les limites du projet."
            }
        }
        Label {
            visible: root.candidates.length > 0
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: "Ou appliquer un fondu sur le chevauchement actuel sans déplacer les clips"
            font.bold: true
        }
        ListView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 4
            clip: true
            model: root.candidates
            ScrollBar.vertical: Ui.ScrollBar {}
            delegate: Ui.Button {
                id: choice
                required property int index
                required property var modelData
                objectName: "crossfadePair_" + index
                width: ListView.view.width - 16
                height: 54
                Accessible.name: modelData.title + " " + modelData.info
                contentItem: Column {
                    spacing: 3
                    Label {
                        width: parent.width
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        text: choice.modelData.title
                        font.bold: true
                    }
                    Label {
                        width: parent.width
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        color: root.tokens.muted
                        text: choice.modelData.info
                    }
                }
                onClicked: if (root.captured === root.contextKey)
                    root.pairChosen(Object.assign({}, modelData.payload, {
                        power: power.checked
                    }))
            }
        }
        Ui.Button {
            Layout.alignment: Qt.AlignRight
            text: "Annuler"
            onClicked: root.close()
        }
    }
}
