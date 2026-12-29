pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Ui.StudioWindow {
    id: root
    objectName: "trackManager"
    title: "Pistes et effets" + (project.name ? " · " + project.name : "")
    // Keep ownership in the workspace but let both surfaces stack independently.
    transientParent: null
    modality: Qt.NonModal
    visible: false
    minimumWidth: 768
    minimumHeight: 540
    width: 1380
    height: 788
    designTokens: tokens
    required property Window workspace
    required property bool playing
    property bool externalDialogOpen: false
    property bool editorOpen: false
    signal workspaceRequested()
    signal masterRequested()
    signal monitorRequested()
    function openMonitor() {
        monitorRequested();
    }
    signal spaceRequested()
    signal saveRequested()
    signal helpRequested()
    signal dismissed()
    readonly property bool canNavigate: visible && !modalDialogOpen && !externalDialogOpen && !fieldMenuVisible
    readonly property bool split: width >= 1056
    readonly property bool listShown: split || !singleRack
    readonly property bool insertsShown: split ? rackEnabled : singleRack
    readonly property int rackWidth: split ? Math.max(732, Math.min(preferredRackWidth || 746, width - 318)) : width
    property int preferredRackWidth: 0
    property bool rackEnabled: true
    property bool singleRack: false
    property bool placed: false
    property var normalGeometry: ({})
    readonly property bool manualPlacement: Qt.platform.pluginName === "xcb"

    function routeSpace() {
        spaceRequested();
    }
    function rememberGeometry() {
        if (visibility !== Window.Windowed || !placed)
            return;
        normalGeometry = manualPlacement ? {width, height, x, y} : {width, height};
    }
    // Never persist a maximized frame as the normal size. Window placement
    // belongs to the compositor under Wayland.
    Timer {
        id: saveBounds
        interval: 180
        onTriggered: root.rememberGeometry()
    }
    onWidthChanged: saveBounds.restart()
    onSplitChanged: if (!split && rackEnabled && rackPane?.activeFocus)
        singleRack = true
    onHeightChanged: saveBounds.restart()
    onXChanged: if (manualPlacement) saveBounds.restart()
    onYChanged: if (manualPlacement) saveBounds.restart()
    function layoutState() {
        rememberGeometry();
        return Object.assign({}, normalGeometry, {rack: preferredRackWidth});
    }
    function restoreLayout(value) {
        normalGeometry = value || {};
        rackEnabled = true;
        singleRack = false;
        preferredRackWidth = Number.isInteger(value?.rack) && value.rack >= 732 && value.rack <= 1200 ? value.rack : 0;
        placed = false;
        if (visible) {
            if (visibility !== Window.Windowed)
                showNormal();
            place();
        }
    }
    function place() {
        const saved = normalGeometry;
        const bounds = workspace.screen;
        const target = manualPlacement && Number.isInteger(saved.x) && Number.isInteger(saved.y)
            ? Qt.application.screens.find(s => saved.x >= s.virtualX && saved.y >= s.virtualY
                && saved.x + 120 <= s.virtualX + s.width && saved.y + 48 <= s.virtualY + s.height) : null;
        const screenInfo = target || bounds;
        const limitWidth = Qt.platform.pluginName === "offscreen" ? 1920 : screenInfo.desktopAvailableWidth;
        const limitHeight = Qt.platform.pluginName === "offscreen" ? 1080 : screenInfo.desktopAvailableHeight;
        width = Math.max(minimumWidth, Math.min(Number.isInteger(saved.width) && saved.width >= minimumWidth ? saved.width : 1380, limitWidth - 24));
        height = Math.max(minimumHeight, Math.min(Number.isInteger(saved.height) && saved.height >= minimumHeight ? saved.height : 788, limitHeight - 36));
        if (manualPlacement) {
            x = screenInfo.virtualX + Math.max(0, Math.min(limitWidth - width, target ? saved.x - screenInfo.virtualX : Math.round((limitWidth - width) / 2)));
            y = screenInfo.virtualY + Math.max(0, Math.min(limitHeight - height, target ? saved.y - screenInfo.virtualY : Math.round((limitHeight - height) / 2)));
        }
        placed = true;
    }
    function open() {
        if (!placed)
            place();
        const wasHidden = !visible;
        if (wasHidden && !selectedTrack && !selectedClip && tracks.length)
            send("track.select", {track: String(tracks[0].id)});
        bringForward();
        if (wasHidden)
            heading.forceActiveFocus(Qt.ShortcutFocusReason);
    }
    onClosing: rememberGeometry()
    onVisibleChanged: if (!visible) {
        removalNotice.stop();
        groupDialog.close();
        removal.close();
        if (returnDialog.parent === root.contentItem)
            returnDialog.close();
        browser.clearFilter();
        dismissed();
    }

    Shortcut {
        sequence: "Escape"
        autoRepeat: false
        enabled: root.canNavigate && !root.editorOpen
        onActivated: root.close()
    }
    Shortcut {
        sequence: "F7"
        autoRepeat: false
        enabled: root.canNavigate && !root.editorOpen
        onActivated: root.masterRequested()
    }
    Shortcut {
        sequence: "F9"
        autoRepeat: false
        enabled: root.canNavigate
        onActivated: root.openMonitor()
    }
    Shortcut {
        sequence: "F8"
        autoRepeat: false
        enabled: root.canNavigate && !root.editorOpen
        onActivated: root.organization || !root.listShown ? root.showConsole() : root.close()
    }
    Shortcut {
        sequence: "F1"
        autoRepeat: false
        enabled: root.canNavigate
        onActivated: root.helpRequested()
    }
    Shortcut {
        sequence: "Ctrl+F"
        autoRepeat: false
        enabled: root.canNavigate && !root.editorOpen
        onActivated: root.showBrowser(true)
    }
    Shortcut {
        sequence: "F4"
        autoRepeat: false
        enabled: root.canNavigate && !root.editorOpen
        onActivated: root.toggleInserts()
    }
    Shortcut {
        sequence: "F5"
        autoRepeat: false
        enabled: root.canNavigate && !!root.track
        onActivated: root.editEffect(root.selectedTrack, root.mixGestures.selectedDevice(root.track))
    }
    Shortcut {
        sequence: "F6"
        autoRepeat: false
        enabled: root.canNavigate && !!root.track && !root.track.frozen
        onActivated: root.chainsRequested()
    }
    Shortcut {
        sequence: "Ctrl+S"
        autoRepeat: false
        enabled: root.canNavigate
        onActivated: root.saveRequested()
    }
    Shortcut {
        sequence: "Ctrl+Z"
        enabled: root.canNavigate && !root.editingText && !!root.project.canUndo
        onActivated: root.command("edit.undo", "", 0, 0)
    }
    Shortcut {
        sequence: "Ctrl+Shift+Z"
        enabled: root.canNavigate && !root.editingText && !!root.project.canRedo
        onActivated: root.command("edit.redo", "", 0, 0)
    }

    property var project: ({})
    property var tokens
    required property var mixGestures
    property var meters: null
    property int sampleRate: 48000
    property var writer: null
    property string selectedTrack: ""
    property var selectedClip: null
    property string status: ""
    readonly property bool modalDialogOpen: groupDialog.visible || returnDialog.visible || removal.visible
    readonly property var tracks: project.tracks || []
    readonly property int trackCapacity: project.trackCapacity || 64
    readonly property var track: tracks.find(t => String(t.id) === selectedTrack) || null
    readonly property string editContext: [project.session, project.revision, selectedTrack, selectedClip?.id].join("/")
    readonly property color trackTint: track ? readableColor(track.color) : tokens.accent
    property bool organization: false

    signal command(string id, string target, real first, real second)
    signal importRequested(string track, string generation)
    signal routingRequested()
    signal sharedChannelRequested(var scope)
    signal chainsRequested()
    signal editEffect(string trackId, string deviceId)

    function showConsole() {
        organization = false;
        singleRack = false;
    }
    function showBrowser(search) {
        organization = true;
        singleRack = false;
        rackEnabled = true;
        if (search)
            Qt.callLater(browser.focusSearch);
    }
    function showInserts() {
        rackEnabled = true;
        singleRack = true;
    }
    function toggleInserts() {
        if (split)
            rackEnabled = !rackEnabled;
        else
            singleRack = !singleRack;
    }
    function showGroups() {
        showBrowser(false);
        browser.clearFilter();
        groupDialog.open();
    }
    function openReturn(effect, anchor) {
        returnDialog.parent = anchor || contentItem;
        returnDialog.prepare(effect);
    }
    function requestEffectRemoval(effect) {
        removal.request(effect);
    }
    function removeInsert(device) {
        if (!track || track.frozen || mixGestures.armed)
            return;
        const index = track.effects.findIndex(e => String(e.id) === device);
        if (index < 0)
            return;
        const target = selectedTrack;
        const name = effectName(track.effects[index].program);
        send("effect.remove", {device});
        if (!track || target !== selectedTrack || track.effects.some(e => String(e.id) === device))
            return;
        removalNotice.name = name;
        removalNotice.context = editContext;
        removalNotice.restart();
        insertRack.focusAfterRemoval(index);
    }
    Timer {
        id: removalNotice
        property string context: ""
        property string name: ""
        interval: 4500
    }
    readonly property string removedInsert: removalNotice.running && removalNotice.context === editContext
        ? removalNotice.name : ""
    function send(id, extra) {
        const payload = Object.assign({
            session: String(project.session),
            revision: String(project.revision),
            track: selectedTrack
        }, extra || {});
        const count = track ? track.effects.length : 0;
        if (id.startsWith("effect.") && payload.device)
            mixGestures.selectInsert(payload.track, payload.device);
        command(id, JSON.stringify(payload), 0, 0);
        if (id === "effect.add")
            mixGestures.selectAdded(payload.track, count);
        if (id.startsWith("track.create_") || id === "track.duplicate")
            browser.clearFilter();
    }
    function number(text) {
        const s = String(text).trim();
        return s === "" ? NaN : Number(s.replace(",", "."));
    }
    function kindIcon(t) {
        return t.kind === "Group" ? "group" : t.kind === "Bus" ? "bus" : t.kind === "Instrument" ? "piano" : "wave";
    }
    function kindName(t) {
        return t.kind === "Group" ? "Groupe" : t.kind === "Bus" ? "Bus" : t.kind === "Instrument" ? "Instrument" : "Audio";
    }
    function parentName(t) {
        const parentTrack = tracks.find(p => String(p.id) === String(t.groupParent));
        return parentTrack ? parentTrack.name : "Racine";
    }
    function outputName(t) {
        const destination = tracks.find(p => String(p.id) === String(t.output));
        return destination ? destination.name : "Master";
    }
    function muteScope(t) {
        if (t.muted)
            return t.kind === "Group" ? "Groupe et descendants muets" : "Piste muette";
        return t.familyMute ? "Muet hérité du groupe parent" : "Aucun mute propre ou hérité";
    }
    function readableColor(value: color): color {
        // The narrow swatch retains the exact project color, even for near-black tracks.
        const level = 0.213 * value.r + 0.715 * value.g + 0.072 * value.b;
        return level >= 0.6 ? value : Qt.tint(value, Qt.alpha(tokens.text, (0.6 - level) / (0.94 - level)));
    }
    function clipCount(t) {
        return t.clips.length + (t.launcherSlots || []).filter(s => s.kind === "Clip").length;
    }
    function effectName(p) {
        return effectPrograms.title(p.kind);
    }
    function effectScope() {
        if (!track)
            return "Créer ou sélectionner une piste.";
        const chain = track.effects.map(e => effectName(e.program) + (e.bypassed ? " (bypass)" : "")).join(" → ");
        if (track.kind === "Bus" || track.kind === "Group")
            return "Portée du bus · signaux routés vers " + track.name + " · " + (chain || "aucun insert");
        const count = clipCount(track);
        return "Portée de la piste · " + count + (count > 1 ? " clips" : " clip")
               + " dans l’arrangement et le lanceur · " + (chain || "aucun insert");
    }

    Ui.EffectPrograms { id: effectPrograms }
    Ui.FxRemoveDialog {
        id: removal
        catalog: effectPrograms.catalog
        tokens: root.tokens
        project: root.project
        track: root.track
        onConfirmed: device => root.removeInsert(device)
    }

    ColumnLayout {
        anchors.fill: parent
        visible: root.visible
        spacing: 0
        TrackWindowBar {
            id: heading
            Layout.fillWidth: true
            manager: root
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 0
            spacing: 0
            StackLayout {
                visible: root.listShown
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumWidth: 0
                Layout.minimumHeight: 0
                currentIndex: root.organization ? 1 : 0
                TrackMixConsole {
                    manager: root
                    Layout.fillHeight: true
                    Layout.fillWidth: true
                }
                TrackBrowser {
                    id: browser
                    manager: root
                    Layout.fillHeight: true
                    Layout.fillWidth: true
                }
            }
            Ui.PanelHandle {
                objectName: "managerRackHandle"
                visible: root.insertsShown && root.listShown
                Layout.fillHeight: true
                tokens: root.tokens
                label: "Largeur des réglages et des inserts"
                reverse: true
                extent: root.rackWidth
                onResizeTo: pixels => root.preferredRackWidth = Math.max(732, Math.min(1200, root.width - 318, pixels))
                onRestore: root.preferredRackWidth = 0
            }
            ColumnLayout {
                id: rackPane
                objectName: "managerRack"
                visible: root.insertsShown
                Layout.fillHeight: true
                Layout.minimumHeight: 0
                Layout.preferredWidth: root.rackWidth
                Layout.minimumWidth: root.rackWidth
                Layout.maximumWidth: root.rackWidth
                spacing: 0
                TrackStrip {
                    manager: root
                    visible: !!root.track
                    Layout.fillWidth: true
                }
                TrackInsertRack {
                    id: insertRack
                    manager: root
                    visible: !!root.track
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.minimumWidth: 0
                    Layout.minimumHeight: 0
                    Layout.leftMargin: 16
                    Layout.rightMargin: 16
                    Layout.topMargin: 10
                    Layout.bottomMargin: 10
                }
                ColumnLayout {
                    visible: !root.track
                    Layout.alignment: Qt.AlignCenter
                    spacing: 10
                    Ui.Icon {
                        name: "mixer"
                        color: root.tokens.accent
                        Layout.alignment: Qt.AlignHCenter
                        Layout.preferredWidth: 30
                        Layout.preferredHeight: 30
                    }
                    Label {
                        Layout.alignment: Qt.AlignHCenter
                        text: root.tracks.length ? "Choisissez une piste" : "Créez votre première piste"
                        font.weight: Font.DemiBold
                        font.pixelSize: 17
                        color: root.tokens.text
                    }
                    Label {
                        Layout.alignment: Qt.AlignHCenter
                        text: root.tracks.length ? "Ses réglages et ses effets s’afficheront ici."
                                                 : "Ajoutez une piste audio, un synthé ou un bus en bas à gauche."
                        color: root.tokens.muted
                    }
                }
            }
        }
        TrackManagerTools {
            manager: root
            Layout.fillWidth: true
            Layout.preferredHeight: 50
        }
    }

    TrackGroupDialog {
        id: groupDialog
        manager: root
    }
    Dialog {
        id: returnDialog
        objectName: "reverbReturnDialog"
        parent: root.contentItem
        anchors.centerIn: parent
        modal: true
        focus: true
        width: 478
        title: "Séparer la réverbération"
        padding: 18
        property string revision: ""
        property string generation: ""
        property string source: ""
        property string device: ""
        property string info: ""
        readonly property bool current: generation === String(root.project.session) && revision === String(root.project.revision)
                                        && source === root.selectedTrack && !!root.track && !root.track.frozen
                                        && root.track.effects.some(e => String(e.id) === device)
        function prepare(effect) {
            revision = String(root.project.revision);
            generation = String(root.project.session);
            source = root.selectedTrack;
            device = String(effect.id);
            info = "Taille " + effect.programText.first + " · Amorti " + effect.programText.second;
            open();
        }
        onOpened: cancelReturn.forceActiveFocus(Qt.ShortcutFocusReason)
        background: Rectangle {
            radius: 8
            color: root.tokens.panel
            border.color: root.tokens.border
        }
        contentItem: ColumnLayout {
            spacing: 12
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "La piste garde le son direct. Sa réverbération passe sur un bus à 100 % d’effet, alimenté après le fader. Réglez le volume du retour dans la console (F3)."
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                color: root.tokens.amber
                text: returnDialog.current ? returnDialog.info + " · Le niveau du mix peut augmenter. Vérifiez le master. Ctrl+Z annule toute l’opération."
                                           : "La piste a changé. Rouvrez ce dialogue."
            }
            RowLayout {
                Layout.alignment: Qt.AlignRight
                Ui.Button {
                    id: cancelReturn
                    text: "Annuler"
                    quiet: true
                    onClicked: returnDialog.close()
                }
                Ui.Button {
                    objectName: "confirmReverbReturn"
                    text: "Créer le retour"
                    accent: true
                    enabled: returnDialog.current
                    onClicked: {
                        returnDialog.close();
                        if (returnDialog.current)
                            root.send("effect.reverbReturn", {session: returnDialog.generation, revision: returnDialog.revision,
                                track: returnDialog.source, device: returnDialog.device});
                    }
                }
            }
        }
    }
}
