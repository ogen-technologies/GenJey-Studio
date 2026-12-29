pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Rectangle {
    id: root
    Ui.EffectPrograms {
        id: effectPrograms
    }
    objectName: "clipInspector"
    required property var tokens
    required property var mixGestures
    Ui.FxRemoveDialog {
        id: removal
        catalog: effectPrograms.catalog
        tokens: root.tokens
        project: root.project
        track: root.track
        onConfirmed: device => root.sendTrack("effect.remove", {device})
    }
    property var detail: null
    property var track: null
    property var project: ({})
    property bool compact: false
    property bool canReactivate: false
    readonly property bool frozen: !!track && !!track.frozen
    readonly property bool hasClip: detail !== null && detail !== undefined
    readonly property bool audioClip: hasClip && detail.kind === "Audio"
    readonly property string contextKey: hasClip ? String(detail.session) + ":" + String(detail.revision) + ":" + String(detail.id) : ""
    readonly property string trackKey: track ? String(project.session) + ":" + String(project.revision) + ":" + String(track.id) : ""
    readonly property var effects: track ? (track.effects || []) : []
    property string capturedClip: ""
    property string capturedTrack: ""
    property string gainGesture: ""
    property real gainAtPress: 1
    property bool gainCancelled: false
    property bool gainInDb: false
    // Preserve the exact multiplier through a round trip via rounded dB text.
    property real gainDraft: 1
    property bool initialized: false
    color: tokens.panel
    signal command(string id, string target, real value, real second)
    signal action(string id)
    signal editEffect(string trackId, string deviceId)
    signal trackCommand(string id, var payload)
    signal clipAction(string id, var payload)
    signal quickEffectsRequested(var anchor, string trackId)
    signal sharedChannelRequested(var scope)
    readonly property bool clipMenuOpen: clipMenu.visible || trackMenu.visible || addMenu.visible || effectMenu.visible || removal.visible
    readonly property string keyboardClip: hasClip && inspectorTabs.currentIndex === 0 && clipActions.activeFocus ? String(detail.id) : ""

    component Heading: Label {
        color: root.tokens.text
        font.pixelSize: root.tokens.fontSize
        font.weight: Font.DemiBold
        elide: Text.ElideRight
        textFormat: Text.PlainText
    }
    component Caption: Label {
        color: root.tokens.muted
        font.pixelSize: 11
        textFormat: Text.PlainText
        elide: Text.ElideRight
    }
    component QuickInsert: Ui.Button {
        Layout.fillWidth: true
        Layout.preferredWidth: 1
        horizontalPadding: 4
        enabled: !!root.track && !root.frozen && root.effects.length < 4
        ToolTip.visible: hovered
        ToolTip.text: Accessible.name + ". Ctrl+Z pour annuler."
    }
    component InsertItem: Ui.MenuAction {
        required property string kind
        objectName: "inspectorInsert_" + kind
        text: root.effectName(kind)
        enabled: addMenu.current
        Accessible.description: effectPrograms.catalog[kind].hint
        onTriggered: if (addMenu.current)
            root.addEffect(kind)
    }
    component ValueField: Ui.TextField {
        required property string savedValue
        property real minimum: 0
        property real maximum: 4
        property real parsed: root.number(text)
        readonly property bool valid: Number.isFinite(parsed) && parsed >= minimum && parsed <= maximum
        color: valid ? root.tokens.text : root.tokens.danger
        horizontalAlignment: TextInput.AlignHCenter
        Accessible.description: valid ? "Entrée pour appliquer, Échap pour rétablir." : "Valeur attendue entre " + minimum + " et " + maximum + "."
        ToolTip.visible: hovered || (activeFocus && !valid)
        ToolTip.text: Accessible.description
        ToolTip.delay: 450
        Keys.onEscapePressed: {
            text = savedValue;
            selectAll();
        }
    }

    function menuKey(event) {
        event.accepted = event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier));
        return event.accepted;
    }
    function number(value) {
        let text = String(value).trim();
        return text === "" ? NaN : Number(text.replace(",", "."));
    }
    function clockText(value) {
        const ms = Math.round(value * 60000 / Math.max(1, Number(project.tempo) || 120));
        return Math.floor(ms / 60000) + ":" + String(Math.floor(ms / 1000) % 60).padStart(2, "0")
            + "." + String(ms % 1000).padStart(3, "0");
    }
    function beatLabel(value) {
        return Number(value || 0).toLocaleString(Qt.locale("fr_FR"), "f", 3).replace(/0+$/, "").replace(/[,.]$/, "");
    }
    function bbt(value, duration) {
        let signature = String(project.signature || "4/4").split("/");
        let numerator = Number(signature[0]), denominator = Number(signature[1]);
        let beat = Number(value || 0) * (denominator > 0 ? denominator : 4) / 4;
        let ticks = Math.floor(beat * 960 + 0.0000001);
        let whole = Math.floor(ticks / 960);
        let meter = numerator > 0 ? numerator : 4;
        let origin = duration ? 0 : 1;
        return [Math.floor(whole / meter) + origin, whole % meter + origin, ticks % 960 + origin].join(".");
    }
    function decibels(value) {
        if (!isFinite(value) || value < 0)
            return "—";
        return value > 0 ? (20 * Math.log(value) / Math.LN10).toFixed(1) + " dB" : "−∞ dB";
    }
    function gainText(value) {
        return !gainInDb ? String(Number(value.toPrecision(6))) : value > 0 ? (20 * Math.log10(value)).toFixed(2) : "−∞";
    }
    function readGain(text) {
        if (text === gainText(gainDraft))
            return gainDraft;
        if (!gainInDb)
            return number(text);
        const entered = text.trim().replace("−", "-");
        if (entered === "-∞" || entered.toLowerCase() === "-inf")
            return 0;
        const db = number(entered);
        return Number.isFinite(db) ? Math.pow(10, db / 20) : NaN;
    }
    function showGain(value) {
        gainDraft = value;
        localGain.text = gainText(value);
    }
    function cancelGain() {
        gainGesture = "";
        gainCancelled = true;
        clipLevel.value = hasClip ? detail.gain : 1;
        showGain(clipLevel.value);
    }
    function clipName() {
        if (!hasClip)
            return "Aucun clip sélectionné";
        return detail.displayName || detail.patternName || String(detail.asset || "").split("/").pop() || "Clip #" + detail.id;
    }
    function effectName(kind) {
        return effectPrograms.title(kind);
    }
    function effectScope() {
        if (!track)
            return "Sélectionnez une piste.";
        if (track.kind === "Bus" || track.kind === "Group")
            return "Signal du bus · " + track.name;
        let count = (track.clips || []).length + (track.launcherSlots || []).filter(s => s.kind === "Clip").length;
        return count + (count > 1 ? " clips" : " clip") + " · Piste " + track.name;
    }
    function addEffect(kind) {
        if (track && !frozen && effects.length < 4)
            sendTrack("effect.add", {program: effectPrograms.create(kind)});
    }
    function applyMix(operation, field) {
        if (track && capturedTrack === trackKey && field.valid)
            command(operation, String(track.id), field.parsed, 0);
    }
    function reloadClip() {
        capturedClip = contextKey;
        gainGesture = "";
        gainCancelled = clipLevel.pressed;
        showGain(hasClip ? detail.gain : 1);
        clipLevel.value = hasClip ? detail.gain : 1;
        localReverse.checked = audioClip && detail.reverse === true;
    }
    function reloadTrack() {
        capturedTrack = trackKey;
        trackGain.text = track ? (track.gainText || String(track.gain)) : "1";
        trackPan.text = track ? (track.panText || String(track.pan)) : "0";
    }
    function properties(gain, reverse) {
        if (hasClip && !frozen && capturedClip === contextKey && gain >= 0 && gain <= 4
                && (gain !== detail.gain || (audioClip && reverse !== detail.reverse)))
            command("clip.properties", String(detail.id), gain, audioClip && reverse ? 1 : 0);
    }
    function sendTrack(id, extra) {
        if (!track || capturedTrack !== trackKey)
            return;
        let payload = {
            session: String(project.session),
            track: String(track.id)
        };
        for (let key in extra || {})
            payload[key] = extra[key];
        const count = effects.length;
        if (id.startsWith("effect.")) {
            payload.revision = String(project.revision);
            if (payload.device)
                mixGestures.selectInsert(track.id, payload.device);
        }
        trackCommand(id, payload);
        if (id === "effect.add")
            mixGestures.selectAdded(payload.track, count);
    }
    Window.onActiveChanged: if (initialized && !Window.active && clipLevel.pressed)
        cancelGain()
    onContextKeyChanged: if (initialized)
        reloadClip()
    onTrackKeyChanged: if (initialized)
        reloadTrack()
    Component.onCompleted: {
        initialized = true;
        reloadClip();
        reloadTrack();
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 1
        spacing: 0
        TabBar {
            id: inspectorTabs
            implicitWidth: 240
            objectName: "inspectorTabs"
            Layout.fillWidth: true
            Layout.preferredHeight: 34
            spacing: 0
            background: null
            onCurrentIndexChanged: if (root.initialized)
                inspectorScroll.contentItem.contentY = 0
            Ui.TabButton {
                objectName: "clipInspectorTab"
                text: "Clip"
                width: inspectorTabs.width / 3
                Accessible.name: "Propriétés du clip sélectionné"
            }
            Ui.TabButton {
                objectName: "trackInspectorTab"
                text: "Piste"
                width: inspectorTabs.width / 3
                Accessible.name: "Mixage et trajet de la piste sélectionnée"
            }
            Ui.TabButton {
                objectName: "projectInspectorTab"
                text: "Projet"
                width: inspectorTabs.width / 3
                Accessible.name: "Informations du projet ouvert"
            }
        }
        Rectangle {
            id: clipSummary
            Layout.fillWidth: true
            Layout.preferredHeight: 56
            color: root.tokens.panelRaised
            function openMenu(at) {
                if (inspectorTabs.currentIndex === 0 && root.hasClip)
                    clipMenu.openFor(root.detail, root.project, at.x, at.y);
                else if (inspectorTabs.currentIndex === 1 && root.track)
                    trackMenu.openFor(root.track, at, trackActions);
            }
            Keys.onPressed: function (event) {
                if (root.menuKey(event)) {
                    const button = clipActions.visible ? clipActions : trackActions;
                    clipSummary.openMenu(button.mapToItem(root, 0, button.height));
                }
            }
            RowLayout {
                anchors.fill: parent
                anchors.margins: 9
                spacing: 9
                Ui.Icon {
                    Layout.preferredWidth: 22
                    Layout.preferredHeight: 22
                    name: inspectorTabs.currentIndex === 2 ? "folder" : inspectorTabs.currentIndex === 1 ? "mixer" : root.hasClip && !root.audioClip ? "piano" : "wave"
                    color: root.track && inspectorTabs.currentIndex !== 2 ? root.track.color : root.tokens.accent
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    spacing: 2
                    Heading {
                        id: selectionName
                        Layout.fillWidth: true
                        text: inspectorTabs.currentIndex === 2 ? (root.project.name || "Projet") : inspectorTabs.currentIndex === 1 ? (root.track ? root.track.name : "Aucune piste") : root.clipName()
                        Accessible.name: text
                    }
                    Caption {
                        id: selectionSummary
                        Layout.fillWidth: true
                        text: {
                            if (inspectorTabs.currentIndex === 2)
                                return "Révision " + String(root.project.revision || "0");
                            if (inspectorTabs.currentIndex === 1)
                                return root.track ? (({Group: "Groupe", Instrument: "Instrument", Audio: "Audio", Bus: "Bus"})[root.track.kind] || root.track.kind) + " · #" + root.track.id : "Sélectionnez une piste";
                            if (!root.hasClip)
                                return root.track ? root.track.name : "Arrangement ou lanceur";
                            return (root.audioClip ? "Audio" : "Notes") + " · " + (root.detail.context === "Launcher" ? "Lanceur" : "Arrangement") + " · #" + root.detail.id;
                        }
                    }
                    HoverHandler {
                        id: summaryHover
                    }
                    ToolTip.visible: summaryHover.hovered && !root.clipMenuOpen && (selectionName.truncated || selectionSummary.truncated)
                    ToolTip.text: selectionName.text + "\n" + selectionSummary.text
                }
                Ui.IconButton {
                    id: clipActions
                    objectName: "inspectorClipActions"
                    visible: inspectorTabs.currentIndex === 0 && root.hasClip
                    Layout.preferredWidth: 30
                    padding: 3
                    iconName: "more"
                    flat: true
                    onClicked: clipSummary.openMenu(mapToItem(root, 0, height))
                    Accessible.name: "Actions sur le clip sélectionné « " + root.clipName() + " »"
                    Accessible.description: root.frozen ? "Piste gelée · Consultation seule" : "Ouvrir les actions du clip · Maj+F10"
                    ToolTip.visible: (hovered || visualFocus) && !root.clipMenuOpen
                    ToolTip.text: Accessible.description
                }
                Ui.IconButton {
                    id: trackActions
                    objectName: "inspectorTrackActions"
                    visible: inspectorTabs.currentIndex === 1 && !!root.track
                    Layout.preferredWidth: 30
                    padding: 3
                    iconName: "more"
                    flat: true
                    onClicked: clipSummary.openMenu(mapToItem(root, 0, height))
                    Accessible.name: "Actions sur la piste « " + (root.track?.name || "") + " »"
                    Accessible.description: "Ouvrir les actions de la piste · Maj+F10"
                    ToolTip.visible: (hovered || visualFocus) && !root.clipMenuOpen
                    ToolTip.text: Accessible.description
                }
            }
            TapHandler {
                enabled: clipActions.visible || trackActions.visible
                acceptedButtons: Qt.RightButton
                onTapped: function (point, button) {
                    clipSummary.openMenu(clipSummary.mapToItem(root, point.position.x, point.position.y));
                }
            }
        }
        Ui.Button {
            objectName: "inspectorReactivate"
            Layout.fillWidth: true
            Layout.leftMargin: 8
            Layout.rightMargin: 8
            visible: root.frozen
            enabled: root.canReactivate
            text: "Réactiver la piste gelée"
            Accessible.description: "Réactiver les clips et les effets de la piste après l’arrêt du transport."
            ToolTip.visible: hovered
            ToolTip.text: enabled ? "Retrouver les clips et les effets modifiables." : "Arrêtez la lecture et attendez la fin du rendu."
            onClicked: root.sendTrack("track.unfreeze", {revision: String(root.project.revision)})
        }
        Ui.ScrollView {
            id: inspectorScroll
            objectName: "inspectorScroll"
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: availableWidth
            clip: true
            ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
            ColumnLayout {
                width: inspectorScroll.availableWidth
                spacing: 0
                ColumnLayout {
                    visible: (inspectorTabs.currentIndex === 0 && !root.hasClip) || (inspectorTabs.currentIndex === 1 && !root.track)
                    Layout.fillWidth: true
                    Layout.margins: 12
                    spacing: 10
                    Label {
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        color: root.tokens.muted
                        text: inspectorTabs.currentIndex === 1 ? "Choisissez une piste pour régler le mixage et les effets." : "Sélectionnez un clip pour régler son gain, sa lecture et ses fondus."
                    }
                    Ui.Button {
                        Layout.fillWidth: true
                        visible: !!root.track
                        text: "Réglages de la piste"
                        onClicked: inspectorTabs.currentIndex = 1
                    }
                    TrackAction {
                        objectName: "inspectorOpenMixer"
                        Layout.fillWidth: true
                        visible: !root.track && !!root.project.tracks?.length
                        glyph: "mixer"
                        text: "Pistes et effets   F8"
                        quiet: false
                        hint: "Ouvrir la fenêtre de mixage"
                        onInvoke: root.action("track.manager")
                    }
                    TrackAction {
                        Layout.fillWidth: true
                        visible: !root.track
                        glyph: "folder"
                        quiet: false
                        text: "Importer de l’audio…"
                        onInvoke: root.action("project.import")
                    }
                    TrackAction {
                        Layout.fillWidth: true
                        visible: !root.track
                        glyph: "keyboard"
                        text: "Gestes et raccourcis   F1"
                        onInvoke: root.action("view.navigationHelp")
                    }
                }
                ColumnLayout {
                    enabled: !root.frozen
                    visible: inspectorTabs.currentIndex === 0 && root.hasClip
                    Layout.fillWidth: true
                    Layout.margins: 10
                    spacing: 6
                    RowLayout {
                        Layout.fillWidth: true
                        Heading {
                            Layout.fillWidth: true
                            text: "Position"
                        }
                        Caption {
                            text: "Mesure.temps.tick"
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 4
                        Repeater {
                            model: ["Début", "Fin", "Durée"]
                            delegate: Column {
                                id: positionCell
                                required property string modelData
                                required property int index
                                readonly property bool inScene: index < 2 && root.hasClip && root.detail.context === "Launcher"
                                readonly property real value: !root.hasClip ? 0 : index === 0 ? root.detail.start : index === 1 ? root.detail.start + root.detail.length : root.detail.length
                                Layout.fillWidth: true
                                Layout.preferredWidth: 1
                                spacing: 3
                                Caption {
                                    text: positionCell.modelData
                                }
                                Heading {
                                    id: beatValue
                                    width: parent.width
                                    text: !root.hasClip ? "—" : positionCell.inScene ? "Lanceur" : root.bbt(positionCell.value, positionCell.index === 2)
                                    Accessible.name: positionCell.modelData + " du clip · " + (positionCell.inScene ? "Lanceur" : root.beatLabel(positionCell.value) + " noires")
                                }
                                Caption {
                                    width: parent.width
                                    text: positionCell.inScene ? "—" : root.clockText(positionCell.value)
                                    Accessible.name: positionCell.modelData + " du clip en minutes, secondes et millisecondes · " + text
                                }
                                HoverHandler {
                                    id: positionHover
                                }
                                ToolTip.visible: positionHover.hovered
                                ToolTip.text: beatValue.text + " · " + beatValue.Accessible.name + (positionCell.inScene ? "" : "\n" + root.clockText(positionCell.value))
                            }
                        }
                    }
                    Rectangle {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 1
                        color: root.tokens.border
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        Heading {
                            Layout.fillWidth: true
                            text: "Gain du clip"
                        }
                        Heading {
                            text: !localGain.valid ? (root.gainInDb ? "Max. +12,04 dB" : "×0 à ×4")
                                : root.gainInDb ? "×" + Number(localGain.parsed.toPrecision(4)) : root.decibels(localGain.parsed)
                            color: localGain.valid ? root.tokens.accent : root.tokens.danger
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 5
                        Ui.Dial {
                            id: clipLevel
                            objectName: "inspectorClipGainDial"
                            Layout.preferredWidth: 42
                            Layout.preferredHeight: 42
                            enabled: root.hasClip
                            from: 0
                            to: 4
                            stepSize: 0.01
                            onPressedChanged: {
                                if (pressed) {
                                    root.gainGesture = root.contextKey;
                                    root.gainCancelled = false;
                                    root.gainAtPress = root.hasClip ? root.detail.gain : value;
                                } else {
                                    if (!root.gainCancelled && root.gainGesture !== "" && root.gainGesture === root.contextKey && Math.abs(value - root.gainAtPress) > 0.000001)
                                        root.properties(value, localReverse.checked);
                                    root.gainGesture = "";
                                    if (root.gainCancelled) {
                                        value = root.hasClip ? root.detail.gain : 1;
                                        root.showGain(value);
                                    }
                                }
                            }
                            onActiveFocusChanged: if (!activeFocus && pressed)
                                root.cancelGain()
                            onMoved: {
                                if (root.gainCancelled || (pressed && root.gainGesture !== root.contextKey))
                                    return;
                                root.showGain(value);
                                if (!pressed)
                                    root.properties(value, localReverse.checked);
                            }
                            Keys.onPressed: function (event) {
                                if (event.key !== Qt.Key_Escape)
                                    root.gainCancelled = false;
                                event.accepted = false;
                            }
                            Keys.onEscapePressed: function (event) {
                                root.cancelGain();
                                event.accepted = true;
                            }
                            Accessible.name: "Gain local du clip, de zéro à quatre"
                            ToolTip.visible: hovered
                            ToolTip.text: "Glissez pour régler le gain. Échap annule le geste."
                        }
                        Ui.Button {
                            objectName: "inspectorGainUnits"
                            text: root.gainInDb ? "dB" : "×"
                            implicitWidth: 32
                            implicitHeight: 30
                            horizontalPadding: 2
                            checked: root.gainInDb
                            enabled: localGain.valid
                            onClicked: {
                                const current = localGain.parsed;
                                root.gainInDb = !root.gainInDb;
                                root.showGain(current);
                            }
                            Accessible.name: root.gainInDb ? "Saisir le multiplicateur de gain" : "Saisir le gain en décibels"
                            ToolTip.visible: hovered || visualFocus
                            ToolTip.text: Accessible.name
                        }
                        ValueField {
                            id: localGain
                            objectName: "inspectorClipGain"
                            Layout.fillWidth: true
                            Layout.minimumWidth: 54
                            enabled: root.hasClip
                            inputMethodHints: Qt.ImhFormattedNumbersOnly
                            parsed: root.readGain(text)
                            leftPadding: 3
                            rightPadding: 3
                            savedValue: root.gainText(root.hasClip ? root.detail.gain : 1)
                            onAccepted: if (valid)
                                root.properties(parsed, localReverse.checked)
                            Keys.onEscapePressed: {
                                root.showGain(root.hasClip ? root.detail.gain : 1);
                                selectAll();
                            }
                            Accessible.name: root.gainInDb ? "Gain du clip en décibels" : "Gain linéaire de ce clip, de zéro à quatre"
                            Accessible.description: valid ? "Entrée pour appliquer, Échap pour rétablir."
                                : root.gainInDb ? "Maximum +12,04 dB. Pour le silence, saisissez -inf." : "Multiplicateur entre zéro et quatre."
                        }
                        Ui.Button {
                            objectName: "inspectorClipGainApply"
                            text: "OK"
                            implicitWidth: 34
                            horizontalPadding: 2
                            property string pressKey: ""
                            onPressed: pressKey = root.contextKey
                            enabled: root.hasClip && localGain.valid
                            onClicked: if (pressKey === root.contextKey)
                                root.properties(localGain.parsed, localReverse.checked)
                            Accessible.name: "Appliquer le gain à ce clip"
                        }
                        Ui.Button {
                            objectName: "inspectorClipGainReset"
                            text: "0 dB"
                            implicitWidth: 42
                            horizontalPadding: 2
                            property string pressKey: ""
                            onPressed: pressKey = root.contextKey
                            flat: true
                            enabled: root.hasClip && (root.detail.gain !== 1 || localGain.parsed !== 1)
                            onClicked: if (pressKey === root.contextKey) {
                                root.showGain(1);
                                if (root.detail.gain !== 1)
                                    root.properties(1, localReverse.checked);
                            }
                            Accessible.name: "Rétablir le gain du clip à zéro décibel"
                            ToolTip.visible: hovered
                            ToolTip.text: Accessible.name
                        }
                    }
                    Ui.CheckBox {
                        id: localReverse
                        objectName: "inspectorReverse"
                        text: "Lecture inversée"
                        visible: root.audioClip
                        onClicked: root.properties(root.detail.gain, checked)
                        Accessible.name: "Inverser ce clip sans modifier le média original"
                    }
                    Rectangle {
                        visible: root.audioClip
                        Layout.fillWidth: true
                        Layout.preferredHeight: 1
                        color: root.tokens.border
                    }
                    RowLayout {
                        visible: root.audioClip
                        Layout.fillWidth: true
                        Heading {
                            Layout.fillWidth: true
                            text: "Fondus"
                        }
                        Caption {
                            text: "↗ Entrée   ↘ Sortie"
                        }
                    }
                    ClipFadeControls {
                        id: fades
                        visible: root.audioClip
                        Layout.fillWidth: true
                        tokens: root.tokens
                        detail: root.audioClip ? root.detail : null
                        tempo: Number(root.project.tempo) || 120
                        inspector: true
                        onCommit: (first, second) => {
                            if (root.audioClip && !root.frozen && root.capturedClip === root.contextKey)
                                root.command("clip.fades", String(root.detail.id), first, second);
                        }
                    }
                    Caption {
                        Layout.fillWidth: true
                        visible: root.audioClip && !fades.valid
                        color: root.tokens.danger
                        text: fades.hint
                        wrapMode: Text.Wrap
                    }
                    RowLayout {
                        visible: root.audioClip
                        Layout.fillWidth: true
                        spacing: 4
                        Repeater {
                            model: [5, 50, 0]
                            delegate: Ui.Button {
                                required property int modelData
                                property string pressKey: ""
                                objectName: "inspectorFadePreset" + modelData
                                Layout.fillWidth: true
                                Layout.preferredWidth: 1
                                implicitHeight: 28
                                horizontalPadding: 2
                                text: modelData ? modelData + " ms" : "Sans"
                                enabled: fades.fitsPreset(modelData) && (modelData > 0 || !fades.valid || fades.changed
                                    || (root.audioClip && (root.detail.fadeIn > 0 || root.detail.fadeOut > 0)))
                                onPressed: pressKey = root.contextKey
                                onClicked: if (pressKey === root.contextKey)
                                    fades.preset(modelData)
                                Accessible.name: modelData ? "Appliquer " + modelData + " ms à chaque bord du clip"
                                                           : "Retirer les deux fondus du clip"
                                ToolTip.visible: hovered || visualFocus
                                ToolTip.text: Accessible.name + ". Ctrl+Z pour annuler."
                            }
                        }
                    }
                }
                ColumnLayout {
                    visible: inspectorTabs.currentIndex === 1 && !!root.track
                    Layout.fillWidth: true
                    Layout.margins: 10
                    spacing: 7
                    RowLayout {
                        Layout.fillWidth: true
                        Heading {
                            Layout.fillWidth: true
                            text: "Mixage de piste"
                        }
                        Heading {
                            text: trackGain.valid ? root.decibels(trackGain.parsed) : "0 à 4"
                            color: trackGain.valid ? root.tokens.accent : root.tokens.danger
                        }
                    }
                    GridLayout {
                        Layout.fillWidth: true
                        columns: 3
                        Label {
                            text: root.track && root.track.automationSummary ? "Base gain" : "Gain linéaire"
                            color: root.tokens.muted
                        }
                        ValueField {
                            id: trackGain
                            minimum: 0
                            maximum: 4
                            savedValue: root.track ? (root.track.gainText || String(root.track.gain)) : "1"
                            onAccepted: root.applyMix("track.gain", trackGain)
                            objectName: "inspectorTrackGain"
                            Layout.fillWidth: true
                            selectByMouse: true
                            enabled: root.track !== null
                            Accessible.name: "Gain linéaire de piste de zéro à quatre"
                        }
                        Ui.Button {
                            text: "OK"
                            enabled: !!root.track && trackGain.valid
                            onClicked: root.applyMix("track.gain", trackGain)
                            Accessible.name: "Appliquer le gain de piste"
                        }
                        Label {
                            text: root.track && root.track.automationSummary ? "Base pan" : "Pan −1 à 1"
                            color: root.tokens.muted
                        }
                        ValueField {
                            id: trackPan
                            minimum: -1
                            maximum: 1
                            savedValue: root.track ? (root.track.panText || String(root.track.pan)) : "0"
                            onAccepted: root.applyMix("track.pan", trackPan)
                            objectName: "inspectorTrackPan"
                            Layout.fillWidth: true
                            selectByMouse: true
                            enabled: root.track !== null
                            Accessible.name: "Panoramique de piste de moins un à un"
                        }
                        Ui.Button {
                            text: "OK"
                            enabled: !!root.track && trackPan.valid
                            onClicked: root.applyMix("track.pan", trackPan)
                            Accessible.name: "Appliquer le panoramique de piste"
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        Ui.Button {
                            Layout.fillWidth: true
                            text: root.track && root.track.muted ? "Muet actif" : "Muet"
                            checkable: true
                            checked: root.track ? root.track.muted : false
                            enabled: root.track !== null
                            onClicked: {
                                if (root.track && root.capturedTrack === root.trackKey)
                                    root.command("track.mute", String(root.track.id), 0, 0);
                            }
                            Accessible.name: "Activer ou désactiver le mute propre de la piste"
                        }
                        Ui.Button {
                            Layout.fillWidth: true
                            text: root.track && root.track.solo ? "Solo actif" : "Solo"
                            checkable: true
                            checked: root.track ? root.track.solo : false
                            enabled: root.track !== null
                            onClicked: root.sendTrack("track.solo", {})
                            Accessible.name: "Activer ou désactiver le solo de la piste"
                        }
                    }
                    Ui.Button {
                        text: "Connexions et départs…"
                        Layout.fillWidth: true
                        enabled: root.track !== null
                        onClicked: root.action("routing.output")
                        Accessible.name: "Afficher le routage réel de cette piste"
                    }
                    Ui.Button {
                        objectName: "inspectorRemoveTrack"
                        text: "Supprimer la piste"
                        Layout.fillWidth: true
                        enabled: !!root.track && root.track.kind !== "Group" && !root.frozen && !(root.track.regions || []).length
                        onClicked: root.sendTrack("track.remove", {revision: String(root.project.revision)})
                        palette.buttonText: root.tokens.danger
                        Accessible.description: "Supprimer la piste et ses clips. Les médias sont conservés. Ctrl+Z pour annuler."
                        ToolTip.visible: hovered
                        ToolTip.text: Accessible.description
                    }
                    Heading {
                        text: "Trajet du son"
                    }
                    Label {
                        objectName: "inspectorSoundPath"
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        text: root.track ? root.track.soundPath : "Sélectionnez une piste."
                        color: root.tokens.text
                        Accessible.name: "Trajet du son : " + text
                    }
                }
                ColumnLayout {
                    visible: inspectorTabs.currentIndex === 2
                    Layout.fillWidth: true
                    Layout.margins: 10
                    spacing: 8
                    Heading {
                        text: "Dossier du projet"
                    }
                    Label {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        text: root.project.dir || "Projet sans dossier"
                        color: root.tokens.muted
                        Accessible.name: "Dossier du projet : " + text
                    }
                    Label {
                        textFormat: Text.PlainText
                        text: (root.project.tempo || 120) + " BPM  ·  " + (root.project.signature || "4/4")
                        color: root.tokens.text
                    }
                    Label {
                        textFormat: Text.PlainText
                        text: (root.project.tracks || []).length + " pistes · " + (root.project.clipList || []).length + " clips"
                        color: root.tokens.text
                    }
                    Ui.Button {
                        text: "Sauvegarder"
                        Layout.fillWidth: true
                        onClicked: root.action("project.save")
                        Accessible.name: "Sauvegarder le projet sur le disque"
                    }
                    Ui.Button {
                        text: "Exporter l’arrangement…"
                        Layout.fillWidth: true
                        onClicked: root.action("project.exportConfigured")
                    }
                }
            }
        }

        // This rack stays visible when scrolling through the clip and mix settings.
        Rectangle {
            visible: fxDock.visible
            Layout.fillWidth: true
            Layout.preferredHeight: 1
            color: root.tokens.border
        }
        Ui.ScrollView {
            id: fxDock
            objectName: "inspectorFxDock"
            visible: !!root.track && inspectorTabs.currentIndex !== 2
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(fxDockContent.implicitHeight, root.height * 0.46, Math.max(100, root.height - inspectorTabs.height - clipSummary.height - 230))
            ColumnLayout {
                id: fxDockContent
                enabled: !root.frozen
                width: fxDock.availableWidth
                spacing: 0
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.margins: 9
                    spacing: 5
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 4
                        ColumnLayout {
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                            spacing: 2
                            Heading {
                                Layout.fillWidth: true
                                text: (root.frozen ? "Effets gelés" : "Effets de piste") + " · " + root.effects.length + "/4"
                            }
                            Caption {
                                objectName: "sampleEffectsScope"
                                Layout.fillWidth: true
                                text: root.effectScope()
                                Accessible.name: text
                                HoverHandler {
                                    id: scopeHover
                                }
                                ToolTip.visible: scopeHover.hovered
                                ToolTip.text: text + "\nLes effets s’appliquent à toute la piste."
                            }
                        }
                        Ui.Button {
                            objectName: "sampleEffectsButton"
                            text: "Mixeur…"
                            enabled: !!root.track
                            onClicked: root.action("track.manager")
                            Accessible.name: "Ouvrir la table de mixage sur cette piste · F8"
                            Accessible.description: "Les effets traitent tous les clips de cette piste. Isoler + FX sépare les réglages."
                            ToolTip.visible: hovered
                            ToolTip.text: Accessible.name + "\n" + Accessible.description
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 4
                        QuickInsert {
                            objectName: "inspectorAddDelay"
                            text: "+ Delay"
                            onClicked: root.addEffect("Delay")
                            Accessible.name: "Ajouter un delay à la piste sélectionnée"
                        }
                        QuickInsert {
                            objectName: "inspectorAddReverb"
                            text: "+ Reverb 2"
                            onClicked: root.addEffect("Reverb2")
                            Accessible.name: "Ajouter Reverb 2 à la piste sélectionnée, durée réglable jusqu’à 20 secondes"
                        }
                        QuickInsert {
                            id: addButton
                            objectName: "inspectorAddEffect"
                            text: "+ Effet…"
                            Accessible.name: "Choisir un effet à ajouter à la piste"
                            onClicked: addMenu.openFor(mapToItem(root, 0, height))
                            Keys.onPressed: function (event) {
                                if (root.menuKey(event))
                                    addMenu.openFor(mapToItem(root, 0, height));
                            }
                            TapHandler {
                                acceptedButtons: Qt.RightButton
                                onTapped: point => addMenu.openFor(addButton.mapToItem(root, point.position.x, point.position.y))
                            }
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 4
                        Ui.Button {
                            objectName: "inspectorEffectEditor"
                            Layout.fillWidth: true
                            Layout.preferredWidth: 1
                            horizontalPadding: 3
                            text: width >= 80 ? "Régler  F5" : "FX  F5"
                            highlighted: true
                            enabled: !!root.track && !root.frozen
                            onClicked: root.editEffect(String(root.track.id), root.mixGestures.selectedDevice(root.track))
                            Accessible.name: "Ouvrir l’éditeur d’effets de la piste · F5"
                            ToolTip.visible: hovered
                            ToolTip.text: Accessible.name
                        }
                        Ui.Button {
                            objectName: "inspectorEffectLibrary"
                            enabled: !!root.track && !root.frozen
                            Layout.fillWidth: true
                            Layout.preferredWidth: 1
                            horizontalPadding: 3
                            text: width >= 83 ? "Chaînes  F6" : "F6"
                            onClicked: root.action("effect.appendChain")
                            Accessible.name: "Ajouter ou mémoriser une chaîne d’effets · F6"
                            ToolTip.visible: hovered
                            ToolTip.text: Accessible.name
                        }
                        Ui.Button {
                            objectName: "inspectorBypassAll"
                            enabled: !root.frozen
                            visible: root.effects.length > 0
                            readonly property bool anyActive: root.effects.some(effect => !effect.bypassed)
                            text: anyActive ? "Bypass tout" : "Activer tout"
                            horizontalPadding: 6
                            highlighted: !anyActive
                            onClicked: root.action("effect.bypassAll")
                            Accessible.name: (anyActive ? "Désactiver" : "Réactiver") + " tous les effets de la piste"
                            ToolTip.visible: hovered
                            ToolTip.text: Accessible.name + ". Ctrl+Z restitue l’état de chaque effet."
                        }
                    }
                    Repeater {
                        model: root.effects
                        delegate: Rectangle {
                            id: effectRow
                            required property var modelData
                            required property int index
                            readonly property string name: root.effectName((modelData.program || {}).kind)
                            Layout.fillWidth: true
                            Layout.preferredHeight: 34
                            radius: root.tokens.radius
                            color: root.tokens.panelRaised
                            Keys.onPressed: function (event) {
                                if (root.menuKey(event))
                                    effectMenu.openFor(modelData, effectActions.mapToItem(root, 0, effectActions.height));
                            }
                            TapHandler {
                                acceptedButtons: Qt.RightButton
                                onTapped: function (point, button) {
                                    const at = effectRow.mapToItem(root, point.position.x, point.position.y);
                                    effectMenu.openFor(effectRow.modelData, at);
                                }
                            }
                            RowLayout {
                                anchors.fill: parent
                                anchors.margins: 3
                                spacing: 3
                                Label {
                                    text: String(effectRow.index + 1)
                                    color: root.tokens.muted
                                    font.pixelSize: 11
                                }
                                Ui.Button {
                                    Layout.fillWidth: true
                                    implicitWidth: 0
                                    implicitHeight: 27
                                    flat: true
                                    objectName: "inspectorEditEffect_" + effectRow.index
                                    highlighted: root.mixGestures.selectedDevice(root.track) === String(effectRow.modelData.id)
                                    Accessible.selected: highlighted
                                    text: effectRow.name
                                    enabled: !root.frozen
                                    horizontalPadding: 2
                                    palette.buttonText: effectRow.modelData.bypassed ? root.tokens.muted : root.tokens.text
                                    onClicked: root.editEffect(String(root.track.id), String(effectRow.modelData.id))
                                    ToolTip.visible: hovered
                                    ToolTip.text: Accessible.name
                                    Accessible.name: "Régler " + text + " · Éditeur d’effets (F5)"
                                }
                                Ui.Button {
                                    objectName: "inspectorBypassEffect_" + effectRow.index
                                    enabled: !root.frozen
                                    text: effectRow.modelData.bypassed ? "OFF" : "ON"
                                    implicitWidth: 36
                                    implicitHeight: 26
                                    horizontalPadding: 3
                                    topPadding: 3
                                    bottomPadding: 3
                                    checkable: true
                                    checked: !effectRow.modelData.bypassed
                                    onClicked: root.sendTrack("effect.bypass", {
                                        device: String(effectRow.modelData.id),
                                        bypassed: !effectRow.modelData.bypassed
                                    })
                                    Accessible.name: (effectRow.modelData.bypassed ? "Activer " : "Bypass de ") + effectRow.name
                                    ToolTip.visible: hovered
                                    ToolTip.text: Accessible.name
                                }
                                Ui.IconButton {
                                    id: effectActions
                                    objectName: "inspectorEffectActions_" + effectRow.index
                                    iconName: "more"
                                    enabled: !root.frozen
                                    flat: true
                                    implicitWidth: 28
                                    implicitHeight: 26
                                    padding: 3
                                    onClicked: effectMenu.openFor(effectRow.modelData, mapToItem(root, 0, height))
                                    Accessible.name: "Actions sur " + effectRow.name
                                    ToolTip.visible: (hovered || visualFocus) && !root.clipMenuOpen
                                    ToolTip.text: "Déplacer, régler ou retirer cet effet · Maj+F10"
                                }
                            }
                        }
                    }
                    Caption {
                        visible: root.effects.length === 0
                        text: "Aucun effet sur cette piste"
                        Layout.fillWidth: true
                    }
                    Ui.Button {
                        objectName: "inspectorIsolateClip"
                        visible: root.audioClip
                        Layout.fillWidth: true
                        flat: true
                        text: "Isoler + FX"
                        Accessible.name: "Isoler ce clip sur une piste avec ses effets"
                        Accessible.description: "Déplacer ce clip sur une piste dédiée avec une copie des effets pour les régler séparément."
                        ToolTip.visible: hovered
                        ToolTip.text: Accessible.description
                        onClicked: if (root.audioClip && root.capturedClip === root.contextKey)
                            root.clipAction("clip.isolate", {
                                session: String(root.project.session),
                                revision: String(root.project.revision),
                                clip: String(root.detail.id)
                            })
                    }
                }
            }
        }
    }
    Ui.ClipContextMenu {
        id: clipMenu
        parent: root
        tokens: root.tokens
        project: root.project
        onAction: function (id, payload) {
            root.clipAction(id, payload);
        }
    }
    Ui.TrackContextMenu {
        id: trackMenu
        parent: root
        project: root.project
        onTrackCommand: (id, payload) => root.trackCommand(id, payload)
        onMuteRequested: trackId => root.command("track.mute", trackId, 0, 0)
        onQuickEffectsRequested: (anchor, trackId) => root.quickEffectsRequested(anchor, trackId)
        onSharedChannelRequested: scope => root.sharedChannelRequested(scope)
        onManagerRequested: root.action("track.manager")
    }
    Ui.StudioMenu {
        id: addMenu
        parent: root
        objectName: "inspectorInsertMenu"
        property string capturedKey: ""
        readonly property bool current: !!root.track && capturedKey === root.trackKey && !root.frozen && root.effects.length < 4
        function openFor(at) {
            capturedKey = root.trackKey;
            if (current)
                popup(at.x, at.y);
        }
        onCurrentChanged: if (!current && visible)
            close()
        Ui.MenuHeading {
            text: root.track?.name || ""
            detail: "Ajouter l’insert " + (root.effects.length + 1) + " sur 4"
            glyph: "fx"
            tint: root.track?.color || root.tokens.accent
        }
        InsertItem { kind: "LowPass"; glyph: "mixer" }
        InsertItem { kind: "ParametricEq"; glyph: "mixer" }
        InsertItem { kind: "Compressor"; glyph: "mixer" }
        InsertItem { kind: "Drive"; glyph: "mixer" }
        Ui.MenuDivider {}
        InsertItem { kind: "Delay"; glyph: "loop" }
        InsertItem { kind: "PingPong"; glyph: "loop" }
        InsertItem { kind: "Reverb2"; glyph: "loop" }
        InsertItem { kind: "Reverb"; glyph: "loop" }
        InsertItem { kind: "Space"; glyph: "loop" }
        Ui.MenuDivider {}
        InsertItem { kind: "Chorus"; glyph: "wave" }
        InsertItem { kind: "Phaser"; glyph: "wave" }
    }
    // Keep a single menu outside the repeater. An insert may change position
    // or disappear while its actions are visible. Never follow its row index.
    Ui.StudioMenu {
        id: effectMenu
        parent: root
        objectName: "inspectorEffectMenu"
        property string capturedKey: ""
        property string device: ""
        readonly property int index: root.effects.findIndex(effect => String(effect.id) === device)
        readonly property var insert: index >= 0 ? root.effects[index] : null
        readonly property bool current: !!insert && capturedKey === root.trackKey && !root.frozen
        function openFor(effect, at) {
            capturedKey = root.trackKey;
            device = String(effect.id);
            if (current)
                popup(at.x, at.y);
        }
        function move(step) {
            if (!current || index + step < 0 || index + step >= root.effects.length)
                return;
            const next = root.effects[index + (step < 0 ? -1 : 2)];
            root.sendTrack("effect.move", {device, before: next ? String(next.id) : null});
        }
        onCurrentChanged: if (!current && visible)
            close()
        Ui.MenuHeading {
            text: effectMenu.insert ? root.effectName(effectMenu.insert.program.kind) : ""
            detail: "Insert " + (effectMenu.index + 1) + " · " + (root.track?.name || "")
            glyph: "fx"
            tint: root.track?.color || root.tokens.accent
        }
        Ui.MenuAction {
            objectName: "inspectorEffectSettings"
            text: "Régler l’effet…"
            glyph: "settings"
            keyHint: "F5"
            enabled: effectMenu.current
            onTriggered: if (enabled)
                root.editEffect(String(root.track.id), effectMenu.device)
        }
        Ui.MenuAction {
            objectName: "inspectorEffectBypass"
            text: effectMenu.insert?.bypassed ? "Réactiver l’effet" : "Désactiver l’effet"
            glyph: "bypass"
            enabled: effectMenu.current
            onTriggered: if (enabled)
                root.sendTrack("effect.bypass", {device: effectMenu.device, bypassed: !effectMenu.insert.bypassed})
        }
        Ui.MenuDivider {}
        Ui.MenuAction {
            objectName: "inspectorEffectMoveUp"
            text: "Monter dans la chaîne"
            glyph: "up"
            enabled: effectMenu.current && effectMenu.index > 0
            Accessible.description: enabled ? "Traiter le signal plus tôt sur cette piste." : "Premier effet de la chaîne."
            onTriggered: effectMenu.move(-1)
        }
        Ui.MenuAction {
            objectName: "inspectorEffectMoveDown"
            text: "Descendre dans la chaîne"
            glyph: "down"
            enabled: effectMenu.current && effectMenu.index < root.effects.length - 1
            Accessible.description: enabled ? "Traiter le signal plus tard sur cette piste." : "Dernier effet de la chaîne."
            onTriggered: effectMenu.move(1)
        }
        Ui.MenuDivider {}
        Ui.MenuAction {
            objectName: "inspectorEffectRemove"
            text: "Retirer l’effet"
            detail: "Pour toute la piste"
            glyph: "trash"
            danger: true
            enabled: effectMenu.current
            onTriggered: if (enabled)
                removal.request(effectMenu.insert)
        }
    }
}
