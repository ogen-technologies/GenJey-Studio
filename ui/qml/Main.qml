pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Window
import QtQuick.Controls
import QtQuick.Templates as ControlTemplates
import QtQuick.Layouts
import QtQuick.Dialogs
import Studio.Native
import "features" as Features
import "components" as Ui

Ui.StudioWindow {
    id: window
    visible: true
    width: 1440
    height: 900
    minimumWidth: 1100
    minimumHeight: 700
    readonly property string projectCaption: (project.name || "Projet") + (session.dirty ? " • modifié" : "")
    // Qt adds the application display name to the native window caption.
    title: projectCaption
    property var presentation: ({
            project: {},
            selectedDetail: null,
            selectedClip: ""
        })
    readonly property var project: presentation.project
    readonly property var levels: JSON.parse(session.meter_projection || "null")
    readonly property var selectedDetail: presentation.selectedDetail
    readonly property var liveMidiState: JSON.parse(session.live_midi_projection || "{}")
    readonly property var captureState: JSON.parse(session.capture_projection || "{}")
    readonly property var launcherState: JSON.parse(session.launcher_projection || "{}")
    property bool launcherVisible: false
    property string publishedDetail: ""
    readonly property string selectedClip: presentation.selectedClip
    property real pixelsPerBeat: 18
    property bool editorVisible: true
    property bool bladeMode: false
    property bool followPlayback: false
    property bool focusArrangement: false
    property bool consoleVisible: false
    property bool stackPanels: true
    readonly property bool bothPanels: stackPanels && height >= (editorMusicalSelection ? 1160 : 1040) && width >= 1500
    readonly property bool blankProject: !project.clipList?.length
    property bool showEmptyEditor: false
    // A drag must not change the height of the timeline underneath the pointer.
    property bool detailSelection: false
    Binding on detailSelection {
        when: !!arrangementView && !arrangementView.selectingFromPointer && !arrangementView.gestureActive
        value: !!window.selectedClip
        restoreMode: Binding.RestoreNone
    }
    readonly property bool detailShown: editorVisible && (detailSelection || showEmptyEditor) && (!consoleVisible || bothPanels) && !focusArrangement
    // Keep a useful timeline as the window changes size. Zero denotes the
    // automatic size, independent of temporary constraints on smaller screens.
    property int browserSize: 0
    property int inspectorSize: 0
    property int detailSize: 0
    property bool preferInspector: false
    readonly property bool singleSidebar: width < 1128
    readonly property bool showBrowser: width >= 860 && browserVisible && !focusArrangement && !(singleSidebar && inspectorVisible && preferInspector)
    readonly property bool showInspector: width >= 920 && inspectorVisible && !focusArrangement && !(singleSidebar && browserVisible && !preferInspector)
    readonly property int sideBudget: width - 640 - 12 - (showBrowser ? 8 : 0) - (showInspector ? 8 : 0)
    readonly property int browserDefault: width < 1400 ? 216 : width >= 1600 ? 264 : 236
    readonly property int inspectorDefault: width < 1400 ? 272 : width >= 1600 ? 316 : 300
    readonly property int browserWidth: showBrowser ? Math.min(browserSize || browserDefault, sideBudget - (showInspector ? 260 : 0)) : 0
    readonly property int inspectorWidth: showInspector ? Math.min(inspectorSize || inspectorDefault, sideBudget - browserWidth) : 0
    readonly property int maxDetailHeight: Math.max(210, Math.min(560,
        centerStack.height - 265 - (consolePanel.visible ? consolePanel.height : 0)))
    readonly property int detailHeight: Math.min(maxDetailHeight, detailSize || (height >= 860 ? 244 : 210))

    function savedSize(value, minimum, maximum) {
        return Number.isInteger(value) && value >= minimum && value <= maximum ? value : 0;
    }
    function toggleBrowser() {
        const open = !showBrowser;
        focusArrangement = false;
        browserVisible = open;
        preferInspector = !open;
    }
    function toggleInspector() {
        const open = !showInspector;
        focusArrangement = false;
        inspectorVisible = open;
        preferInspector = open;
    }
    function findInBrowser() {
        if (!showBrowser)
            toggleBrowser();
        Qt.callLater(projectBrowser.focusSearch);
    }
    readonly property var gestureState: JSON.parse(session.gesture_projection || "{}")
    function applyWorkspace() {
        let p;
        try {
            p = JSON.parse(session.workspace() || "{}");
        } catch (e) {
            return;
        }
        if (!p || p.v !== 1)
            return;
        browserVisible = p.browser !== false;
        inspectorVisible = p.inspector !== false;
        editorVisible = p.editor !== false;
        compact = p.compact === true;
        waveStyle.restore(p.waves);
        followPlayback = p.follow === true;
        consoleVisible = p.mixer === true;
        stackPanels = p.stack !== false;
        browserSize = savedSize(p.browserWidth, 200, 340);
        inspectorSize = savedSize(p.inspectorWidth, 260, 400);
        detailSize = savedSize(p.detailHeight, 210, 560);
        preferInspector = p.preferInspector === true;
        trackManager.restoreLayout(p.mixWindow);
        productionDialog.restoreQuality(p.wav);
        if (Number.isInteger(p.grid) && p.grid >= 0 && p.grid <= 7)
            editingBar.chooseStep(p.grid);
    }
    function storeWorkspace() {
        session.keep_workspace(JSON.stringify({
            waves: {scale: waveStyle.magnification, channels: waveStyle.channels, energy: waveStyle.energy},
            v: 1, browser: browserVisible, inspector: inspectorVisible, editor: editorVisible,
            compact: compact, follow: followPlayback, mixer: consoleVisible, grid: editingBar.stepIndex,
            stack: stackPanels, browserWidth: browserSize, inspectorWidth: inspectorSize,
            detailHeight: detailSize, preferInspector: preferInspector, wav: productionDialog.quality, mixWindow: trackManager.layoutState()
        }));
    }
    readonly property bool arrangementAudio: {
        let c = clipData();
        return !!c && c.kind === "Audio" && c.context === "Arrangement";
    }
    readonly property var arrangementSelection: !launcherVisible && arrangementView ? arrangementView.selectedIds : []
    readonly property string syncReference: arrangementSelection.length === 2 ? arrangementSelection[1] : ""
    readonly property string syncProblem: {
        if (!arrangementSelection.length || arrangementSelection[0] !== selectedClip)
            return "Sélectionnez le titre entrant dans l’arrangement.";
        if (arrangementSelection.length > 2)
            return "Sélectionnez uniquement le titre entrant et sa référence.";
        return syncDialog.selectionProblem(selectedClip, syncReference);
    }
    property bool clipboardAvailable: false
    property bool keepAudioClock: true
    readonly property bool multipleClips: arrangementSelection.length > 1
    readonly property var selectedPlacements: arrangementSelection.map(id => arrangementView.findClip(id)?.clip).filter(c => !!c)
    readonly property bool canSplitCursor: {
        if (multipleClips) {
            let at = session.position;
            let targets = selectedPlacements.filter(c => c.kind === "Audio" && c.start < at && at < c.start + c.length);
            return targets.length > 0 && targets.every(c => c.canCut && at >= c.start + c.fadeIn && at <= c.start + c.length - c.fadeOut);
        }
        let c = clipData();
        if (!c || !arrangementAudio || !c.canCut)
            return false;
        let delta = session.position - c.start;
        return delta > 0 && delta < c.length && delta >= c.fadeIn && delta <= c.length - c.fadeOut;
    }
    onLauncherVisibleChanged: if (launcherVisible) {
        bladeMode = false;
        focusArrangement = false;
        arrangementView.clearGroup();
    }
    readonly property var selectedTrackData: (project.tracks || []).find(t => String(t.id) === session.selected_track) || null
    readonly property var clipTrackData: {
        let c = clipData();
        return c ? (project.tracks || []).find(t => String(t.id) === String(c.trackId)) || null : selectedTrackData;
    }
    readonly property bool musicalSelection: {
        let c = clipData();
        return c !== null && c.kind === "Notes";
    }
    readonly property bool launcherSelection: {
        let c = clipData();
        return c !== null && c.context === "Launcher";
    }
    readonly property bool editorMusicalSelection: arrangementView && (arrangementView.selectingFromPointer || arrangementView.gestureActive) ? arrangementView.editorVisibleAtGestureStart : musicalSelection
    property bool closeAfterSave: false
    property bool closeAfterJobs: false
    property bool compact: false
    property bool browserVisible: true
    property bool inspectorVisible: true
    readonly property bool clipNavigationFocus: {
        let item = activeFocusItem;
        while (item) {
            if (item === projectBrowser.clipList)
                return true;
            item = item.parent;
        }
        return false;
    }
    function routeSpace() {
        if (mastering.visible) {
            mastering.togglePreview();
        } else if (syncDialog.visible) {
            syncDialog.togglePreview();
        } else if (productionDialog.visible && productionDialog.hasPlayer) {
            productionDialog.togglePreview(true);
        } else {
            window.execute("transport.space", "", 0, 0);
        }
    }
    readonly property bool controlOwnsHome: {
        let item = activeFocusItem;
        while (item) {
            if (item instanceof ControlTemplates.ComboBox || item instanceof ControlTemplates.Slider || item instanceof ControlTemplates.Dial || item instanceof ControlTemplates.SpinBox)
                return true;
            item = item.parent;
        }
        return false;
    }
    property bool closeAccepted: false
    designTokens: tokens
    readonly property var waveAppearance: waveStyle
    readonly property var studioSession: session
    Ui.WaveStyle {
        id: waveStyle
        objectName: "waveStyle"
    }
    Ui.MixGestures {
        id: mixController
        session: window.studioSession
        project: window.project
        gestureState: window.gestureState
        armed: automationDialog.armed
    }
    Tokens {
        id: tokens
    }
    StudioSession {
        id: session
        objectName: "studioSession"
    }
    Component.onCompleted: {
        if (Qt.platform.pluginName !== "offscreen") {
            width = Math.max(minimumWidth, Math.min(width, Screen.desktopAvailableWidth - 24));
            height = Math.max(minimumHeight, Math.min(height, Screen.desktopAvailableHeight - 48));
        }
        applyWorkspace();
        session.initialize();
        if (!presentation.project.session)
            publishPresentation(true);
    }
    onClosing: function (event) {
        if ((session.dirty || session.busy) && !closeAccepted) {
            event.accepted = false;
            closeDialog.open();
        } else {
            storeWorkspace();
            masterMonitor.close();
            trackManager.close();
        }
    }
    function execute(command, target, first, second) {
        session.dispatch(command, target || "", first === undefined ? 0 : first, second === undefined ? 0 : second);
    }
    function toggleFreeze() {
        let t = selectedTrackData;
        if (t)
            execute(t.frozen ? "track.unfreeze" : "track.freeze", JSON.stringify({session: String(project.session), revision: String(project.revision), track: String(t.id)}));
    }
    function noteExecute(command, note, key, velocity, start, length) {
        session.dispatch_note(command, selectedClip, note, JSON.stringify([key, velocity, start, length]));
    }
    function available(command) {
        if (command === "arrange.selectAll")
            return !launcherVisible && (project.clipList || []).some(c => c.context === "Arrangement");
        if (arrangementView.frozenSelection && !launcherVisible
                && ["arrange.cut", "arrange.align", "arrange.earlier", "arrange.later", "arrange.sync"].includes(command))
            return false;
        if (clipTrackData && clipTrackData.frozen && command !== "clip.exportMidi"
                && ["clip.", "take.", "comp.", "note.", "device."].some(prefix => command.startsWith(prefix)))
            return false;
        if (selectedTrackData && selectedTrackData.frozen
                && (command.startsWith("effect.") || command === "instrument.addClip" || command === "track.importAudio"))
            return false;
        if (command === "arrange.sync")
            return syncProblem === "";
        if (command === "arrange.markers")
            return !launcherVisible;
        if (command === "arrange.paste")
            return !launcherVisible && clipboardAvailable;
        if (["arrange.copy", "arrange.cut", "arrange.align", "arrange.earlier", "arrange.later"].includes(command))
            return arrangementSelection.length > 0;
        if (command.indexOf("view.") === 0)
            return true;
        if (["clip.rename", "clip.remove"].indexOf(command) >= 0)
            return clipData() !== null;
        if (command.indexOf("scene.") === 0 || command.indexOf("launcher.") === 0)
            return launcherView.available(command);
        if (command === "clip.splitCursor")
            return !launcherVisible && canSplitCursor;
        if (command === "clip.crossfade")
            return arrangementAudio;
        if (command === "transport.loopSelection")
            return session.looping || (arrangementAudio && (!audioEditor.visible
                || (audioEditor.validRangeInput && !audioEditor.rangeGesture)));
        if (["clip.removeRange", "clip.splitRange", "clip.keepRange"].includes(command))
            return audioEditor.visible && audioEditor.canEditRange;
        if (command === "clip.move" || command === "clip.split")
            return selectedClip !== "" && !launcherSelection && (command !== "clip.split" || !musicalSelection);
        let t = (project.tracks || []).find(t => String(t.id) === session.selected_track);
        if (command === "clip.duplicateLinked")
            return selectedClip !== "";
        if (command === "clip.makeIndependent") {
            const clip = clipData();
            return !!clip && (clip.kind !== "Notes" || Number(clip.linkedCount || 0) > 1);
        }
        if (command.indexOf("take.") === 0 || command.indexOf("comp.") === 0)
            return selectedClip !== "" && !musicalSelection;
        if (command === "clip.isolate")
            return selectedClip !== "" && !musicalSelection;
        if (command === "clip.moveTrack")
            return selectedClip !== "";
        if (command === "instrument.addClip")
            return !!t && t.kind === "Instrument";
        if (command === "track.importAudio")
            return !!t && t.kind === "Audio";
        if (command === "automation.editor")
            return !!t;
        if (command === "project.mastering")
            return !productionDialog.visible && !syncDialog.visible && (!session.export_active || !!session.master_stage);
        if (command === "project.portableCopy" || command === "project.exportConfigured" || command === "project.export")
            return !session.export_active;
        if (command === "automation.set" || command === "automation.remove")
            return automationDialog.opened;
        if (command === "track.create_group")
            return (project.tracks || []).length > 0;
        if (command === "track.group_parent")
            return !!t;
        if (command === "track.dissolve_group")
            return !!t && t.kind === "Group" && !t.muted && !t.solo;
        if (command === "track.remove")
            return !!t && t.kind !== "Group" && !t.frozen && !(t.regions || []).length;
        if (command === "track.duplicate")
            return !!t && t.kind !== "Group";
        if (["track.rename", "track.solo", "track.move"].indexOf(command) >= 0)
            return !!t;
        if (command === "effect.appendChain" || command === "effect.editor")
            return !!t;
        if (command.indexOf("effect.") === 0)
            return !!t && (command === "effect.add" ? t.effects.length < 4 : t.effects.length > 0);
        if (command === "midi.activate" || command === "midi.live")
            return true;
        if (command === "midi.record_start")
            return true;
        if (command === "midi.record_stop")
            return (liveMidiState.recording || {}).active === true;
        if (command === "clip.exportMidi")
            return musicalSelection && !session.export_active;
        if (command.indexOf("device.") === 0) {
            // Bindings can be reevaluated in a different order when presentation
            // changes. Validate one current detail instead of combining it with
            // a musicalSelection value from the previous publication.
            let c = clipData();
            if (!c || c.kind !== "Notes")
                return false;
            if (command === "device.synth")
                return c.deviceKind === "SubtractiveSynth" && c.synth !== null && c.synth !== undefined;
            if (command === "device.sampler")
                return c.deviceKind === "Sampler";
            if (command === "device.drumpad")
                return c.deviceKind === "DrumRack";
            return false;
        }
        if (command.indexOf("note.") === 0)
            return musicalSelection;
        if (["clip.trim", "clip.split", "clip.fades"].indexOf(command) >= 0)
            return selectedClip !== "" && !musicalSelection;
        return command.indexOf("clip.") !== 0 || selectedClip !== "";
    }
    function numeric(text) {
        let value = String(text).trim();
        return value === "" ? NaN : Number(value.replace(",", "."));
    }
    function selectedFxScope() {
        let clip = clipData();
        let track = (project.tracks || []).find(t => clip && String(t.id) === String(clip.trackId));
        if (!clip || !track)
            return "Sélectionner un clip pour voir la portée des effets.";
        let names = {
            LowPass: "Filtre",
            Drive: "Saturation",
            Delay: "Delay",
            ParametricEq: "EQ",
            MultiEq: "EQ 7",
            Compressor: "Compresseur",
            Reverb: "Réverbération",
            Reverb2: "Reverb 2",
            Space: "Space",
            PingPong: "Ping-pong",
            Chorus: "Chorus",
            Phaser: "Phaser"
        };
        let chain = track.effects.map(e => (names[e.program.kind] || "Effet absent") + (e.bypassed ? " (bypass)" : "")).join(" → ");
        let count = track.clips.length + (track.launcherSlots || []).filter(s => s.kind === "Clip").length;
        return "Piste " + track.name + " : " + (chain || "aucun insert") + " · effets communs à " + count + " clip(s), arrangement et lanceur. " + (clip.kind === "Audio" ? "Isoler + FX crée des réglages indépendants." : "La copie du pattern conserve ces inserts de piste.");
    }
    property Item editorOpener: null
    property string editorOpenerScope: ""
    function focusWorkspace() {
        if (effectEditor.visible || quickEffects.visible || effectLibrary.visible)
            return;
        if (consolePanel.visible)
            consolePanel.focusChannel();
        else if (launcherView.visible)
            launcherView.forceActiveFocus(Qt.ShortcutFocusReason);
        else
            arrangementView.forceActiveFocus(Qt.ShortcutFocusReason);
    }
    function showQuickEffects(anchor, track) {
        if (quickEffects.visible && quickEffects.opener === anchor) {
            quickEffects.close();
            return;
        }
        if (session.selected_track !== track)
            sendTrack("track.select", {track: track});
        if (session.selected_track !== track || !anchor || !anchor.visible)
            return;
        effectEditor.close();
        quickEffects.present(anchor, track);
    }
    function openChains(owner) {
        if (!available("effect.appendChain"))
            return;
        quickEffects.close();
        effectLibrary.parent = owner;
        effectLibrary.open();
    }
    function editEffect(track, device, owner) {
        const source = owner || window;
        const opener = quickEffects.visible ? quickEffects.opener : source.activeFocusItem;
        if (session.selected_track !== track)
            sendTrack("track.select", {track: track});
        if (session.selected_track !== track || !available("effect.editor"))
            return;
        editorOpener = opener;
        editorOpenerScope = [project.session, track, opener?.objectName].join("/");
        quickEffects.close();
        effectEditor.parent = source.contentItem;
        effectEditor.present(device || mixController.deviceId);
    }
    function sendTrack(command, payload) {
        let data = Object.assign({}, payload || {});
        if (data.session === undefined)
            data.session = String(project.session);
        if (data.track === undefined)
            data.track = session.selected_track;
        execute(command, JSON.stringify(data), 0, 0);
    }
    function selectClip(id) {
        execute("select", id, 0, 0);
        let clip = (project.clipList || []).find(c => String(c.id) === id);
        launcherVisible = !!clip && clip.context === "Launcher";
        editorVisible = true;
        consoleVisible = false;
        let selectionSession = String(project.session);
        Qt.callLater(function () {
            if (window.selectedClip !== id || selectionSession !== String(window.project.session))
                return;
            if (window.launcherVisible)
                launcherView.revealClip(id);
            else
                arrangementView.revealClip(id);
        });
    }
    function panelAction(id) {
        if (id === "take.editor") {
            takeEditor.open();
            return;
        }
        if (["track.manager", "effect.appendChain", "effect.bypassAll"].includes(id) && clipTrackData
            && String(clipTrackData.id) !== session.selected_track)
            sendTrack("track.select", {
                track: String(clipTrackData.id)
            });
        trigger(id);
        if (id === "track.manager")
            trackManager.showInserts();
    }
    function fitArrangement() {
        arrangementView.fitContent(true);
    }
    function navigationTarget() {
        if (audioEditor.visible && audioEditor.navigationFocus)
            return audioEditor;
        if (pianoEditor.visible && pianoEditor.navigationFocus)
            return pianoEditor;
        if (arrangementView.visible && arrangementView.navigationFocus)
            return arrangementView;
        return null;
    }
    function navigate(command, explicit) {
        if (command === "view.navigationHelp") {
            navigationHelp.present(window.contentItem, 0);
            return;
        }
        let target = navigationTarget();
        if (!target && explicit && arrangementView.visible)
            target = arrangementView;
        if (target)
            target.navigate(command);
    }
    function toggleEditor() {
        if (!detailSelection)
            showEmptyEditor = !detailShown;
        if ((consoleVisible && !bothPanels) || focusArrangement || (!detailSelection && showEmptyEditor)) {
            consoleVisible = false;
            focusArrangement = false;
            editorVisible = true;
        } else
            editorVisible = !editorVisible;
    }
    function restoreWorkspace() {
        trackManager.restoreLayout(null);
        focusArrangement = false;
        consoleVisible = false;
        browserVisible = true;
        inspectorVisible = true;
        editorVisible = true;
        compact = false;
        stackPanels = true;
        showEmptyEditor = false;
        launcherVisible = false;
        browserSize = 0;
        inspectorSize = 0;
        detailSize = 0;
        preferInspector = false;
        followPlayback = false;
        editingBar.chooseStep(0);
        pixelsPerBeat = 18;
    }
    function clipScope(clip) {
        return {
            session: String(project.session),
            revision: String(project.revision),
            clip: String(clip.id)
        };
    }
    function currentClipScope(payload) {
        return payload && String(payload.session) === String(project.session) && String(payload.revision) === String(project.revision) && (project.clipList || []).some(c => String(c.id) === String(payload.clip));
    }
    function handleClipAction(id, payload) {
        if (!currentClipScope(payload)) {
            // Rust reports the stale scope without selecting or editing another clip.
            session.dispatch_checked("clip.check", JSON.stringify(payload || {}), 0, 0);
            return;
        }
        if (id === "clip.open") {
            selectClip(String(payload.clip));
            return;
        }
        if (id === "clip.rename") {
            clipRename.captured = Object.assign({}, payload);
            let c = (project.clipList || []).find(c => String(c.id) === String(payload.clip));
            clipRename.initialName = c.clipName;
            clipRenameField.text = c.displayName || "";
            clipRename.open();
            clipRenameField.forceActiveFocus();
            clipRenameField.selectAll();
            return;
        }
        let command = id === "clip.duplicate" ? "clip.duplicateScoped" : id === "clip.isolate" ? "clip.isolateScoped" : id === "clip.duplicateLinked" ? "clip.duplicateLinkedScoped" : id === "clip.makeIndependent" ? "clip.makeIndependentScoped" : id;
        if (session.dispatch_checked(command, JSON.stringify(payload), 0, 0) && (id === "clip.duplicate" || id === "clip.isolate" || id === "clip.duplicateLinked")) {
            let capturedId = window.selectedClip;
            let capturedSession = String(project.session);
            let current = (project.clipList || []).find(c => String(c.id) === capturedId);
            launcherVisible = !!current && current.context === "Launcher";
            Qt.callLater(function () {
                if (window.selectedClip !== capturedId || String(window.project.session) !== capturedSession)
                    return;
                if (window.launcherVisible)
                    launcherView.revealClip(capturedId);
                else
                    arrangementView.revealClip(capturedId);
            });
        }
    }
    readonly property bool clipMenuOpen: arrangementView.clipMenuOpen || launcherView.clipMenuOpen || projectBrowser.clipMenuOpen || clipInspector.clipMenuOpen
    function clipShortcutTarget() {
        if (clipMenuOpen)
            return "";
        let target = arrangementView.visible ? arrangementView.keyboardClip : launcherView.keyboardClip;
        return target || projectBrowser.keyboardClip || clipInspector.keyboardClip || "";
    }
    function editSelection(operation, ids, delta) {
        if (launcherVisible || (!ids.length && operation !== "paste") || arrangementView.gestureActive)
            return;
        let oldIds = new Set((project.clipList || []).map(c => String(c.id)));
        let payload = {
            session: String(project.session),
            revision: String(project.revision),
            ids: ids,
            operation: operation,
            delta: delta
        };
        if (!session.dispatch_checked("clip.group", JSON.stringify(payload), 0, 0))
            return;
        if (operation === "clipboard" || operation === "cut") {
            clipboardAvailable = true;
            if (operation === "clipboard")
                return;
        }
        if (operation === "remove" || operation === "cut") {
            arrangementView.clearGroup();
        } else {
            let added = (project.clipList || []).map(c => String(c.id)).filter(id => !oldIds.has(id));
            arrangementView.setSelection(added.length ? added : ids);
            if (operation === "duplicate" || operation === "paste")
                arrangementView.revealClip(window.selectedClip);
        }
    }
    function trigger(command) {
        if (!available(command))
            return;
        if (command === "project.monitor") {
            masterMonitor.bringForward();
            return;
        }
        if (command === "project.mastering") {
            window.bringForward();
            mastering.open();
            return;
        }
        if (command === "arrange.sync") {
            syncDialog.openFor(selectedClip, syncReference);
            return;
        }
        if (command === "arrange.markers") {
            markerDialog.open();
            return;
        }
        if (command === "arrange.paste") {
            editSelection("paste", [], session.position);
            return;
        }
        if (command === "arrange.copy" || command === "arrange.cut") {
            editSelection(command === "arrange.copy" ? "clipboard" : "cut", arrangementSelection, 0);
            return;
        }
        if (command === "arrange.align") {
            const start = Math.min(...selectedPlacements.map(c => c.start));
            if (Number.isFinite(start) && start !== session.position)
                editSelection("move", arrangementSelection, session.position - start);
            return;
        }
        if (command === "arrange.selectAll") {
            arrangementView.forceActiveFocus();
            arrangementView.selectAllClips();
            return;
        }
        if (command === "arrange.earlier" || command === "arrange.later") {
            let step = editingBar.snapBeats || Number(project.tempo) / 6000;
            editSelection("move", arrangementSelection, command === "arrange.earlier" ? -step : step);
            return;
        }
        if (multipleClips && ["clip.duplicate", "clip.remove", "clip.splitCursor"].includes(command)) {
            let split = command === "clip.splitCursor";
            editSelection(split ? "split" : command === "clip.duplicate" ? "duplicate" : "remove", arrangementSelection, split ? session.position : 0);
            return;
        }
        if (command.indexOf("arrange.") === 0) {
            if (command === "arrange.mixer") {
                quickEffects.close();
                consoleVisible = focusArrangement || !consoleVisible;
                focusArrangement = false;
                Qt.callLater(window.focusWorkspace);
                return;
            } else {
                launcherVisible = false;
                if (command === "arrange.focus")
                    focusArrangement = !focusArrangement;
                else if (command === "arrange.follow")
                    followPlayback = !followPlayback;
                else if (command === "arrange.snap")
                    editingBar.toggleGrid();
                else
                    bladeMode = command === "arrange.blade" && !bladeMode;
            }
            arrangementView.forceActiveFocus();
            return;
        }
        if (command === "clip.splitCursor") {
            let c = clipData();
            execute("clip.split", String(c.id), session.position - c.start, 0);
            return;
        }
        if (command === "clip.crossfade") {
            crossfadeDialog.openFor(clipData(), arrangementSelection.length === 2 ? arrangementSelection[1] : "");
            return;
        }
        if (command === "transport.loopSelection") {
            if (session.looping)
                execute("transport.loop", "", 0, 0);
            else {
                let c = clipData();
                let range = audioEditor.visible && audioEditor.hasRange;
                execute(command, String(c.id), range ? audioEditor.selectionStart : 0, range ? audioEditor.selectionEnd : c.length);
            }
            return;
        }
        if (["clip.removeRange", "clip.splitRange", "clip.keepRange"].includes(command)) {
            audioEditor.apply(command);
            return;
        }
        if (command.indexOf("view.") === 0) {
            navigate(command, true);
            return;
        }
        if (["clip.rename", "clip.remove"].indexOf(command) >= 0) {
            let c = clipData();
            if (c)
                handleClipAction(command, clipScope(c));
        } else if (command.indexOf("scene.") === 0 || command.indexOf("launcher.") === 0) {
            launcherVisible = true;
            launcherView.trigger(command);
        } else if (["transport.meter", "transport.metronome", "transport.metronome_level"].indexOf(command) >= 0)
            clockDialog.open();
        else if (musicalSelection && (command === "clip.duplicateLinked" || command === "clip.makeIndependent"))
            handleClipAction(command, clipScope(clipData()));
        else if (command.indexOf("take.") === 0 || command.indexOf("comp.") === 0 || command === "clip.duplicateLinked" || command === "clip.makeIndependent")
            takeEditor.open();
        else if (command.indexOf("capture.") === 0 && command !== "capture.stop")
            captureDialog.open();
        else if (command === "midi.live" || command === "midi.activate" || command === "midi.record_start")
            liveMidiDialog.open();
        else if (["note.add", "note.set", "note.remove"].indexOf(command) >= 0)
            pianoEditor.apply(command);
        else if (["device.synth", "device.sampler", "device.drumpad"].indexOf(command) >= 0)
            pianoEditor.showSynth();
        else if (["instrument.sampler", "instrument.drumrack"].indexOf(command) >= 0) {
            sampleDialog.rack = command === "instrument.drumrack";
            sampleDialog.open();
        } else if (command === "note.quantize")
            pianoEditor.quantify();
        else if (command === "track.create_audio")
            trackManager.send(command, {
                name: "Audio"
            });
        else if (command === "track.create_bus")
            trackManager.send(command, {
                name: "Bus"
            });
        else if (command === "track.create_group") {
            trackManager.open();
            Qt.callLater(function () {
                trackManager.showGroups();
            });
        } else if (command === "track.dissolve_group")
            trackManager.send(command, {});
        else if (command.indexOf("routing.") === 0)
            routingManager.present(window.contentItem);
        else if (command === "track.create_instrument")
            trackManager.send(command, {
                name: "Synthétiseur"
            });
        else if (["track.solo", "track.duplicate", "track.remove"].indexOf(command) >= 0)
            trackManager.send(command, {revision: String(project.revision)});
        else if (command === "clip.isolate")
            trackManager.send(command, {
                clip: selectedClip
            });
        else if (command === "instrument.addClip")
            trackManager.send(command, {
                start: session.position
            });
        else if (command === "project.bookmarks")
            projectShelf.showBookmarks();
        else if (command === "effect.editor") {
            if (effectEditor.visible)
                effectEditor.close();
            else
                editEffect(session.selected_track, mixController.deviceId);
        } else if (command === "effect.appendChain") {
            openChains(window.contentItem);
        } else if (command === "effect.bypassAll")
            sendTrack(command, {revision: String(project.revision), bypassed: selectedTrackData.effects.some(e => !e.bypassed)});
        else if (command === "track.manager") {
            if (!trackManager.visible)
                trackManager.showConsole();
            trackManager.open();
        } else if (command.indexOf("track.") === 0 || command.indexOf("effect.") === 0 || command === "clip.isolate" || command === "clip.moveTrack")
            trackManager.open();
        else if (command === "project.import")
            importDialog.open();
        else if (command === "project.importMidi") {
            midiNotesOnly.checked = false;
            midiImportOptions.open();
        } else if (command === "clip.exportMidi") {
            midiRound.checked = false;
            midiExportOptions.capturedClip = window.selectedClip;
            midiExportOptions.capturedGeneration = String(project.session);
            midiExportOptions.open();
        } else if (command === "automation.editor")
            automationDialog.open();
        else if (command === "project.exportConfigured")
            productionDialog.openForExport();
        else if (command === "project.portableCopy")
            productionDialog.openForCopy();
        else if (command === "project.export")
            exportDialog.open();
        else if (command === "project.new")
            newProject.open();
        else if (command === "project.open")
            openDialog.open();
        else if (command === "project.close")
            window.close();
        else if (command === "clip.split")
            audioEditor.apply(command);
        else if (musicalSelection && ["clip.move", "clip.properties"].indexOf(command) >= 0)
            pianoEditor.applyClip(command);
        else if (command === "clip.move")
            audioEditor.apply(command);
        else if (command === "clip.fades")
            audioEditor.apply(command);
        else if (command === "clip.trim")
            audioEditor.apply(command);
        else if (command === "clip.duplicate") {
            let c = clipData();
            if (c) {
                execute(command, selectedClip, c.context === "Launcher" ? session.position : c.start + c.length, 0);
                if (c.context === "Launcher") {
                    launcherVisible = false;
                    Qt.callLater(function () {
                        arrangementView.revealClip(window.selectedClip);
                    });
                }
            }
        } else if (command === "clip.properties")
            audioEditor.apply(command);
        else
            execute(command, "", 0, 0);
    }
    Features.SyncDialog {
        id: syncDialog
        project: window.project
        tokens: window.designTokens
        controller: session
        state: JSON.parse(session.transition_state || "{}")
        onTransitionAccepted: function (first, second) {
            const a = arrangementView.findClip(first)?.clip;
            const b = arrangementView.findClip(second)?.clip;
            if (a && b)
                arrangementView.fitTransition(b.start, a.start + a.length, window.project.tempo / 30);
        }
    }
    Features.MarkerDialog {
        id: markerDialog
        tokens: window.designTokens
        project: window.project
        controller: session
        cursor: session.position
        onMarkerReached: beat => arrangementView.revealMarker(beat)
    }
    Features.CrossfadeDialog {
        id: crossfadeDialog
        tokens: window.designTokens
        selectedClip: window.selectedClip
        project: window.project
        onPairChosen: function (payload) {
            const fit = fitAfter;
            const loop = loopAfter;
            if (session.dispatch_checked("clip.crossfade", JSON.stringify(payload), 0, 0)) {
                crossfadeDialog.close();
                const clips = window.project.tracks.reduce((acc, track) => acc.concat(track.clips), []);
                const first = clips.find(c => String(c.id) === String(payload.first));
                const second = clips.find(c => String(c.id) === String(payload.second));
                if (!first || !second)
                    return;
                const end = first.start + first.length;
                const margin = 2 * window.project.tempo / 60;
                if (fit)
                    arrangementView.fitTransition(second.start, end, margin);
                if (loop)
                    window.execute("transport.loopRange", window.project.session + "/" + window.project.revision, Math.max(0, second.start - margin), Math.min(second.start + second.length, end + margin));
            } else
                crossfadeDialog.errorMessage = session.status;
        }
    }
    Dialog {
        id: clipRename
        objectName: "clipRenameDialog"
        title: "Renommer ce clip"
        modal: true
        anchors.centerIn: parent
        width: Math.min(window.width - 40, 480)
        property var captured: ({})
        property var initialName: null
        function applyName(name) {
            let payload = Object.assign({}, captured, {
                name: name
            });
            if (session.dispatch_checked("clip.rename", JSON.stringify(payload), 0, 0))
                close();
        }
        contentItem: ColumnLayout {
            Label {
                text: "Nom de cette instance uniquement. Piste, autres copies, notes et média conservés."
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
            Ui.TextField {
                id: clipRenameField
                objectName: "clipRenameField"
                Layout.fillWidth: true
                Accessible.name: "Nom propre du clip"
                onAccepted: clipRename.applyName(text)
            }
            Label {
                Layout.fillWidth: true
                text: session.status
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: tokens.muted
            }
            RowLayout {
                Ui.Button {
                    objectName: "clipRenameApply"
                    text: "Renommer"
                    enabled: clipRenameField.text.trim().length > 0
                    onClicked: clipRename.applyName(clipRenameField.text)
                }
                Ui.Button {
                    objectName: "clipRenameInherit"
                    text: "Hériter du nom"
                    onClicked: clipRename.applyName(null)
                    Accessible.description: "Utilise le nom du pattern ou de la piste sans modifier les autres instances"
                }
                Ui.Button {
                    text: "Annuler"
                    onClicked: clipRename.close()
                }
            }
        }
    }
    Features.TakeEditor {
        id: takeEditor
        waveStyle: window.waveAppearance
        anchors.centerIn: parent
        tokens: window.designTokens
        detail: window.selectedDetail
        generation: String(window.project.session || "")
        status: session.status
        onCommand: function (id, payload) {
            window.execute(id, payload, 0, 0);
        }
    }
    Features.LiveMidiDialog {
        id: liveMidiDialog
        status: session.status
        anchors.centerIn: parent
        state: window.liveMidiState
        tokens: window.designTokens
        onCommand: function (id, target, first, second) {
            window.execute(id, target, first, second);
        }
    }
    Features.CaptureDialog {
        id: captureDialog
        anchors.centerIn: parent
        state: window.captureState
        tokens: window.designTokens
        onCommand: function (id, payload) {
            window.execute(id, payload, 0, 0);
        }
    }
    Features.AutomationEditor {
        id: automationDialog
        playhead: session.position
        playing: session.playing
        onTogglePlayback: window.execute("transport.toggle", "", 0, 0)
        gestureState: window.gestureState
        selectedClip: window.selectedClip
        project: window.project
        track: window.selectedTrackData
        tokens: window.designTokens
        status: session.status
        onCommand: function (id, target, first, second) {
            if (session.dispatch_checked(id, target, first, second))
                automationDialog.acceptCommand(id);
        }
    }
    Features.MasteringDialog {
        id: mastering
        anchors.centerIn: parent
        project: window.project
        tokens: window.designTokens
        studio: session
        launcher: window.launcherState
        onBrowse: masterPathDialog.open()
    }
    FileDialog {
        id: masterPathDialog
        fileMode: FileDialog.SaveFile
        title: "Enregistrer un nouveau master"
        defaultSuffix: "wav"
        nameFilters: ["Audio WAV (*.wav)"]
        onAccepted: mastering.setDestination(decodeURIComponent(String(selectedFile).replace("file://","")))
    }
    Features.ProductionDialog {
        id: productionDialog
        anchors.centerIn: parent
        project: window.project
        tokens: window.designTokens
        status: session.status
        busy: session.export_active
        progress: session.export_progress
        mixRate: session.output_rate || 48000
        playing: session.playing
        previewState: JSON.parse(session.transition_state || "{}")
        launcher: window.launcherState
        missingFrames: Number(window.gestureState.missingFrames || 0)
        automationPhase: String(window.gestureState.phase || "idle")
        loopStart: Number(window.captureState.loopStartBeat || 0)
        loopLength: Number(window.captureState.loopLengthBeats || 0)
        onCommand: function (id, target, first, second) {
            window.execute(id, target, first, second);
        }
        onChoosePath: function (directory) {
            if (directory)
                portableParent.open();
            else
                configuredExportPath.open();
        }
    }
    FileDialog {
        id: configuredExportPath
        fileMode: FileDialog.SaveFile
        title: "Choisir le nouveau WAV"
        defaultSuffix: "wav"
        nameFilters: ["Audio WAV (*.wav)"]
        onAccepted: productionDialog.destination = decodeURIComponent(String(selectedFile).replace("file://", ""))
    }
    FolderDialog {
        id: portableParent
        title: productionDialog.stems ? "Choisir le dossier parent des pistes séparées" : "Choisir le parent de la copie autonome"
        onAccepted: productionDialog.destination = decodeURIComponent(String(selectedFolder).replace("file://", "")) + (productionDialog.stems ? "/Pistes " : "/Copie autonome ") + Qt.formatDateTime(new Date(), "yyyyMMdd-HHmmss")
    }
    Features.ClockDialog {
        id: clockDialog
        anchors.centerIn: parent
        tokens: window.designTokens
        state: window.captureState.clock || ({})
        generation: String(window.project.session || "")
        status: session.status
        onCommand: function (id, target, first, second) {
            window.execute(id, target, first, second);
        }
    }
    Features.ProjectShelf {
        id: projectShelf
        anchors.centerIn: parent
        project: window.project
        tokens: window.designTokens
        session: window.studioSession
        onBrowse: openDialog.open()
    }
    Features.QuickEffects {
        id: quickEffects
        tokens: window.designTokens
        project: window.project
        session: window.studioSession
        track: window.selectedTrackData
        mixGestures: mixController
        onEditEffect: (trackId, deviceId) => window.editEffect(trackId, deviceId)
        onChainsRequested: window.trigger("effect.appendChain")
    }
    Features.EffectLibrary {
        id: effectLibrary
        mixGestures: mixController
        anchors.centerIn: parent
        project: window.project
        tokens: window.designTokens
        session: window.studioSession
        track: window.selectedTrackData
    }
    Features.EffectEditor {
        id: effectEditor
        meters: window.levels
        mixGestures: mixController
        onClosed: Qt.callLater(function () {
            if (effectEditor.visible || quickEffects.visible || effectLibrary.visible)
                return;
            const scope = [window.project.session, session.selected_track, window.editorOpener?.objectName].join("/");
            if (window.editorOpener && window.editorOpener.visible && window.editorOpener.enabled && window.editorOpenerScope === scope)
                window.editorOpener.forceActiveFocus(Qt.ShortcutFocusReason);
            else
                window.focusWorkspace();
            window.editorOpener = null;
        })
        tokens: window.designTokens
        project: window.project
        session: window.studioSession
        track: window.selectedTrackData
        gestureState: window.gestureState
        onReturnRequested: effect => trackManager.openReturn(effect, effectEditor.parent)
        onChainsRequested: window.openChains(effectEditor.parent)
        onManageRequested: {
            effectEditor.close();
            trackManager.showInserts();
            trackManager.open();
        }
    }
    function linkTracks(scope, owner) {
        sharedChannel.parent = owner || window.contentItem;
        sharedChannel.showFor(scope);
    }
    Features.SharedChannel {
        id: sharedChannel
        controller: session
        tokens: window.designTokens
        project: window.project
        onLinked: {
            trackManager.showConsole();
            trackManager.showInserts();
            trackManager.open();
        }
    }
    Features.MasterMonitor {
        id: masterMonitor
        controller: session
        tokens: window.designTokens
        scope: String(window.project.session || "")
        onSpaceRequested: window.routeSpace()
    }
    Features.TrackManager {
        id: trackManager
        sampleRate: session.output_rate
        mixGestures: mixController
        workspace: window
        playing: session.playing
        externalDialogOpen: mastering.visible || sharedChannel.visible || effectLibrary.visible || trackImport.visible || routingManager.visible || navigationHelp.visible
        editorOpen: effectEditor.visible && effectEditor.parent === trackManager.contentItem
        onSpaceRequested: window.routeSpace()
        onWorkspaceRequested: window.bringForward()
        onMasterRequested: window.trigger("project.mastering")
        onMonitorRequested: window.trigger("project.monitor")
        onSaveRequested: window.trigger("project.save")
        onHelpRequested: navigationHelp.present(trackManager.contentItem, 3)
        onDismissed: {
            if (editorOpen)
                effectEditor.close();
            if (sharedChannel.parent === trackManager.contentItem)
                sharedChannel.close();
            if (navigationHelp.parent === trackManager.contentItem)
                navigationHelp.close();
            if (routingManager.parent === trackManager.contentItem)
                routingManager.close();
            if (effectLibrary.parent === trackManager.contentItem)
                effectLibrary.close();
            if (window.visible)
                window.bringForward();
        }
        onEditEffect: (trackId, deviceId) => {
            if (editorOpen)
                effectEditor.close();
            else
                window.editEffect(trackId, deviceId, trackManager);
        }
        onChainsRequested: window.openChains(trackManager.contentItem)
        meters: trackManager.visible && trackManager.visibility !== Window.Minimized ? window.levels : null
        writer: automationDialog
        onSharedChannelRequested: scope => window.linkTracks(scope, trackManager.contentItem)
        project: window.project
        tokens: window.designTokens
        selectedTrack: session.selected_track
        selectedClip: window.clipData()
        status: session.status
        onCommand: function (id, target, first, second) {
            window.execute(id, target, first, second);
        }
        onRoutingRequested: routingManager.present(trackManager.contentItem)
        onImportRequested: function (track, generation) {
            trackImport.parentWindow = trackManager;
            trackImport.track = track;
            trackImport.generation = generation;
            trackImport.start = session.position;
            trackImport.open();
        }
    }
    Features.RoutingManager {
        id: routingManager
        anchors.centerIn: parent
        project: window.project
        tokens: window.designTokens
        selectedTrack: session.selected_track
        status: session.status
        onCommand: function (id, target, first, second) {
            window.execute(id, target, first, second);
        }
        onEffectsRequested: {
            routingManager.close();
            trackManager.showInserts();
            trackManager.open();
        }
    }
    function requestAudioFiles(payload) {
        const batch = JSON.stringify(payload);
        if (payload.sources.length < 2)
            return session.dispatch_checked("project.importFiles", batch, 0, 0);
        if (!session.dispatch_checked("project.estimateFiles", batch, 0, 0))
            return false;
        importBudget.batch = batch;
        return true;
    }
    Dialog {
        id: importBudget
        objectName: "importBudget"
        title: "Importer sur le disque du projet"
        modal: true
        anchors.centerIn: parent
        width: Math.min(544, window.width - 64)
        property string batch
        readonly property var estimate: JSON.parse(session.import_estimate || "{}")
        readonly property bool partial: (estimate.unknown || 0) > 0
        function size(bytes) {
            if (bytes === null || bytes === undefined)
                return "Inconnu";
            return (Math.ceil(bytes / 104857.6) / 10).toLocaleString(Qt.locale("fr_FR"), "f", 1) + " Mio";
        }
        onEstimateChanged: if (estimate.files && batch.length)
            open()
        contentItem: ColumnLayout {
            spacing: 12
            Label {
                text: (importBudget.estimate.files || 0) + " fichiers  ·  originaux conservés"
                font.bold: true
                color: tokens.text
            }
            GridLayout {
                Layout.fillWidth: true
                columns: 2
                columnSpacing: 20
                rowSpacing: 7
                Repeater {
                    model: ["Copies dans le projet", importBudget.size(importBudget.estimate.permanent), "Pic avec les fichiers temporaires", importBudget.size(importBudget.estimate.peak), "Espace disponible", importBudget.size(importBudget.estimate.available), "Volume audio décodé · lecture par blocs", importBudget.size(importBudget.estimate.decoded)]
                    Label {
                        required property int index
                        required property string modelData
                        Layout.fillWidth: index % 2 === 0
                        Layout.alignment: index % 2 === 0 ? Qt.AlignLeft : Qt.AlignRight
                        text: modelData
                        color: index % 2 === 0 ? tokens.muted : tokens.text
                    }
                }
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                color: importBudget.estimate.reason ? tokens.danger : importBudget.partial ? tokens.amber : tokens.muted
                text: importBudget.estimate.reason || (importBudget.partial ? "Estimation partielle. Durée inconnue pour " + importBudget.estimate.unknown + " fichier(s). La place nécessaire sera contrôlée pendant le décodage." : "Estimation avant déduplication. L’espace libre sera vérifié pendant l’import.")
            }
            RowLayout {
                Layout.alignment: Qt.AlignRight
                Ui.Button {
                    text: "Annuler"
                    onClicked: importBudget.reject()
                }
                Ui.Button {
                    objectName: "confirmImportBudget"
                    text: "Importer"
                    enabled: !!importBudget.estimate.files && !importBudget.estimate.reason
                    onClicked: importBudget.accept()
                }
            }
        }
        onAccepted: window.execute("project.importFiles", batch, 0, 0)
    }
    FileDialog {
        id: trackImport
        property string track: ""
        property string generation: ""
        property string revision: ""
        property real start: 0
        title: (track ? "Importer sur la piste" : "Importer sur de nouvelles pistes") + " · " + start.toFixed(3) + " temps"
        fileMode: FileDialog.OpenFiles
        nameFilters: ["Audio WAV / MP3 / FLAC (*.wav *.WAV *.mp3 *.MP3 *.flac *.FLAC)"]
        onVisibleChanged: if (visible)
            revision = String(window.project.revision)
        onAccepted: window.requestAudioFiles({
            session: generation,
            revision: revision,
            track: track || null,
            sources: selectedFiles.map(url => String(url)),
            start: trackImport.start
        })
    }
    function publishPresentation(projectChanged) {
        let nextProject = projectChanged ? JSON.parse(session.projection) : presentation.project;
        let switched = nextProject.session !== presentation.project.session;
        let firstContent = (switched || !(presentation.project.clipList || []).length) && (nextProject.clipList || []).length > 0;
        if (switched || session.selected)
            showEmptyEditor = false;
        if (switched) {
            clipboardAvailable = false;
            bladeMode = false;
            if (presentation.project.session && !(nextProject.tracks || []).length) {
                launcherVisible = false;
                consoleVisible = false;
                focusArrangement = false;
                pixelsPerBeat = 18;
            }
        }
        let detailText = session.selected_clip_projection;
        let nextDetail = detailText === publishedDetail ? presentation.selectedDetail : JSON.parse(detailText);
        let selected = session.selected;
        publishedDetail = detailText;
        if (nextProject !== presentation.project || nextDetail !== presentation.selectedDetail || selected !== presentation.selectedClip)
            presentation = {
                project: nextProject,
                selectedDetail: nextDetail,
                selectedClip: selected
            };
        if (firstContent) {
            // A navigation gesture immediately after opening a project has
            // priority over the initial fit, even on the first frame.
            let zoom = pixelsPerBeat;
            let view = arrangementView.navigationSerial;
            Qt.callLater(function () {
                if (window.pixelsPerBeat === zoom && window.project.session === nextProject.session && view === arrangementView.navigationSerial)
                    window.fitArrangement();
            });
        }
    }
    function clipData() {
        let state = presentation;
        let clip = state.selectedDetail;
        return clip && String(clip.id) === state.selectedClip && String(clip.session) === String(state.project.session) && String(clip.revision) === String(state.project.revision) ? clip : null;
    }
    FileDialog {
        id: importDialog
        objectName: "sampleImportDialog"
        property string generation: ""
        property string revision: ""
        title: "Importer WAV / MP3 / FLAC — nouvelles pistes audio"
        fileMode: FileDialog.OpenFiles
        nameFilters: ["Audio WAV / MP3 / FLAC (*.wav *.WAV *.mp3 *.MP3 *.flac *.FLAC)"]
        onVisibleChanged: if (visible) {
            generation = String(window.project.session);
            revision = String(window.project.revision);
        }
        onAccepted: window.requestAudioFiles({
            session: generation,
            revision: revision,
            sources: selectedFiles.map(url => String(url)),
            start: 0
        })
    }
    FileDialog {
        id: sampleDialog
        property bool rack: false
        title: rack ? "Créer une batterie : choisir un à seize WAV / MP3 / FLAC" : "Créer un sampler : choisir un WAV / MP3 / FLAC"
        fileMode: rack ? FileDialog.OpenFiles : FileDialog.OpenFile
        nameFilters: ["Samples WAV / MP3 / FLAC (*.wav *.WAV *.mp3 *.MP3 *.flac *.FLAC)"]
        onAccepted: session.import_samples(rack, JSON.stringify(selectedFiles.map(url => String(url))))
    }
    Ui.StudioMenu {
        id: sampleMenu
        Ui.MenuAction {
            glyph: "wave"
            text: "Sampler depuis WAV / MP3 / FLAC"
            onTriggered: window.trigger("instrument.sampler")
        }
        Ui.MenuAction {
            glyph: "editor"
            text: "Batterie depuis WAV / MP3 / FLAC"
            onTriggered: window.trigger("instrument.drumrack")
        }
    }
    FileDialog {
        id: exportDialog
        title: "Export rapide · WAV stéréo 48 kHz / PCM 16 bits"
        fileMode: FileDialog.SaveFile
        defaultSuffix: "wav"
        nameFilters: ["Audio WAV (*.wav)"]
        onAccepted: window.execute("project.export", decodeURIComponent(String(selectedFile).replace("file://", "")), 0, 0)
    }
    Ui.StudioMenu {
        id: importMenu
        Ui.MenuAction {
            glyph: "wave"
            objectName: "importWavCommand"
            text: "Importer WAV / MP3 / FLAC…"
            onTriggered: window.trigger("project.import")
            Accessible.name: "Choisir des WAV, MP3 ou FLAC locaux, conserver les sources et créer des pistes audio"
        }
        Ui.MenuAction {
            glyph: "piano"
            text: "Importer les notes d'un MIDI…"
            onTriggered: window.trigger("project.importMidi")
        }
    }
    Ui.StudioMenu {
        id: exportMenu
        Ui.MenuAction {
            glyph: "wave"
            text: "Mastering automatique…"
            keyHint: "F7"
            onTriggered: window.trigger("project.mastering")
        }
        Ui.MenuAction {
            glyph: "export"
            objectName: "exportConfiguredCommand"
            text: "Exporter en WAV…"
            keyHint: "Ctrl+E"
            enabled: !session.export_active
            onTriggered: window.trigger("project.exportConfigured")
        }
        Ui.MenuAction {
            glyph: "mixer"
            objectName: "exportStemsCommand"
            text: "Pistes séparées en WAV…"
            enabled: !session.export_active
            onTriggered: productionDialog.openForExport(true)
        }
        Ui.MenuAction {
            glyph: "export"
            objectName: "exportArrangementWav"
            text: "Export rapide · 48 kHz / 16 bits…"
            enabled: !session.export_active
            onTriggered: window.trigger("project.export")
            Accessible.name: "Export rapide du mix complet en WAV stéréo PCM 16 bits à 48 kHz"
        }
        Ui.MenuDivider {}
        Ui.MenuAction {
            glyph: "copy"
            objectName: "portableCopyCommand"
            text: "Préparer une copie autonome…"
            enabled: !session.export_active
            onTriggered: window.trigger("project.portableCopy")
        }
        Ui.MenuAction {
            glyph: "piano"
            text: "Exporter le pattern MIDI…"
            enabled: window.available("clip.exportMidi")
            onTriggered: window.trigger("clip.exportMidi")
        }
    }
    Dialog {
        id: midiImportOptions
        objectName: "midiImportOptions"
        title: "Importer des notes MIDI"
        modal: true
        anchors.centerIn: parent
        width: 570
        contentItem: ColumnLayout {
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: "SMF0/1 PPQ : une nouvelle piste synthé par partie, en une édition annulable. Tempo et métrique du projet conservés. Aucune source modifiée."
                wrapMode: Text.Wrap
            }
            Ui.CheckBox {
                id: midiNotesOnly
                objectName: "midiNotesOnly"
                text: "Notes seules : écarter contrôleurs, sustain et programmes"
                Accessible.name: text
            }
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: midiNotesOnly.checked ? "Les durées s'arrêtent au note-off physique. Les données écartées seront comptées dans le rapport." : "Les données de performance non prises en charge font refuser l'import complet."
                wrapMode: Text.Wrap
                color: tokens.muted
            }
            RowLayout {
                Ui.Button {
                    objectName: "chooseMidiInput"
                    text: "Choisir le fichier MIDI"
                    onClicked: {
                        midiImportOptions.close();
                        midiInput.open();
                    }
                }
                Ui.Button {
                    text: "Annuler"
                    onClicked: midiImportOptions.close()
                }
            }
        }
    }
    FileDialog {
        id: midiInput
        title: "Importer les notes MIDI"
        nameFilters: ["MIDI SMF (*.mid *.midi)"]
        onAccepted: window.execute("project.importMidi", decodeURIComponent(String(selectedFile).replace("file://", "")), 0, midiNotesOnly.checked ? 1 : 0)
    }
    Dialog {
        id: midiExportOptions
        objectName: "midiExportOptions"
        title: "Exporter le pattern MIDI"
        modal: true
        anchors.centerIn: parent
        width: 570
        property string capturedClip: ""
        property string capturedGeneration: ""
        contentItem: ColumnLayout {
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: "Contenu entier du pattern sélectionné depuis zéro, au tempo et à la métrique du projet. Les transformations de clip, le device et le routage audio sont exclus."
                wrapMode: Text.Wrap
            }
            RowLayout {
                Label {
                    textFormat: Text.PlainText
                    text: "Canal MIDI"
                }
                SpinBox {
                    id: midiChannel
                    from: 1
                    to: 16
                    value: 1
                    editable: true
                    Accessible.name: "Canal MIDI1 à16"
                }
            }
            Ui.CheckBox {
                id: midiRound
                objectName: "midiRound"
                text: "Autoriser l’arrondi à 100 ticks (PPQ 9600)"
                Accessible.name: text
            }
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: midiRound.checked ? "Début/fin : ±50 ticks au plus ; durée : ±100 ticks au plus. Le rapport donne l'erreur réelle. Le projet reste inchangé." : "Précision exacte : l'export est refusé si une position n'est pas représentable. Aucun arrondi dans le projet."
                wrapMode: Text.Wrap
                color: tokens.muted
            }
            RowLayout {
                Ui.Button {
                    objectName: "chooseMidiOutput"
                    text: "Choisir une nouvelle sortie"
                    enabled: window.available("clip.exportMidi")
                    onClicked: {
                        midiExportOptions.close();
                        midiOutput.open();
                    }
                }
                Ui.Button {
                    text: "Annuler"
                    onClicked: midiExportOptions.close()
                }
            }
        }
    }
    FileDialog {
        id: midiOutput
        title: "Exporter un nouveau fichier MIDI"
        fileMode: FileDialog.SaveFile
        defaultSuffix: "mid"
        nameFilters: ["MIDI SMF (*.mid)"]
        onAccepted: session.export_midi_scoped(decodeURIComponent(String(selectedFile).replace("file://", "")), midiExportOptions.capturedClip, midiExportOptions.capturedGeneration, midiRound.checked, midiChannel.value)
    }
    Dialog {
        id: midiReportDialog
        objectName: "midiReportDialog"
        title: "Rapport MIDI"
        modal: true
        anchors.centerIn: parent
        width: 600
        height: 280
        standardButtons: Dialog.Close
        contentItem: Ui.ScrollView {
            TextArea {
                textFormat: TextEdit.PlainText
                readOnly: true
                text: session.midi_report
                wrapMode: Text.Wrap
                Accessible.name: "Rapport d'import ou export MIDI, sélectionnable"
            }
        }
    }
    Dialog {
        id: newProject
        objectName: "newProjectDialog"
        title: "Nouveau projet"
        modal: true
        anchors.centerIn: parent
        width: Math.min(580, window.width - 40)
        property string generation: ""
        property string revision: ""
        property string errorMessage: ""
        property var afterSave: null
        readonly property bool current: generation === String(window.project.session) && revision === String(window.project.revision)
        readonly property bool ready: current && !session.busy && !session.export_active && !afterSave
                                      && projectParent.text.startsWith("/") && projectTitle.text.trim() !== "" && !projectTitle.text.includes("/")
        function create(request) {
            if (session.dispatch_checked("project.new", JSON.stringify(request), 0, 0))
                close();
            else
                errorMessage = session.status;
        }
        function submit(skipSave) {
            if (!ready)
                return;
            errorMessage = "";
            const request = {
                session: generation,
                revision: revision,
                parent: projectParent.text,
                name: projectTitle.text.trim(),
                skipSave: skipSave
            };
            if (session.dirty && !skipSave) {
                afterSave = request;
                if (!session.dispatch_checked("project.save", "", 0, 0)) {
                    afterSave = null;
                    errorMessage = session.status;
                }
                return;
            }
            create(request);
        }
        function finishSave() {
            if (!afterSave || session.busy || !opened)
                return;
            const request = afterSave;
            afterSave = null;
            if (!current || session.dirty) {
                errorMessage = session.status;
                return;
            }
            create(request);
        }
        onClosed: afterSave = null
        onOpened: {
            errorMessage = "";
            generation = String(window.project.session);
            revision = String(window.project.revision);
            projectTitle.clear();
            let current = String(window.project.dir || "");
            projectParent.text = current.startsWith("/") ? current.slice(0, current.lastIndexOf("/")) || "/" : "";
            projectTitle.forceActiveFocus();
        }
        contentItem: ColumnLayout {
            spacing: 10
            Label {
                text: "Nom du projet"
            }
            Ui.TextField {
                id: projectTitle
                objectName: "newProjectName"
                enabled: !newProject.afterSave
                Layout.fillWidth: true
                maximumLength: 128
                placeholderText: "Mon mix"
                Accessible.name: "Nom du nouveau projet et de son dossier"
            }
            Label {
                text: "Créer dans"
            }
            RowLayout {
                Layout.fillWidth: true
                Ui.TextField {
                    id: projectParent
                    objectName: "newProjectParent"
                    enabled: !newProject.afterSave
                    Layout.fillWidth: true
                    Accessible.name: "Dossier parent du nouveau projet"
                    placeholderText: "Choisir un dossier local…"
                }
                Ui.Button {
                    text: "Parcourir…"
                    enabled: !newProject.afterSave
                    onClicked: newParentDialog.open()
                }
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                color: session.dirty ? tokens.amber : tokens.muted
                textFormat: Text.PlainText
                text: !newProject.current ? "Le projet a changé. Rouvrez ce dialogue."
                    : newProject.afterSave ? "Sauvegarde du projet actuel en cours…"
                    : session.export_active ? "Attendez la fin du rendu ou annulez-le."
                    : session.dirty ? "« " + window.project.name + " » a des modifications non sauvegardées. Sans sauvegarde, seules les modifications déjà inscrites au journal pourront être récupérées."
                    : "GenJey Studio crée un dossier au nom du projet. Si ce dossier existe déjà, choisissez un autre nom."
            }
            Label {
                Layout.fillWidth: true
                visible: text !== ""
                text: newProject.errorMessage
                wrapMode: Text.Wrap
                color: tokens.amber
                textFormat: Text.PlainText
            }
            RowLayout {
                Layout.fillWidth: true
                Ui.Button {
                    objectName: "newProjectCancel"
                    text: "Annuler"
                    onClicked: newProject.close()
                }
                Item { Layout.fillWidth: true }
                Ui.Button {
                    objectName: "newProjectSkipSave"
                    text: "Créer sans sauvegarder"
                    visible: session.dirty && !newProject.afterSave
                    enabled: newProject.ready
                    onClicked: newProject.submit(true)
                    Accessible.description: "Conserver la dernière sauvegarde du projet actuel et son journal de récupération."
                }
                Ui.Button {
                    objectName: "newProjectCreate"
                    text: session.dirty || newProject.afterSave ? "Sauvegarder et créer" : "Créer"
                    accent: true
                    enabled: newProject.ready
                    onClicked: newProject.submit(false)
                }
            }
        }
    }
    FolderDialog {
        id: newParentDialog
        title: "Choisir le dossier parent du nouveau projet"
        onAccepted: projectParent.text = decodeURIComponent(String(selectedFolder).replace("file://", ""))
    }
    FolderDialog {
        id: openDialog
        title: "Ouvrir un dossier projet"
        onAccepted: projectShelf.request(decodeURIComponent(String(selectedFolder).replace("file://", "")))
    }
    Dialog {
        id: closeDialog
        title: "Modifications non sauvegardées"
        modal: true
        anchors.centerIn: parent
        width: 600
        contentItem: ColumnLayout {
            Label {
                textFormat: Text.PlainText
                text: "Sauvegarder la révision avant de fermer ?"
            }
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: session.durability_status
                wrapMode: Text.Wrap
            }
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: session.busy ? "Une opération est en cours. La fermeture attendra les imports et écritures admis ; le rendu sera annulé proprement." : "Sans sauvegarde, les modifications déjà récupérables seront retrouvées à la prochaine ouverture."
                wrapMode: Text.Wrap
            }
            RowLayout {
                Ui.Button {
                    text: "Sauvegarder et fermer"
                    enabled: !session.busy
                    onClicked: {
                        window.closeAfterSave = true;
                        window.execute("project.save", "", 0, 0);
                        if (!session.dirty && !session.busy) {
                            window.closeAccepted = true;
                            window.close();
                        }
                    }
                }
                Ui.Button {
                    objectName: "finishCloseButton"
                    text: "Fermer sans sauvegarder"
                    onClicked: {
                        window.closeAfterSave = false;
                        window.closeAfterJobs = true;
                        closeDialog.close();
                        window.execute("project.close", "", 0, 0);
                        if (!session.busy) {
                            window.closeAccepted = true;
                            window.close();
                        }
                    }
                }
                Ui.Button {
                    text: "Revenir au projet"
                    onClicked: {
                        window.closeAfterSave = false;
                        closeDialog.close();
                    }
                }
            }
        }
    }
    Connections {
        id: selectionConnections
        target: session
        function onWaveViewsReady(payload) {
            const batch = JSON.parse(payload);
            if (batch.view === "arrangement")
                arrangementView.waves.accept(batch);
            else if (batch.view === "editor")
                audioEditor.waves.accept(batch);
            else if (batch.view === "browser")
                projectBrowser.waves.accept(batch);
        }
        function onPresentationCommitted(projectChanged) {
            window.publishPresentation(projectChanged);
        }
        function onDirtyChanged() {
            if (window.closeAfterSave && !session.dirty && !session.busy) {
                window.closeAccepted = true;
                window.close();
            }
        }
        function onBusyChanged() {
            if (newProject.afterSave && !session.busy)
                Qt.callLater(newProject.finishSave);
            if ((window.closeAfterJobs || (window.closeAfterSave && !session.dirty)) && !session.busy) {
                window.closeAccepted = true;
                window.close();
            }
        }
    }
    readonly property bool workspaceKeys: !editingText && !closeDialog.visible && !engineDialog.visible && !aboutDialog.visible && !licenseDialog.visible
        && !midiImportOptions.visible && !midiExportOptions.visible && !midiReportDialog.visible
        && !sampleDialog.visible && !midiInput.visible && !midiOutput.visible
        && !syncDialog.visible && !markerDialog.visible && !importBudget.visible && !newProject.visible
        && !crossfadeDialog.visible && !clipRename.visible && !commandPalette.visible && !navigationHelp.visible
        && !importDialog.visible && !exportDialog.visible && !openDialog.visible && !launcherView.dialogOpen
        && !projectShelf.visible && !effectLibrary.visible
        && !mastering.visible && !productionDialog.opened && !clockDialog.opened && !liveMidiDialog.opened && !captureDialog.opened
        && !takeEditor.opened && !sharedChannel.visible && !trackManager.modalDialogOpen && !routingManager.opened
    readonly property bool shortcutsAvailable: workspaceKeys && !automationDialog.visible
    function shortcutEnabled(command) {
        let id = command.id;
        if (!command.shortcut)
            return false;
        if (id === "midi.panic")
            return true;
        if (!shortcutsAvailable || id === "transport.space" || clipMenuOpen || fieldMenuVisible || (command.shortcut === "Home" && (clipNavigationFocus || controlOwnsHome)))
            return false;
        if (id === "clip.splitCursor" && audioEditor.navigationFocus)
            return !multipleClips && canSplitCursor && !audioEditor.rangeGesture;
        if (id === "clip.duplicate" && multipleClips)
            return arrangementView.navigationFocus && !arrangementView.gestureActive;
        if (["arrange.markers", "arrange.copy", "arrange.cut", "arrange.paste", "arrange.selectAll", "arrange.earlier", "arrange.later", "arrange.blade", "arrange.follow", "arrange.snap", "clip.splitCursor"].includes(id))
            return arrangementView.navigationFocus && !arrangementView.gestureActive;
        if (id.indexOf("view.") === 0 && id !== "view.navigationHelp")
            return navigationTarget() !== null;
        return !["clip.rename", "clip.remove"].includes(id) || clipShortcutTarget() !== "";
    }
    Repeater {
        model: window.project.commands || []
        delegate: Item {
            id: commandItem
            required property var modelData
            visible: false
            Shortcut {
                sequence: commandItem.modelData.shortcut
                autoRepeat: commandItem.modelData.id.indexOf("view.") === 0 && commandItem.modelData.id !== "view.navigationHelp"
                enabled: window.shortcutEnabled(commandItem.modelData)
                onActivated: {
                    if (commandItem.modelData.id === "clip.remove" && window.multipleClips && arrangementView.keyboardClip !== "") {
                        window.trigger("clip.remove");
                    } else if (["clip.rename", "clip.remove"].indexOf(commandItem.modelData.id) >= 0) {
                        let id = window.clipShortcutTarget();
                        if (id)
                            window.handleClipAction(commandItem.modelData.id, {
                                session: String(window.project.session),
                                revision: String(window.project.revision),
                                clip: id
                            });
                    } else
                        window.trigger(commandItem.modelData.id);
                }
            }
        }
    }
    Timer {
        interval: 33
        running: true
        repeat: true
        onTriggered: session.poll()
    }
    Shortcut {
        sequence: "Ctrl+F"
        enabled: window.shortcutsAvailable
        autoRepeat: false
        onActivated: window.findInBrowser()
    }
    Shortcut {
        sequence: "Ctrl+P"
        enabled: window.shortcutsAvailable
        onActivated: commandPalette.open()
    }
    Features.CommandPalette {
        id: commandPalette
        anchors.centerIn: parent
        commands: window.project.commands || []
        tokens: window.designTokens
        controller: window
        onExecute: id => window.trigger(id)
    }
    Features.NavigationHelp {
        id: navigationHelp
        tokens: window.designTokens
    }
    Dialog {
        id: engineDialog
        objectName: "engineDiagnostic"
        title: "Trajet du son et état du moteur"
        modal: true
        anchors.centerIn: parent
        width: Math.min(760, window.width - 40)
        height: Math.min(520, window.height - 60)
        standardButtons: Dialog.Close
        contentItem: Ui.ScrollView {
            TextArea {
                textFormat: TextEdit.PlainText
                readOnly: true
                selectByMouse: true
                wrapMode: Text.Wrap
                text: session.engine_status + "\n\n" + session.inspector + "\n\n" + session.durability_status + "\n" + session.status
                Accessible.name: "Diagnostic réel du moteur et du trajet du son"
            }
        }
    }
    Dialog {
        id: licenseDialog
        objectName: "licenseDialog"
        title: "Licence de GenJey Studio · GNU GPL version 3"
        modal: true
        focus: true
        anchors.centerIn: parent
        width: Math.min(780, window.width - 40)
        height: Math.min(580, window.height - 60)
        standardButtons: Dialog.Close
        onOpened: {
            standardButton(Dialog.Close).text = "Fermer";
            licenseBody.cursorPosition = 0;
            licenseBody.forceActiveFocus(Qt.TabFocusReason);
        }
        contentItem: Ui.ScrollView {
            TextArea {
                id: licenseBody
                objectName: "licenseBody"
                readOnly: true
                selectByMouse: true
                textFormat: TextEdit.PlainText
                wrapMode: Text.Wrap
                text: licenseDialog.visible ? session.license_text() : ""
                Accessible.name: "Texte intégral de la licence GNU GPL version 3 en anglais"
            }
        }
    }
    Dialog {
        id: aboutDialog
        objectName: "aboutDialog"
        title: "À propos de " + Qt.application.name
        modal: true
        focus: true
        anchors.centerIn: parent
        width: Math.min(440, window.width - 40)
        padding: 22
        standardButtons: Dialog.Close
        onOpened: standardButton(Dialog.Close).text = "Fermer"
        contentItem: ColumnLayout {
            spacing: 12
            Ui.GenJeyLogo {
                objectName: "aboutLogo"
                symbolSize: 60
                Layout.alignment: Qt.AlignHCenter
            }
            Label {
                objectName: "aboutVersion"
                Layout.alignment: Qt.AlignHCenter
                text: "Version " + Qt.application.version + "  ·  Ubuntu"
                color: tokens.accent
            }
            Label {
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                text: "Station de travail audio et MIDI"
                font.pixelSize: 16
                font.bold: true
            }
            Label {
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                text: "Montage multipiste, enregistrement et mixage.\nVos projets et vos médias restent sur cet ordinateur."
                wrapMode: Text.Wrap
                color: tokens.muted
            }
            Label {
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignHCenter
                text: "© 2026 Studio contributors\nLogiciel libre, modifiable et redistribuable selon la GNU GPL version 3 uniquement. Fourni sans garantie."
                color: tokens.muted
                wrapMode: Text.Wrap
            }
            Ui.Button {
                objectName: "licenseButton"
                Layout.alignment: Qt.AlignHCenter
                text: "Lire la licence GPL v3"
                onClicked: licenseDialog.open()
            }
        }
    }
    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        Rectangle {
            objectName: "studioTitleBar"
            Layout.fillWidth: true
            Layout.preferredHeight: 40
            color: tokens.background
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 12
                anchors.rightMargin: 6
                spacing: 6
                Ui.Button {
                    objectName: "aboutButton"
                    flat: true
                    padding: 2
                    horizontalPadding: 2
                    implicitHeight: 34
                    implicitWidth: contentItem.implicitWidth + 4
                    Layout.rightMargin: 6
                    contentItem: Ui.GenJeyLogo {
                        objectName: "windowLogo"
                        symbolSize: window.width < 1200 ? 23 : 26
                        Accessible.ignored: true
                    }
                    Accessible.name: aboutDialog.title
                    ToolTip.visible: hovered && !aboutDialog.visible
                    ToolTip.delay: 450
                    ToolTip.text: aboutDialog.title
                    onClicked: aboutDialog.open()
                }
                MenuBar {
                    id: menus
                    visible: window.width >= 970
                    Layout.preferredWidth: Math.ceil(contentWidth)
                    padding: 0
                    spacing: 0
                    background: Item {}
                    delegate: MenuBarItem {
                        id: menuControl
                        implicitHeight: 30
                        implicitWidth: contentItem.implicitWidth + (window.width < 1250 ? 13 : 20)
                        hoverEnabled: true
                        contentItem: Text {
                            text: menuControl.text
                            font: menuControl.font
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                            color: menuControl.highlighted || menuControl.hovered ? tokens.text : tokens.muted
                        }
                        background: Rectangle {
                            color: menuControl.highlighted || menuControl.hovered ? tokens.surface : "transparent"
                            radius: tokens.radius
                            border.color: menuControl.visualFocus ? tokens.accent : "transparent"
                        }
                    }
                    Ui.StudioMenu {
                        title: "Fichier"
                        Ui.MenuAction {
                            glyph: "plus"
                            text: "Nouveau projet…"
                            keyHint: "Ctrl+N"
                            onTriggered: window.trigger("project.new")
                        }
                        Ui.MenuAction {
                            glyph: "folder"
                            text: "Projets favoris…"
                            keyHint: "Ctrl+Maj+O"
                            onTriggered: window.trigger("project.bookmarks")
                        }
                        Ui.MenuAction {
                            glyph: "open"
                            text: "Ouvrir un projet…"
                            keyHint: "Ctrl+O"
                            onTriggered: window.trigger("project.open")
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "wave"
                            text: "Importer de l’audio…"
                            keyHint: "Ctrl+I"
                            onTriggered: window.trigger("project.import")
                        }
                        Ui.MenuAction {
                            glyph: "piano"
                            text: "Importer des notes MIDI…"
                            onTriggered: window.trigger("project.importMidi")
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "save"
                            text: "Sauvegarder"
                            keyHint: "Ctrl+S"
                            onTriggered: window.trigger("project.save")
                        }
                        Ui.MenuAction {
                            glyph: "wave"
                            text: "Mastering automatique…"
                            keyHint: "F7"
                            onTriggered: window.trigger("project.mastering")
                        }
                        Ui.MenuAction {
                            glyph: "export"
                            text: "Exporter en WAV…"
                            keyHint: "Ctrl+E"
                            enabled: !session.export_active
                            onTriggered: window.trigger("project.exportConfigured")
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "close"
                            text: "Fermer le projet"
                            onTriggered: window.trigger("project.close")
                        }
                    }
                    Ui.StudioMenu {
                        title: "Édition"
                        implicitWidth: 322
                        Ui.MenuAction {
                            glyph: "undo"
                            text: "Annuler"
                            keyHint: "Ctrl+Z"
                            enabled: window.project.canUndo || false
                            onTriggered: window.trigger("edit.undo")
                        }
                        Ui.MenuAction {
                            glyph: "redo"
                            text: "Rétablir"
                            keyHint: "Ctrl+Maj+Z"
                            enabled: window.project.canRedo || false
                            onTriggered: window.trigger("edit.redo")
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "cut"
                            text: "Couper dans le presse-papiers"
                            keyHint: "Ctrl+X"
                            enabled: window.available("arrange.cut")
                            onTriggered: window.trigger("arrange.cut")
                        }
                        Ui.MenuAction {
                            glyph: "copy"
                            text: "Copier les clips"
                            keyHint: "Ctrl+C"
                            enabled: window.available("arrange.copy")
                            onTriggered: window.trigger("arrange.copy")
                        }
                        Ui.MenuAction {
                            glyph: "paste"
                            text: "Coller au curseur"
                            keyHint: "Ctrl+V"
                            enabled: window.available("arrange.paste")
                            onTriggered: window.trigger("arrange.paste")
                        }
                        Ui.MenuAction {
                            glyph: "follow"
                            text: "Placer au curseur"
                            enabled: window.available("arrange.align")
                            onTriggered: window.trigger("arrange.align")
                        }
                        Ui.MenuAction {
                            glyph: "expand"
                            text: "Tout sélectionner"
                            keyHint: "Ctrl+A"
                            enabled: window.available("arrange.selectAll")
                            onTriggered: window.trigger("arrange.selectAll")
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "scissors"
                            text: "Ciseaux"
                            keyHint: "B"
                            checkable: true
                            checked: window.bladeMode
                            onTriggered: window.trigger("arrange.blade")
                        }
                        Ui.MenuAction {
                            glyph: "split"
                            text: "Couper au curseur"
                            keyHint: "S"
                            enabled: window.available("clip.splitCursor")
                            onTriggered: window.trigger("clip.splitCursor")
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "follow"
                            text: "Repères…"
                            keyHint: "M"
                            enabled: window.available("arrange.markers")
                            onTriggered: window.trigger("arrange.markers")
                        }
                        Ui.MenuAction {
                            glyph: "link"
                            text: "Synchroniser deux morceaux…"
                            enabled: window.available("arrange.sync")
                            onTriggered: window.trigger("arrange.sync")
                        }
                        Ui.MenuAction {
                            glyph: "wave"
                            text: "Enchaîner deux clips…"
                            enabled: window.available("clip.crossfade")
                            onTriggered: window.trigger("clip.crossfade")
                        }
                        Ui.MenuAction {
                            glyph: "loop"
                            text: "Boucler la sélection"
                            keyHint: "Ctrl+L"
                            enabled: window.available("transport.loopSelection")
                            onTriggered: window.trigger("transport.loopSelection")
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "rename"
                            text: "Renommer le clip…"
                            enabled: window.available("clip.rename")
                            onTriggered: window.trigger("clip.rename")
                        }
                        Ui.MenuAction {
                            glyph: "duplicate"
                            keyHint: "Ctrl+D"
                            text: window.multipleClips ? "Dupliquer les " + window.arrangementSelection.length + " clips" : "Dupliquer le clip"
                            enabled: window.available("clip.duplicate")
                            onTriggered: window.trigger("clip.duplicate")
                        }
                        Ui.MenuAction {
                            glyph: "isolate"
                            text: "Isoler avec ses effets"
                            enabled: window.available("clip.isolate")
                            onTriggered: window.trigger("clip.isolate")
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "trash"
                            danger: true
                            keyHint: "Suppr"
                            text: window.multipleClips ? "Supprimer les " + window.arrangementSelection.length + " clips" : "Supprimer le clip"
                            enabled: window.available("clip.remove")
                            onTriggered: window.trigger("clip.remove")
                        }
                    }
                    Ui.StudioMenu {
                        title: "Projet"
                        Ui.MenuAction {
                            text: "Préserver la durée audio"
                            detail: "Lors des changements de tempo"
                            checkable: true
                            checked: window.keepAudioClock
                            onTriggered: window.keepAudioClock = !window.keepAudioClock
                        }
                        Ui.MenuAction {
                            glyph: "wave"
                            text: "Ajouter une piste audio"
                            onTriggered: window.trigger("track.create_audio")
                        }
                        Ui.MenuAction {
                            glyph: "piano"
                            text: "Ajouter un synthétiseur"
                            onTriggered: window.trigger("instrument.create")
                        }
                        Ui.MenuAction {
                            glyph: "wave"
                            text: "Créer un sampler…"
                            onTriggered: window.trigger("instrument.sampler")
                        }
                        Ui.MenuAction {
                            glyph: "editor"
                            text: "Créer un drum rack…"
                            onTriggered: window.trigger("instrument.drumrack")
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "mixer"
                            text: "Table de mixage…"
                            keyHint: "F8"
                            onTriggered: window.trigger("track.manager")
                        }
                        Ui.MenuAction {
                            glyph: "wave"
                            text: "Moniteur du master…"
                            keyHint: "F9"
                            onTriggered: window.trigger("project.monitor")
                        }
                        Ui.MenuAction {
                            glyph: "fx"
                            text: "Éditeur d’effets…"
                            keyHint: "F5"
                            enabled: window.available("effect.editor")
                            onTriggered: window.trigger("effect.editor")
                        }
                        Ui.MenuAction {
                            glyph: "plus"
                            text: "Chaînes d’effets…"
                            keyHint: "F6"
                            enabled: window.available("effect.appendChain")
                            onTriggered: window.trigger("effect.appendChain")
                        }
                        Ui.MenuAction {
                            glyph: "freeze"
                            objectName: "freezeTrackAction"
                            text: window.selectedTrackData && window.selectedTrackData.frozen ? "Réactiver la piste gelée" : "Geler la piste après effets"
                            enabled: !!window.selectedTrackData && ["Instrument", "Audio"].includes(window.selectedTrackData.kind) && !session.playing && !session.export_active
                            onTriggered: window.toggleFreeze()
                        }
                        Ui.MenuAction {
                            glyph: "send"
                            text: "Routage…"
                            onTriggered: window.trigger("routing.manager")
                        }
                        Ui.MenuAction {
                            glyph: "metronome"
                            text: "Métrique et métronome…"
                            onTriggered: window.trigger("transport.meter")
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "trash"
                            danger: true
                            objectName: "removeSelectedTrack"
                            text: "Supprimer la piste"
                            enabled: window.available("track.remove")
                            onTriggered: window.trigger("track.remove")
                            Accessible.description: "Retirer la piste sélectionnée et ses clips. Ctrl+Z pour annuler."
                        }
                    }
                    Ui.StudioMenu {
                        title: "Affichage"
                        Ui.WaveDisplayMenu {
                            objectName: "waveDisplayMenu"
                            waveStyle: window.waveAppearance
                        }
                        Ui.MenuAction {
                            text: "Navigateur"
                            checkable: true
                            checked: window.showBrowser
                            onTriggered: window.toggleBrowser()
                        }
                        Ui.MenuAction {
                            text: "Rechercher un média"
                            keyHint: "Ctrl+F"
                            onTriggered: window.findInBrowser()
                        }
                        Ui.MenuAction {
                            text: "Inspecteur"
                            checkable: true
                            checked: window.showInspector
                            onTriggered: window.toggleInspector()
                        }
                        Ui.MenuAction {
                            text: "Éditeur"
                            checkable: true
                            checked: window.detailShown
                            onTriggered: window.toggleEditor()
                        }
                        Ui.MenuAction {
                            glyph: "mixer"
                            text: "Console compacte"
                            keyHint: "F3"
                            checkable: true
                            checked: window.consoleVisible && !window.focusArrangement
                            onTriggered: window.trigger("arrange.mixer")
                        }
                        Ui.MenuAction {
                            glyph: "expand"
                            text: "Agrandir le montage"
                            keyHint: "F4"
                            checkable: true
                            checked: window.focusArrangement
                            onTriggered: window.trigger("arrange.focus")
                        }
                        Ui.MenuAction {
                            text: "Éditeur sous la console"
                            detail: "Quand la hauteur le permet"
                            checkable: true
                            checked: window.stackPanels
                            onTriggered: window.stackPanels = !window.stackPanels
                        }
                        Ui.MenuAction {
                            text: "Densité compacte"
                            checkable: true
                            checked: window.compact
                            onTriggered: window.compact = !window.compact
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "undo"
                            text: "Restaurer la disposition"
                            onTriggered: window.restoreWorkspace()
                        }
                    }
                    Ui.StudioMenu {
                        title: "Navigation"
                        Ui.MenuAction {
                            text: "Zoomer le temps"
                            keyHint: "Page ↑"
                            onTriggered: window.trigger("view.zoomIn")
                        }
                        Ui.MenuAction {
                            text: "Dézoomer le temps"
                            keyHint: "Page ↓"
                            onTriggered: window.trigger("view.zoomOut")
                        }
                        Ui.MenuAction {
                            glyph: "expand"
                            text: "Tout le contenu"
                            keyHint: "Ctrl+Début"
                            onTriggered: window.trigger("view.fitContent")
                        }
                        Ui.MenuAction {
                            glyph: "expand"
                            text: "Voir la sélection"
                            keyHint: "Maj+5"
                            onTriggered: window.trigger("view.fitSelection")
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "keyboard"
                            text: "Gestes et raccourcis…"
                            keyHint: "F1"
                            onTriggered: window.trigger("view.navigationHelp")
                        }
                    }
                    Ui.StudioMenu {
                        title: "Outils"
                        Ui.MenuAction {
                            glyph: "menu"
                            text: "Palette de commandes"
                            keyHint: "Ctrl+P"
                            onTriggered: commandPalette.open()
                        }
                        Ui.MenuAction {
                            glyph: "settings"
                            text: "Trajet du son et diagnostic…"
                            onTriggered: engineDialog.open()
                        }
                        Ui.MenuAction {
                            glyph: "record"
                            text: "Entrée audio et enregistrement…"
                            onTriggered: window.trigger("capture.panel")
                        }
                        Ui.MenuAction {
                            glyph: "piano"
                            text: "MIDI live…"
                            onTriggered: window.trigger("midi.live")
                        }
                    }
                    Ui.StudioMenu {
                        title: "Aide"
                        Ui.MenuAction {
                            glyph: "info"
                            text: aboutDialog.title
                            onTriggered: aboutDialog.open()
                        }
                    }
                }
                Ui.IconButton {
                    visible: !menus.visible && window.width >= 460
                    iconName: "menu"
                    implicitHeight: 30
                    onClicked: commandPalette.open()
                    Accessible.name: "Commandes · Ctrl+P"
                }
                Item {
                    objectName: "windowTitleBar"
                    Layout.fillWidth: true
                    Layout.minimumWidth: window.width < 600 ? 48 : 100
                    Layout.fillHeight: true
                    Accessible.role: Accessible.TitleBar
                    Accessible.name: "Déplacer la fenêtre " + window.title + ". Double-clic pour agrandir ou restaurer."
                    Label {
                        id: caption
                        anchors.fill: parent
                        anchors.margins: 6
                        verticalAlignment: Text.AlignVCenter
                        horizontalAlignment: Text.AlignHCenter
                        elide: Text.ElideMiddle
                        text: window.projectCaption
                        textFormat: Text.PlainText
                        color: tokens.text
                        font.weight: Font.DemiBold
                        ToolTip.visible: titleHover.hovered && truncated
                        ToolTip.text: text
                    }
                    Item {
                        objectName: "windowMoveArea"
                        anchors.fill: parent
                        HoverHandler { id: titleHover }
                        TapHandler {
                            acceptedButtons: Qt.LeftButton
                            onDoubleTapped: window.toggleMaximized()
                        }
                        DragHandler {
                            target: null
                            acceptedButtons: Qt.LeftButton
                            onActiveChanged: if (active) window.startSystemMove()
                        }
                    }
                }
                Ui.IconButton {
                    objectName: "saveButton"
                    visible: window.width >= 620
                    iconName: "save"
                    iconColor: session.dirty ? tokens.amber : tokens.text
                    quiet: true
                    implicitHeight: 30
                    implicitWidth: 32
                    onClicked: window.trigger("project.save")
                    Accessible.name: "Sauvegarder le projet"
                    ToolTip.visible: hovered
                    ToolTip.delay: 450
                    ToolTip.text: "Sauvegarder · Ctrl+S"
                }
                Ui.Button {
                    id: importControl
                    objectName: "importMenuButton"
                    visible: window.width >= 780
                    text: session.importing ? "Annuler l’import" : "Importer"
                    implicitHeight: 30
                    implicitWidth: contentItem.implicitWidth + 20
                    contentItem: Row {
                        spacing: 6
                        Label {
                            text: importControl.text
                            anchors.verticalCenter: parent.verticalCenter
                            color: tokens.text
                        }
                        Ui.Icon {
                            visible: !session.importing
                            width: 14
                            height: 14
                            anchors.verticalCenter: parent.verticalCenter
                            name: "chevronDown"
                            color: tokens.muted
                        }
                    }
                    onClicked: session.importing ? window.execute("project.cancelImport") : importMenu.popup(importControl, importControl.width - importMenu.width, importControl.height + 4)
                    Accessible.name: session.importing ? text : "Importer WAV / MP3 / FLAC ou notes MIDI"
                    ToolTip.visible: hovered && !importMenu.visible
                    ToolTip.delay: 450
                    ToolTip.text: session.importing ? text : "Importer de l’audio · Ctrl+I, ou un fichier MIDI"
                }
                Rectangle {
                    Layout.leftMargin: 6
                    implicitWidth: 1
                    implicitHeight: 20
                    color: tokens.grid
                }
                Row {
                    Ui.IconButton {
                        objectName: "minimizeWindowButton"
                        iconName: "windowMinimize"
                        implicitWidth: 38
                        implicitHeight: 30
                        quiet: true
                        onClicked: window.showMinimized()
                        Accessible.name: "Réduire la fenêtre"
                        ToolTip.visible: hovered
                        ToolTip.delay: 600
                        ToolTip.text: Accessible.name
                    }
                    Ui.IconButton {
                        objectName: "maximizeWindowButton"
                        iconName: window.visibility === Window.Maximized ? "windowRestore" : "windowMaximize"
                        implicitWidth: 38
                        implicitHeight: 30
                        quiet: true
                        onClicked: window.toggleMaximized()
                        Accessible.name: window.visibility === Window.Maximized ? "Restaurer la fenêtre" : "Agrandir la fenêtre"
                        ToolTip.visible: hovered
                        ToolTip.delay: 600
                        ToolTip.text: Accessible.name
                    }
                    Ui.IconButton {
                        id: closeWindow
                        objectName: "closeWindowButton"
                        iconName: "windowClose"
                        iconColor: hovered ? tokens.background : tokens.text
                        implicitWidth: 38
                        implicitHeight: 30
                        background: Rectangle {
                            radius: tokens.radius
                            color: closeWindow.hovered ? tokens.danger : "transparent"
                            border.color: closeWindow.visualFocus ? tokens.accent : "transparent"
                        }
                        onClicked: window.close()
                        Accessible.name: "Fermer GenJey Studio"
                        ToolTip.visible: hovered
                        ToolTip.delay: 600
                        ToolTip.text: Accessible.name
                    }
                }
            }
        }
        Ui.TransportBar {
            id: transportBar
            mono: masterMonitor.mono
            observing: masterMonitor.visible
            mixGestures: mixController
            meters: window.levels
            Layout.fillWidth: true
            Layout.preferredHeight: 64
            tokens: window.designTokens
            project: window.project
            sessionState: session
            capture: window.captureState
            midi: window.liveMidiState
            selectedTrack: window.selectedTrackData
            editorShown: window.detailShown
            mixerShown: trackManager.visible
            browserShown: window.showBrowser
            onBrowserRequested: window.toggleBrowser()
            onDiagnosticRequested: engineDialog.open()
            onEditorRequested: window.toggleEditor()
            onMixerRequested: window.trigger("track.manager")
            onCommand: function (id, target, first, second) {
                window.execute(id, id === "transport.tempo" && window.keepAudioClock ? "seconds" : target, first, second);
            }
            onExportMenuRequested: anchor => exportMenu.popup(anchor, anchor.width - exportMenu.width, anchor.height + 4)
            onAction: id => window.trigger(id)
        }
        RowLayout {
            Layout.fillWidth: true
            objectName: "captureTransportStatusRow"
            Layout.preferredHeight: 30
            visible: session.export_active || window.captureState.active || window.captureState.publishing || (window.liveMidiState.recording || {}).active === true
            Layout.leftMargin: 8
            Layout.rightMargin: 8
            spacing: 8
            Label {
                objectName: "captureTransportStatus"
                visible: window.captureState.active === true || window.captureState.publishing === true
                textFormat: Text.PlainText
                text: captureDialog.recordingStatus + " · " + captureDialog.capturedDuration
                Accessible.name: text
            }
            Label {
                objectName: "captureTransportDestination"
                visible: window.captureState.active === true || window.captureState.publishing === true
                Layout.fillWidth: true
                Layout.minimumWidth: 80
                textFormat: Text.PlainText
                elide: Text.ElideRight
                text: captureDialog.recordingDestination
                Accessible.name: text
            }
            Label {
                objectName: "captureTransportSynchronization"
                textFormat: Text.PlainText
                visible: (window.captureState.active === true || window.captureState.publishing === true) && captureDialog.synchronizing
                text: "Synchronisation…"
                color: tokens.amber
                Accessible.name: "Synchronisation de la prise en attente"
            }
            Ui.Button {
                objectName: "captureTransportStop"
                visible: window.captureState.active === true
                enabled: window.captureState.ending !== true
                text: "Terminer la prise"
                onClicked: window.execute("capture.stop", "", 0, 0)
                Accessible.name: "Terminer la prise et conserver les frames valides"
            }
            Ui.Button {
                objectName: "midiRecordingTransportStop"
                visible: (window.liveMidiState.recording || {}).active === true
                text: "Terminer la prise MIDI"
                onClicked: window.execute("midi.record_stop", "", 0, 0)
            }
            ProgressBar {
                visible: session.export_active
                value: session.export_progress
                Layout.fillWidth: true
                Accessible.name: "Progression réelle du rendu"
            }
            Ui.Button {
                objectName: "cancelExportButton"
                visible: session.export_active
                text: session.master_stage === 1 ? "Annuler l’analyse" : "Annuler export"
                onClicked: window.trigger("project.cancelExport")
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.margins: 6
            spacing: 0
            Features.ProjectBrowser {
                id: projectBrowser
                onCommand: (id, target, first, second) => window.execute(id, target, first, second)
                onTrackCommand: (id, payload) => window.sendTrack(id, payload)
                onQuickEffectsRequested: (anchor, trackId) => window.showQuickEffects(anchor, trackId)
                onSharedChannelRequested: scope => window.linkTracks(scope)
                waveStyle: window.waveAppearance
                waveSession: window.studioSession
                onClipAction: function (id, payload) {
                    window.handleClipAction(id, payload);
                }
                requestAudioImport: window.requestAudioFiles
                visible: window.showBrowser
                Layout.preferredWidth: window.browserWidth
                Layout.fillHeight: true
                tokens: window.designTokens
                project: window.project
                detail: window.clipData()
                selectedClip: window.selectedClip
                selectedTrack: window.clipTrackData
                compact: window.compact
                onAction: function (id) {
                    window.trigger(id);
                }
                onSelectClip: function (id) {
                    window.selectClip(id);
                }
                onTrackSelected: function (id) {
                    window.sendTrack("track.select", {
                        track: id
                    });
                }
            }
            Ui.PanelHandle {
                objectName: "browserHandle"
                tokens: window.designTokens
                visible: window.showBrowser
                label: "Largeur du navigateur"
                extent: window.browserWidth
                Layout.fillHeight: true
                onResizeTo: pixels => window.browserSize = Math.max(200, Math.min(340, window.sideBudget - window.inspectorWidth, pixels))
                onRestore: window.browserSize = 0
            }
            ColumnLayout {
                id: centerStack
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 0
                Rectangle {
                    objectName: "sequencerPanel"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    color: tokens.background
                    border.color: tokens.border
                    radius: 4
                    clip: true
                    ColumnLayout {
                        anchors.fill: parent
                        spacing: 0
                        Rectangle {
                            id: sequencerBar
                            Layout.fillWidth: true
                            Layout.preferredHeight: 38
                            color: tokens.panel
                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: 4
                                anchors.rightMargin: 4
                                spacing: 3
                                TabBar {
                                    implicitWidth: 210
                                    Layout.preferredWidth: sequencerBar.width < 670 ? 186 : 210
                                    currentIndex: window.launcherVisible ? 1 : 0
                                    Ui.TabButton {
                                        objectName: "arrangementTab"
                                        text: "Arrangement"
                                        onClicked: window.launcherVisible = false
                                        Accessible.name: "Afficher l’arrangement sans changer le transport"
                                    }
                                    Ui.TabButton {
                                        objectName: "launcherTab"
                                        text: "Lanceur"
                                        onClicked: window.launcherVisible = true
                                        Accessible.name: "Afficher le lanceur sans changer le transport"
                                    }
                                }
                                Ui.Button {
                                    objectName: "consoleButton"
                                    text: sequencerBar.width < 740 ? "Mix · F3" : "Console · F3"
                                    implicitWidth: sequencerBar.width < 740 ? 76 : 102
                                    highlighted: window.consoleVisible && !window.focusArrangement
                                    onClicked: window.trigger("arrange.mixer")
                                    Accessible.name: "Afficher ou masquer la console compacte sous le montage · F3"
                                    ToolTip.visible: hovered
                                    ToolTip.text: Accessible.name
                                }
                                Ui.Button {
                                    objectName: "trackManagerButton"
                                    text: "Mixeur · F8"
                                    highlighted: trackManager.visible
                                    quiet: true
                                    onClicked: window.trigger("track.manager")
                                    Accessible.name: trackManager.visible ? "Ramener la fenêtre Pistes et effets au premier plan · F8" : "Ouvrir Pistes et effets dans une fenêtre indépendante · F8"
                                    ToolTip.visible: hovered
                                    ToolTip.text: Accessible.name
                                }
                                Ui.Button {
                                    objectName: "automationEditorButton"
                                    text: "Automation"
                                    implicitWidth: 98
                                    quiet: true
                                    enabled: window.available("automation.editor")
                                    onClicked: window.trigger("automation.editor")
                                }
                                Ui.Button {
                                    objectName: "freezeTrackButton"
                                    visible: sequencerBar.width >= 805 && !!window.selectedTrackData && ["Instrument", "Audio"].includes(window.selectedTrackData.kind)
                                    text: window.selectedTrackData && window.selectedTrackData.frozen ? "Réactiver" : "Geler"
                                    quiet: true
                                    enabled: !session.playing && !session.export_active
                                    onClicked: window.toggleFreeze()
                                    ToolTip.visible: hovered
                                    ToolTip.text: "Rendu stéréo de la piste après effets. Le fader et le panoramique restent actifs."
                                }
                                Item {
                                    Layout.fillWidth: true
                                }
                                Label {
                                    visible: sequencerBar.width >= 860
                                    text: "Zoom"
                                    color: tokens.muted
                                }
                                Ui.IconButton {
                                    visible: !window.launcherVisible
                                    iconName: "minus"
                                    implicitHeight: 28
                                    implicitWidth: 28
                                    horizontalPadding: 5
                                    padding: 5
                                    onClicked: arrangementView.zoomBy(0.8)
                                    Accessible.name: "Dézoomer l’arrangement"
                                }
                                Ui.IconButton {
                                    objectName: "fitArrangementButton"
                                    visible: !window.launcherVisible
                                    iconName: "expand"
                                    implicitHeight: 28
                                    implicitWidth: 28
                                    horizontalPadding: 5
                                    padding: 5
                                    onClicked: arrangementView.fitContent()
                                    ToolTip.visible: hovered
                                    ToolTip.delay: 500
                                    ToolTip.text: "Cadrer le projet · Ctrl+Début"
                                    Accessible.name: "Ajuster l’arrangement au contenu"
                                }
                                Ui.IconButton {
                                    objectName: "zoomInButton"
                                    visible: !window.launcherVisible
                                    iconName: "plus"
                                    implicitHeight: 28
                                    implicitWidth: 28
                                    horizontalPadding: 5
                                    padding: 5
                                    onClicked: arrangementView.zoomBy(1.25)
                                    Accessible.name: "Zoomer l’arrangement"
                                }
                            }
                        }
                        Ui.EditingBar {
                            id: editingBar
                            visible: !window.launcherVisible
                            Layout.fillWidth: true
                            tokens: window.designTokens
                            bladeMode: window.bladeMode
                            following: window.followPlayback
                            expanded: window.focusArrangement
                            audioSelected: window.arrangementAudio
                            syncProblem: window.syncProblem
                            canSplit: window.canSplitCursor
                            canUndo: window.project.canUndo || false
                            canRedo: window.project.canRedo || false
                            looping: session.looping
                            beatsPerBar: arrangementView.beatsPerBar
                            hint: window.multipleClips ? window.arrangementSelection.length + " clips  ·  Ctrl+D pour dupliquer" : window.bladeMode ? "Cliquez pour couper  ·  Échap pour quitter" : window.arrangementAudio ? "Bords pour rogner  ·  Coins pour les fondus" : window.selectedClip ? "Ctrl + glisser pour copier" : "Glissez un fichier audio sur la grille"
                            onAction: function (id) {
                                window.trigger(id);
                            }
                        }
                        Features.ArrangementView {
                            id: arrangementView
                            clipboardAvailable: window.clipboardAvailable
                            onSharedChannelRequested: scope => window.linkTracks(scope)
                            onImportAtRequested: (track, generation, start) => {
                                trackImport.parentWindow = window;
                                trackImport.track = track;
                                trackImport.generation = generation;
                                trackImport.start = start;
                                trackImport.open();
                            }
                            onTrackManagerRequested: window.trigger("track.manager")
                            stretchMode: audioEditor.stretchMode
                            waveStyle: window.waveAppearance
                            waveSession: window.studioSession
                            mixGestures: mixController
                            onQuickEffectsRequested: (anchor, trackId) => window.showQuickEffects(anchor, trackId)
                            bladeMode: window.bladeMode
                            snapBeats: editingBar.snapBeats
                            followPlayback: window.followPlayback && session.playing
                            loopStartBeat: Number(window.captureState.loopStartBeat || 0)
                            loopLengthBeats: Number(window.captureState.loopLengthBeats || 0)
                            onBladeExitRequested: window.bladeMode = false
                            onGroupAction: function (operation, ids, delta) {
                                window.editSelection(operation, ids, delta);
                            }
                            onZoomChanged: function (value) {
                                window.pixelsPerBeat = value;
                            }
                            onClipAction: function (id, payload) {
                                window.handleClipAction(id, payload);
                            }
                            requestAudioImport: window.requestAudioFiles
                            visible: !window.launcherVisible
                            enabled: visible
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            project: window.project
                            tokens: window.designTokens
                            compact: window.compact
                            selectedClip: window.selectedClip
                            selectedTrack: session.selected_track
                            notesSelected: window.musicalSelection
                            position: session.position
                            pixelsPerBeat: window.pixelsPerBeat
                            onCommand: function (id, target, first, second) {
                                window.execute(id, target, first, second);
                            }
                            onTrackCommand: function (id, payload) {
                                window.sendTrack(id, payload);
                            }
                            onAddTrackRequested: window.trigger("track.create_audio")
                            Column {
                                id: emptyHint
                                objectName: "newProjectHint"
                                readonly property bool unavailable: !window.project.dir && !session.busy
                                anchors.centerIn: parent
                                anchors.horizontalCenterOffset: Math.round(arrangementView.headerWidth / 2)
                                anchors.verticalCenterOffset: Math.round(arrangementView.rulerHeight / 2)
                                visible: window.blankProject && !arrangementView.tracks.length && parent.height > 184 && !session.importing
                                spacing: 10
                                Ui.Icon {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    name: "wave"
                                    color: tokens.accent
                                    width: 32
                                    height: 32
                                }
                                Label {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    font.pixelSize: 17
                                    font.weight: Font.DemiBold
                                    text: emptyHint.unavailable ? "Projet indisponible" : "Déposez vos fichiers audio ici"
                                }
                                Label {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    width: Math.max(220, Math.min(480, arrangementView.musicWidth - 16))
                                    textFormat: Text.PlainText
                                    horizontalAlignment: Text.AlignHCenter
                                    wrapMode: Text.Wrap
                                    maximumLineCount: 2
                                    elide: Text.ElideRight
                                    text: emptyHint.unavailable ? session.status : "WAV, MP3 ou FLAC  ·  Une piste par fichier"
                                    color: emptyHint.unavailable ? tokens.amber : tokens.muted
                                }
                                Row {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    spacing: 8
                                    Ui.Button {
                                        objectName: "emptyImportButton"
                                        text: emptyHint.unavailable ? "Ouvrir…  Ctrl+O" : "Importer  ·  Ctrl+I"
                                        accent: true
                                        onClicked: window.trigger(emptyHint.unavailable ? "project.open" : "project.import")
                                    }
                                    Ui.Button {
                                        text: emptyHint.unavailable ? "Nouveau projet" : "Créer une piste audio"
                                        onClicked: window.trigger(emptyHint.unavailable ? "project.new" : "track.create_audio")
                                    }
                                }
                            }
                        }
                        Features.LauncherView {
                            id: launcherView
                            onClipAction: function (id, payload) {
                                window.handleClipAction(id, payload);
                            }
                            visible: window.launcherVisible
                            enabled: visible
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            project: window.project
                            state: window.launcherState
                            performance: JSON.parse(session.performance_projection || "{}")
                            tokens: window.designTokens
                            compact: window.compact
                            selectedClip: window.selectedClip
                            selectedTrack: session.selected_track
                            arrangementPosition: session.position
                            onCommand: function (id, target, first, second) {
                                window.execute(id, target, first, second);
                            }
                        }
                    }
                }
                Features.MixerView {
                    id: consolePanel
                    mixGestures: mixController
                    onQuickEffectsRequested: (anchor, trackId) => window.showQuickEffects(anchor, trackId)
                    onEditEffect: (trackId, deviceId) => window.editEffect(trackId, deviceId)
                    writer: automationDialog
                    meters: window.levels
                    visible: window.consoleVisible && !window.focusArrangement
                    enabled: visible
                    Layout.fillWidth: true
                    Layout.preferredHeight: Math.round(Math.max(260, Math.min(360, window.height * 0.35)))
                    tokens: window.designTokens
                    project: window.project
                    selectedTrack: session.selected_track
                    selectedClip: window.selectedClip
                    onCommand: function (id, target, first, second) {
                        window.execute(id, target, first, second);
                    }
                    onAction: function (id) {
                        window.trigger(id);
                    }
                    onCloseRequested: {
                        window.consoleVisible = false;
                        Qt.callLater(window.focusWorkspace);
                    }
                }
                Ui.PanelHandle {
                    objectName: "detailHandle"
                    tokens: window.designTokens
                    visible: audioEditor.visible
                    label: "Hauteur de l’éditeur audio"
                    extent: window.detailHeight
                    horizontalBar: true
                    reverse: true
                    Layout.fillWidth: true
                    onResizeTo: pixels => window.detailSize = Math.max(210, Math.min(window.maxDetailHeight, pixels))
                    onRestore: window.detailSize = 0
                }
                Features.AudioClipEditor {
                    id: audioEditor
                    waveStyle: window.waveAppearance
                    waveSession: window.studioSession
                    looping: session.looping
                    timelineGuides: arrangementView
                    outputRate: session.output_rate || 48000
                    visible: window.detailShown && !window.editorMusicalSelection
                    snapBeats: editingBar.snapBeats
                    arrangementPosition: session.position
                    preview: JSON.parse(session.wave_preview || "null")
                    enabled: visible
                    Layout.fillWidth: true
                    Layout.preferredHeight: window.detailHeight
                    tokens: window.designTokens
                    detail: window.clipData()
                    track: window.clipTrackData
                    project: window.project
                    compact: window.compact
                    onCommand: function (id, target, first, second) {
                        window.execute(id, target, first, second);
                    }
                    onAction: function (id) {
                        window.panelAction(id);
                    }
                }
                Features.PianoEditor {
                    id: pianoEditor
                    project: window.project
                    onControllerEdit: function (id, payload) {
                        window.execute(id, payload, 0, 0);
                    }
                    objectName: "pianoEditor"
                    visible: window.detailShown && window.editorMusicalSelection
                    enabled: visible && !(window.clipTrackData && window.clipTrackData.frozen)
                    Layout.fillWidth: true
                    Layout.preferredHeight: 360
                    tokens: window.designTokens
                    patternClip: window.musicalSelection ? window.clipData() : null
                    arrangementPosition: session.position
                    onEdit: function (command, note, key, velocity, start, length) {
                        window.noteExecute(command, note, key, velocity, start, length);
                    }
                    onClipEdit: function (command, first, second) {
                        if (window.available(command)) {
                            let fromLauncher = window.launcherSelection;
                            window.execute(command, window.selectedClip, first, second);
                            if (command === "clip.duplicate" && fromLauncher) {
                                window.launcherVisible = false;
                                Qt.callLater(function () {
                                    arrangementView.revealClip(window.selectedClip);
                                });
                            }
                        }
                    }
                    onQuantize: function (grid, swing) {
                        window.execute("note.quantize", window.selectedClip, grid, swing);
                    }
                    onEditProgram: function (device, values) {
                        session.dispatch_synth(device, JSON.stringify(values));
                    }
                    onEditSample: function (device, pad, values) {
                        session.dispatch_sample(device, pad, JSON.stringify(values));
                    }
                }
            }
            Ui.PanelHandle {
                objectName: "inspectorHandle"
                tokens: window.designTokens
                visible: window.showInspector
                label: "Largeur de l’inspecteur"
                extent: window.inspectorWidth
                reverse: true
                Layout.fillHeight: true
                onResizeTo: pixels => window.inspectorSize = Math.max(260, Math.min(400, window.sideBudget - window.browserWidth, pixels))
                onRestore: window.inspectorSize = 0
            }
            Features.ClipInspector {
                id: clipInspector
                onQuickEffectsRequested: (anchor, trackId) => window.showQuickEffects(anchor, trackId)
                onSharedChannelRequested: scope => window.linkTracks(scope)
                mixGestures: mixController
                onEditEffect: (trackId, deviceId) => window.editEffect(trackId, deviceId)
                canReactivate: !session.playing && !session.export_active
                onClipAction: function (id, payload) {
                    window.handleClipAction(id, payload);
                }
                visible: window.showInspector
                Layout.preferredWidth: window.inspectorWidth
                Layout.fillHeight: true
                tokens: window.designTokens
                detail: window.clipData()
                track: window.clipTrackData
                project: window.project
                compact: window.compact
                onCommand: function (id, target, first, second) {
                    window.execute(id, target, first, second);
                }
                onAction: function (id) {
                    window.panelAction(id);
                }
                onTrackCommand: function (id, payload) {
                    window.sendTrack(id, payload);
                }
            }
        }
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 28
            color: tokens.background
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 10
                anchors.rightMargin: 10
                spacing: 8
                Ui.Icon {
                    name: session.dirty ? "info" : "check"
                    color: session.dirty ? tokens.amber : tokens.success
                    Layout.preferredWidth: 14
                    Layout.preferredHeight: 14
                }
                Label {
                    visible: session.dirty
                    text: "Modifications non enregistrées"
                    color: tokens.muted
                    font.pixelSize: 11
                    Accessible.name: session.durability_status
                }
                Label {
                    Layout.fillWidth: true
                    text: session.status
                    textFormat: Text.PlainText
                    color: tokens.muted
                    elide: Text.ElideRight
                    font.pixelSize: 12
                    Accessible.name: session.status
                    HoverHandler { id: statusHover }
                    ToolTip.visible: statusHover.hovered && truncated
                    ToolTip.text: text
                }
                Label {
                    visible: Number(window.gestureState.missingFrames || 0) > 0
                    text: "Audio en retard · " + window.gestureState.missingFrames + " trames"
                    color: tokens.amber
                    Accessible.name: text
                }
                Ui.Button {
                    objectName: "midiReportButton"
                    visible: session.midi_report !== ""
                    text: "Rapport MIDI"
                    implicitHeight: 23
                    onClicked: midiReportDialog.open()
                }
                BusyIndicator {
                    running: session.busy
                    visible: running
                    Layout.preferredWidth: 18
                    Layout.preferredHeight: 18
                    Accessible.name: "Opération de projet en cours"
                }
                Ui.Button {
                    text: "Trajet du son"
                    implicitHeight: 24
                    quiet: true
                    onClicked: engineDialog.open()
                    Accessible.name: "Afficher l’état réel du moteur et la durabilité"
                }
                Ui.Button {
                    text: "Commandes · Ctrl+P"
                    implicitHeight: 24
                    quiet: true
                    onClicked: commandPalette.open()
                    Accessible.name: "Palette de commandes et raccourcis · Ctrl+P"
                }
                Rectangle {
                    implicitWidth: 1
                    implicitHeight: 16
                    color: tokens.grid
                }
                Ui.Button {
                    objectName: "layoutButton"
                    text: window.focusArrangement ? "Montage étendu" : consolePanel.visible ? "Mixage" : "Disposition"
                    implicitHeight: 24
                    quiet: true
                    onClicked: layoutMenu.popup(width - layoutMenu.width, -layoutMenu.height - 4)
                    Accessible.name: "Choisir la disposition de l’espace de travail"
                    Ui.StudioMenu {
                        id: layoutMenu
                        Ui.MenuAction {
                            glyph: "mixer"
                            text: "Montage avec éditeur"
                            onTriggered: {
                                window.focusArrangement = false;
                                window.launcherVisible = false;
                                window.consoleVisible = false;
                                window.editorVisible = true;
                            }
                        }
                        Ui.MenuAction {
                            glyph: "expand"
                            text: "Montage étendu"
                            keyHint: "F4"
                            onTriggered: {
                                window.launcherVisible = false;
                                window.focusArrangement = true;
                            }
                        }
                        Ui.MenuAction {
                            glyph: "mixer"
                            text: "Mixage"
                            keyHint: "F3"
                            onTriggered: {
                                window.focusArrangement = false;
                                window.consoleVisible = true;
                            }
                        }
                        Ui.MenuDivider {}
                        Ui.MenuAction {
                            glyph: "undo"
                            text: "Restaurer la disposition"
                            onTriggered: window.restoreWorkspace()
                        }
                    }
                }
                Ui.IconButton {
                    objectName: "toggleBrowserPanel"
                    iconName: "leftPanel"
                    iconColor: window.showBrowser ? tokens.accent : tokens.muted
                    quiet: true
                    implicitHeight: 26
                    implicitWidth: 28
                    onClicked: window.toggleBrowser()
                    Accessible.name: window.showBrowser ? "Masquer le navigateur" : "Afficher le navigateur"
                    ToolTip.visible: hovered
                    ToolTip.text: Accessible.name
                }
                Ui.IconButton {
                    objectName: "toggleDetailPanel"
                    iconName: "bottomPanel"
                    iconColor: window.detailShown ? tokens.accent : tokens.muted
                    quiet: true
                    implicitHeight: 26
                    implicitWidth: 28
                    onClicked: window.toggleEditor()
                    Accessible.name: window.detailShown ? "Masquer l’éditeur" : "Afficher l’éditeur"
                    ToolTip.visible: hovered
                    ToolTip.text: Accessible.name
                }
                Ui.IconButton {
                    objectName: "toggleInspectorButton"
                    iconName: "rightPanel"
                    iconColor: window.showInspector ? tokens.accent : tokens.muted
                    quiet: true
                    implicitHeight: 26
                    implicitWidth: 32
                    onClicked: window.toggleInspector()
                    Accessible.name: window.showInspector ? "Masquer l’inspecteur" : "Afficher l’inspecteur"
                    ToolTip.visible: hovered
                    ToolTip.text: Accessible.name
                }
            }
        }
    }
}
