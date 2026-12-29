pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui
import QtQuick.Dialogs

Dialog {
    id: editor
    required property var tokens
    required property var waveStyle
    property var detail: null
    property string generation: ""
    property string status: ""
    property string capturedClip: ""
    property string capturedSession: ""
    property string chosenRegion: ""
    readonly property var comp: detail && String(detail.id) === capturedClip ? detail.comp : null
    signal command(string id, string payload)
    objectName: "takeEditor"
    title: "Prises et comp — sources conservées"
    modal: true
    width: Math.min(940, parent.width - 40)
    height: Math.min(650, parent.height - 60)
    standardButtons: Dialog.Close
    onOpened: {
        capturedClip = detail ? String(detail.id) : "";
        capturedSession = generation;
        chosenRegion = "";
    }
    onGenerationChanged: if (opened && generation !== capturedSession)
        close()
    onDetailChanged: if (opened && (!detail || String(detail.id) !== capturedClip))
        close()
    function send(id, values) {
        editor.command(id, JSON.stringify(Object.assign({
            session: capturedSession,
            clip: capturedClip
        }, values || {})));
    }
    function selectedRegion() {
        return comp ? comp.regions.find(r => r.id === chosenRegion) : null;
    }
    function addTake() {
        let fields = {
            source: sourcePath.text,
            source_offset: sourceOffset.text,
            destination_start: destination.text
        };
        if (takeName.text.trim() !== "")
            fields.name = takeName.text;
        if (takeLength.text.trim() !== "")
            fields.source_length = takeLength.text;
        send("take.add", fields);
    }
    FileDialog {
        id: file
        title: "Ajouter une prise WAV sans remplacer ses sources"
        nameFilters: ["Audio WAV (*.wav)"]
        onAccepted: sourcePath.text = decodeURIComponent(String(selectedFile).replace("file://", ""))
    }
    contentItem: ColumnLayout {
        spacing: 6
        RowLayout {
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: "Clip #" + editor.capturedClip + (editor.comp ? " • comp #" + editor.comp.id + " • " + editor.comp.sampleRate + " Hz" : " • audio original")
                color: editor.tokens.text
                font.bold: true
            }
            Ui.Button {
                objectName: "createTakeSet"
                text: "Créer le jeu de prises"
                visible: !editor.comp
                enabled: editor.capturedClip !== ""
                onClicked: editor.send("take.create", {})
                Accessible.name: "Convertir ce clip en jeu de prises sans changer son son"
            }
            Ui.Button {
                objectName: "takesUndo"
                text: "Annuler"
                onClicked: editor.command("edit.undo", "")
                Accessible.name: "Annuler la dernière modification"
            }
            Ui.Button {
                objectName: "takesRedo"
                text: "Rétablir"
                onClicked: editor.command("edit.redo", "")
                Accessible.name: "Rétablir la dernière modification"
            }
        }
        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: editor.comp ? "Choix de régions partagé par les clips " + editor.comp.linkedClips.map(id => "#" + id).join(", ") + ". Les fondus de comp et transformations restent locaux au clip #" + editor.capturedClip + "." : "Le média original reste immuable. Créer le jeu conserve trim, gain, fondus, reverse et position du clip."
            color: editor.tokens.muted
            Accessible.name: text
        }
        RowLayout {
            visible: !!editor.comp
            Ui.Button {
                objectName: "duplicateLinkedTake"
                text: "Dupliquer en liant"
                onClicked: editor.send("clip.duplicateLinked", {
                    start: editor.detail.start + editor.detail.length
                })
                Accessible.name: "Dupliquer en partageant explicitement les choix de comp"
            }
            Ui.Button {
                objectName: "independentTake"
                text: "Rendre indépendant"
                enabled: !!editor.comp && editor.comp.linkedClips.length > 1
                onClicked: editor.send("clip.makeIndependent", {})
                Accessible.name: "Détacher ce clip sans changement sonore"
            }
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: "Dupliquer dans l'arrangement produit une copie indépendante."
                color: editor.tokens.muted
                wrapMode: Text.Wrap
            }
        }
        TabBar {
            id: tabs
            objectName: "takeEditorTabs"
            Layout.fillWidth: true
            visible: !!editor.comp
            Ui.TabButton {
                text: "Régions du comp"
            }
            Ui.TabButton {
                text: "Prises et import"
            }
        }
        StackLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: !!editor.comp
            currentIndex: tabs.currentIndex
            ColumnLayout {
                RowLayout {
                    Label {
                        textFormat: Text.PlainText
                        text: "Coupe (frame absolue)"
                        color: editor.tokens.text
                    }
                    Ui.TextField {
                        id: split
                        objectName: "compSplitFrame"
                        text: editor.comp ? String(Math.floor(Number(editor.comp.length) / 2)) : "0"
                        Layout.preferredWidth: 120
                        Accessible.name: "Frame absolue de découpe dans le jeu de prises"
                    }
                    Ui.Button {
                        objectName: "splitCompRegion"
                        text: "Couper la région"
                        enabled: editor.selectedRegion() !== undefined && editor.selectedRegion() !== null
                        onClicked: editor.send("comp.split", {
                            region: editor.chosenRegion,
                            frame: split.text
                        })
                        Accessible.name: "Créer une frontière de comp en une modification annulable"
                    }
                    Item {
                        Layout.fillWidth: true
                    }
                }
                ListView {
                    id: regions
                    objectName: "compRegionList"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    reuseItems: true
                    model: editor.comp ? editor.comp.regions : []
                    ScrollBar.vertical: Ui.ScrollBar {}
                    delegate: Rectangle {
                        id: regionRow
                        required property var modelData
                        required property int index
                        width: regions.width
                        height: 70
                        color: editor.chosenRegion === regionRow.modelData.id ? editor.tokens.surface : editor.tokens.panel
                        border.color: editor.tokens.border
                        RowLayout {
                            anchors.fill: parent
                            anchors.margins: 6
                            Ui.Button {
                                objectName: "selectCompRegion_" + regionRow.index
                                text: "#" + regionRow.modelData.id + "  [" + regionRow.modelData.start + ", " + (Number(regionRow.modelData.start) + Number(regionRow.modelData.length)) + ")"
                                Layout.preferredWidth: 230
                                onClicked: editor.chosenRegion = regionRow.modelData.id
                                Accessible.name: "Sélectionner la région de comp de la frame " + regionRow.modelData.start + " sur " + regionRow.modelData.length + " frames"
                            }
                            Ui.ComboBox {
                                id: laneChoice
                                objectName: "compLane_" + regionRow.index
                                Layout.fillWidth: true
                                model: editor.comp ? [
                                    {
                                        id: "",
                                        name: "Silence explicite"
                                    }
                                ].concat(editor.comp.lanes) : []
                                textRole: "name"
                                currentIndex: Math.max(0, model.findIndex(l => l.id === regionRow.modelData.lane))
                                Accessible.name: "Prise choisie pour la région " + regionRow.modelData.id
                            }
                            Ui.Button {
                                objectName: "applyCompLane_" + regionRow.index
                                text: "Choisir"
                                onClicked: editor.send("comp.select", {
                                    region: regionRow.modelData.id,
                                    lane: laneChoice.model[laneChoice.currentIndex].id
                                })
                                Accessible.name: "Affecter la prise choisie à cette région du comp"
                            }
                            Ui.TextField {
                                id: fade
                                objectName: "compCrossfade_" + regionRow.index
                                text: regionRow.modelData.crossfade
                                Layout.preferredWidth: 80
                                enabled: regionRow.index > 0
                                Accessible.name: "Largeur du fondu centré avant cette région, en frames ; zéro retire le fondu"
                            }
                            Ui.Button {
                                objectName: "applyCompFade_" + regionRow.index
                                text: "Fondu"
                                enabled: regionRow.index > 0
                                onClicked: editor.send("comp.crossfade", {
                                    region: regionRow.modelData.id,
                                    frames: fade.text
                                })
                                Accessible.name: "Appliquer le fondu local à ce clip"
                            }
                        }
                    }
                }
                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    color: editor.tokens.muted
                    text: "Les frames appartiennent au jeu entier, avant trim et reverse du clip. Les fondus sont linéaires et centrés ; les deux prises doivent couvrir leurs poignées. Une prise incomplète ne remplit pas silencieusement les parties manquantes."
                }
            }
            ColumnLayout {
                GridLayout {
                    columns: 4
                    Layout.fillWidth: true
                    Label {
                        textFormat: Text.PlainText
                        text: "WAV local"
                        color: editor.tokens.text
                    }
                    Ui.TextField {
                        id: sourcePath
                        objectName: "takeSourcePath"
                        Layout.fillWidth: true
                        Layout.columnSpan: 2
                        placeholderText: "Chemin du WAV"
                        Accessible.name: "Fichier WAV à copier comme nouvelle prise"
                    }
                    Ui.Button {
                        text: "Parcourir"
                        onClicked: file.open()
                    }
                    Label {
                        textFormat: Text.PlainText
                        text: "Nom"
                        color: editor.tokens.text
                    }
                    Ui.TextField {
                        id: takeName
                        objectName: "takeName"
                        Layout.fillWidth: true
                        Accessible.name: "Nom de la prise ; vide reprend le nom du WAV"
                    }
                    Label {
                        textFormat: Text.PlainText
                        text: "Début dans la source"
                        color: editor.tokens.text
                    }
                    Ui.TextField {
                        id: sourceOffset
                        objectName: "takeSourceOffset"
                        text: "0"
                        Layout.preferredWidth: 120
                        Accessible.name: "Offset source de la prise en frames"
                    }
                    Label {
                        textFormat: Text.PlainText
                        text: "Début dans le jeu"
                        color: editor.tokens.text
                    }
                    Ui.TextField {
                        id: destination
                        objectName: "takeDestinationStart"
                        text: "0"
                        Layout.preferredWidth: 120
                        Accessible.name: "Position de la prise dans le jeu en frames"
                    }
                    Label {
                        textFormat: Text.PlainText
                        text: "Longueur (optionnelle)"
                        color: editor.tokens.text
                    }
                    Ui.TextField {
                        id: takeLength
                        objectName: "takeSourceLength"
                        placeholderText: "Portion disponible"
                        Layout.preferredWidth: 120
                        Accessible.name: "Longueur de la prise en frames ; vide utilise la portion disponible"
                    }
                }
                RowLayout {
                    Ui.Button {
                        objectName: "importTakeWav"
                        text: "Copier et ajouter la prise"
                        enabled: !!editor.comp
                        onClicked: editor.addTake()
                        Accessible.name: "Importer une copie WAV immuable et ajouter une lane sans changer le choix audible"
                    }
                    Label {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        text: "Même fréquence que le jeu. L'import conserve la cible au début de l'action ; sélectionner une autre piste ne la change pas."
                        color: editor.tokens.muted
                    }
                }
                ListView {
                    id: lanes
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    reuseItems: true
                    model: editor.comp ? editor.comp.lanes : []
                    ScrollBar.vertical: Ui.ScrollBar {}
                    delegate: Column {
                        id: laneRow
                        required property var modelData
                        width: lanes.width
                        height: 80
                        spacing: 2
                        Label {
                            textFormat: Text.PlainText
                            width: parent.width
                            elide: Text.ElideMiddle
                            text: laneRow.modelData.name + " #" + laneRow.modelData.id + " • " + laneRow.modelData.path
                            color: editor.tokens.text
                            Accessible.name: text
                        }
                        Label {
                            textFormat: Text.PlainText
                            text: "Source [" + laneRow.modelData.sourceOffset + ", +" + laneRow.modelData.sourceLength + ") → jeu à " + laneRow.modelData.destinationStart + " frames"
                            color: editor.tokens.muted
                        }
                        Ui.WaveformCanvas {
                            width: parent.width
                            height: 32
                            waveStyle: editor.waveStyle
                            waveColor: editor.tokens.accent
                            backgroundColor: editor.tokens.well
                            gridColor: editor.tokens.grid
                            drawGrid: false
                            peaks: laneRow.modelData.waveform
                            Accessible.name: "Aperçu agrégé de la source originale de " + laneRow.modelData.name + ", " + (peaks.length ? "non éditable" : "indisponible")
                        }
                    }
                }
            }
        }
        Label {
            textFormat: Text.PlainText
            Layout.fillWidth: true
            text: editor.status
            color: editor.tokens.text
            wrapMode: Text.Wrap
            maximumLineCount: 3
            Accessible.name: editor.status
        }
    }
}
