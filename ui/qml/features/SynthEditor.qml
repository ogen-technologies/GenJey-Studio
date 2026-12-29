import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

ColumnLayout {
    id: editor
    required property var tokens
    property var program: null
    property var programText: null
    property string device: ""
    signal apply(var values)
    function display(field, fallback) {
        return editor.programText ? editor.programText[field] : fallback;
    }
    function number(text) {
        let value = String(text).trim();
        return value === "" ? NaN : Number(value.replace(",", "."));
    }
    function applyProgram() {
        editor.apply({
            waveform: ["Sine", "Saw", "Square"][wave.currentIndex],
            attack_ms: number(attack.text),
            decay_ms: number(decay.text),
            sustain: number(sustain.text),
            release_ms: number(release.text),
            cutoff_hz: number(cutoff.text),
            gain: number(gain.text)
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
    Label {
        Layout.fillWidth: true
        text: "SYNTHÉTISEUR  ·  #" + editor.device
        color: editor.tokens.accent
        font.bold: true
        textFormat: Text.PlainText
        elide: Text.ElideRight
    }
    Label {
        Layout.fillWidth: true
        text: "Programme de toute la piste. Appliquer relance les notes actives ; annuler restaure le programme exact."
        color: editor.tokens.muted
        wrapMode: Text.Wrap
        font.pixelSize: 11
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
                    text: "Oscillateur"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.ComboBox {
                    id: wave
                    objectName: "synthWave"
                    Layout.fillWidth: true
                    model: ["Sinus", "Dent de scie", "Carré"]
                    currentIndex: editor.program ? ["Sine", "Saw", "Square"].indexOf(editor.program.waveform) : 1
                    Accessible.name: "Forme d'onde du synthétiseur"
                    onActiveFocusChanged: if (activeFocus)
                        editor.revealField(wave)
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 3
                Label {
                    text: "Filtre · Hz"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: cutoff
                    objectName: "synthCutoff"
                    Layout.fillWidth: true
                    text: editor.display("cutoff_hz", "1800")
                    selectByMouse: true
                    Accessible.name: "Fréquence du filtre en hertz, de vingt à vingt mille"
                    onActiveFocusChanged: if (activeFocus)
                        editor.revealField(cutoff)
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
                    Layout.fillWidth: true
                    text: editor.display("attack_ms", "5")
                    selectByMouse: true
                    Accessible.name: "Durée d'attaque en millisecondes, de zéro virgule cinq à cinq mille"
                    onActiveFocusChanged: if (activeFocus)
                        editor.revealField(attack)
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 3
                Label {
                    text: "Déclin · ms"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: decay
                    Layout.fillWidth: true
                    text: editor.display("decay_ms", "150")
                    selectByMouse: true
                    Accessible.name: "Durée du déclin en millisecondes, de zéro virgule cinq à cinq mille"
                    onActiveFocusChanged: if (activeFocus)
                        editor.revealField(decay)
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 3
                Label {
                    text: "Sustain · 0–1"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: sustain
                    Layout.fillWidth: true
                    text: editor.display("sustain", "0.65")
                    selectByMouse: true
                    Accessible.name: "Niveau de sustain, de zéro à un"
                    onActiveFocusChanged: if (activeFocus)
                        editor.revealField(sustain)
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
                    Layout.fillWidth: true
                    text: editor.display("release_ms", "120")
                    selectByMouse: true
                    Accessible.name: "Durée de release en millisecondes, de zéro virgule cinq à dix mille"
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
                    Layout.fillWidth: true
                    text: editor.display("gain", "0.2")
                    selectByMouse: true
                    Accessible.name: "Gain du programme instrument, de zéro à un"
                    onActiveFocusChanged: if (activeFocus)
                        editor.revealField(gain)
                }
            }
        }
    }
    RowLayout {
        Layout.fillWidth: true
        Label {
            Layout.fillWidth: true
            text: "Une application = une étape d'historique"
            font.pixelSize: 11
            color: editor.tokens.muted
            elide: Text.ElideRight
        }
        Ui.Button {
            objectName: "applySynthButton"
            text: "Appliquer le programme"
            enabled: editor.program !== null
            onClicked: editor.applyProgram()
            Accessible.name: "Modifier le synthétiseur de la piste en une transaction annulable"
        }
    }
}
