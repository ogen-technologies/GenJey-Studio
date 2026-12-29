import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "clockDialog"
    title: "Métrique et métronome"
    modal: true
    width: Math.min(560, parent.width - 40)
    height: Math.min(400, parent.height - 60)
    standardButtons: Dialog.Close
    required property var state
    required property var tokens
    required property string generation
    required property string status
    property string capturedGeneration: ""
    readonly property var denominators: [1, 2, 4, 8, 16, 32]
    signal command(string id, string target, real first, real second)
    function scope() {
        return JSON.stringify({
            session: capturedGeneration
        });
    }
    onOpened: {
        standardButton(Dialog.Close).text = "Fermer";
        capturedGeneration = generation;
        numerator.value = state.numerator || 4;
        denominator.currentIndex = denominators.indexOf(state.denominator || 4);
        level.text = String((state.levelMilli === undefined ? 200 : state.levelMilli) / 10);
    }
    contentItem: Ui.ScrollView {
        id: details
        clip: true
        contentWidth: availableWidth
        ColumnLayout {
            width: details.availableWidth
            spacing: 12
            Label {
                text: "Métrique du projet"
                color: root.tokens.text
                font.bold: true
            }
            RowLayout {
                SpinBox {
                    id: numerator
                    objectName: "clockNumerator"
                    from: 1
                    to: 32
                    editable: true
                    Accessible.name: "Nombre de temps par mesure"
                }
                Label {
                    text: "/"
                }
                Ui.ComboBox {
                    id: denominator
                    objectName: "clockDenominator"
                    model: root.denominators
                    Accessible.name: "Valeur d'un temps de la mesure"
                }
                Ui.Button {
                    objectName: "clockApplyMeter"
                    text: "Appliquer"
                    enabled: root.state.canEditMeter === true
                    onClicked: root.command("transport.meter", root.scope(), numerator.value, root.denominators[denominator.currentIndex])
                    Accessible.description: "Une édition annulable ; notes et clips gardent leur position"
                }
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                text: "En 7/8, le clic marque sept croches et accentue la première. Changer la métrique ne déplace aucune note ni aucun clip."
                Accessible.name: text
            }
            Label {
                text: "Métronome d'écoute"
                color: root.tokens.text
                font.bold: true
            }
            RowLayout {
                Ui.Button {
                    objectName: "clockToggle"
                    text: root.state.enabled ? "Couper le clic" : "Activer le clic"
                    enabled: root.state.canToggle === true
                    onClicked: root.command("transport.metronome", root.scope(), 0, 0)
                    Accessible.name: "Activer ou couper le métronome d'écoute"
                }
                Ui.TextField {
                    id: level
                    objectName: "clockLevel"
                    Layout.preferredWidth: 80
                    validator: DoubleValidator {
                        bottom: 0
                        top: 100
                        decimals: 1
                    }
                    Accessible.name: "Niveau du clic en pourcentage de zéro à cent"
                }
                Label {
                    text: "%"
                }
                Ui.Button {
                    objectName: "clockApplyLevel"
                    text: "Niveau"
                    enabled: root.state.canListen === true && level.acceptableInput
                    onClicked: root.command("transport.metronome_level", root.scope(), Math.round(Number(level.text.replace(",", ".")) * 10), 0)
                }
            }
            Label {
                objectName: "clockState"
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                text: root.state.pending ? "Application audio en attente…" : ((root.state.enabled ? "Clic activé" : "Clic coupé") + " · niveau confirmé " + (root.state.levelMilli || 0) / 10 + " %")
                Accessible.name: text
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                text: "Trajet : métronome → sorties audio actives. Le clic joue pendant la lecture, reste séparé de la prise brute et n'entre pas dans le WAV exporté."
                Accessible.name: text
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                color: root.tokens.muted
                text: root.status
                Accessible.name: text
            }
        }
    }
}
