pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "routingManager"
    title: "Routage — bus et départs auxiliaires"
    modal: true
    focus: true
    width: Math.min(1000, parent.width - 24)
    height: Math.min(620, parent.height - 24)
    padding: 14
    readonly property bool compact: width < 870 || height < 566
    background: Rectangle {
        color: root.tokens.panel
        radius: 8
        border.color: root.tokens.border
    }
    header: Item {
        implicitHeight: 48
        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: 16
            anchors.rightMargin: 10
            spacing: 10
            Ui.Icon { name: "send"; color: root.tokens.accent }
            Label {
                Layout.fillWidth: true
                text: "Routage audio"
                font.pixelSize: 17
                font.weight: Font.DemiBold
            }
            TrackAction {
                objectName: "routingUndo"
                glyph: "undo"
                hint: "Annuler la dernière modification (Ctrl+Z)"
                enabled: !!root.project.canUndo
                onInvoke: root.command("edit.undo", "", 0, 0)
            }
            TrackAction {
                objectName: "routingRedo"
                glyph: "redo"
                hint: "Rétablir la modification (Ctrl+Maj+Z)"
                enabled: !!root.project.canRedo
                onInvoke: root.command("edit.redo", "", 0, 0)
            }
            TrackAction {
                objectName: "routingClose"
                glyph: "windowClose"
                hint: "Fermer le routage (Échap)"
                onInvoke: root.close()
            }
        }
        Rectangle {
            anchors.bottom: parent.bottom
            width: parent.width
            height: 1
            color: root.tokens.border
        }
    }
    property var project: ({})
    property var tokens
    property string selectedTrack: ""
    property string status: ""
    readonly property var tracks: project.tracks || []
    readonly property var track: tracks.find(t => String(t.id) === selectedTrack) || null
    readonly property var buses: tracks.filter(t => (t.kind === "Bus" || t.kind === "Group") && String(t.id) !== selectedTrack)
    readonly property var outputs: [
        {
            id: "",
            name: "Master — sortie stéréo"
        }
    ].concat(buses)
    signal command(string id, string target, real first, real second)
    signal effectsRequested
    function present(owner) {
        parent = owner;
        open();
    }
    function send(id, extra) {
        let p = {
            session: String(project.session),
            revision: String(project.revision),
            track: selectedTrack
        };
        for (let key in extra || {})
            p[key] = extra[key];
        command(id, JSON.stringify(p), 0, 0);
    }
    function number(text) {
        let s = String(text).trim();
        return s === "" ? NaN : Number(s.replace(",", "."));
    }
    function outputIndex() {
        return Math.max(0, outputs.findIndex(t => track && String(t.id) === track.output));
    }
    contentItem: RowLayout {
        spacing: 16
        ColumnLayout {
            Layout.preferredWidth: root.compact ? 164 : 222
            Layout.maximumWidth: root.compact ? 164 : 222
            Layout.fillHeight: true
            Ui.Button {
                objectName: "routingCreateBus"
                Layout.fillWidth: true
                text: "+ Bus stéréo"
                enabled: root.tracks.length < root.project.trackCapacity
                onClicked: root.send("track.create_bus", {
                    name: "Bus"
                })
                Accessible.name: "Créer un bus audio stéréo"
            }
            ListView {
                id: sources
                Layout.fillWidth: true
                spacing: 3
                currentIndex: root.tracks.findIndex(t => String(t.id) === root.selectedTrack)
                highlightMoveDuration: 0
                boundsBehavior: Flickable.StopAtBounds
                keyNavigationEnabled: false
                Layout.minimumHeight: 0
                Layout.fillHeight: true
                clip: true
                model: root.tracks
                ScrollBar.vertical: Ui.ScrollBar {}
                delegate: ItemDelegate {
                    id: routingTrackDelegate
                    required property var modelData
                    width: Math.max(0, ListView.view.width - 12)
                    height: 38
                    leftPadding: 12 + Math.min(4, modelData.groupDepth || 0) * 6
                    rightPadding: 5
                    text: (modelData.kind === "Group" ? "Groupe · " : modelData.kind === "Bus" ? "Bus · " : "") + modelData.name
                    highlighted: String(modelData.id) === root.selectedTrack
                    onActiveFocusChanged: if (activeFocus) sources.positionViewAtIndex(index, ListView.Contain)
                    required property int index
                    background: Rectangle {
                        radius: 4
                        color: routingTrackDelegate.highlighted ? root.tokens.selection
                            : routingTrackDelegate.hovered ? root.tokens.surface : root.tokens.well
                        border.color: routingTrackDelegate.visualFocus ? root.tokens.accent : "transparent"
                        Rectangle {
                            width: 3
                            height: 22
                            x: 4
                            anchors.verticalCenter: parent.verticalCenter
                            color: routingTrackDelegate.modelData.color
                        }
                    }
                    ToolTip.visible: hovered && routingName.truncated
                    ToolTip.text: text
                    onClicked: root.send("track.select", {
                        track: String(modelData.id)
                    })
                    Accessible.name: "Sélectionner " + modelData.kind + " " + modelData.name + ", profondeur " + (modelData.groupDepth || 0) + (modelData.familyMute && !modelData.muted ? ", mute hérité du parent" : "")
                    contentItem: Text {
                        id: routingName
                        text: routingTrackDelegate.text
                        font: routingTrackDelegate.font
                        color: routingTrackDelegate.highlighted ? root.tokens.accent : root.tokens.text
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        verticalAlignment: Text.AlignVCenter
                        horizontalAlignment: routingTrackDelegate.mirrored ? Text.AlignRight : Text.AlignLeft
                    }
                }
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "Connexions stéréo. Les entrées MIDI et l’armement restent inchangés."
                font.pixelSize: 12
                color: root.tokens.muted
            }
        }
        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: root.track ? root.track.name + "  →  " + root.outputs[root.outputIndex()].name : "Choisir une piste"
                font.weight: Font.DemiBold
                font.pixelSize: 16
                Layout.minimumWidth: 0
                elide: Text.ElideMiddle
                color: root.tokens.accent
                Accessible.name: text
            }
            RowLayout {
                Label {
                    text: "Sortie principale"
                }
                TrackDestination {
                    id: output
                    objectName: "routingOutput"
                    Layout.fillWidth: true
                    model: root.outputs
                    textRole: "name"
                    currentIndex: root.outputIndex()
                    Accessible.name: "Bus, groupe ou Master de destination audio réelle"
                }
                Ui.Button {
                    objectName: "routingApplyOutput"
                    text: "Connecter"
                    accent: output.currentIndex !== root.outputIndex()
                    enabled: root.track && output.currentIndex >= 0
                    onClicked: root.send("routing.output", {
                        destination: String(root.outputs[output.currentIndex].id)
                    })
                }
            }
            Ui.ScrollView {
                id: pathScroll
                objectName: "routingPathScroll"
                Layout.fillWidth: true
                Layout.preferredWidth: 0
                Layout.minimumWidth: 0
                rightPadding: 16
                Layout.preferredHeight: root.compact ? 92 : 96
                Layout.minimumHeight: 54
                Layout.maximumHeight: 96
                clip: true
                ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
                Label {
                    objectName: "routingSoundPath"
                    textFormat: Text.PlainText
                    width: pathScroll.availableWidth
                    wrapMode: Text.Wrap
                    text: root.track ? root.track.soundPath : ""
                    color: root.tokens.muted
                    font.pixelSize: 12
                    Accessible.name: text
                }
            }
            RowLayout {
                Ui.Button {
                    objectName: "routingMute"
                    text: "Muet"
                    highlighted: !!root.track?.muted
                    enabled: root.track
                    onClicked: root.command("track.mute", root.selectedTrack, 0, 0)
                    Accessible.description: root.track && root.track.kind === "Group" ? "Mute de ce groupe et de tous ses descendants, flags des membres conservés" : "Mute propre de cette piste ; un mute parent peut rester actif"
                }
                Ui.Button {
                    objectName: "routingSolo"
                    text: "Solo"
                    highlighted: !!root.track?.solo
                    enabled: root.track
                    onClicked: root.send("track.solo", {})
                    Accessible.description: root.track && root.track.kind === "Group" ? "Solo du groupe, descendants, sources extérieures connectées et retours partagés" : "Solo selon les connexions audio"
                }
                Ui.Button {
                    objectName: "routingEffects"
                    text: "Inserts et mix…"
                    enabled: root.track
                    onClicked: root.effectsRequested()
                }
                Item {
                    Layout.fillWidth: true
                }
            }
            Label {
                Layout.topMargin: 6
                text: "Départs auxiliaires  ·  " + (root.track?.sends.length ?? 0)
                font.weight: Font.DemiBold
                font.pixelSize: 15
                color: root.tokens.accent
            }
            RowLayout {
                TrackDestination {
                    id: newBus
                    objectName: "newSendBus"
                    Layout.fillWidth: true
                    model: root.buses
                    Layout.minimumWidth: 100
                    displayText: count ? currentText : "Créez un bus pour ajouter un départ"
                    textRole: "name"
                    Accessible.name: "Bus du nouveau départ"
                }
                Ui.ComboBox {
                    id: newTap
                    objectName: "newSendTap"
                    model: ["Post-fader", "Pré-fader"]
                    Accessible.name: "Départ avant ou après gain et panoramique"
                }
                Ui.Button {
                    objectName: "routingAddSend"
                    text: "+ Départ"
                    enabled: root.track && newBus.currentIndex >= 0
                    onClicked: root.send("routing.add_send", {
                        destination: String(root.buses[newBus.currentIndex].id),
                        gain: 0.25,
                        tap: newTap.currentIndex === 0 ? "PostFader" : "PreFader"
                    })
                }
            }
            Ui.ScrollView {
                id: sendScroll
                objectName: "routingSendScroll"
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumHeight: 50
                clip: true
                contentWidth: availableWidth
                ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
                ColumnLayout {
                    width: sendScroll.availableWidth
                    spacing: 8
                    Repeater {
                        model: root.track ? root.track.sends : []
                        delegate: RowLayout {
                            id: sendRow
                            required property var modelData
                            required property int index
                            Layout.fillWidth: true
                            Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                Layout.minimumWidth: 60
                                elide: Text.ElideRight
                                text: sendRow.modelData.name + (sendRow.modelData.enabled ? "" : " · SOLO/MUTE")
                                Accessible.name: "Send vers " + sendRow.modelData.name
                            }
                            Ui.TextField {
                                inputMethodHints: Qt.ImhFormattedNumbersOnly
                                id: sendGain
                                objectName: "sendGain_" + sendRow.index
                                Layout.preferredWidth: 70
                                text: sendRow.modelData.gainText
                                Accessible.name: "Niveau du send " + sendRow.modelData.id + " vers " + sendRow.modelData.name + ", de zéro à deux"
                            }
                            Ui.ComboBox {
                                id: sendTap
                                objectName: "sendTap_" + sendRow.index
                                model: ["Post-fader", "Pré-fader"]
                                currentIndex: sendRow.modelData.tap === "PreFader" ? 1 : 0
                                Accessible.name: "Tap du send vers " + sendRow.modelData.name
                            }
                            Ui.Button {
                                objectName: "routingApplySend_" + sendRow.index
                                text: "Appliquer"
                                Accessible.name: "Appliquer le send " + sendRow.modelData.id + " vers " + sendRow.modelData.name
                                onClicked: root.send("routing.set_send", {
                                    connection: String(sendRow.modelData.id),
                                    gain: root.number(sendGain.text),
                                    tap: sendTap.currentIndex === 0 ? "PostFader" : "PreFader"
                                })
                            }
                            Ui.Button {
                                objectName: "routingRemoveSend_" + sendRow.index
                                text: "Retirer"
                                palette.buttonText: root.tokens.danger
                                Accessible.name: "Retirer le send " + sendRow.modelData.id + " vers " + sendRow.modelData.name
                                onClicked: root.send("routing.remove_send", {
                                    connection: String(sendRow.modelData.id)
                                })
                            }
                        }
                    }
                    Label {
                        visible: root.track && root.track.sends.length === 0
                        text: "Aucun départ auxiliaire sur cette piste"
                        color: root.tokens.muted
                    }
                }
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "Les départs suivent les inserts. Pré-fader ignore le gain et le panoramique. Les boucles sont refusées."
                color: root.tokens.muted
                font.pixelSize: 12
            }
            Label {
                objectName: "routingStatus"
                textFormat: Text.PlainText
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                elide: Text.ElideRight
                HoverHandler { id: statusHover }
                ToolTip.visible: statusHover.hovered && truncated
                ToolTip.text: text
                text: root.status
                color: root.tokens.text
                Accessible.name: "Résultat de la commande : " + text
            }
        }
    }
    Action {
        shortcut: StandardKey.Undo
        enabled: root.opened
        onTriggered: root.command("edit.undo", "", 0, 0)
    }
    Action {
        shortcut: StandardKey.Redo
        enabled: root.opened
        onTriggered: root.command("edit.redo", "", 0, 0)
    }
}
