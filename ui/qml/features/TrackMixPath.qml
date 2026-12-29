pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls
import "../components" as Ui

// The wide console can show upstream tracks and the selected insert chain
// without hiding faders or instantiating the full editor a second time.
Rectangle {
    id: flow
    required property var desk
    readonly property var manager: desk.manager
    readonly property var tokens: desk.tokens
    readonly property var track: desk.selected
    readonly property bool bus: desk.isBus(track)
    readonly property var inputs: desk.inputs
    readonly property var effects: track?.effects || []
    color: tokens.panel
    border.color: tokens.border
    radius: 5
    component Section: Label {
        color: flow.tokens.muted
        font.weight: Font.DemiBold
        font.pixelSize: 11
        font.letterSpacing: 0.8
    }
    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 12
        spacing: 6
        RowLayout {
            Layout.fillWidth: true
            Ui.Icon { name: "send"; color: flow.manager.trackTint }
            Label {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                text: flow.track?.name || ""
                textFormat: Text.PlainText
                elide: Text.ElideRight
                font.pixelSize: 16
                font.weight: Font.DemiBold
                color: flow.manager.trackTint
            }
            TrackAction {
                objectName: "mixPathEdit"
                glyph: "settings"
                hint: "Ouvrir les réglages de la tranche"
                onInvoke: flow.manager.showInserts()
            }
        }
        RowLayout {
            Section {
                text: flow.bus ? "ENTRÉES  ·  " + flow.inputs.length : "SOURCE"
                Layout.fillWidth: true
            }
            TrackAction {
                visible: flow.bus
                text: "Modifier…"
                contextKey: flow.manager.editContext
                onInvoke: flow.desk.connectInputs(flow.desk.trackId, [])
            }
        }
        Rectangle {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 32
            color: flow.tokens.well
            radius: 4
            Label {
                anchors.fill: parent
                anchors.margins: 8
                verticalAlignment: Text.AlignVCenter
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                visible: !flow.bus || !flow.inputs.length
                text: flow.bus ? "Aucune sortie principale reliée" : !flow.track ? ""
                      : flow.manager.kindName(flow.track) + " · " + flow.manager.clipCount(flow.track)
                        + (flow.manager.clipCount(flow.track) > 1 ? " clips" : " clip")
                color: flow.tokens.muted
            }
            ListView {
                id: feeds
                anchors.fill: parent
                anchors.margins: 3
                model: flow.bus ? flow.inputs : []
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                ScrollBar.vertical: Ui.ScrollBar { id: scroll }
                delegate: TrackAction {
                    id: input
                    required property var modelData
                    required property int index
                    width: feeds.width - (scroll.visible ? scroll.width : 0)
                    height: 32
                    text: modelData.name
                    ink: flow.manager.readableColor(modelData.color)
                    glyph: flow.manager.kindIcon(modelData)
                    hint: "Accéder à " + modelData.name
                    contextKey: flow.manager.editContext + "/" + modelData.id
                    onInvoke: flow.desk.select(String(modelData.id), false)
                    onActiveFocusChanged: if (activeFocus) feeds.positionViewAtIndex(index, ListView.Contain)
                }
            }
        }
        RowLayout {
            Section { text: "INSERTS  ·  " + flow.effects.length + "/4"; Layout.fillWidth: true }
            TrackAction {
                glyph: "plus"
                hint: "Ouvrir les réglages pour ajouter un effet"
                enabled: flow.effects.length < 4 && !flow.track?.frozen
                onInvoke: flow.manager.showInserts()
            }
        }
        Repeater {
            model: flow.effects
            delegate: RowLayout {
                id: insert
                required property int index
                required property var modelData
                readonly property string address: flow.manager.editContext + "/" + modelData.id
                Layout.fillWidth: true
                Label {
                    text: String(insert.index + 1)
                    color: flow.tokens.muted
                    font.pixelSize: 11
                }
                TrackAction {
                    objectName: "mixPathInsert_" + insert.modelData.id
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    text: flow.manager.effectName(insert.modelData.program)
                    contextKey: insert.address
                    quiet: false
                    ink: insert.modelData.bypassed ? flow.tokens.muted : flow.tokens.text
                    highlighted: flow.manager.mixGestures.deviceId === String(insert.modelData.id)
                    font.strikeout: !!insert.modelData.bypassed
                    hint: (flow.track?.frozen ? "Consulter " : "Éditer ") + text
                    onInvoke: flow.desk.editInsert(flow.track, String(insert.modelData.id))
                }
                TrackAction {
                    contextKey: insert.address
                    glyph: "bypass"
                    enabled: !flow.track?.frozen && !flow.desk.armed
                    highlighted: !insert.modelData.bypassed
                    hint: (insert.modelData.bypassed ? "Activer " : "Désactiver ") + flow.manager.effectName(insert.modelData.program)
                    onInvoke: flow.manager.send("effect.bypass", {device: String(insert.modelData.id), bypassed: !insert.modelData.bypassed})
                }
            }
        }
        TrackAction {
            visible: !flow.effects.length
            text: "Ajouter un effet…"
            Layout.fillWidth: true
            quiet: false
            enabled: !flow.track?.frozen && !flow.desk.armed
            onInvoke: flow.manager.showInserts()
        }
        Section { text: "SORTIE" }
        TrackAction {
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            text: flow.track ? flow.manager.outputName(flow.track) : ""
            glyph: "send"
            contextKey: flow.manager.editContext
            highlighted: true
            onInvoke: {
                if (flow.track?.output)
                    flow.desk.select(String(flow.track.output), false);
                else
                    flow.desk.connectInputs("", [flow.desk.trackId]);
            }
        }
    }
}
