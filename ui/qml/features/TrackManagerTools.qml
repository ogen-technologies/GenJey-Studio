pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Rectangle {
    id: tools
    required property var manager
    readonly property var tokens: manager.tokens
    readonly property var track: manager.track
    readonly property var selectedClip: manager.selectedClip
    readonly property bool full: manager.tracks.length >= manager.trackCapacity
    readonly property bool group: track?.kind === "Group"
    readonly property var siblings: manager.tracks.filter(t => track && String(t.groupParent || "") === String(track.groupParent || ""))
    readonly property int index: siblings.findIndex(t => String(t.id) === manager.selectedTrack)
    readonly property string contextKey: manager.editContext
    readonly property bool compact: width < 1030
    readonly property bool showNames: !compact && (!selectedClip || width >= 1230)

    color: tokens.panel

    component Divider: Rectangle {
        Layout.leftMargin: 6
        Layout.rightMargin: 6
        implicitWidth: 1
        implicitHeight: 24
        color: tools.tokens.border
    }

    Rectangle {
        width: parent.width
        height: 1
        color: tools.tokens.grid
    }
    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: 12
        anchors.rightMargin: 12
        spacing: 4

        RowLayout {
            enabled: !tools.full
            spacing: 2
            TrackAction {
                objectName: "createAudioTrack"
                glyph: "plus"
                text: "Audio"
                hint: "Créer une piste audio vide"
                ink: tools.tokens.accent
                contextKey: tools.contextKey
                Accessible.name: hint
                onInvoke: tools.manager.send("track.create_audio", {name: "Audio"})
            }
            TrackAction {
                objectName: "createInstrumentTrack"
                glyph: "plus"
                text: "Synthé"
                hint: "Créer une piste synthétiseur vide"
                contextKey: tools.contextKey
                Accessible.name: hint
                onInvoke: tools.manager.send("track.create_instrument", {name: "Synthétiseur"})
            }
            TrackAction {
                objectName: "createBusTrack"
                glyph: "plus"
                text: "Bus"
                hint: "Créer un bus stéréo"
                contextKey: tools.contextKey
                Accessible.name: hint
                onInvoke: tools.manager.send("track.create_bus", {name: "Bus"})
            }
            TrackAction {
                objectName: "createTrackGroup"
                glyph: "group"
                text: tools.compact && tools.selectedClip ? "" : "Regrouper"
                enabled: !!tools.manager.tracks.length
                hint: "Choisir les pistes d’un nouveau groupe"
                contextKey: tools.contextKey
                onInvoke: tools.manager.showGroups()
            }
        }
        Divider {}
        RowLayout {
            visible: !!tools.selectedClip
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            spacing: 7
            Ui.Icon {
                visible: !tools.compact
                name: tools.selectedClip?.kind === "Audio" ? "wave" : "piano"
                color: tools.manager.trackTint
            }
            Label {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                text: tools.selectedClip?.displayName || ""
                textFormat: Text.PlainText
                elide: Text.ElideRight
                color: tools.tokens.text
                font.weight: Font.DemiBold
                Accessible.name: "Clip sélectionné, " + text
                HoverHandler { id: clipHover }
                ToolTip.visible: clipHover.hovered
                ToolTip.text: Accessible.name
            }
            TrackAction {
                objectName: "isolateSample"
                visible: tools.selectedClip?.kind === "Audio"
                enabled: !tools.full
                glyph: "isolate"
                text: tools.compact ? "" : "Isoler + FX"
                hint: "Déplacer ce clip sur une nouvelle piste avec une copie indépendante du mix, du routage et des effets"
                Accessible.name: "Isoler le sample sélectionné avec des effets indépendants"
                contextKey: tools.contextKey
                onInvoke: tools.manager.send("clip.isolate", {clip: String(tools.selectedClip.id)})
            }
            TrackDestination {
                id: destination
                objectName: "clipTrackDestination"
                Layout.preferredWidth: tools.compact ? 126 : 180
                Layout.minimumWidth: 120
                model: tools.manager.tracks.filter(t => tools.selectedClip && String(t.id) !== String(tools.selectedClip.trackId)
                    && t.kind === (tools.selectedClip.kind === "Audio" ? "Audio" : "Instrument"))
                enabled: count > 0
                displayText: count ? currentText : "Aucune autre piste"
                Accessible.name: "Piste de destination du clip sélectionné"
            }
            TrackAction {
                objectName: "moveClipToTrack"
                text: tools.compact ? "Déplacer" : "Déplacer le clip"
                hint: "Déplacer le clip sélectionné sur la piste choisie"
                enabled: !!tools.selectedClip && destination.currentIndex >= 0
                contextKey: tools.contextKey + "/" + destination.currentIndex
                onInvoke: tools.manager.send("clip.moveTrack", {
                    track: String(destination.model[destination.currentIndex].id),
                    clip: String(tools.selectedClip.id),
                    start: tools.selectedClip.start
                })
            }
        }
        Label {
            visible: !tools.selectedClip
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            text: tools.full ? "Limite de " + tools.manager.trackCapacity + " pistes atteinte" : tools.track ? tools.track.name : "Sélectionnez une piste"
            textFormat: Text.PlainText
            elide: Text.ElideRight
            horizontalAlignment: Text.AlignRight
            color: tools.manager.trackTint
            font.weight: Font.DemiBold
        }
        Divider { visible: !!tools.track }
        RowLayout {
            visible: !!tools.track
            spacing: 3
            TrackAction {
                objectName: "managerTrackUp"
                glyph: "up"
                hint: "Monter la piste et son sous-arbre dans le même groupe"
                enabled: tools.index > 0
                contextKey: tools.contextKey
                onInvoke: tools.manager.send("track.move", {before: String(tools.siblings[tools.index - 1].id)})
            }
            TrackAction {
                objectName: "managerTrackDown"
                glyph: "down"
                hint: "Descendre la piste et son sous-arbre dans le même groupe"
                enabled: tools.index >= 0 && tools.index < tools.siblings.length - 1
                contextKey: tools.contextKey
                onInvoke: {
                    const following = tools.siblings[tools.index + 2];
                    tools.manager.send("track.move", {before: following ? String(following.id) : null});
                }
            }
            TrackAction {
                objectName: "duplicateTrack"
                visible: !tools.group
                enabled: !!tools.track && !tools.group && !tools.full
                glyph: "duplicate"
                text: tools.showNames ? "Dupliquer" : ""
                hint: "Dupliquer la piste et ses effets indépendamment"
                contextKey: tools.contextKey
                onInvoke: tools.manager.send("track.duplicate")
            }
            TrackAction {
                objectName: "removeTrack"
                visible: !tools.group
                enabled: !!tools.track && !tools.group
                glyph: "trash"
                text: tools.showNames ? "Supprimer" : ""
                ink: tools.tokens.danger
                hint: "Supprimer la piste " + (tools.track?.name || "") + " et ses clips. Ctrl+Z pour annuler. Les médias originaux sont conservés."
                Accessible.name: "Supprimer la piste " + (tools.track?.name || "")
                contextKey: tools.contextKey
                onInvoke: tools.manager.send("track.remove")
            }
            TrackAction {
                objectName: "dissolveTrackGroup"
                visible: tools.group
                enabled: tools.group && !tools.track.muted && !tools.track.solo
                text: tools.compact && tools.selectedClip ? "" : "Dissoudre en bus"
                glyph: "unlink"
                hint: "Dissoudre en bus. Conserver le bus, les inserts et le routage. Désactivez d’abord Muet et Solo."
                contextKey: tools.contextKey
                onInvoke: tools.manager.send("track.dissolve_group")
            }
        }
    }
}
