pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

FocusScope {
    id: root
    objectName: "launcherView"
    property var project: ({})
    property var state: ({})
    property var performance: ({})
    property var tokens
    property bool compact: false
    property string selectedClip: ""
    property string selectedTrack: ""
    property var focusedCell: null
    readonly property string keyboardClip: focusedCell && focusedCell.keyboardActive && focusedCell.sourceClip ? String(focusedCell.sourceClip.id) : ""
    property real arrangementPosition: 0
    property string activeScene: ""
    property string activeTrack: ""
    property string knownSession: ""
    property string operation: ""
    property var captured: ({})
    property var previousScenes: []
    property bool selectCreatedScene: false
    readonly property var scenes: project.scenes || []
    readonly property var tracks: project.tracks || []
    readonly property var scene: scenes.find(s => String(s.id) === activeScene) || null
    readonly property var track: tracks.find(t => String(t.id) === activeTrack) || null
    readonly property var slot: slotFor(track)
    readonly property var source: findClip(selectedClip)
    readonly property bool dialogOpen: takeDialog.opened || discardDialog.opened || operationDialog.opened || clipMenuOpen
    readonly property bool playbackAvailable: String(state.session) === String(project.session) && String(state.revision) === String(project.revision) && state.available === true
    readonly property bool cancellationAvailable: String(state.session) === String(project.session) && String(state.revision) === String(project.revision) && state.canCancelPending === true
    readonly property string unavailableReason: playbackAvailable ? "" : state.fresh && state.engineRevision !== null ? "Lecture indisponible : révision audio " + state.engineRevision + ", projet " + project.revision + ". Préparation en cours." : "Lecture indisponible : aucun état récent du moteur audio. Édition et rendu Arrangement disponibles."
    readonly property var copyTracks: compatibleTracks(source)
    readonly property var sequencedTracks: tracks.filter(t => playable(t))
    readonly property var sceneTargets: sequencedTracks.filter(t => slotFor(t) !== null)
    readonly property var batchPending: state.batchPending || []
    readonly property bool anyPending: (state.tracks || []).some(t => t.pending !== null && t.pending !== undefined)
    signal command(string id, string target, real first, real second)
    signal clipAction(string id, var payload)
    readonly property bool clipMenuOpen: clipMenu.visible || cellMenu.visible || globalMenu.visible
    Accessible.role: Accessible.Pane
    Accessible.name: "Lanceur, une scène à la fois, même ordre que les pistes"
    Accessible.description: "Sélectionner une cellule ne lance rien. Vide ne change pas la lecture ; un slot Stop est explicite."

    component LiteralCombo: Ui.ComboBox {
        textRole: "name"
    }
    function slotFor(t) {
        return t && (t.launcherSlots || []).find(s => String(s.sceneId) === activeScene) || null;
    }
    function playable(t) {
        return t && (t.kind === "Audio" || t.kind === "Instrument");
    }
    function compatibleTracks(clip) {
        if (!clip)
            return [];
        return tracks.filter(t => (clip.kind === "Audio" && t.kind === "Audio") || (clip.kind === "Notes" && t.kind === "Instrument"));
    }
    function findClip(id) {
        for (let t of tracks) {
            for (let c of t.clips || [])
                if (String(c.id) === String(id))
                    return c;
            for (let s of t.launcherSlots || [])
                if (s.clip && String(s.clip.id) === String(id))
                    return s.clip;
        }
        return null;
    }
    function quantizationName(value) {
        return ({
                Immediate: "Immédiat",
                Quarter: "Prochaine noire",
                Bar: "Prochaine mesure"
            })[value] || value;
    }
    function playback(t) {
        return (state.tracks || []).find(s => String(s.track) === String(t.id)) || {
            authority: "Unknown"
        };
    }
    function authorityText(t) {
        let a = playback(t);
        return (!state.fresh && a.authority !== "Unknown" ? "Dernier état : " : "") + (({
                    Arrangement: "Arrangement",
                    Launcher: "Lanceur · clip " + a.clip,
                    LauncherSilent: "Lanceur silencieux",
                    Unknown: "État audio inconnu"
                })[a.authority] || "État audio inconnu") + (a.reason ? " · " + a.reason : "");
    }
    function pendingText(t) {
        let p = playback(t).pending;
        return p ? "En attente : " + (({
                    Launch: "Lancement",
                    StopClip: "Arrêt du clip",
                    ResumeArrangement: "Reprise Arrangement"
                })[p.action] || p.action) + " · " + quantizationName(p.quantization) + " · " + (p.batch ? "groupe atomique " : "demande ") + p.serial : "Aucune demande en attente";
    }
    function registered(id) {
        return (project.commands || []).some(c => c.id === id);
    }
    function targetsReady(targets) {
        return targets.every(t => playback(t).authority !== "Unknown" && !playback(t).pending);
    }
    function targetsReason(targets) {
        if (!playbackAvailable)
            return unavailableReason;
        if (targets.some(t => playback(t).pending))
            return "Attendre ou annuler les demandes en cours sur les pistes ciblées.";
        if (targets.some(t => playback(t).authority === "Unknown"))
            return "État audio des pistes ciblées encore inconnu. Attendre sa publication.";
        return "";
    }
    function sceneScope() {
        if (!scene)
            return "Créer une scène, puis déplacer ou copier un clip sélectionné.";
        let slots = sequencedTracks.map(t => slotFor(t)).filter(s => s !== null);
        let clips = slots.filter(s => s.kind === "Clip").length;
        let stops = slots.length - clips;
        return "Scène « " + scene.name + " » : " + clips + " clips · " + stops + " Stop · " + (sequencedTracks.length - slots.length) + " vides inchangés · " + quantizationName(scene.quantization);
    }
    function batchName(batch) {
        return ({
                Scene: "Scène",
                ResumeAll: "Reprise de toutes les pistes",
                StopAll: "Arrêt de toutes les pistes"
            })[batch.kind] || batch.kind;
    }
    function globalStatus() {
        let current = batchPending.map(b => "En attente : " + batchName(b) + " · " + b.tracks.length + " pistes · " + quantizationName(b.quantization) + " · demande " + b.serial).join(" ; ");
        let receipt = state.lastBatchReceipt;
        let history = receipt ? "Reçu historique " + receipt.serial + " : " + batchName(receipt) + (receipt.applied ? " appliquée · " + receipt.transitions.length + " pistes au même sample · frame " + receipt.engineFrame + ", offset " + receipt.offset : (receipt.reason === "Cancelled" ? " annulée" : " refusée pour toutes les pistes") + " · " + receipt.reason) : "";
        return current + (current && history ? "\n" : "") + history;
    }
    function globalScope() {
        return sequencedTracks.length + " pistes Audio/Instrument · immédiat · transport, MIDI live et entrée indépendants";
    }
    function cellText(t) {
        let s = slotFor(t);
        return !playable(t) ? t.kind + " · aucune source séquencée" : s ? s.kind === "Stop" ? "■ Stop explicite" : (s.clip.displayName || "Clip " + s.clip.id) + " · " + s.clip.kind + " · " + s.clip.length + " beats" : "Vide · ne change rien";
    }
    function context() {
        return {
            session: String(project.session),
            revision: String(project.revision)
        };
    }
    function send(id, fields, base) {
        root.command(id, JSON.stringify(Object.assign({}, base || context(), fields)), 0, 0);
    }
    function available(id) {
        if (id === "scene.launch")
            return registered(id) && scene !== null && playbackAvailable && targetsReady(sceneTargets);
        if (id === "launcher.resumeAll" || id === "launcher.stopAll")
            return registered(id) && playbackAvailable && sequencedTracks.length > 0 && targetsReady(sequencedTracks);
        if (id === "launcher.cancelPending")
            return registered(id) && cancellationAvailable;
        if (id === "scene.create")
            return scenes.length < 64;
        if (id === "scene.identity" || id === "scene.remove")
            return scene !== null;
        if (id === "launcher.move")
            return scene !== null && source !== null && source.context === "Arrangement";
        if (id === "launcher.copy")
            return scene !== null && source !== null && copyTracks.length > 0;
        if (id === "launcher.arrange")
            return slot !== null && slot.kind === "Clip";
        if (id === "launcher.stopSlot")
            return scene !== null && playable(track) && slot === null;
        if (id === "launcher.clear")
            return slot !== null;
        if (id === "launcher.launch")
            return slot !== null && playbackAvailable && !playback(track).pending;
        if (id === "launcher.stop" || id === "launcher.resume")
            return playable(track) && playbackAvailable && !playback(track).pending;
        return false;
    }
    function trigger(id) {
        if (!available(id))
            return;
        if (id === "scene.launch") {
            send(id, {
                scene: activeScene
            });
            return;
        }
        if (id === "launcher.resumeAll" || id === "launcher.stopAll") {
            send(id, {
                quantization: "Immediate"
            });
            return;
        }
        if (id === "launcher.cancelPending") {
            send(id, {});
            return;
        }
        if (["scene.create", "scene.identity", "scene.remove", "launcher.move", "launcher.copy", "launcher.arrange"].indexOf(id) >= 0) {
            openOperation(id, Object.assign(context(), {
                scene: activeScene,
                track: activeTrack,
                clip: selectedClip,
                slot: slot ? String(slot.id) : ""
            }));
        } else if (id === "launcher.stopSlot")
            send(id, {
                track: activeTrack,
                scene: activeScene
            });
        else if (id === "launcher.clear" || id === "launcher.launch")
            send(id, {
                slot: String(slot.id)
            });
        else
            send(id, {
                track: activeTrack,
                quantization: scene ? scene.quantization : "Immediate"
            });
    }
    function openOperation(id, scope) {
        operation = id;
        captured = scope;
        sceneName.text = id === "scene.create" ? "Scène " + (scenes.length + 1) : scene ? scene.name : "";
        sceneQuantization.currentIndex = id === "scene.create" ? 2 : ["Immediate", "Quarter", "Bar"].indexOf(scene.quantization);
        destinationScene.currentIndex = scenes.findIndex(s => String(s.id) === scope.scene);
        destinationTrack.currentIndex = Math.max(0, operationDialog.destinations.findIndex(t => String(t.id) === scope.track));
        arrangementStart.text = String(arrangementPosition);
        operationDialog.open();
    }
    function applyOperation() {
        let fields = {};
        if (operation === "scene.create" || operation === "scene.identity") {
            fields = {
                name: sceneName.text,
                quantization: ["Immediate", "Quarter", "Bar"][sceneQuantization.currentIndex]
            };
            if (operation === "scene.identity")
                fields.scene = captured.scene;
            else {
                previousScenes = scenes.map(s => String(s.id));
                selectCreatedScene = true;
            }
        } else if (operation === "scene.remove")
            fields = {
                scene: captured.scene
            };
        else if (operation === "launcher.arrange")
            fields = {
                slot: captured.slot,
                start: Number(arrangementStart.text.trim().replace(",", "."))
            };
        else {
            fields = {
                clip: captured.clip,
                scene: String(scenes[destinationScene.currentIndex].id)
            };
            if (operation === "launcher.copy")
                fields.track = String(operationDialog.destinations[destinationTrack.currentIndex].id);
        }
        send(operation, fields, {
            session: captured.session,
            revision: captured.revision
        });
        operationDialog.close();
    }
    function openCellMenu(t, x, y) {
        if (!playable(t))
            return;
        const cell = slotFor(t);
        if (cell?.clip)
            clipMenu.openFor(cell.clip, project, x, y);
        else
            cellMenu.openFor(t, cell, x, y);
    }
    function selectCell(t) {
        activeTrack = String(t.id);
        send("track.select", {
            track: activeTrack
        }, {
            session: String(project.session)
        });
        let s = slotFor(t);
        if (s && s.clip)
            root.command("select", String(s.clip.id), 0, 0);
    }
    function revealClip(id) {
        let c = findClip(id);
        if (!c || c.context !== "Launcher")
            return;
        activeScene = String(c.sceneId);
        activeTrack = String(c.trackId);
        Qt.callLater(function () {
            rows.positionViewAtIndex(tracks.findIndex(t => String(t.id) === activeTrack), ListView.Contain);
        });
    }
    function navigate(index) {
        if (!tracks.length)
            return;
        index = Math.max(0, Math.min(tracks.length - 1, index));
        rows.currentIndex = index;
        rows.positionViewAtIndex(index, ListView.Contain);
        activeTrack = String(tracks[index].id);
        Qt.callLater(function () {
            let row = rows.itemAtIndex(index);
            if (row)
                row.focusCell();
        });
    }
    onSelectedTrackChanged: if (tracks.some(t => String(t.id) === selectedTrack))
        activeTrack = selectedTrack
    onActiveSceneChanged: if (clipMenu?.visible)
        clipMenu.close()
    onProjectChanged: {
        // Dependent QML bindings may still expose the previous projection here.
        // Reconcile identities from this exact published project, never indices.
        let currentScenes = project.scenes || [];
        let currentTracks = project.tracks || [];
        if (knownSession !== String(project.session)) {
            knownSession = String(project.session);
            activeScene = "";
            activeTrack = selectedTrack;
            operationDialog.close();
            discardDialog.close();
            takeDialog.close();
            selectCreatedScene = false;
        }
        if (selectCreatedScene) {
            let created = currentScenes.find(s => previousScenes.indexOf(String(s.id)) < 0);
            if (created) {
                activeScene = String(created.id);
                selectCreatedScene = false;
            }
        }
        if (!currentScenes.some(s => String(s.id) === activeScene))
            activeScene = currentScenes.length ? String(currentScenes[0].id) : "";
        if (!currentTracks.some(t => String(t.id) === activeTrack))
            activeTrack = currentTracks.length ? String(currentTracks[0].id) : "";
    }
    ColumnLayout {
        anchors.fill: parent
        anchors.margins: root.tokens.spacing
        spacing: 4
        RowLayout {
            Layout.fillWidth: true
            LiteralCombo {
                id: scenePicker
                objectName: "launcherScene"
                Layout.fillWidth: true
                Layout.minimumWidth: 100
                Layout.maximumWidth: 250
                model: root.scenes
                currentIndex: root.scenes.findIndex(s => String(s.id) === root.activeScene)
                onActivated: root.activeScene = String(root.scenes[currentIndex].id)
                Accessible.name: "Scène affichée, sélectionner ne lance pas les clips"
            }
            Ui.Button {
                objectName: "scenesLaunch"
                text: "Lancer scène"
                enabled: root.available("scene.launch")
                onClicked: root.trigger("scene.launch")
                Accessible.name: "Lancer atomiquement la scène affichée, " + root.sceneScope()
                Accessible.description: root.targetsReason(root.sceneTargets) || "Une seule frontière et un seul reçu pour tous les clips et Stop ; aucune cellule vide modifiée"
                ToolTip.visible: hovered
                ToolTip.text: Accessible.description
            }
            Ui.Button {
                objectName: "launcherCreateScene"
                text: "+ Scène"
                enabled: root.available("scene.create")
                onClicked: root.trigger("scene.create")
                Accessible.name: "Créer une scène"
            }
            Ui.Button {
                objectName: "launcherEditScene"
                text: "Modifier"
                enabled: root.available("scene.identity")
                onClicked: root.trigger("scene.identity")
                Accessible.name: "Renommer et quantifier la scène affichée"
            }
            Ui.Button {
                objectName: "launcherRemoveScene"
                text: "Supprimer…"
                enabled: root.available("scene.remove")
                onClicked: root.trigger("scene.remove")
                Accessible.name: "Supprimer la scène et ses clips, action annulable"
            }
        }
        Label {
            objectName: "scenesScope"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            elide: Text.ElideRight
            text: root.sceneScope()
            color: root.tokens.muted
            Accessible.name: text
        }
        RowLayout {
            Ui.Button {
                objectName: "launcherMove"
                text: "Déplacer ici…"
                enabled: root.available("launcher.move")
                onClicked: root.trigger("launcher.move")
                Accessible.name: "Déplacer le clip de l’arrangement vers le lanceur"
            }
            Ui.Button {
                objectName: "launcherCopy"
                text: "Copier ici…"
                enabled: root.available("launcher.copy")
                onClicked: root.trigger("launcher.copy")
                Accessible.name: "Copier le clip dans le lanceur, contenu indépendant, inserts de piste communs"
            }
            Ui.Button {
                objectName: "launcherArrange"
                text: "Arrangement…"
                enabled: root.available("launcher.arrange")
                onClicked: root.trigger("launcher.arrange")
                Accessible.name: "Déplacer le clip du slot dans l’arrangement à une position numérique"
            }
            Ui.Button {
                objectName: "launcherStopSlot"
                text: "Slot Stop"
                enabled: root.available("launcher.stopSlot")
                onClicked: root.trigger("launcher.stopSlot")
                Accessible.name: "Créer un slot Stop explicite dans la cellule vide choisie"
            }
            Ui.Button {
                objectName: "launcherClear"
                text: "Vider"
                enabled: root.available("launcher.clear")
                onClicked: root.trigger("launcher.clear")
                Accessible.name: "Vider le slot choisi, conserver le média original"
            }
        }
        ListView {
            id: rows
            objectName: "launcherTracks"
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 52
            model: root.tracks
            clip: true
            reuseItems: true
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: Ui.ScrollBar {}
            Accessible.role: Accessible.List
            Accessible.name: "Cellules de la scène, même ordre que les pistes"
            delegate: Rectangle {
                id: row
                required property var modelData
                required property int index
                width: rows.width
                height: root.compact ? 70 : 82
                color: root.activeTrack === String(modelData.id) ? root.tokens.surface : root.tokens.panel
                readonly property var sourceClip: {
                    let slot = root.slotFor(modelData);
                    return slot && slot.clip ? slot.clip : null;
                }
                readonly property bool keyboardActive: cell.activeFocus || actions.activeFocus
                function focusCell() {
                    cell.forceActiveFocus(Qt.TabFocusReason);
                }
                Keys.onPressed: function (event) {
                    if (root.playable(row.modelData) && (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier)))) {
                        const button = actions.activeFocus ? actions : cell;
                        const at = button.mapToItem(root, 0, button.height);
                        root.openCellMenu(row.modelData, at.x, at.y);
                        event.accepted = true;
                    } else {
                        event.accepted = false;
                    }
                }
                RowLayout {
                    anchors.fill: parent
                    anchors.margins: 4
                    spacing: 6
                    Rectangle {
                        Layout.preferredWidth: 3
                        Layout.fillHeight: true
                        color: row.modelData.color
                    }
                    ColumnLayout {
                        Layout.preferredWidth: root.compact ? 140 : 170
                        Label {
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            text: row.modelData.name
                            leftPadding: Math.min(24, row.modelData.groupDepth * 8)
                            color: root.tokens.text
                            elide: Text.ElideRight
                            Accessible.name: "Piste " + row.modelData.name
                        }
                        Label {
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            text: root.authorityText(row.modelData)
                            color: root.tokens.muted
                            elide: Text.ElideRight
                            Accessible.name: "Lecture réelle : " + text
                        }
                    }
                    ItemDelegate {
                        id: cell
                        objectName: "launcherCell_" + row.modelData.id
                        palette.highlightedText: root.tokens.background
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        text: root.cellText(row.modelData)
                        contentItem: Text {
                            textFormat: Text.PlainText
                            text: cell.text
                            font: cell.font
                            color: cell.highlighted ? cell.palette.highlightedText : cell.palette.buttonText
                            wrapMode: Text.Wrap
                            verticalAlignment: Text.AlignVCenter
                            elide: Text.ElideRight
                            maximumLineCount: 2
                        }
                        highlighted: root.activeTrack === String(row.modelData.id)
                        onClicked: root.selectCell(row.modelData)
                        onActiveFocusChanged: if (activeFocus) {
                            rows.currentIndex = row.index;
                            root.focusedCell = row;
                        }
                        TapHandler {
                            acceptedButtons: Qt.RightButton
                            onTapped: function (point, button) {
                                cell.forceActiveFocus();
                                let at = cell.mapToItem(root, point.position.x, point.position.y);
                                root.openCellMenu(row.modelData, at.x, at.y);
                            }
                        }
                        Keys.onReturnPressed: root.selectCell(row.modelData)
                        Keys.onEnterPressed: root.selectCell(row.modelData)
                        Keys.onUpPressed: root.navigate(row.index - 1)
                        Keys.onDownPressed: root.navigate(row.index + 1)
                        Accessible.name: "Piste " + row.modelData.name + ", scène " + (root.scene ? root.scene.name : "absente") + ", " + text
                        Accessible.description: "Entrée sélectionne. Maj+F10 ouvre les actions. " + root.authorityText(row.modelData) + ". " + root.pendingText(row.modelData)
                    }
                    Ui.IconButton {
                        id: actions
                        objectName: "launcherClipActions_" + row.modelData.id
                        Layout.preferredWidth: 30
                        iconName: "more"
                        flat: true
                        enabled: root.playable(row.modelData)
                        onActiveFocusChanged: if (activeFocus) {
                            rows.currentIndex = row.index;
                            root.focusedCell = row;
                        }
                        onClicked: {
                            let at = mapToItem(root, 0, height);
                            root.openCellMenu(row.modelData, at.x, at.y);
                        }
                        Accessible.name: "Actions sur la cellule de la piste " + row.modelData.name
                        Accessible.description: enabled ? "Actions de la cellule · Maj+F10" : "Les groupes et les bus ne contiennent pas de cellules de lecture."
                        ToolTip.visible: (hovered || visualFocus) && !root.clipMenuOpen
                        ToolTip.text: Accessible.description
                    }
                }
            }
        }
        RowLayout {
            Ui.Button {
                objectName: "launcherLaunch"
                text: root.slot && root.slot.kind === "Stop" ? "Appliquer Stop" : "Lancer"
                enabled: root.available("launcher.launch")
                onClicked: root.trigger("launcher.launch")
                Accessible.name: "Lancer le slot choisi à la frontière de sa scène"
            }
            Ui.Button {
                objectName: "launcherStop"
                text: "Arrêter clip"
                enabled: root.available("launcher.stop")
                onClicked: root.trigger("launcher.stop")
                Accessible.name: "Arrêter le clip de cette piste, le lanceur reste propriétaire et silencieux"
            }
            Ui.Button {
                objectName: "launcherResume"
                text: "Reprendre"
                enabled: root.available("launcher.resume")
                onClicked: root.trigger("launcher.resume")
                Accessible.name: "Reprendre l’arrangement sur cette piste"
            }
            Ui.Button {
                id: globalActions
                objectName: "scenesGlobalMenu"
                text: "Toutes les pistes ▾"
                onClicked: globalMenu.openFor()
                TapHandler {
                    acceptedButtons: Qt.RightButton
                    onTapped: globalMenu.openFor()
                }
                Keys.onPressed: function (event) {
                    if (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier))) {
                        globalMenu.openFor();
                        event.accepted = true;
                    } else {
                        event.accepted = false;
                    }
                }
                Accessible.name: "Commandes atomiques de toutes les pistes et annulation des demandes"
                Accessible.description: root.globalScope()
            }
            Ui.Button {
                objectName: "sceneTake"
                text: root.performance.recording ? (root.performance.armed ? "Fin prise · " + root.performance.count : "Annuler") : root.performance.review ? "Vérifier prise…" : "Prises…"
                accent: !!(root.performance.recording || root.performance.review)
                enabled: !root.performance.busy || root.performance.recording === true
                onClicked: {
                    if (root.performance.recording)
                        root.send("performance.stop", {});
                    else
                        takeDialog.open();
                }
                Accessible.name: root.performance.recording ? "Terminer la prise de scènes" : "Enregistrer, récupérer ou modifier une prise de scènes"
                ToolTip.visible: hovered
                ToolTip.text: root.performance.detail || Accessible.name
            }
            Label {
                objectName: "launcherPending"
                textFormat: Text.PlainText
                Layout.fillWidth: true
                elide: Text.ElideRight
                text: root.track ? root.track.name + " · " + root.pendingText(root.track) : "Choisir une piste"
                color: root.tokens.muted
                Accessible.name: text
            }
        }
        Label {
            objectName: "launcherAvailability"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            maximumLineCount: 3
            elide: Text.ElideRight
            wrapMode: Text.Wrap
            text: (root.unavailableReason || "Révision audio " + root.state.engineRevision + " · état confirmé par le moteur · rendu WAV : Arrangement") + (root.globalStatus() ? "\n" + root.globalStatus() : "")
            color: root.tokens.muted
            Accessible.name: text
        }
    }
    Ui.ClipContextMenu {
        id: clipMenu
        parent: root
        tokens: root.tokens
        project: root.project
        launcherControls: true
        launchAvailable: !!channel && !channel.frozen && root.playbackAvailable && !root.playback(channel).pending
        onAction: (id, payload) => root.clipAction(id, payload)
        onCellRequested: function (id, target) {
            if (!contextCurrent || !editable || String(target.sceneId) !== root.activeScene)
                return;
            if (id === "launcher.launch" && launchAvailable) {
                root.send(id, {slot: String(target.slotId)});
            } else if (id === "launcher.arrange") {
                root.openOperation(id, Object.assign(root.context(), {
                    scene: String(target.sceneId), track: String(target.trackId),
                    clip: String(target.id), slot: String(target.slotId)
                }));
            }
        }
    }
    Ui.StudioMenu {
        id: cellMenu
        parent: root
        objectName: "launcherCellMenu"
        property var captured: null
        readonly property var target: captured && root.tracks.find(t => String(t.id) === captured.track)
        readonly property bool current: !!target && captured.session === String(root.project.session)
                                        && captured.revision === String(root.project.revision) && captured.scene === root.activeScene
        readonly property bool stop: !!captured?.slot
        readonly property bool writable: current && !!root.scene && !target?.frozen
        readonly property bool compatible: current && !!root.scene && !stop && captured.clip === root.selectedClip
                                           && root.copyTracks.some(t => String(t.id) === captured.track)
        readonly property bool movable: compatible && root.source?.context === "Arrangement" && String(root.source.trackId) === captured.track
        function openFor(track, cell, x, y) {
            captured = Object.assign(root.context(), {
                scene: root.activeScene,
                track: String(track.id),
                clip: root.selectedClip,
                slot: cell ? String(cell.id) : ""
            });
            if (current)
                popup(x, y);
        }
        onCurrentChanged: if (!current && visible)
            close()

        Ui.MenuHeading {
            text: cellMenu.target?.name || ""
            glyph: cellMenu.stop ? "stop" : "plus"
            tint: cellMenu.target?.color || root.tokens.accent
            detail: !root.scene ? "Aucune scène" : (cellMenu.stop ? "Stop" : "Cellule vide") + " · " + root.scene.name
        }
        Ui.MenuAction {
            objectName: "launcherContextScene"
            shown: !root.scene
            text: "Créer une scène…"
            glyph: "plus"
            enabled: cellMenu.current && root.available("scene.create")
            onTriggered: if (enabled)
                root.trigger("scene.create")
        }
        Ui.MenuAction {
            objectName: "launcherContextCopy"
            shown: !!root.scene && !cellMenu.stop
            text: "Copier le clip ici…"
            detail: cellMenu.target?.frozen ? "Piste gelée" : cellMenu.compatible ? root.source?.displayName || "" : "Sélectionner un clip compatible"
            glyph: "copy"
            enabled: cellMenu.writable && cellMenu.compatible
            onTriggered: if (enabled)
                root.openOperation("launcher.copy", cellMenu.captured)
        }
        Ui.MenuAction {
            objectName: "launcherContextMove"
            shown: cellMenu.movable
            text: "Déplacer le clip ici…"
            detail: "Retirer le clip de l’arrangement"
            glyph: "send"
            enabled: cellMenu.writable && cellMenu.movable
            onTriggered: if (enabled)
                root.openOperation("launcher.move", cellMenu.captured)
        }
        Ui.MenuAction {
            objectName: "launcherContextStopSlot"
            shown: !!root.scene && !cellMenu.stop
            text: "Insérer un Stop"
            detail: cellMenu.target?.frozen ? "Piste gelée" : "Arrêter cette piste au lancement"
            glyph: "stop"
            enabled: cellMenu.writable && !cellMenu.stop
            onTriggered: if (enabled)
                root.send("launcher.stopSlot", {track: cellMenu.captured.track, scene: cellMenu.captured.scene})
        }
        Ui.MenuAction {
            objectName: "launcherContextApplyStop"
            shown: cellMenu.stop
            text: "Appliquer le Stop"
            glyph: "stop"
            enabled: cellMenu.stop && cellMenu.writable && root.playbackAvailable && !root.playback(cellMenu.target).pending
            detail: cellMenu.target?.frozen ? "Piste gelée" : enabled && root.scene ? root.quantizationName(root.scene.quantization) : "Lecture indisponible ou en attente"
            onTriggered: if (enabled)
                root.send("launcher.launch", {slot: cellMenu.captured.slot})
        }
        Ui.MenuDivider {
            shown: cellMenu.stop
        }
        Ui.MenuAction {
            objectName: "launcherContextClear"
            shown: cellMenu.stop
            text: "Retirer le Stop"
            detail: "Laisser la cellule vide"
            glyph: "trash"
            danger: true
            enabled: cellMenu.writable && cellMenu.stop
            onTriggered: if (enabled)
                root.send("launcher.clear", {slot: cellMenu.captured.slot})
        }
    }
    Ui.StudioMenu {
        id: globalMenu
        parent: globalActions
        property var captured: null
        readonly property bool current: !!captured && captured.session === String(root.project.session)
                                        && captured.revision === String(root.project.revision)
        function openFor() {
            captured = root.context();
            popup(0, globalActions.height);
        }
        onCurrentChanged: if (!current && visible)
            close()
        Ui.MenuHeading {
            text: "Toutes les pistes"
            glyph: "group"
            detail: root.sequencedTracks.filter(t => !t.frozen).length + " pistes séquencées · Immédiat"
        }
        Ui.MenuAction {
            objectName: "scenesResumeAll"
            text: "Reprendre l’arrangement"
            glyph: "play"
            enabled: globalMenu.current && root.available("launcher.resumeAll")
            onTriggered: if (enabled)
                root.trigger("launcher.resumeAll")
            Accessible.name: "Reprendre atomiquement tout l’arrangement"
            Accessible.description: root.targetsReason(root.sequencedTracks) || root.globalScope()
        }
        Ui.MenuAction {
            objectName: "scenesStopAll"
            text: "Arrêter tous les clips"
            glyph: "stop"
            enabled: globalMenu.current && root.available("launcher.stopAll")
            onTriggered: if (enabled)
                root.trigger("launcher.stopAll")
            Accessible.name: "Arrêter toutes les sources séquencées sans arrêter le transport"
            Accessible.description: root.targetsReason(root.sequencedTracks) || root.globalScope()
        }
        Ui.MenuDivider {
            shown: root.registered("launcher.cancelPending")
        }
        Ui.MenuAction {
            objectName: "scenesCancelPending"
            shown: root.registered("launcher.cancelPending")
            text: "Annuler les demandes en attente"
            glyph: "close"
            enabled: globalMenu.current && root.available("launcher.cancelPending")
            onTriggered: if (enabled)
                root.trigger("launcher.cancelPending")
            Accessible.name: "Annuler les demandes de lecture en attente sans changer les sources déjà actives"
            Accessible.description: root.cancellationAvailable ? "Annule les demandes déjà présentes en conservant la position et l’état du transport." : !root.anyPending && !root.batchPending.length ? "Aucune demande de lecture en attente." : "Annulation indisponible pendant une transition du transport ou un arrêt du moteur."
        }
    }
    Dialog {
        id: takeDialog
        objectName: "sceneTakeDialog"
        parent: Overlay.overlay
        modal: true
        anchors.centerIn: parent
        width: Math.min(650, parent.width - 32)
        title: root.performance.review ? "Vérifier la prise de scènes" : "Prises de scènes"
        property var rows: root.performance.regions || []
        property var selected: rows[regionPicker.currentIndex] || null
        readonly property bool reviewing: root.performance.review === true
        readonly property bool idle: !root.performance.busy && !reviewing
        property var loaded: ({})
        function loadSelection() {
            loaded = root.context();
            if (selected) {
                regionStart.text = String(selected.start);
                regionEnd.text = String(selected.end);
                regionPhase.text = String(selected.phase);
                regionRead.checked = selected.enabled;
            }
        }
        onSelectedChanged: if (opened) loadSelection()
        onOpened: loadSelection()
        contentItem: ColumnLayout {
            spacing: 10
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                color: root.tokens.text
                text: takeDialog.reviewing ? "Choisissez une passe. Elle recouvrira le montage uniquement pendant ses régions. Reprenez l’arrangement après validation pour l’écouter." : "Armez puis lancez la lecture et vos scènes. La prise suit ce que joue le moteur. Chaque tour de boucle crée une passe. Les cases Stop ajoutent du silence et la reprise rend la main au montage."
            }
            Label {
                objectName: "sceneTakeStatus"
                textFormat: Text.PlainText
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                color: root.tokens.muted
                text: root.performance.recording && root.performance.armed ? "Enregistrement armé · " + root.performance.count + " régions" : root.performance.detail || root.unavailableReason
                visible: text.length > 0
                Accessible.name: text
            }
            LiteralCombo {
                id: passPicker
                objectName: "sceneTakePass"
                Layout.fillWidth: true
                visible: takeDialog.reviewing
                enabled: !root.performance.busy
                model: root.performance.passes || []
                currentIndex: root.performance.selection || 0
                onActivated: root.send("performance.select", {pass: currentIndex})
                Accessible.name: "Passe de la prise à conserver"
            }
            LiteralCombo {
                id: regionPicker
                objectName: "sceneTakeRegion"
                Layout.fillWidth: true
                visible: takeDialog.rows.length > 0
                model: takeDialog.rows
                onActivated: takeDialog.loadSelection()
                Accessible.name: "Régions de la passe en temps musicaux"
            }
            GridLayout {
                Layout.fillWidth: true
                columns: 4
                visible: takeDialog.selected !== null && !takeDialog.reviewing
                Label { text: "Début" }
                Label { text: "Fin" }
                Label { text: "Phase du clip" }
                Label { text: "Lecture" }
                Ui.TextField {
                    id: regionStart
                    objectName: "sceneTakeStart"
                    Layout.fillWidth: true
                    Accessible.name: "Début en temps"
                    validator: DoubleValidator { locale: "C"; bottom: 0; top: 32000; decimals: 18 }
                }
                Ui.TextField {
                    id: regionEnd
                    objectName: "sceneTakeEnd"
                    Layout.fillWidth: true
                    Accessible.name: "Fin en temps"
                    validator: DoubleValidator { locale: "C"; bottom: 0; top: 32000; decimals: 18 }
                }
                Ui.TextField {
                    id: regionPhase
                    objectName: "sceneTakePhase"
                    Layout.fillWidth: true
                    enabled: takeDialog.selected !== null && !!takeDialog.selected.clip
                    Accessible.name: "Phase initiale du clip en temps"
                    validator: DoubleValidator { locale: "C"; bottom: 0; top: 32000; decimals: 18 }
                }
                Ui.CheckBox {
                    id: regionRead
                    text: "Active"
                    Accessible.name: "Lire cette région"
                }
            }
            RowLayout {
                visible: takeDialog.idle && takeDialog.selected !== null
                Ui.Button {
                    objectName: "sceneTakeEdit"
                    text: "Appliquer"
                    enabled: regionStart.acceptableInput && regionEnd.acceptableInput && regionPhase.acceptableInput && Number(regionEnd.text) > Number(regionStart.text)
                    onClicked: root.send("performance.edit", {id: takeDialog.selected.id, start: Number(regionStart.text), end: Number(regionEnd.text), phase: Number(regionPhase.text), enabled: regionRead.checked}, takeDialog.loaded)
                    Accessible.name: "Appliquer les limites et l’état de la région"
                }
                Ui.Button {
                    objectName: "sceneTakeRemove"
                    text: "Retirer la région"
                    onClicked: root.send("performance.remove", {id: takeDialog.selected.id}, takeDialog.loaded)
                    Accessible.name: "Retirer la région en conservant le clip d’origine"
                }
                Ui.Button {
                    objectName: "sceneTakeToggle"
                    readonly property bool anyActive: takeDialog.rows.some(r => r.enabled)
                    text: anyActive ? "Tout désactiver" : "Tout activer"
                    onClicked: root.send("performance.toggle", {enabled: !anyActive}, takeDialog.loaded)
                    Accessible.name: text + " dans les prises de scènes"
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Ui.Button {
                    objectName: "sceneTakeArm"
                    text: "Armer la prise"
                    visible: takeDialog.idle
                    enabled: root.playbackAvailable
                    accent: true
                    onClicked: {
                        root.send("performance.arm", {});
                        takeDialog.close();
                    }
                    Accessible.name: "Armer la prise de scènes pour la lecture"
                }
                Ui.Button {
                    objectName: "sceneTakeRecover"
                    text: "Récupérer"
                    visible: takeDialog.idle
                    onClicked: root.send("performance.recover", {})
                    Accessible.name: "Récupérer le brouillon de ce projet"
                }
                Ui.Button {
                    objectName: "sceneTakeCommit"
                    text: "Valider la passe"
                    visible: takeDialog.reviewing
                    enabled: root.performance.canCommit === true
                    accent: true
                    onClicked: root.send("performance.commit", {pass: passPicker.currentIndex})
                    Accessible.name: "Appliquer la passe choisie en une édition annulable"
                }
                Ui.Button {
                    objectName: "sceneTakeDiscard"
                    text: "Abandonner…"
                    visible: takeDialog.reviewing && !root.performance.committed
                    enabled: !root.performance.busy
                    onClicked: discardDialog.open()
                    Accessible.name: "Abandonner toutes les passes du brouillon"
                }
                Item { Layout.fillWidth: true }
                Ui.Button {
                    text: "Fermer"
                    onClicked: takeDialog.close()
                    Accessible.name: "Fermer en conservant la prise"
                }
            }
        }
    }
    Dialog {
        id: discardDialog
        parent: Overlay.overlay
        anchors.centerIn: parent
        modal: true
        title: "Abandonner toutes les passes de cette prise ?"
        standardButtons: Dialog.Discard | Dialog.Cancel
        onDiscarded: root.send("performance.discard", {})
    }
    Dialog {
        id: operationDialog
        objectName: "launcherOperationDialog"
        // A selection elsewhere must not replace the target list of a copy
        // already in progress. Resolve it from the captured source clip.
        readonly property var destinations: root.operation === "launcher.copy" ? root.compatibleTracks(root.findClip(root.captured.clip)) : []
        parent: Overlay.overlay
        modal: true
        anchors.centerIn: parent
        width: Math.min(560, parent.width - 32)
        title: ({
                "scene.create": "Créer une scène",
                "scene.identity": "Modifier la scène",
                "scene.remove": "Supprimer la scène et ses clips",
                "launcher.move": "Déplacer dans le lanceur",
                "launcher.copy": "Copier dans le lanceur",
                "launcher.arrange": "Déplacer dans l’arrangement"
            })[root.operation] || "Lanceur"
        contentItem: ColumnLayout {
            Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                color: root.tokens.muted
                text: root.operation === "scene.remove" ? "Supprimer « " + (root.scene ? root.scene.name : "") + " » et tous ses clips en une transaction annulable. Médias originaux conservés." : root.operation === "launcher.copy" ? "Contenu indépendant. Inserts de la piste cible communs ; Isoler + FX sépare les réglages." : root.operation === "launcher.move" ? "Cette instance quitte l’arrangement. Piste, contenu et effets restent identiques." : root.operation === "launcher.arrange" ? "Cette instance quitte le lanceur ; aucun doublon sonore. Choisir sa position absolue en beats." : "Nom et quantification ne lancent aucun clip."
            }
            Ui.TextField {
                id: sceneName
                objectName: "launcherSceneName"
                visible: root.operation === "scene.create" || root.operation === "scene.identity"
                Layout.fillWidth: true
                maximumLength: 512
                Accessible.name: "Nom de scène"
            }
            Ui.ComboBox {
                id: sceneQuantization
                objectName: "launcherQuantization"
                visible: sceneName.visible
                model: ["Immédiat", "Prochaine noire", "Prochaine mesure"]
                Layout.fillWidth: true
                Accessible.name: "Quantification du lancement de cette scène"
            }
            LiteralCombo {
                id: destinationScene
                objectName: "launcherDestinationScene"
                visible: root.operation === "launcher.move" || root.operation === "launcher.copy"
                model: root.scenes
                Layout.fillWidth: true
                Accessible.name: "Scène de destination"
            }
            LiteralCombo {
                id: destinationTrack
                objectName: "launcherDestinationTrack"
                visible: root.operation === "launcher.copy"
                model: operationDialog.destinations
                Layout.fillWidth: true
                Accessible.name: "Piste cible compatible, inserts communs"
            }
            Ui.TextField {
                id: arrangementStart
                objectName: "launcherArrangementStart"
                visible: root.operation === "launcher.arrange"
                Layout.fillWidth: true
                validator: DoubleValidator {
                    bottom: 0
                    top: 216000
                    decimals: 6
                }
                Accessible.name: "Position dans l’arrangement en beats"
            }
            Label {
                textFormat: Text.PlainText
                visible: String(root.project.session) !== root.captured.session || String(root.project.revision) !== root.captured.revision
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: "Projet changé. Annuler et recommencer depuis la révision affichée."
                color: root.tokens.muted
            }
            RowLayout {
                Ui.Button {
                    objectName: "launcherOperationApply"
                    text: root.operation === "scene.remove" ? "Supprimer scène et clips" : "Appliquer"
                    enabled: String(root.project.session) === root.captured.session && String(root.project.revision) === root.captured.revision && (sceneName.visible ? sceneName.text.trim().length > 0 : arrangementStart.visible ? arrangementStart.text.trim().length > 0 && arrangementStart.acceptableInput : true)
                    onClicked: root.applyOperation()
                    Accessible.name: text
                }
                Ui.Button {
                    text: "Annuler"
                    onClicked: operationDialog.close()
                    Accessible.name: "Annuler sans modifier le projet"
                }
            }
        }
        onOpened: if (sceneName.visible)
            sceneName.forceActiveFocus(Qt.TabFocusReason)
    }
}
