pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Rectangle {
    id: strip
    required property int index
    required property var desk
    readonly property var manager: desk.manager
    readonly property var tokens: desk.tokens
    readonly property var channel: desk.channels[index] || null
    readonly property string uid: channel ? String(channel.id) : ""
    readonly property string label: channel?.name || ""
    readonly property bool selected: !!channel && uid === desk.trackId
    readonly property bool bus: desk.isBus(channel)
    readonly property var inputs: desk.routes[uid] || []
    readonly property string editKey: desk.editContext + "/" + uid
    readonly property color tint: channel ? manager.readableColor(channel.color) : tokens.muted
    readonly property string output: channel ? manager.outputName(channel) : ""
    readonly property bool sendsToSelection: !!desk.trackId && channel?.output === desk.trackId
    readonly property bool receivesSelection: !!uid && desk.selected?.output === uid
    readonly property bool narrow: width < 94
    readonly property bool shortStrip: desk.shortStrips
    readonly property var effects: channel?.effects || []
    readonly property bool activeFx: effects.some(e => !e.bypassed)
    readonly property string path: bus ? inputs.map(t => t.name).join(" + ") : manager.kindName(channel || {})
    objectName: "consoleStrip_" + uid
    radius: 5
    color: selected ? Qt.tint(tokens.panel, Qt.alpha(tint, 0.1)) : bus ? tokens.panelRaised : tokens.panel
    border.color: selected ? tint : receivesSelection || sendsToSelection ? tokens.accent : tokens.border
    border.width: selected ? 2 : 1

    function focusHeader() {
        header.forceActiveFocus(Qt.ShortcutFocusReason);
    }
    function db(value) {
        if (value <= 0)
            return "−∞ dB";
        const number = 20 * Math.log10(value);
        return (number >= 0.05 ? "+" : "") + number.toFixed(1).replace(".", ",") + " dB";
    }
    TapHandler {
        acceptedButtons: Qt.RightButton
        onTapped: point => strip.desk.popup(strip.channel, strip.mapToItem(strip.desk, point.position), header)
    }
    component Key: TrackAction {
        contextKey: strip.editKey
        horizontalPadding: 2
        padding: 2
        implicitHeight: strip.shortStrip ? 23 : 26
        font.pixelSize: 12
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        Layout.preferredWidth: 0
        enabled: !!strip.channel
        onActiveFocusChanged: if (activeFocus) strip.desk.revealKeyboardTarget(this)
    }
    ColumnLayout {
        anchors.fill: parent
        anchors.margins: strip.narrow || strip.shortStrip ? 4 : 6
        spacing: strip.shortStrip ? 2 : 4
        Key {
            id: header
            objectName: "consoleTrack_" + strip.uid
            Layout.preferredHeight: strip.shortStrip ? 42 : 50
            hint: strip.label + "\n" + (strip.path ? strip.path + " → " : "") + strip.output
                  + "\n← → pour changer de piste · Page précédente ou suivante pour sauter un écran"
                  + "\nClic droit pour les commandes de piste"
            Accessible.name: "Sélectionner " + strip.label
            Accessible.selected: strip.selected
            onInvoke: strip.desk.select(strip.uid, false)
            Keys.onLeftPressed: strip.desk.selectAt(strip.index - 1)
            Keys.onRightPressed: strip.desk.selectAt(strip.index + 1)
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Home)
                    strip.desk.selectAt(0);
                else if (event.key === Qt.Key_End)
                    strip.desk.selectAt(strip.desk.channels.length - 1);
                else if (event.key === Qt.Key_PageUp || event.key === Qt.Key_PageDown)
                    strip.desk.page(strip.index, event.key === Qt.Key_PageUp ? -1 : 1);
                else
                    return;
                event.accepted = true;
            }
            Keys.onMenuPressed: strip.desk.popup(strip.channel, header.mapToItem(strip.desk, 4, height), header)
            background: Rectangle {
                radius: 4
                color: Qt.alpha(strip.tint, header.hovered || strip.selected ? 0.22 : 0.09)
                border.color: header.visualFocus ? strip.tint : "transparent"
                Rectangle {
                    width: parent.width
                    height: 3
                    color: strip.channel?.color || strip.tint
                    radius: 2
                }
            }
            contentItem: ColumnLayout {
                spacing: 1
                RowLayout {
                    Layout.fillWidth: true
                    Layout.topMargin: 3
                    Layout.leftMargin: 4
                    Layout.rightMargin: 4
                    spacing: 4
                    Ui.Icon {
                        Layout.preferredWidth: 14
                        Layout.preferredHeight: 14
                        color: strip.tint
                        name: strip.channel?.frozen ? "freeze" : strip.manager.kindIcon(strip.channel || {})
                    }
                    Label {
                        visible: !!strip.channel?.automationSummary && !strip.narrow
                        color: strip.tokens.amber
                        text: "Read"
                        font.pixelSize: 10
                    }
                    Label {
                        Layout.fillWidth: true
                        text: strip.bus ? strip.inputs.length + " IN" : String(strip.desk.tracks.indexOf(strip.channel) + 1).padStart(2, "0")
                        font.pixelSize: 11
                        font.weight: Font.DemiBold
                        horizontalAlignment: Text.AlignRight
                        color: strip.tint
                    }
                }
                Label {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    text: strip.label
                    textFormat: Text.PlainText
                    color: strip.tokens.text
                    font.pixelSize: 12
                    font.weight: Font.DemiBold
                    horizontalAlignment: Text.AlignHCenter
                    elide: Text.ElideMiddle
                }
            }
        }
        Key {
            objectName: "consoleFx_" + strip.uid
            glyph: strip.effects.length || strip.channel?.frozen ? "fx" : "plus"
            text: strip.effects.length ? strip.effects.length + "/4" : "Effet"
            ink: strip.activeFx ? strip.tokens.accent : strip.tokens.muted
            hint: "Afficher les inserts de " + strip.label + "\n" + (strip.effects.map(e => strip.manager.effectName(e.program)).join(" → ") || "Aucun effet")
            onInvoke: strip.desk.select(strip.uid, true)
            Accessible.name: hint
        }
        Item {
            id: inserts
            readonly property int columns: strip.effects.length > 2 ? strip.desk.insertColumns : 1
            readonly property int rowHeight: strip.shortStrip ? 24 : 26
            visible: strip.desk.insertRows > 0
            Layout.fillWidth: true
            Layout.preferredHeight: (rowHeight + 2) * strip.desk.insertRows - 2
            Repeater {
                model: strip.effects.length
                delegate: RowLayout {
                    id: slot
                    required property int index
                    readonly property var effect: strip.effects[index]
                    readonly property string device: String(effect?.id || "")
                    readonly property string address: strip.editKey + "/" + device
                    readonly property string name: effect ? strip.manager.effectName(effect.program) : ""
                    readonly property bool bypassed: !!effect?.bypassed
                    readonly property bool current: strip.selected && strip.desk.mixGestures.deviceId === device
                    x: (index % inserts.columns) * (width + 2)
                    y: Math.floor(index / inserts.columns) * (inserts.rowHeight + 2)
                    width: Math.floor((inserts.width + 2) / inserts.columns) - 2
                    height: inserts.rowHeight
                    spacing: 1
                    Key {
                        objectName: "consoleBypass_" + strip.uid + "_" + slot.device
                        contextKey: slot.address
                        visible: slot.width >= 64
                        enabled: !!slot.effect && !strip.channel?.frozen && !strip.desk.armed
                        Layout.fillWidth: false
                        Layout.preferredWidth: 23
                        Layout.fillHeight: true
                        quiet: false
                        glyph: "bypass"
                        ink: slot.bypassed ? strip.tokens.muted : strip.tokens.accent
                        hint: (slot.bypassed ? "Activer " : "Désactiver ") + slot.name + " · " + strip.label
                        Accessible.name: hint
                        Accessible.checkable: true
                        Accessible.checked: !slot.bypassed
                        onInvoke: strip.manager.send("effect.bypass", {
                            track: strip.uid, device: slot.device, bypassed: !slot.bypassed
                        })
                    }
                    Key {
                        id: insertButton
                        objectName: "consoleInsert_" + strip.uid + "_" + slot.device
                        contextKey: slot.address
                        enabled: !!slot.effect
                        Layout.fillHeight: true
                        text: slot.effect ? strip.desk.effectTab(slot.effect.program, width) : ""
                        font.pixelSize: strip.narrow || inserts.columns === 2 ? 11 : 12
                        font.strikeout: slot.bypassed
                        quiet: false
                        highlighted: slot.current
                        ink: slot.bypassed ? strip.tokens.muted : slot.current ? strip.tokens.accent : strip.tokens.text
                        hint: (strip.channel?.frozen ? "Consulter " : "Éditer ") + slot.name + " · " + strip.label
                              + "\nInsert " + (slot.index + 1) + (slot.bypassed ? " · Désactivé" : " · Actif")
                        Accessible.name: hint
                        Accessible.selected: slot.current
                        onInvoke: strip.desk.editInsert(strip.channel, slot.device)
                        contentItem: Text {
                            text: insertButton.text
                            textFormat: Text.PlainText
                            font: insertButton.font
                            fontSizeMode: Text.HorizontalFit
                            minimumPixelSize: 10
                            color: insertButton.ink
                            elide: Text.ElideRight
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                        }
                    }
                }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: 4
            Key {
                objectName: "consoleMute_" + strip.uid
                text: "M"
                quiet: false
                accent: !!strip.channel?.muted
                palette.highlight: strip.tokens.danger
                ink: accent ? strip.tokens.well : strip.channel?.familyMute ? strip.tokens.danger : strip.tokens.text
                hint: "Muet · " + strip.label + (strip.channel?.familyMute ? " (groupe muet)" : "")
                Accessible.checkable: true
                Accessible.checked: accent
                Accessible.name: hint
                onInvoke: strip.manager.command("track.mute", strip.uid, 0, 0)
            }
            Key {
                objectName: "consoleSolo_" + strip.uid
                text: "S"
                quiet: false
                accent: !!strip.channel?.solo
                palette.highlight: strip.tokens.amber
                ink: accent ? strip.tokens.well : strip.tokens.text
                hint: "Solo · " + strip.label
                Accessible.checkable: true
                Accessible.checked: accent
                Accessible.name: hint
                onInvoke: strip.manager.send("track.solo", {track: strip.uid})
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: 1
            MixAdjustment {
                id: pan
                objectName: "consolePan_" + strip.uid
                desk: strip.desk
                targetKey: strip.uid
                channel: strip.channel
                parameter: "Pan"
                writeKey: "track/" + strip.uid + "/Pan"
                Layout.fillWidth: true
                Layout.preferredWidth: 0
                Layout.preferredHeight: strip.shortStrip ? 22 : 26
                Layout.minimumWidth: 0
                from: -1
                to: 1
                stepSize: 0.01
                original: writing ? desk.writer.writeValue : channel?.pan || 0
                onCommit: next => strip.manager.command("track.pan", strip.uid, next, 0)
                Accessible.name: "Panoramique · " + strip.label
                readonly property int positionPct: Math.round(Math.abs(value) * 100)
                readonly property string display: positionPct ? (value < 0 ? "Gauche " : "Droite ") + positionPct + " %" : "Centre"
                ToolTip.visible: hovered || pressed
                ToolTip.text: display + " · " + listening
                Accessible.description: ToolTip.text
                background: Rectangle {
                    anchors.centerIn: parent
                    width: pan.availableWidth
                    height: 3
                    radius: 2
                    color: strip.tokens.border
                    Rectangle {
                        x: Math.min(parent.width / 2, pan.visualPosition * parent.width)
                        width: Math.abs(pan.visualPosition - 0.5) * parent.width
                        height: parent.height
                        color: strip.tint
                    }
                    Rectangle { anchors.centerIn: parent; width: 1; height: 11; color: strip.tokens.muted }
                }
            }
            Key {
                objectName: "consoleCenter_" + strip.uid
                Layout.fillWidth: false
                Layout.preferredWidth: strip.narrow ? 30 : 35
                horizontalPadding: 0
                font.pixelSize: 11
                font.weight: Font.DemiBold
                text: pan.positionPct ? (pan.value < 0 ? "G" : "D") + pan.positionPct : "C"
                hint: "Recentrer le panoramique de " + strip.label + " · " + pan.display
                Accessible.name: hint
                ink: pan.positionPct ? strip.tint : strip.tokens.muted
                enabled: !!strip.channel && !strip.desk.armed
                onInvoke: if (strip.channel.pan !== 0) strip.manager.command("track.pan", strip.uid, 0, 0)
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 0
            spacing: 2
            MixFader {
                id: volume
                objectName: "consoleGain_" + strip.uid
                desk: strip.desk
                Layout.preferredWidth: strip.narrow ? 27 : 46
                Layout.fillHeight: true
                Layout.minimumHeight: 0
                targetKey: strip.uid
                channel: strip.channel
                parameter: "Gain"
                writeKey: "track/" + strip.uid + "/Gain"
                original: Math.pow((writing ? desk.writer.writeValue : channel?.gain || 0) / 4, 1 / 3)
                gestureValue: 4 * Math.pow(value, 3)
                onCommit: next => strip.manager.command("track.gain", strip.uid, 4 * Math.pow(next, 3), 0)
                Accessible.name: "Volume · " + strip.label + ", " + strip.db(gestureValue)
                Accessible.description: listening
                ToolTip.visible: pressed
                ToolTip.text: strip.db(gestureValue) + " · " + listening
            }
            Ui.StereoMeter {
                objectName: "consoleMeter_" + strip.uid
                tokens: strip.tokens
                history: strip.desk.history
                trackId: strip.uid
                channelName: "Sortie de " + strip.label
                vertical: true
                Layout.fillWidth: true
                Layout.preferredWidth: 0
                Layout.minimumWidth: 0
                Layout.fillHeight: true
                Layout.minimumHeight: 0
                onActiveFocusChanged: if (activeFocus) strip.desk.revealKeyboardTarget(this)
            }
        }
        Key {
            objectName: "consoleUnity_" + strip.uid
            text: strip.db(volume.gestureValue)
            hint: "Rétablir 0 dB sur " + strip.label
            enabled: !!strip.channel && !strip.desk.armed
            ink: strip.channel?.effectiveMute ? strip.tokens.muted : strip.tokens.text
            onInvoke: if (strip.channel.gain !== 1) strip.manager.command("track.gain", strip.uid, 1, 0)
        }
        Key {
            objectName: "consoleOutput_" + strip.uid
            text: strip.output
            glyph: strip.narrow ? "" : "send"
            hint: "Sortie principale de " + strip.label + " → " + strip.output
            highlighted: strip.sendsToSelection || strip.receivesSelection
            ink: strip.channel?.output ? strip.tokens.accent : strip.tokens.muted
            onInvoke: strip.desk.connectInputs(String(strip.channel.output || ""), [strip.uid])
        }
    }
}
