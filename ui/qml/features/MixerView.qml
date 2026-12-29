pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Rectangle {
    id: root
    objectName: "mixerView"
    property var tokens
    property var project: ({})
    property var meters: null
    required property var mixGestures
    property var writer: null
    readonly property bool armed: !!writer && writer.armed
    property string selectedTrack: ""
    property string selectedClip: ""
    signal command(string id, string target, real first, real second)
    signal action(string id)
    signal editEffect(string trackId, string deviceId)
    signal quickEffectsRequested(Item anchor, string trackId)
    signal closeRequested

    color: tokens.panel
    radius: tokens.radius
    clip: true
    readonly property var tracks: project.tracks || []
    readonly property int trackIndex: tracks.findIndex(t => String(t.id) === selectedTrack)
    readonly property var track: tracks[trackIndex] || null
    readonly property bool frozen: !!track && !!track.frozen
    readonly property var chain: track ? track.effects : []
    readonly property string trackKey: String(project.session) + "/" + selectedTrack
    readonly property string editContext: trackKey + "/" + String(project.revision) + "/" + selectedClip
    readonly property string chosenDevice: mixGestures.deviceId
    readonly property int insertIndex: {
        const index = chain.findIndex(e => String(e.id) === chosenDevice);
        return index >= 0 ? index : chain.length - 1;
    }
    readonly property var insert: chain[insertIndex] || null
    readonly property string deviceId: insert ? String(insert.id) : ""
    readonly property string insertName: insert ? catalog[insert.program.kind].title : ""
    readonly property var parameters: insert && programs.hasBandGain(insert.program) ? catalog[insert.program.kind].params : []
    readonly property var kinds: programs.kinds
    readonly property var catalog: programs.catalog
    Ui.EffectPrograms {
        id: programs
    }
    Ui.FxRemoveDialog {
        id: removal
        catalog: programs.catalog
        tokens: root.tokens
        project: root.project
        track: root.track
        onConfirmed: device => root.send("effect.remove", root.selectedTrack, {device})
    }
    Ui.MeterHistory {
        id: trackHistory
        master: false
        meters: root.meters
    }

    function send(id, targetTrack, extra) {
        const payload = Object.assign({
            session: String(project.session),
            revision: String(project.revision),
            track: String(targetTrack)
        }, extra || {});
        command(id, JSON.stringify(payload), 0, 0);
    }
    function selectChannel(targetTrack) {
        if (String(targetTrack) !== selectedTrack)
            send("track.select", targetTrack);
        return String(targetTrack) === selectedTrack;
    }
    function selectInsert(targetTrack, device) {
        if (selectChannel(targetTrack))
            mixGestures.selectInsert(targetTrack, device);
    }
    function focusChannel() {
        if (!visible)
            return;
        if (!tracks.length) {
            importButton.forceActiveFocus(Qt.ShortcutFocusReason);
            return;
        }
        const index = Math.max(0, trackIndex);
        strips.forceLayout();
        strips.positionViewAtIndex(index, ListView.Contain);
        const channel = strips.itemAtIndex(index) as Channel;
        if (channel)
            channel.focusTrack();
    }
    function adjustParameter(id, value) {
        if (!insert || !isFinite(value) || Math.fround(programs.fieldValue(insert.program,id)) === Math.fround(value))
            return;
        const program = programs.withField(insert.program, id, value);
        if (!program) return;
        send("effect.set", selectedTrack, {
            device: deviceId,
            program: program,
            bypassed: insert.bypassed
        });
    }
    function shiftInsert(direction) {
        const before = direction < 0 ? insertIndex - 1 : insertIndex + 2;
        mixGestures.selectInsert(selectedTrack, deviceId);
        send("effect.move", selectedTrack, {
            device: deviceId,
            before: before < chain.length ? String(chain[before].id) : null
        });
    }
    function scope(channel) {
        if (!channel)
            return "";
        if (channel.kind === "Group" || channel.kind === "Bus")
            return "Signal envoyé au bus";
        const count = channel.clips.length + (channel.launcherSlots || []).filter(slot => slot.kind === "Clip").length;
        return "Toute la piste · " + count + (count > 1 ? " clips" : " clip");
    }
    function output(channel) {
        if (!channel)
            return "";
        if (channel.muted)
            return "Muet";
        if (channel.familyMute)
            return "Groupe muet";
        if (channel.effectiveMute)
            return "Hors écoute";
        const bus = channel.output && tracks.find(t => String(t.id) === String(channel.output));
        const activeSends = channel.sends.filter(send => send.enabled).length;
        if (!bus && !channel.directOutput)
            return activeSends ? "Envois seuls" : "Hors écoute";
        return "→ " + (bus ? bus.name : "Master") + (activeSends ? "  +" + activeSends : "");
    }
    function decibels(gain) {
        if (gain <= 0)
            return "−∞ dB";
        const db = 20 * Math.log10(gain);
        return (db > 0.05 ? "+" : "") + db.toFixed(1) + " dB";
    }
    function panName(pan) {
        return Math.abs(pan) < 0.005 ? "Centre" : (pan < 0 ? "G " : "D ") + Math.round(Math.abs(pan) * 100);
    }
    function reveal() {
        if (visible && trackIndex >= 0 && strips.width > 0)
            strips.positionViewAtIndex(trackIndex, ListView.Contain);
    }
    function revealKeyboardTarget(control) {
        if (control.focusReason !== Qt.TabFocusReason && control.focusReason !== Qt.BacktabFocusReason)
            return;
        // A wheel gesture can leave the first or last channel only partly visible.
        // Reveal that channel on Tab without moving a pointer target mid-press.
        let item = control;
        while (item && item.parent !== strips.contentItem)
            item = item.parent;
        if (item)
            strips.positionViewAtIndex(item.index, ListView.Contain);
    }
    onTrackKeyChanged: {
        if (chooser && chooser.popup.visible)
            chooser.popup.close();
    }
    onTrackIndexChanged: Qt.callLater(reveal)
    onVisibleChanged: {
        if (visible)
            Qt.callLater(reveal);
        else if (chooser && chooser.popup.visible)
            chooser.popup.close();
    }

    // Preserve the binding to the projection even when Rust rejects an edit.
    // The local thumb is a preview. The release owns the only persistent edit.
    component MixerButton: Ui.Button {
        id: button
        property string targetKey: ""
        property string hint: ""
        ToolTip.text: hint
        ToolTip.visible: hint !== "" && (hovered || visualFocus)
        ToolTip.delay: 450
        signal invoke
        readonly property string contextKey: root.editContext + "/" + targetKey
        property string captured: ""
        implicitHeight: 26
        implicitWidth: Math.max(26, contentItem.implicitWidth + 14)
        padding: 3
        horizontalPadding: 5
        onPressed: captured = contextKey
        onCanceled: captured = ""
        onContextKeyChanged: captured = ""
        onActiveFocusChanged: if (activeFocus)
            root.revealKeyboardTarget(button)
        onClicked: {
            const valid = captured === contextKey && visible && enabled;
            captured = "";
            if (valid)
                invoke();
        }
    }

    component Channel: Rectangle {
        id: strip
        required property int index
        readonly property var channel: root.tracks[index] || null
        readonly property string trackId: channel ? String(channel.id) : ""
        readonly property bool selected: trackId === root.selectedTrack
        readonly property bool wide: width >= 262
        readonly property bool narrow: width < 164
        readonly property string label: channel ? channel.name : ""
        function focusTrack() {
            selectTrack.forceActiveFocus(Qt.ShortcutFocusReason);
        }
        width: strips.stripWidth
        height: strips.height
        color: selected ? root.tokens.panelRaised : root.tokens.well
        clip: true
        enabled: !!channel && x + width > strips.contentX && x < strips.contentX + strips.width
        Rectangle {
            anchors.top: parent.top
            anchors.left: parent.left
            anchors.right: parent.right
            height: 3
            color: strip.channel ? strip.channel.color : root.tokens.border
        }
        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 5
            anchors.topMargin: 6
            anchors.bottomMargin: 2
            spacing: 2
            MixerButton {
                id: selectTrack
                objectName: "mixerTrack_" + strip.trackId
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.preferredWidth: 0
                targetKey: strip.trackId
                text: (strip.index + 1) + "  " + strip.label
                quiet: !strip.selected
                highlighted: strip.selected
                font.weight: strip.selected ? Font.DemiBold : Font.Normal
                hint: text + (strip.channel && strip.channel.frozen ? " · Piste gelée" : "")
                Accessible.name: "Sélectionner la piste " + text
                Accessible.description: strip.channel ? strip.channel.soundPath : ""
                Accessible.selected: strip.selected
                onInvoke: root.send("track.select", strip.trackId)
            }
            RowLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: strip.narrow ? 2 : 5
                MixFader {
                    desk: root
                    id: volume
                    objectName: "mixerGain_" + strip.trackId
                    Layout.preferredWidth: strip.narrow ? 28 : 49
                    Layout.fillHeight: true
                    targetKey: strip.trackId
                    channel: strip.channel
                    parameter: "Gain"
                    writeKey: "track/" + strip.trackId + "/Gain"
                    original: writing ? Math.pow(root.writer.writeValue / 4, 1 / 3) : strip.channel ? Math.pow(strip.channel.gain / 4, 1 / 3) : 0
                    gestureValue: gain
                    readonly property real gain: 4 * Math.pow(value, 3)
                    onCommit: next => root.command("track.gain", strip.trackId, 4 * Math.pow(next, 3), 0)
                    Accessible.name: (writing ? "Automation du volume de " : "Volume de base de ") + strip.label + ", " + root.decibels(gain)
                    Accessible.description: "Glisser pour régler le gain. " + listening + ". Saisie numérique dans Pistes et effets."
                    ToolTip.visible: pressed
                    ToolTip.text: root.decibels(gain) + " · " + listening
                }
                Ui.StereoMeter {
                    id: trackMeter
                    objectName: "mixerMeter_" + strip.trackId
                    tokens: root.tokens
                    history: trackHistory
                    trackId: strip.trackId
                    channelName: "Sortie principale de " + strip.label
                    vertical: true
                    Layout.preferredWidth: strip.narrow ? 36 : 42
                    Layout.fillHeight: true
                    onActiveFocusChanged: if (activeFocus)
                        root.revealKeyboardTarget(trackMeter)
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.maximumWidth: strip.wide ? 106 : 168
                    spacing: Math.min(7, Math.max(1, (volume.height - 135) / 8))
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 2
                        MixerButton {
                            objectName: "mixerMute_" + strip.trackId
                            Layout.fillWidth: true
                            targetKey: strip.trackId
                            text: "M"
                            font.bold: accent
                            font.underline: accent
                            accent: strip.channel ? strip.channel.muted : false
                            palette.highlight: root.tokens.danger
                            Accessible.name: "Muet sur " + strip.label
                            Accessible.checkable: true
                            Accessible.checked: accent
                            hint: accent ? "Réactiver la piste" : "Couper le son de cette piste"
                            onInvoke: root.command("track.mute", strip.trackId, 0, 0)
                        }
                        MixerButton {
                            objectName: "mixerSolo_" + strip.trackId
                            Layout.fillWidth: true
                            targetKey: strip.trackId
                            text: "S"
                            font.bold: accent
                            font.underline: accent
                            accent: strip.channel ? strip.channel.solo : false
                            palette.highlight: root.tokens.amber
                            Accessible.name: "Solo de " + strip.label
                            Accessible.checkable: true
                            Accessible.checked: accent
                            hint: accent ? "Quitter le solo" : "Écouter le trajet de la piste en solo"
                            onInvoke: root.send("track.solo", strip.trackId)
                        }
                    }
                    MixerButton {
                        objectName: "mixerCenter_" + strip.trackId
                        enabled: !root.armed
                        Layout.fillWidth: true
                        targetKey: strip.trackId
                        quiet: true
                        font.pixelSize: 11
                        Layout.preferredWidth: 0
                        horizontalPadding: 1
                        text: (strip.narrow ? "" : "Pan  ") + root.panName(pan.value)
                        Accessible.name: "Recentrer le panoramique de " + strip.label
                        hint: "Panoramique · " + root.panName(pan.value) + "\nCliquer pour recentrer"
                        onInvoke: if (strip.channel.pan !== 0)
                            root.command("track.pan", strip.trackId, 0, 0)
                    }
                    MixAdjustment {
                        desk: root
                        id: pan
                        objectName: "mixerPan_" + strip.trackId
                        Layout.fillWidth: true
                        Layout.preferredWidth: 0
                        Layout.preferredHeight: 21
                        horizontalPadding: 1
                        targetKey: strip.trackId
                        from: -1
                        to: 1
                        stepSize: 0.01
                        channel: strip.channel
                        parameter: "Pan"
                        writeKey: "track/" + strip.trackId + "/Pan"
                        original: writing ? root.writer.writeValue : strip.channel ? strip.channel.pan : 0
                        background: Rectangle {
                            anchors.centerIn: parent
                            width: pan.availableWidth
                            height: 4
                            radius: 2
                            color: root.tokens.border
                            Rectangle {
                                x: Math.min(parent.width / 2, pan.visualPosition * parent.width)
                                width: Math.abs(pan.visualPosition - 0.5) * parent.width
                                height: parent.height
                                color: pan.writing ? root.tokens.amber : root.tokens.accent
                            }
                            Rectangle {
                                anchors.centerIn: parent
                                width: 1
                                height: 9
                                color: root.tokens.muted
                            }
                        }
                        onCommit: next => root.command("track.pan", strip.trackId, next, 0)
                        Accessible.name: (writing ? "Automation du panoramique de " : "Panoramique de base de ") + strip.label + ", " + root.panName(value)
                        Accessible.description: "Moins un à gauche, zéro au centre et un à droite. " + listening
                        ToolTip.visible: pressed
                        ToolTip.text: root.panName(value) + " · " + listening
                    }
                    MixerButton {
                        objectName: "mixerUnity_" + strip.trackId
                        enabled: !root.armed
                        Layout.fillWidth: true
                        Layout.preferredWidth: 0
                        horizontalPadding: 1
                        targetKey: strip.trackId
                        font.pixelSize: 11
                        text: root.decibels(volume.gain)
                        Accessible.name: "Rétablir le gain de " + strip.label + " à zéro décibel"
                        hint: "Gain de base · " + text + "\nCliquer pour rétablir 0 dB"
                        onInvoke: if (strip.channel.gain !== 1)
                            root.command("track.gain", strip.trackId, 1, 0)
                    }
                    MixerButton {
                        id: quickButton
                        objectName: "mixerFx_" + strip.trackId
                        Layout.fillWidth: true
                        targetKey: strip.trackId
                        enabled: !!strip.channel
                        highlighted: strip.selected
                        font.pixelSize: 11
                        text: strip.channel && strip.channel.effects.length ? "FX " + strip.channel.effects.length : "+ FX"
                        Accessible.name: "Afficher les effets de " + strip.label
                        hint: strip.channel && strip.channel.effects.length ? strip.channel.effects.map(effect => root.catalog[effect.program.kind].title + (effect.bypassed ? " (désactivé)" : "")).join(" → ") : "Choisir un effet"
                        onInvoke: root.quickEffectsRequested(quickButton, strip.trackId)
                    }
                }
                ColumnLayout {
                    visible: strip.wide && !!strip.channel && strip.channel.effects.length > 0
                    Layout.fillWidth: true
                    spacing: 3
                    Label {
                        Layout.fillWidth: true
                        text: "Inserts"
                        color: root.tokens.muted
                        font.pixelSize: 12
                    }
                    Repeater {
                        model: strip.wide && strip.channel ? strip.channel.effects.length : 0
                        delegate: MixerButton {
                            id: quick
                            required property int index
                            readonly property var processor: strip.channel && strip.channel.effects[index]
                            targetKey: processor ? String(processor.id) : ""
                            Layout.fillWidth: true
                            Layout.preferredWidth: 0
                            text: processor ? (index + 1) + "  " + root.catalog[processor.program.kind].tab : ""
                            hint: processor ? root.catalog[processor.program.kind].title + (processor.bypassed ? " · désactivé" : "") : ""
                            font.strikeout: !!processor && processor.bypassed
                            font.pixelSize: 12
                            highlighted: strip.selected && root.deviceId === targetKey
                            Accessible.name: "Régler " + hint + " sur " + strip.label
                            onInvoke: root.selectInsert(strip.trackId, targetKey)
                        }
                    }
                }
            }
            MixerButton {
                objectName: "mixerOutput_" + strip.trackId
                Layout.fillWidth: true
                Layout.preferredWidth: 0
                Layout.preferredHeight: 23
                targetKey: strip.trackId
                quiet: true
                horizontalPadding: 1
                text: strip.channel ? (strip.channel.automationSummary ? "Auto · " : "") + root.output(strip.channel) : ""
                palette.buttonText: strip.channel && (strip.channel.effectiveMute || strip.channel.automationSummary) ? root.tokens.amber : root.tokens.muted
                font.pixelSize: 11
                Accessible.name: "Routage de " + strip.label + " · " + text
                Accessible.description: strip.channel ? strip.channel.soundPath + ". " + strip.channel.automationSummary : ""
                hint: strip.channel ? "Routage de " + strip.label + "\n" + strip.channel.soundPath : ""
                onInvoke: if (root.selectChannel(strip.trackId))
                    root.action("routing.manager")
            }
        }
    }

    component Parameter: RowLayout {
        id: row
        required property int index
        readonly property var spec: root.parameters[index] || ["", "", 0, 1, 0.1, ""]
        readonly property string field: spec[0]
        readonly property real low: spec[2]
        readonly property real high: spec[3]
        readonly property real increment: spec[4]
        readonly property bool logarithmic: !!spec[6]
        readonly property real setting: root.insert ? Number(programs.fieldValue(root.insert.program, field) ?? low) : low
        readonly property real number: slider.pressed || slider.writing ? valueAt(slider.value) : setting
        readonly property real scale: spec[5] === "%" ? 100 : 1
        readonly property string inputValue: programs.formatValue(number, scale, 0)
        readonly property string display: inputValue + (spec[5] ? " " + spec[5] : "")
        spacing: 5
        function reveal() {
            const viewport = paramsView.contentItem as Flickable;
            if (viewport)
                viewport.contentY = Math.max(0, Math.min(row.y, Math.max(viewport.contentY, row.y + row.height - viewport.height)));
        }
        function valueAt(position) {
            const raw = logarithmic ? low * Math.pow(high / low, position) : position;
            return Math.max(low, Math.min(high, Number((Math.round(raw / increment) * increment).toFixed(3))));
        }
        Label {
            text: row.spec[1]
            color: slider.writing ? root.tokens.amber : root.tokens.text
            Layout.preferredWidth: 84
            font.pixelSize: 12
            elide: Text.ElideRight
        }
        MixAdjustment {
            desk: root
            id: slider
            objectName: "mixerParam_" + row.field
            targetKey: root.deviceId + "/" + row.field
            Layout.fillWidth: true
            Layout.preferredWidth: 0
            Layout.preferredHeight: 26
            from: row.logarithmic ? 0 : row.low
            to: row.logarithmic ? 1 : row.high
            stepSize: row.logarithmic ? 0.001 : row.increment
            channel: root.track
            effect: root.insert
            parameter: effect && row.field === programs.controlField(effect) ? effect.control.parameter : ""
            writeKey: "insert/" + root.deviceId + "/" + row.field
            readonly property real sourceValue: writing ? root.writer.writeValue : row.setting
            original: row.logarithmic ? Math.log(sourceValue / row.low) / Math.log(row.high / row.low) : sourceValue
            gestureValue: row.valueAt(value)
            onCommit: next => root.adjustParameter(row.field, row.valueAt(next))
            Accessible.name: root.insertName + " · " + row.spec[1] + " · " + row.display
            Accessible.description: "Réglage sur toute la piste. " + listening + ". Tab pour saisir une valeur."
            ToolTip.visible: pressed || (hovered && !root.armed)
            ToolTip.delay: pressed ? 0 : 550
            ToolTip.text: row.spec[1] + " · " + row.display + "\n" + listening
            onActiveFocusChanged: if (activeFocus)
                row.reveal()
        }
        // An edit belongs to one project revision, processor and parameter.
        // Tabbing away never commits an unfinished value or retargets it.
        Ui.TextField {
            inputMethodHints: Qt.ImhFormattedNumbersOnly
            id: input
            objectName: "mixerValue_" + row.field
            readonly property string contextKey: root.editContext + "/" + root.deviceId + "/" + row.field
            property string captured: ""
            property bool edited: false
            readonly property real parsed: programs.parseValue(text, row.spec[5], row.scale)
            readonly property bool invalid: activeFocus && edited && (!Number.isFinite(parsed) || parsed < row.low || parsed > row.high)
            Layout.preferredWidth: 85
            Layout.preferredHeight: 25
            maximumLength: 18
            enabled: !root.armed
            text: activeFocus ? row.inputValue : row.display
            horizontalAlignment: Text.AlignRight
            verticalAlignment: Text.AlignVCenter
            padding: 3
            rightPadding: 5
            color: invalid ? root.tokens.danger : slider.activeFocus || activeFocus ? root.tokens.accent : root.tokens.text
            font.pixelSize: 12
            font.features: ({ "tnum": 1 })
            palette.highlight: invalid ? root.tokens.danger : root.tokens.accent
            Accessible.name: "Valeur de " + row.spec[1] + " · " + root.insertName
            Accessible.description: "De " + row.low * row.scale + " à " + row.high * row.scale + " " + row.spec[5] + ". Entrée valide, Échap annule."
            ToolTip.visible: invalid || hovered
            ToolTip.delay: invalid ? 0 : 450
            ToolTip.text: Accessible.description
            function finish() {
                if (invalid)
                    return;
                const commit = edited && captured === contextKey && visible && enabled;
                const value = parsed;
                slider.forceActiveFocus();
                if (commit)
                    root.adjustParameter(row.field, value);
            }
            onActiveFocusChanged: {
                edited = false;
                captured = activeFocus ? contextKey : "";
                if (activeFocus) {
                    row.reveal();
                    // A pointer press sets the cursor after activeFocus changes.
                    Qt.callLater(function () {
                        if (input.activeFocus && !input.edited)
                            input.selectAll();
                    });
                }
            }
            onTextEdited: edited = true
            onContextKeyChanged: if (captured && captured !== contextKey)
                focus = false
            onVisibleChanged: if (!visible)
                focus = false
            Keys.onReturnPressed: finish()
            Keys.onEnterPressed: finish()
            Keys.onEscapePressed: slider.forceActiveFocus()
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 6
        spacing: 5
        RowLayout {
            Layout.fillWidth: true
            spacing: 5
            Ui.Icon {
                name: "mixer"
                color: root.tokens.accent
                Accessible.ignored: true
            }
            Label {
                text: "Console"
                font.weight: Font.DemiBold
                color: root.tokens.text
            }
            Label {
                objectName: "mixerScope"
                Layout.fillWidth: true
                Layout.preferredWidth: 0
                textFormat: Text.PlainText
                elide: Text.ElideRight
                text: {
                    if (!root.track)
                        return "";
                    if (root.armed)
                        return root.writer.captureMode + " · " + root.writer.capturedName + " · " + root.writer.parameterLabel;
                    const gesture = root.mixGestures.request;
                    if (gesture) {
                        const channel = root.mixGestures.trackById(gesture.track);
                        const fx = channel && gesture.device ? channel.effects.find(e => String(e.id) === gesture.device) : null;
                        return root.mixGestures.hint(channel, gesture.parameter, fx);
                    }
                    const automated = root.track.automationSummary;
                    if (!automated) {
                        const spec = programs.controlSpec(root.insert);
                        if (spec && (root.insert.bypassed || root.mixGestures.reading(root.track, root.insert.control.parameter, root.insert)
                                || root.mixGestures.ready))
                            return spec[1] + " · " + root.mixGestures.hint(root.track, root.insert.control.parameter, root.insert);
                        return root.scope(root.track);
                    }
                    if (root.width < 816)
                        return "Base · " + automated.replace("volume", "vol.").replace("panoramique", "pan");
                    return "Automation active · " + automated + " · valeurs de base";
                }
                color: root.armed || root.track && root.track.automationSummary ? root.tokens.amber : root.tokens.muted
                font.pixelSize: 12
                HoverHandler { id: scopeHover }
                ToolTip.visible: truncated && scopeHover.hovered
                ToolTip.text: text
            }
            MixerButton {
                objectName: "mixerAutomation"
                text: "Automation"
                enabled: !!root.track
                quiet: true
                hint: "Dessiner ou enregistrer une courbe d’automation"
                highlighted: !!root.track && !!root.track.automationSummary
                onInvoke: root.action("automation.editor")
            }
            MixerButton {
                objectName: "mixerRouting"
                text: "Routage"
                enabled: !!root.track
                quiet: true
                hint: root.track ? root.track.soundPath : ""
                onInvoke: root.action("routing.manager")
            }
            MixerButton {
                objectName: "mixerTracks"
                text: "Pistes / FX"
                hint: Accessible.name
                Accessible.name: "Ouvrir les réglages détaillés des pistes et des effets"
                onInvoke: root.action("track.manager")
            }
            Ui.Button {
                objectName: "mixerClose"
                text: "×"
                font.pixelSize: 18
                quiet: true
                padding: 1
                implicitWidth: 28
                implicitHeight: 26
                Accessible.name: "Fermer la console de mixage · F3"
                ToolTip.visible: hovered || visualFocus
                ToolTip.text: Accessible.name
                onClicked: root.closeRequested()
            }
        }
        ColumnLayout {
            visible: !root.tracks.length
            Layout.alignment: Qt.AlignCenter
            Layout.fillHeight: true
            spacing: 10
            Item { Layout.fillHeight: true }
            Label {
                Layout.alignment: Qt.AlignHCenter
                text: "Ajoutez une piste pour commencer le mixage"
                color: root.tokens.muted
            }
            RowLayout {
                Layout.alignment: Qt.AlignHCenter
                Ui.Button {
                    id: importButton
                    objectName: "mixerImport"
                    text: "Importer de l’audio"
                    accent: true
                    onClicked: root.action("project.import")
                }
                Ui.Button {
                    objectName: "mixerCreateTrack"
                    text: "Créer une piste audio"
                    onClicked: root.action("track.create_audio")
                }
            }
            Item { Layout.fillHeight: true }
        }
        RowLayout {
            visible: root.tracks.length > 0
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 0
            spacing: 6
            Item {
                Layout.fillWidth: true
                Layout.fillHeight: true
                ListView {
                    id: strips
                    objectName: "mixerStrips"
                    anchors.fill: parent
                    anchors.bottomMargin: stripBar.visible ? stripBar.height : 0
                    clip: true
                    orientation: ListView.Horizontal
                    interactive: false
                    keyNavigationEnabled: false
                    boundsBehavior: Flickable.StopAtBounds
                    spacing: 2
                    readonly property int columns: Math.max(1, Math.min(count, Math.floor((width + spacing) / (134 + spacing))))
                    readonly property int stripWidth: Math.floor((width + spacing) / columns) - spacing
                    onStripWidthChanged: Qt.callLater(root.reveal)
                    model: root.visible ? root.tracks.length : 0
                    delegate: Channel {}
                    ScrollBar.horizontal: Ui.ScrollBar {
                        id: stripBar
                        objectName: "mixerStripScrollBar"
                        parent: strips.parent
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        interactive: true
                        Accessible.name: "Parcourir les pistes de la console"
                    }
                }
                Ui.ViewportNavigation {
                    anchors.fill: strips
                    horizontalZoomEnabled: false
                    onPanRequested: function (dx, dy) {
                        const distance = dx !== 0 ? dx : dy;
                        strips.contentX = Math.max(strips.originX, Math.min(strips.originX + strips.contentWidth - strips.width, strips.contentX + distance));
                    }
                }
            }
            Rectangle {
                id: rack
                // Keep at least two channels at 640 px, three at 764 px and
                // five at 1144 px without sacrificing the numeric FX controls.
                Layout.preferredWidth: Math.max(300, Math.round((root.width - 18) * (root.tracks.length <= 2 ? 0.48 : 0.38)))
                Layout.fillHeight: true
                radius: root.tokens.radius
                color: root.tokens.panelRaised
                clip: true
                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 6
                    spacing: 4
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 5
                        MixerButton {
                            objectName: "mixerPreviousTrack"
                            visible: root.tracks.length > strips.columns
                            enabled: root.trackIndex > 0
                            text: "‹"
                            font.pixelSize: 18
                            Accessible.name: "Piste précédente"
                            hint: Accessible.name
                            onInvoke: root.send("track.select", root.tracks[root.trackIndex - 1].id)
                        }
                        MixerButton {
                            objectName: "mixerNextTrack"
                            visible: root.tracks.length > strips.columns
                            enabled: root.trackIndex + 1 < root.tracks.length
                            text: "›"
                            font.pixelSize: 18
                            Accessible.name: "Piste suivante"
                            hint: Accessible.name
                            onInvoke: root.send("track.select", root.tracks[root.trackIndex + 1].id)
                        }
                        Rectangle {
                            width: 4
                            height: 18
                            color: root.track ? root.track.color : root.tokens.border
                        }
                        Label {
                            objectName: "mixerTarget"
                            Layout.fillWidth: true
                            Layout.preferredWidth: 0
                            textFormat: Text.PlainText
                            text: root.track ? (root.frozen ? "Gel · " : "") + (root.trackIndex + 1) + "  " + root.track.name : "Piste"
                            font.weight: Font.DemiBold
                            color: root.tokens.text
                            elide: Text.ElideRight
                            Accessible.name: text + ", " + root.scope(root.track)
                            HoverHandler { id: targetHover }
                            ToolTip.visible: targetHover.hovered
                            ToolTip.text: Accessible.name
                        }
                        Label {
                            text: "Effets  " + root.chain.length + " / 4"
                            font.pixelSize: 12
                            color: root.tokens.muted
                            Accessible.name: root.chain.length + " inserts sur quatre"
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 5
                        Ui.ComboBox {
                            id: chooser
                            objectName: "mixerEffectKind"
                            Layout.fillWidth: true
                            Layout.preferredHeight: 26
                            model: root.kinds.map(kind => root.catalog[kind].title)
                            currentIndex: 2
                            enabled: !!root.track && !root.frozen && root.chain.length < 4
                            Accessible.name: "Effet à insérer après le dernier traitement de la piste"
                            ToolTip.visible: hovered && !popup.visible && currentIndex >= 0
                            ToolTip.delay: 450
                            ToolTip.text: currentIndex >= 0 ? root.catalog[root.kinds[currentIndex]].hint : ""
                        }
                        MixerButton {
                            objectName: "mixerAddEffect"
                            enabled: chooser.enabled && chooser.currentIndex >= 0
                            accent: enabled
                            text: root.frozen ? "Gelé" : root.chain.length === 4 ? "Complet" : "+ Ajouter"
                            Accessible.name: !root.track ? "Choisir une piste pour ajouter un effet" : root.frozen ? "Réactiver la piste pour ajouter un effet" : enabled ? "Ajouter " + chooser.currentText + " sur " + root.track.name : "Quatre inserts maximum par piste"
                            hint: Accessible.name
                            onInvoke: {
                                const size = root.chain.length;
                                root.send("effect.add", root.selectedTrack, {
                                    program: programs.create(root.kinds[chooser.currentIndex])
                                });
                                root.mixGestures.selectAdded(root.selectedTrack, size);
                            }
                        }
                    }
                    Label {
                        visible: !root.insert
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        wrapMode: Text.Wrap
                        lineHeight: 1.15
                        font.pixelSize: 12
                        text: !root.track ? "Choisissez une piste dans la console." : "Aucun insert sur cette piste.\n\n" + (chooser.currentIndex >= 0 ? root.catalog[root.kinds[chooser.currentIndex]].hint : "")
                        color: root.tokens.muted
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        visible: !!root.insert
                        spacing: 3
                        Repeater {
                            id: insertTabs
                            model: root.chain.length
                            delegate: MixerButton {
                                id: chip
                                required property int index
                                readonly property var processor: root.chain[index]
                                objectName: "mixerInsert_" + index
                                targetKey: processor ? String(processor.id) : ""
                                Layout.fillWidth: true
                                Layout.preferredWidth: 0
                                horizontalPadding: 1
                                text: processor ? (index + 1) + " " + root.catalog[processor.program.kind].tab : ""
                                highlighted: root.insertIndex === index
                                font.weight: highlighted ? Font.DemiBold : Font.Normal
                                font.strikeout: !!processor && processor.bypassed
                                font.pixelSize: 12
                                hint: Accessible.name
                                Accessible.name: processor ? (index + 1) + ". " + root.catalog[processor.program.kind].title + (processor.bypassed ? " désactivé" : " actif") : ""
                                Accessible.selected: highlighted
                                onInvoke: root.selectInsert(root.selectedTrack, targetKey)
                            }
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 3
                        visible: !!root.insert
                        enabled: !root.frozen
                        MixerButton {
                            objectName: "mixerEditEffect"
                            Layout.fillWidth: true
                            Layout.preferredWidth: 0
                            targetKey: root.deviceId
                            text: root.insertName + "…"
                            hint: "Régler " + root.insertName + " (F5)"
                            font.pixelSize: 12
                            onInvoke: root.editEffect(root.selectedTrack, root.deviceId)
                        }
                        MixerButton {
                            objectName: "mixerBypass"
                            targetKey: root.deviceId
                            text: root.insert && root.insert.bypassed ? "Inactif" : "Actif"
                            implicitWidth: 55
                            hint: Accessible.name
                            accent: !!root.insert && !root.insert.bypassed
                            palette.highlight: root.tokens.success
                            Accessible.name: (accent ? "Contourner " : "Activer ") + root.insertName
                            Accessible.checkable: true
                            Accessible.checked: accent
                            onInvoke: root.send("effect.bypass", root.selectedTrack, {
                                device: targetKey,
                                bypassed: !root.insert.bypassed
                            })
                        }
                        MixerButton {
                            objectName: "mixerEarlier"
                            targetKey: root.deviceId
                            text: "←"
                            enabled: root.insertIndex > 0
                            Accessible.name: "Avancer " + root.insertName + " dans la chaîne"
                            hint: Accessible.name
                            onInvoke: root.shiftInsert(-1)
                        }
                        MixerButton {
                            objectName: "mixerLater"
                            targetKey: root.deviceId
                            text: "→"
                            enabled: root.insertIndex < root.chain.length - 1
                            Accessible.name: "Reculer " + root.insertName + " dans la chaîne"
                            hint: Accessible.name
                            onInvoke: root.shiftInsert(1)
                        }
                        RemoveInsertButton {
                            objectName: "mixerRemove"
                            tokens: root.tokens
                            effectName: root.insertName
                            trackName: root.track?.name ?? ""
                            contextKey: root.editContext + "/" + root.deviceId
                            implicitHeight: 28
                            font.pixelSize: 12
                            horizontalPadding: 6
                            onActiveFocusChanged: if (activeFocus) root.revealKeyboardTarget(this)
                            onInvoke: removal.request(root.insert)
                        }
                    }
                    Ui.ScrollView {
                        id: paramsView
                        objectName: "mixerParameters"
                        visible: !!root.insert
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        Layout.minimumHeight: 0
                        Layout.preferredHeight: 0
                        contentHeight: paramColumn.implicitHeight
                        ColumnLayout {
                            id: paramColumn
                            enabled: !root.frozen
                            width: paramsView.availableWidth
                            spacing: 2
                            Ui.Button {
                                visible: root.insert?.program.kind === "MultiEq"
                                Layout.fillWidth: true
                                text: visible && root.insert?.program.kind === "MultiEq" ? programs.bandText(root.insert.program) + "   ·   Éditer la courbe  F5" : ""
                                onClicked: root.editEffect(root.selectedTrack, root.deviceId)
                            }
                            Repeater {
                                model: root.parameters.length
                                delegate: Parameter {
                                    Layout.fillWidth: true
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    onDeviceIdChanged: if (paramsView)
        paramsView.contentItem.contentY = 0
}
