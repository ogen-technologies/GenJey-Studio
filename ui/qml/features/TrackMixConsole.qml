pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Item {
    id: root
    objectName: "trackMixConsole"
    required property var manager
    readonly property var tokens: manager.tokens
    readonly property var tracks: manager.tracks
    readonly property var selected: manager.track
    readonly property string trackId: manager.selectedTrack
    readonly property var mixGestures: manager.mixGestures
    readonly property var writer: manager.writer
    readonly property bool armed: !!writer && writer.armed
    readonly property string editContext: manager.editContext
    readonly property bool dense: width < 510
    readonly property bool canAdd: tracks.length < (manager.project.trackCapacity || 64)
    readonly property var routes: {
        const inputs = Object.create(null);
        for (let t of tracks) {
            const to = String(t.output || "");
            if (!inputs[to])
                inputs[to] = [];
            inputs[to].push(t);
        }
        return inputs;
    }
    readonly property var inputs: routes[trackId] || []
    readonly property var channels: busesOnly ? tracks.filter(isBus) : tracks
    readonly property int selectedIndex: channels.findIndex(t => String(t.id) === trackId)
    // Keep the faders aligned, even if only one channel has inserts.
    readonly property int insertCount: channels.reduce((n, track) => Math.max(n, track.effects.length), 0)
    readonly property bool shortStrips: strips.height < 434
    readonly property int insertColumns: shortStrips && insertCount > 2 ? 2 : 1
    readonly property int insertRows: Math.ceil(insertCount / insertColumns)
    property bool busesOnly: false
    property bool compact: false
    readonly property var history: trackHistory
    readonly property string meterScope: trackHistory.last?.scope || ""
    property string peakId: ""
    property string peakName: ""
    property real peak: 0
    property int overCount: 0
    readonly property string peakText: peak > 0
        ? (peak > 1 ? "+" : "") + (20 * Math.log10(peak)).toFixed(1).replace(".", ",") : "—"

    Ui.EffectPrograms { id: programs }
    Ui.MeterHistory {
        id: trackHistory
        master: false
        meters: root.visible ? root.manager.meters : null
    }
    Ui.MeterHistory {
        id: masterHistory
        master: true
        meters: root.visible ? root.manager.meters : null
    }
    // MeterHistory holds peaks for the entire project. Read the cached values
    // at a slower UI cadence, including strips outside the ListView viewport.
    Timer {
        interval: 180
        running: root.visible && !!trackHistory.last
        repeat: true
        onTriggered: root.scanPeaks()
    }
    function scanPeaks() {
        const entries = trackHistory.entries;
        let hottest = null;
        let value = 0;
        let count = 0;
        for (const track of channels) {
            const entry = entries[track.id];
            if (!entry)
                continue;
            const level = Math.max(entry.peakLeft, entry.peakRight);
            if (level > 1)
                ++count;
            if (level > value) {
                hottest = track;
                value = level;
            }
        }
        peakId = hottest ? String(hottest.id) : "";
        peakName = hottest ? hottest.name : "";
        peak = value;
        overCount = count;
    }
    onChannelsChanged: Qt.callLater(scanPeaks)
    onMeterScopeChanged: Qt.callLater(scanPeaks)
    function effectTab(program, width) {
        // Two-column layouts still distinguish a classic reverb from Reverb 2.
        if (width < 56) {
            switch (program.kind) {
            case "Reverb2": return "Rév 2";
            case "Reverb": return "Rév.";
            case "PingPong": return "P-P";
            case "Compressor": return "Comp";
            case "Chorus": return "Chor.";
            case "Phaser": return "Phas.";
            }
        }
        return programs.catalog[program.kind]?.tab || manager.effectName(program);
    }
    function editInsert(channel, device) {
        const target = String(channel.id);
        if (channel.frozen) {
            mixGestures.selectInsert(target, device);
            select(target, true);
        } else {
            manager.editEffect(target, device);
        }
    }
    function isBus(track) {
        return !!track && (track.kind === "Bus" || track.kind === "Group");
    }
    function scope(source) {
        return {track: source, session: String(manager.project.session), revision: String(manager.project.revision)};
    }
    function connectInputs(target, members) {
        manager.sharedChannelRequested(Object.assign(scope(""), {destination: target, members: members}));
    }
    function select(id, inserts) {
        if (id !== trackId)
            manager.send("track.select", {track: id});
        if (inserts)
            manager.showInserts();
    }
    function selectAt(next) {
        if (next < 0 || next >= channels.length)
            return;
        const id = String(channels[next].id);
        select(id, false);
        strips.positionViewAtIndex(next, ListView.Contain);
        strips.forceLayout();
        const item = strips.itemAtIndex(next) as TrackMixChannel;
        if (item && item.uid === id)
            item.focusHeader();
    }
    function page(index, direction) {
        selectAt(Math.max(0, Math.min(channels.length - 1, index + direction * strips.fit)));
    }
    function revealKeyboardTarget(control) {
        if (control.focusReason !== Qt.TabFocusReason && control.focusReason !== Qt.BacktabFocusReason)
            return;
        let item = control;
        while (item && item.parent !== strips.contentItem)
            item = item.parent;
        if (item)
            strips.positionViewAtIndex(item.index, ListView.Contain);
    }
    function reveal() {
        if (visible && selectedIndex >= 0 && strips.width > 0) {
            strips.forceLayout();
            strips.positionViewAtIndex(selectedIndex, ListView.Contain);
        }
    }
    onSelectedIndexChanged: Qt.callLater(reveal)
    onVisibleChanged: if (visible) Qt.callLater(reveal)
    onTrackIdChanged: {
        if (!isBus(selected))
            busesOnly = false;
        Qt.callLater(reveal);
    }
    onWidthChanged: Qt.callLater(reveal)
    function popup(channel, point, anchor) {
        context.openFor(channel, point, anchor);
    }
    Ui.TrackContextMenu {
        id: context
        objectName: "consoleTrackMenu"
        project: root.manager.project
        onTrackCommand: (id, payload) => root.manager.send(id, payload)
        onMuteRequested: id => root.manager.command("track.mute", id, 0, 0)
        onQuickEffectsRequested: (anchor, trackId) => root.select(trackId, true)
        onManagerRequested: root.manager.showInserts()
        onSharedChannelRequested: scope => root.manager.sharedChannelRequested(scope)
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 8
        spacing: 7
        RowLayout {
            Layout.fillWidth: true
            spacing: 3
            TrackAction {
                objectName: "mixShowAll"
                text: root.width < 400 ? "Tout" : "Tout · " + root.tracks.length
                hint: "Afficher toutes les pistes et les bus"
                highlighted: !root.busesOnly
                onInvoke: root.busesOnly = false
            }
            TrackAction {
                objectName: "mixShowBuses"
                text: "Bus"
                hint: "Voir seulement les bus et les groupes"
                highlighted: root.busesOnly
                onInvoke: {
                    root.busesOnly = true;
                    if (root.channels.length && root.selectedIndex < 0)
                        root.select(String(root.channels[0].id), false);
                }
            }
            TrackAction {
                objectName: "mixDensity"
                glyph: root.compact ? "expand" : "mixer"
                text: root.width >= 725 ? "Compact" : ""
                hint: root.compact ? "Tranches normales" : "Tranches étroites"
                highlighted: root.compact
                Accessible.checkable: true
                Accessible.checked: highlighted
                onInvoke: root.compact = !root.compact
            }
            Rectangle {
                Layout.preferredHeight: 20
                Layout.preferredWidth: 1
                color: root.tokens.border
            }
            TrackAction {
                objectName: "mixPeakTrack"
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.preferredWidth: 340
                Layout.maximumWidth: 340
                contextKey: root.editContext + "/" + root.meterScope + "/" + root.peakId
                enabled: !!root.peakId
                horizontalPadding: 2
                font.pixelSize: 12
                text: (root.dense ? "Pic " : "Crête ") + root.peakText
                      + (root.dense ? "" : " dBFS")
                      + (root.width >= 590 && root.peakName ? " · " + root.peakName : "")
                highlighted: root.overCount > 0
                palette.highlight: root.tokens.danger
                ink: highlighted ? root.tokens.danger : enabled ? root.tokens.text : root.tokens.muted
                opacity: 1
                hint: enabled ? "Aller à " + root.peakName + " · " + root.peakText + " dBFS"
                      + (root.overCount ? "\n" + root.overCount + (root.overCount === 1 ? " tranche dépasse" : " tranches dépassent") + " 0 dBFS" : "")
                      : "Crête la plus élevée parmi les tranches affichées"
                Accessible.name: hint
                onInvoke: root.selectAt(root.channels.findIndex(t => String(t.id) === root.peakId))
            }
            TrackAction {
                objectName: "mixResetPeaks"
                contextKey: root.meterScope
                text: root.width >= 790 ? "Effacer les pics" : "RAZ"
                font.pixelSize: 12
                enabled: !!trackHistory.last || !!masterHistory.last
                hint: "Réinitialiser les crêtes de toutes les tranches et du Master"
                Accessible.name: hint
                onInvoke: {
                    trackHistory.resetAll();
                    masterHistory.resetAll();
                    root.scanPeaks();
                }
            }
            Item {
                visible: root.width >= 790
                Layout.fillWidth: true
                Layout.preferredWidth: 0
            }
            TrackAction {
                objectName: "sharedChannelButton"
                contextKey: root.editContext
                glyph: "link"
                text: root.width < 390 ? "" : root.dense ? "Relier" : "Relier des pistes"
                hint: "Envoyer plusieurs pistes vers une tranche d’effets commune"
                accent: true
                enabled: root.tracks.length > 0
                onInvoke: root.manager.sharedChannelRequested(root.scope(root.trackId))
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 0
            spacing: 6
            Rectangle {
                Layout.preferredWidth: root.dense ? 59 : 71
                Layout.fillHeight: true
                Layout.bottomMargin: 14
                color: root.tokens.panel
                border.color: root.tokens.border
                radius: 5
                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 5
                    spacing: 5
                    Label {
                        Layout.alignment: Qt.AlignHCenter
                        color: root.tokens.text
                        text: "MASTER"
                        font.pixelSize: 10
                        font.letterSpacing: 0.6
                        font.weight: Font.Bold
                    }
                    Label {
                        Layout.alignment: Qt.AlignHCenter
                        text: "dBFS"
                        color: root.tokens.muted
                        font.pixelSize: 10
                    }
                    TrackAction {
                        objectName: "consoleMonitor"
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        Layout.preferredWidth: 0
                        text: "Mesure"
                        font.pixelSize: 12
                        horizontalPadding: 1
                        highlighted: true
                        hint: "Analyser le niveau et la stéréo du Master en direct"
                        Accessible.name: hint
                        onInvoke: root.manager.openMonitor()
                    }
                    Ui.StereoMeter {
                        objectName: "consoleMaster"
                        tokens: root.tokens
                        history: masterHistory
                        channelName: "Master avant métronome"
                        vertical: true
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        Layout.minimumHeight: 0
                    }
                    TrackAction {
                        objectName: "consoleMastering"
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        Layout.preferredWidth: 0
                        text: "Auto"
                        quiet: false
                        horizontalPadding: 1
                        ink: root.tokens.accent
                        hint: "Mastering automatique de l’arrangement (F7)"
                        onInvoke: root.manager.masterRequested()
                    }
                    TrackAction {
                        objectName: "mixMasterInputs"
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        Layout.preferredWidth: 0
                        glyph: "send"
                        text: String((root.routes[""] || []).length)
                        hint: "Choisir les pistes qui vont directement au Master"
                        horizontalPadding: 1
                        enabled: root.tracks.length > 0
                        onInvoke: root.connectInputs("", [])
                    }
                }
            }
            Item {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumWidth: 0
                Layout.minimumHeight: 0
                ListView {
                    id: strips
                    objectName: "consoleChannels"
                    anchors.fill: parent
                    orientation: ListView.Horizontal
                    boundsBehavior: Flickable.StopAtBounds
                    clip: true
                    keyNavigationEnabled: false
                    spacing: 4
                    readonly property int fit: Math.max(1, Math.floor((width + spacing) / (root.compact ? 80 : 107)))
                    readonly property int span: Math.min(root.compact ? 92 : 136, Math.floor((width + spacing) / fit) - spacing)
                    onSpanChanged: Qt.callLater(root.reveal)
                    model: root.channels.length
                    footer: Item {
                        width: strips.count && root.canAdd ? 84 : 0
                        height: Math.max(1, strips.height - 14)
                        visible: width > 0
                        TrackAction {
                            id: addBus
                            objectName: "consoleAddBus"
                            anchors.fill: parent
                            anchors.leftMargin: 5
                            hint: "Ajouter une tranche de bus à la suite de la console"
                            contextKey: root.editContext
                            background: Rectangle {
                                radius: 5
                                color: addBus.hovered ? Qt.alpha(root.tokens.accent, 0.1) : Qt.alpha(root.tokens.surface, 0.36)
                                border.color: addBus.hovered || addBus.visualFocus ? root.tokens.accent : root.tokens.border
                            }
                            contentItem: Column {
                                spacing: 7
                                topPadding: 17
                                Ui.Icon {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    name: "plus"
                                    color: root.tokens.accent
                                }
                                Label {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    text: "Bus"
                                    color: root.tokens.muted
                                    font.pixelSize: 12
                                }
                            }
                            onInvoke: root.manager.send("track.create_bus", {
                                name: "Bus " + (root.tracks.filter(t => t.kind === "Bus").length + 1)
                            })
                        }
                    }
                    delegate: TrackMixChannel {
                        desk: root
                        width: strips.span
                        height: Math.max(1, strips.height - 14)
                    }
                    ScrollBar.horizontal: Ui.ScrollBar {
                        objectName: "consoleScroll"
                        policy: ScrollBar.AsNeeded
                    }
                    WheelHandler {
                        target: null
                        orientation: Qt.Vertical
                        onWheel: event => {
                            if (strips.contentWidth <= strips.width)
                                return;
                            let delta = event.pixelDelta.y || event.angleDelta.y * (strips.span + strips.spacing) / 120;
                            strips.contentX = Math.max(strips.originX, Math.min(strips.originX + strips.contentWidth - strips.width, strips.contentX - delta));
                            event.accepted = true;
                        }
                    }
                }
                ColumnLayout {
                    visible: !strips.count
                    anchors.centerIn: parent
                    width: Math.min(290, parent.width - 12)
                    spacing: 10
                    Ui.Icon {
                        Layout.alignment: Qt.AlignHCenter
                        name: root.busesOnly ? "bus" : "mixer"
                        width: 28
                        height: 28
                        color: root.tokens.muted
                    }
                    Label {
                        Layout.fillWidth: true
                        horizontalAlignment: Text.AlignHCenter
                        color: root.tokens.text
                        wrapMode: Text.Wrap
                        text: root.busesOnly ? "Aucune tranche partagée" : "Aucune piste à mixer"
                    }
                    TrackAction {
                        Layout.alignment: Qt.AlignHCenter
                        text: root.busesOnly ? "Créer un bus" : "Créer une piste audio"
                        glyph: "plus"
                        enabled: root.canAdd
                        onInvoke: root.manager.send(root.busesOnly ? "track.create_bus" : "track.create_audio", {name: root.busesOnly ? "Bus" : "Audio"})
                    }
                }
            }
            Loader {
                Layout.fillHeight: true
                Layout.preferredWidth: Math.min(344, Math.round(root.width * 0.28))
                Layout.bottomMargin: 14
                active: root.visible && !!root.selected && !root.manager.insertsShown && root.width >= 880 && root.height >= 575
                    && root.channels.length * (root.compact ? 90 : 116) + 188 < root.width * 0.72
                visible: active
                sourceComponent: TrackMixPath { desk: root }
            }
        }
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 42
            radius: 5
            color: root.tokens.panel
            RowLayout {
                anchors.fill: parent
                anchors.margins: 5
                spacing: 3
                Ui.Icon {
                    name: "send"
                    color: root.manager.trackTint
                    Layout.preferredWidth: 16
                    Layout.preferredHeight: 16
                }
                Label {
                    Layout.minimumWidth: 0
                    Layout.fillWidth: true
                    text: !root.selected ? "Sélectionnez une tranche" : root.isBus(root.selected)
                          ? root.inputs.length + (root.inputs.length === 1 ? " entrée" : " entrées") + " → " + root.selected.name
                          : root.selected.name + " → " + root.manager.outputName(root.selected)
                    textFormat: Text.PlainText
                    color: root.tokens.text
                    elide: Text.ElideMiddle
                }
                TrackAction {
                    objectName: "mixInputs"
                    visible: !!root.selected
                    contextKey: root.editContext
                    text: root.isBus(root.selected) ? "Entrées…" : "Sortie…"
                    hint: root.isBus(root.selected) ? "Modifier les pistes connectées à ce bus" : "Choisir une destination pour la piste"
                    highlighted: true
                    onInvoke: {
                        if (root.isBus(root.selected))
                            root.connectInputs(root.trackId, []);
                        else
                            root.connectInputs(String(root.selected.output || ""), [root.trackId]);
                    }
                }
                TrackAction {
                    objectName: "mixFollow"
                    visible: !!root.selected?.output
                    contextKey: root.editContext
                    glyph: "right"
                    hint: "Accéder à la tranche de destination"
                    onInvoke: root.select(String(root.selected.output), true)
                }
            }
        }
    }
}
