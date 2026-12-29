pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Rectangle {
    id: strip
    required property var manager
    readonly property var tokens: manager.tokens
    readonly property var track: manager.track
    readonly property int trackIndex: manager.tracks.indexOf(track)
    readonly property bool group: !!track && track.kind === "Group"
    readonly property string contextKey: manager.editContext
    readonly property var groups: manager.tracks.filter(t => t.kind === "Group")
    readonly property var parentChoices: [{id: "", name: "Racine — sans groupe"}].concat(
        groups.filter(t => String(t.id) !== manager.selectedTrack && !(track?.groupMembers || []).includes(String(t.id))))
    readonly property bool changed: !!track && (trackName.text !== track.name || trackColor.text !== track.color)
    readonly property bool editing: changing || changed
    property bool changing: false
    color: Qt.tint(tokens.panel, Qt.alpha(manager.trackTint, 0.045))
    implicitHeight: content.implicitHeight + 20

    function startRename() {
        changing = true;
        trackName.forceActiveFocus(Qt.ShortcutFocusReason);
        trackName.selectAll();
    }
    function resetName() {
        if (!trackName || !trackColor)
            return;
        changing = false;
        trackName.text = track ? track.name : "";
        trackColor.text = track ? track.color : "";
        trackName.cursorPosition = 0;
    }
    function applyName() {
        if (!changed) {
            cancelName();
            return;
        }
        if (!save.enabled || !editing)
            return;
        manager.send("track.rename", {name: trackName.text, color: trackColor.text});
        if (!editing)
            editName.forceActiveFocus(Qt.OtherFocusReason);
    }
    function cancelName() {
        resetName();
        editName.forceActiveFocus(Qt.ShortcutFocusReason);
    }
    onContextKeyChanged: resetName()
    onTrackChanged: resetName()
    onVisibleChanged: resetName()
    Component.onCompleted: resetName()
    Keys.onShortcutOverride: event => {
        if (editing && event.key === Qt.Key_Escape)
            event.accepted = true;
    }
    Keys.onEscapePressed: event => {
        event.accepted = editing;
        if (editing)
            cancelName();
    }

    // The console owns the live faders. These entries preserve full precision
    // and send an explicit single edit, including when a Read curve is active.
    component ExactValue: RowLayout {
        id: field
        required property string parameter
        readonly property bool gain: parameter === "Gain"
        property bool decibels: false
        readonly property bool reading: strip.manager.mixGestures.reading(strip.track, parameter)
        readonly property string baseText: strip.track ? (gain ? strip.track.gainText : strip.track.panText) : ""
        readonly property string original: !decibels || !baseText ? baseText : db(Number(baseText), 2)
        readonly property real next: decibels ? parseDb(entry.text) : strip.manager.number(entry.text)
        readonly property bool valid: Number.isFinite(next) && next >= (gain ? 0 : -1) && next <= (gain ? 4 : 1)
        readonly property bool modified: entry.text !== original
        readonly property string rangeHint: decibels ? "Gain en dB jusqu’à +12,04 dB. Saisir −∞ pour le silence."
                                            : gain ? "Gain linéaire de 0 à 4" : "Panoramique de −1 à 1"
        readonly property string editKey: strip.contextKey
        enabled: !!strip.track && !strip.manager.mixGestures.armed
        spacing: 6
        function db(value, digits) {
            return value > 0 ? (20 * Math.log10(value)).toFixed(digits).replace(".", ",") : "−∞";
        }
        function parseDb(text) {
            const input = text.trim().replace("−", "-").replace(/\s*db$/i, "");
            if (/^-(?:∞|inf)$/i.test(input))
                return 0;
            const value = strip.manager.number(input);
            if (!Number.isFinite(value))
                return NaN;
            const linear = Math.fround(Math.pow(10, value / 20));
            return linear > 0 ? linear : NaN;
        }
        function apply() {
            if (!enabled || !valid) {
                entry.selectAll();
                return;
            }
            // Opening an entry in dB must never quantize its stored linear gain.
            if (modified && Math.fround(next) !== Math.fround(Number(baseText)))
                strip.manager.command(gain ? "track.gain" : "track.pan", strip.manager.selectedTrack, next, 0);
            else
                entry.text = original;
        }
        onEditKeyChanged: if (entry) entry.text = original
        onOriginalChanged: if (entry) entry.text = original
        onVisibleChanged: if (entry) entry.text = original
        Label {
            visible: !field.gain
            text: field.reading ? "Base Pan" : "Pan"
            color: field.reading ? strip.tokens.amber : strip.tokens.muted
        }
        TrackAction {
            objectName: field.gain ? "managerGainUnit" : ""
            visible: field.gain
            enabled: !field.modified
            quiet: false
            contextKey: field.editKey
            text: (field.reading ? "Base " : "") + (field.decibels ? "Gain dB" : "Gain ×")
            ink: field.reading ? strip.tokens.amber : strip.tokens.accent
            highlighted: field.decibels
            hint: field.decibels ? "Saisir le gain linéaire" : "Saisir le gain en décibels"
            Accessible.name: hint
            onInvoke: {
                field.decibels = !field.decibels;
                entry.forceActiveFocus(Qt.ShortcutFocusReason);
                entry.selectAll();
            }
        }
        Ui.TextField {
            id: entry
            objectName: "manager" + field.parameter + "Field"
            Layout.preferredWidth: field.gain ? 78 : 68
            text: field.original
            color: field.valid ? strip.tokens.text : strip.tokens.danger
            horizontalAlignment: TextInput.AlignHCenter
            inputMethodHints: Qt.ImhFormattedNumbersOnly
            Accessible.name: field.rangeHint
            Accessible.description: strip.manager.mixGestures.hint(strip.track, field.parameter) + ". Entrée pour appliquer, Échap pour annuler."
            ToolTip.visible: (activeFocus && !field.valid) || hovered
            ToolTip.text: Accessible.name + "\n" + Accessible.description
            onAccepted: field.apply()
            Keys.onShortcutOverride: event => {
                if (field.modified && event.key === Qt.Key_Escape)
                    event.accepted = true;
            }
            Keys.onEscapePressed: event => {
                event.accepted = field.modified;
                text = field.original;
            }
        }
        Item {
            Layout.preferredWidth: 54
            Layout.preferredHeight: 30
            TrackAction {
                objectName: "managerApply" + field.parameter
                anchors.centerIn: parent
                visible: field.modified
                enabled: field.valid
                glyph: "check"
                ink: strip.tokens.accent
                hint: field.gain ? "Appliquer le gain de piste" : "Appliquer le panoramique"
                contextKey: field.editKey
                onInvoke: field.apply()
            }
            Label {
                anchors.verticalCenter: parent.verticalCenter
                visible: !field.modified
                color: strip.tokens.muted
                font.pixelSize: 11
                text: field.decibels ? "× " + Number(field.baseText).toFixed(3).replace(".", ",")
                      : field.gain ? field.db(field.next, 1) + " dB"
                      : field.next === 0 ? "Centre" : (field.next < 0 ? "G " : "D ") + Math.round(Math.abs(field.next) * 100)
            }
        }
    }

    Rectangle {
        width: 3
        height: parent.height
        color: strip.track?.color || strip.tokens.border
    }
    ColumnLayout {
        id: content
        anchors.fill: parent
        anchors.leftMargin: 16
        anchors.rightMargin: 16
        anchors.topMargin: 10
        anchors.bottomMargin: 10
        spacing: 8

        RowLayout {
            Layout.fillWidth: true
            spacing: 5
            RowLayout {
                visible: !strip.editing && strip.manager.tracks.length > 1
                spacing: 2
                TrackAction {
                    objectName: "managerPreviousTrack"
                    glyph: "left"
                    quiet: false
                    enabled: strip.trackIndex > 0
                    hint: "Piste précédente"
                    contextKey: strip.contextKey
                    onInvoke: strip.manager.send("track.select", {track: String(strip.manager.tracks[strip.trackIndex - 1].id)})
                }
                Label {
                    text: String(strip.trackIndex + 1).padStart(2, "0")
                    color: strip.manager.trackTint
                    horizontalAlignment: Text.AlignHCenter
                    Layout.preferredWidth: 28
                    font.weight: Font.DemiBold
                    Accessible.name: "Piste " + text + " sur " + strip.manager.tracks.length
                }
                TrackAction {
                    objectName: "managerNextTrack"
                    glyph: "right"
                    quiet: false
                    enabled: strip.trackIndex >= 0 && strip.trackIndex + 1 < strip.manager.tracks.length
                    hint: "Piste suivante"
                    contextKey: strip.contextKey
                    onInvoke: strip.manager.send("track.select", {track: String(strip.manager.tracks[strip.trackIndex + 1].id)})
                }
            }
            Ui.Icon {
                Layout.preferredWidth: 22
                Layout.preferredHeight: 22
                name: strip.track ? strip.manager.kindIcon(strip.track) : "mixer"
                color: strip.manager.trackTint
            }
            Ui.TextField {
                id: trackName
                objectName: "trackNameField"
                Layout.fillWidth: true
                Layout.minimumWidth: 70
                Layout.maximumWidth: strip.editing ? 360 : Math.max(70, contentWidth + 18)
                Layout.preferredHeight: 34
                maximumLength: 512
                activeFocusOnTab: strip.editing
                color: strip.manager.trackTint
                font.weight: Font.DemiBold
                font.pixelSize: strip.editing ? 15 : 17
                placeholderText: "Nom de piste"
                Accessible.name: "Nom de la piste"
                Accessible.description: "Modifier le nom et la couleur en une édition"
                ToolTip.visible: hovered && !activeFocus
                ToolTip.delay: 450
                ToolTip.text: text + "\nRenommer la piste"
                background: Rectangle {
                    radius: strip.tokens.radius
                    color: strip.editing ? strip.tokens.background : "transparent"
                    border.color: trackName.activeFocus ? strip.tokens.accent
                                  : strip.editing || trackName.hovered ? strip.tokens.border : "transparent"
                }
                onActiveFocusChanged: if (activeFocus) strip.changing = true
                onAccepted: strip.applyName()
            }
            TrackAction {
                id: editName
                objectName: "editTrackIdentity"
                visible: !strip.editing
                glyph: "rename"
                ink: strip.tokens.muted
                hint: "Modifier le nom ou la couleur de la piste"
                onInvoke: strip.startRename()
            }
            RowLayout {
                visible: strip.editing
                spacing: 2
                Repeater {
                    // The project's four creation colors, plus two contrasting accents.
                    model: ["#68b9d9", "#d5a768", "#98bc7a", "#b69dd9", String(strip.tokens.accent), String(strip.tokens.danger)]
                    delegate: Ui.Button {
                        id: swatch
                        required property string modelData
                        implicitHeight: 28
                        implicitWidth: 25
                        padding: 3
                        horizontalPadding: 3
                        quiet: true
                        highlighted: trackColor.text.toLowerCase() === modelData
                        Accessible.name: "Couleur de piste " + modelData
                        Accessible.selected: highlighted
                        onClicked: trackColor.text = modelData
                        contentItem: Rectangle {
                            color: swatch.modelData
                            radius: 4
                        }
                    }
                }
            }
            Ui.TextField {
                id: trackColor
                objectName: "trackColorField"
                visible: strip.editing
                Layout.preferredWidth: 92
                maximumLength: 7
                placeholderText: "#RRGGBB"
                readonly property bool valid: /^#[0-9a-f]{6}$/i.test(text)
                color: valid ? strip.tokens.text : strip.tokens.danger
                Accessible.name: "Couleur RGB de la piste"
                ToolTip.visible: activeFocus && !valid
                ToolTip.text: "Couleur attendue au format #RRGGBB"
                onAccepted: strip.applyName()
            }
            TrackAction {
                id: save
                objectName: "applyTrackIdentity"
                visible: strip.editing
                enabled: strip.changed && !!trackName.text.trim() && trackColor.valid
                glyph: "check"
                text: "Appliquer"
                hint: "Appliquer le nom et la couleur en une édition"
                contextKey: strip.contextKey
                accent: true
                onInvoke: strip.applyName()
            }
            TrackAction {
                visible: strip.editing
                glyph: "close"
                hint: "Annuler les changements (Échap)"
                onInvoke: strip.cancelName()
            }
            Item {
                visible: !strip.editing
                Layout.fillWidth: true
            }
            Label {
                visible: !strip.editing && !!strip.track?.automationSummary
                color: strip.tokens.amber
                Layout.maximumWidth: 166
                elide: Text.ElideRight
                text: "Read · " + (strip.track?.automationSummary || "")
                font.pixelSize: 12
                Accessible.description: "Les courbes remplacent les valeurs de base. Modifiez-les dans Automation."
                HoverHandler { id: readHover }
                ToolTip.visible: readHover.hovered
                ToolTip.text: Accessible.description
            }
            TrackAction {
                objectName: "addPatternOnTrack"
                visible: !strip.editing && strip.track?.kind === "Instrument"
                text: "Pattern"
                glyph: "plus"
                hint: "Créer un pattern de huit temps sur cette piste"
                contextKey: strip.contextKey
                onInvoke: strip.manager.send("instrument.addClip", {start: 0})
            }
            TrackAction {
                objectName: "importOnTrack"
                visible: !strip.editing && strip.track?.kind === "Audio"
                text: "Importer…"
                glyph: "folder"
                hint: "Ajouter un fichier WAV, MP3 ou FLAC sur cette piste"
                contextKey: strip.contextKey
                onInvoke: strip.manager.importRequested(strip.manager.selectedTrack, String(strip.manager.project.session))
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 5
            TrackAction {
                objectName: "managerMute"
                text: "Muet"
                quiet: false
                accent: !!strip.track?.muted
                palette.highlight: strip.tokens.danger
                Accessible.checkable: true
                Accessible.checked: accent
                Accessible.name: strip.group ? "Mute propre du groupe et de tous ses descendants" : "Mute propre de cette piste"
                hint: strip.track ? strip.manager.muteScope(strip.track) : ""
                contextKey: strip.contextKey
                onInvoke: strip.manager.command("track.mute", strip.manager.selectedTrack, 0, 0)
            }
            TrackAction {
                objectName: "managerSolo"
                text: "Solo"
                quiet: false
                accent: !!strip.track?.solo
                palette.highlight: strip.tokens.amber
                Accessible.checkable: true
                Accessible.checked: accent
                hint: strip.group ? "Écouter le groupe, ses descendants, les sources connectées et les retours partagés"
                                  : "Écouter cette piste et ses connexions audio"
                contextKey: strip.contextKey
                onInvoke: strip.manager.send("track.solo")
            }
            Item { Layout.fillWidth: true }
            ExactValue { parameter: "Gain" }
            Item { Layout.fillWidth: true }
            ExactValue { parameter: "Pan" }
            Item { Layout.fillWidth: true }
            TrackAction {
                objectName: "routingManagerButton"
                Layout.preferredWidth: 150
                Layout.minimumWidth: 88
                text: strip.track ? strip.manager.outputName(strip.track) : "Routage"
                glyph: "send"
                ink: strip.manager.trackTint
                hint: "Routage vers " + text + " · Gérer la sortie et les départs auxiliaires"
                Accessible.name: hint
                contextKey: strip.contextKey
                onInvoke: strip.manager.routingRequested()
            }
        }

        RowLayout {
            visible: !!strip.groups.length
            spacing: 6
            Label {
                text: "Parent"
                color: strip.tokens.muted
            }
            TrackDestination {
                id: groupParent
                objectName: "trackGroupParent"
                Layout.preferredWidth: 162
                model: strip.parentChoices
                currentIndex: Math.max(0, model.findIndex(t => String(t.id) === String(strip.track?.groupParent || "")))
                Accessible.name: "Groupe parent de la piste, sans changer le routage audio"
            }
            TrackAction {
                objectName: "applyTrackGroupParent"
                text: "Déplacer"
                hint: "Déplacer le sous-arbre sans changer les connexions"
                enabled: groupParent.currentIndex >= 0
                         && String(groupParent.model[groupParent.currentIndex]?.id) !== String(strip.track?.groupParent || "")
                contextKey: strip.contextKey + "/" + groupParent.currentIndex
                onInvoke: strip.manager.send("track.group_parent", {parent: String(groupParent.model[groupParent.currentIndex].id)})
            }
            Label {
                objectName: "trackGroupScope"
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                textFormat: Text.PlainText
                elide: Text.ElideRight
                font.pixelSize: 12
                color: strip.track?.familyMute ? strip.tokens.danger : strip.tokens.muted
                text: strip.group ? "Solo avec descendants, sources et retours partagés"
                      : strip.track ? strip.manager.muteScope(strip.track) : ""
                Accessible.name: text + (strip.group ? ". Gain et inserts traitent seulement les signaux connectés au bus." : "")
                HoverHandler { id: scopeHover }
                ToolTip.visible: scopeHover.hovered
                ToolTip.text: Accessible.name
            }
        }
    }
}
