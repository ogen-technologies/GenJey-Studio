import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

ColumnLayout {
    id: editor
    required property var tokens
    property string device: ""
    property string deviceType: "Sampler"
    property var sample: null
    property var pads: []
    property string selectedPad: ""
    readonly property bool rack: deviceType === "DrumRack"
    readonly property var currentPad: pads.find(p => p.id === selectedPad) || (pads.length ? pads[0] : null)
    readonly property var currentSample: rack ? (currentPad ? currentPad.sample : null) : sample
    readonly property var params: currentSample ? currentSample.params : null
    signal apply(string pad, var values)
    function number(text) {
        let v = String(text).trim();
        return v === "" ? NaN : Number(v.replace(",", "."));
    }
    function display(key, fallback) {
        return currentSample ? currentSample.text[key] : fallback;
    }
    function applyProgram() {
        editor.apply(rack && currentPad ? currentPad.id : "", {
            root_key: number(root.text),
            attack_ms: number(attack.text),
            release_ms: number(release.text),
            gain: number(gain.text),
            pan: number(pan.text),
            looping: loop.checked
        });
    }
    function revealField(field) {
        let view = programScroll.contentItem;
        if (!view || view.contentY === undefined)
            return;
        let y = field.mapToItem(programFields, 0, 0).y;
        if (y < view.contentY)
            view.contentY = y;
        else if (y + field.height > view.contentY + programScroll.availableHeight)
            view.contentY = Math.max(0, y + field.height - programScroll.availableHeight);
    }
    spacing: 6
    RowLayout {
        Layout.fillWidth: true
        Label {
            Layout.fillWidth: true
            text: (editor.rack ? "BATTERIE" : "SAMPLER") + "  ·  #" + editor.device
            color: editor.tokens.accent
            font.bold: true
            textFormat: Text.PlainText
            elide: Text.ElideRight
        }
        Ui.ComboBox {
            objectName: "drumPadSelector"
            visible: editor.rack
            Layout.preferredWidth: Math.min(310, editor.width * 0.58)
            model: editor.pads.map(p => p.name + " · MIDI " + p.note + " · #" + p.id)
            currentIndex: Math.max(0, editor.pads.findIndex(p => p.id === editor.selectedPad))
            onActivated: function (index) {
                if (index >= 0 && index < editor.pads.length)
                    editor.selectedPad = editor.pads[index].id;
            }
            Accessible.name: "Pad dont le programme sera modifié"
        }
    }
    Label {
        Layout.fillWidth: true
        text: editor.rack ? "Programme du pad choisi dans tous les clips de la piste. Les notes partagent un seul pattern." : "Programme du sampler de toute la piste, y compris ses clips dupliqués."
        color: editor.tokens.muted
        wrapMode: Text.Wrap
        font.pixelSize: 11
    }
    Label {
        Layout.fillWidth: true
        text: "Source immuable : " + (editor.currentSample ? editor.currentSample.path : "absente") + (editor.rack && editor.currentPad ? " · MIDI " + editor.currentPad.note : "")
        color: editor.tokens.muted
        elide: Text.ElideMiddle
        textFormat: Text.PlainText
        font.pixelSize: 11
        Accessible.name: text
    }
    Ui.ScrollView {
        id: programScroll
        Layout.fillWidth: true
        Layout.fillHeight: true
        clip: true
        contentWidth: availableWidth
        ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
        GridLayout {
            id: programFields
            width: programScroll.availableWidth
            columns: width >= 560 ? 4 : 2
            columnSpacing: 10
            rowSpacing: 10
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 3
                Label {
                    text: "Note source · MIDI"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: root
                    objectName: "sampleRoot"
                    Layout.fillWidth: true
                    text: editor.params ? String(editor.params.root_key) : "60"
                    selectByMouse: true
                    Accessible.name: "Note MIDI à la hauteur originale du sample, de zéro à cent vingt-sept"
                    onActiveFocusChanged: if (activeFocus)
                        editor.revealField(root)
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 3
                Label {
                    text: "Attaque · ms"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: attack
                    objectName: "sampleAttack"
                    Layout.fillWidth: true
                    text: editor.display("attack_ms", "1")
                    selectByMouse: true
                    Accessible.name: "Attaque du sample en millisecondes, de zéro virgule cinq à cinq mille"
                    onActiveFocusChanged: if (activeFocus)
                        editor.revealField(attack)
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 3
                Label {
                    text: "Release · ms"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: release
                    objectName: "sampleRelease"
                    Layout.fillWidth: true
                    text: editor.display("release_ms", "30")
                    selectByMouse: true
                    Accessible.name: "Release du sample en millisecondes, de zéro virgule cinq à dix mille"
                    onActiveFocusChanged: if (activeFocus)
                        editor.revealField(release)
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 3
                Label {
                    text: "Gain programme · 0–1"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: gain
                    objectName: "sampleGain"
                    Layout.fillWidth: true
                    text: editor.display("gain", "1")
                    selectByMouse: true
                    Accessible.name: "Gain du sampler ou du pad choisi, de zéro à un"
                    onActiveFocusChanged: if (activeFocus)
                        editor.revealField(gain)
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 3
                Label {
                    text: "Panoramique · −1–1"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: pan
                    objectName: "samplePan"
                    Layout.fillWidth: true
                    text: editor.display("pan", "0")
                    selectByMouse: true
                    Accessible.name: "Pan du sampler ou du pad choisi, de moins un à un"
                    onActiveFocusChanged: if (activeFocus)
                        editor.revealField(pan)
                }
            }
            Ui.CheckBox {
                id: loop
                objectName: "sampleLoop"
                Layout.columnSpan: programFields.columns === 4 ? 3 : 1
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignBottom
                text: "Boucler la source"
                checked: editor.params ? editor.params.looping : false
                Accessible.name: "Boucler toute la source jusqu'à la fin de note"
                onActiveFocusChanged: if (activeFocus)
                    editor.revealField(loop)
            }
        }
    }
    RowLayout {
        Layout.fillWidth: true
        Label {
            Layout.fillWidth: true
            text: "Resampling linéaire : hauteur et durée liées. Appliquer relance les notes actives ; undo restaure le programme."
            color: editor.tokens.muted
            wrapMode: Text.Wrap
            font.pixelSize: 11
        }
        Ui.Button {
            objectName: "applySampleButton"
            text: "Appliquer le programme"
            enabled: editor.params !== null
            onClicked: editor.applyProgram()
            Accessible.name: "Modifier le programme sample en une transaction annulable"
        }
    }
}
