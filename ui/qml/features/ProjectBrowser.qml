pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Rectangle {
    id: root
    objectName: "projectBrowser"
    required property var tokens
    required property var waveStyle
    required property var waveSession
    readonly property alias waves: waveWindows
    Ui.WaveWindow {
        id: waveWindows
        name: "browser"
        shown: previewWave.visible && previewWave.width > 0
        session: root.waveSession
        project: root.project
        readonly property real extent: previewWave.width * (root.Screen.devicePixelRatio || 1)
        readonly property var detail: root.detail
        onExtentChanged: schedule()
        onDetailChanged: schedule()
        onCollecting: function (targets) {
            if (!detail || !detail.clipFrames)
                return [];
            const item = request(detail, 0, detail.clipFrames, detail.clipFrames / extent, 0);
            if (item)
                targets.push(item);
        }
        onReady: previewWave.windowData = get(detail)
    }
    property var project: ({})
    property var detail: null
    property var selectedTrack: null
    property string selectedClip: ""
    property bool compact: false
    property var requestAudioImport: null
    property alias clipList: clips
    signal action(string id)
    signal selectClip(string id)
    signal clipAction(string id, var payload)
    signal trackSelected(string id)
    signal command(string id, string target, real first, real second)
    signal trackCommand(string id, var payload)
    signal quickEffectsRequested(var anchor, string trackId)
    signal sharedChannelRequested(var scope)
    readonly property bool clipMenuOpen: soundMenu.visible || trackMenu.visible || clips.clipMenuOpen || !!filterBy.popup?.visible || !!orderBy.popup?.visible
    readonly property string keyboardClip: {
        if (clips.visible)
            return clips.keyboardClip;
        let item = soundList.visible && soundList.activeFocus ? soundClips[soundList.currentIndex] : null;
        return item ? String(item.id) : "";
    }
    color: tokens.panel
    Accessible.name: "Bibliothèque du projet " + (project.name || "Nouveau projet")

    readonly property string generation: String(project.session || "")
    onGenerationChanged: if (search && filterBy && orderBy)
        clearSearch(false)
    readonly property bool tracksTab: tabs.currentIndex === 1
    readonly property bool soundsTab: tabs.currentIndex === 2
    readonly property var filters: {
        const fx = [{key: "fx", label: "Avec effets"}, {key: "dry", label: "Sans effet"}];
        const audio = {key: "Audio", label: "Audio"};
        if (tracksTab)
            return [{key: "", label: "Toutes les pistes"}, audio, {key: "Instrument", label: "Instruments"},
                    {key: "Bus", label: "Bus"}, {key: "Group", label: "Groupes"}].concat(fx);
        const types = soundsTab ? [{key: "", label: "Tous les sons"}]
                                : [{key: "", label: "Tous les clips"}, audio, {key: "Notes", label: "Notes MIDI"}];
        return types.concat({key: "selected", label: "Piste sélectionnée", shortLabel: "Piste active"}, fx,
                            {key: "Arrangement", label: "Arrangement", shortLabel: "Arrang."}, {key: "Launcher", label: "Lanceur"});
    }
    readonly property var ordering: tracksTab ? ["Ordre du projet", "Nom", "Nombre d’effets"]
                                               : ["Ordre du projet", "Nom", "Position", "Durée décroissante"]
    readonly property string filter: filters[filterBy.currentIndex]?.key || ""
    readonly property string query: normalize(search.text)
    readonly property var words: query ? query.split(/\s+/) : []
    readonly property bool searching: words.length > 0
    readonly property bool hasFilter: !!filter
    readonly property bool hasSort: orderBy.currentIndex > 0
    readonly property bool modified: search.text.length > 0 || hasFilter || hasSort
    readonly property bool needsText: searching || orderBy.currentIndex === 1
    readonly property var results: [clips, trackList, soundList][tabs.currentIndex] || null

    function normalize(value) {
        return value.trim().toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "");
    }

    // Index only the semantic summaries. Playback polls and keystrokes leave
    // names and effect descriptions intact until the projection changes.
    readonly property var tracksById: {
        const tracks = {};
        const effects = { LowPass: "filtre passe-bas", Drive: "saturation", Delay: "delay",
                          ParametricEq: "eq parametrique egaliseur", MultiEq: "eq parametrique egaliseur 7 bandes", Compressor: "compresseur", Reverb: "reverberation", Reverb2: "reverb 2 reverberation longue", Space: "reverberation space",
                          PingPong: "delay ping-pong echo", Chorus: "chorus stereo modulation", Phaser: "phaser modulation" };
        for (const track of project.tracks || []) {
            const name = normalize(track.name);
            const fx = track.effects.map(e => effects[e.program.kind] || e.program.kind).join(" ");
            tracks[track.id] = {name: name, text: name + " " + fx, count: track.effects.length};
        }
        return tracks;
    }
    readonly property var clipIndex: {
        if (!needsText || tracksTab)
            return {};
        const scenes = {};
        for (const scene of project.scenes || [])
            scenes[scene.id] = normalize(scene.name);
        const index = {};
        for (const clip of project.clipList || []) {
            const track = tracksById[clip.trackId];
            const name = normalize(clip.displayName || clip.trackName);
            const source = clip.context === "Launcher" ? "lanceur " + (scenes[clip.sceneId] || "") : "arrangement";
            const kind = clip.kind === "Audio" ? "audio" : "notes midi";
            index[clip.id] = {name: name, text: [name, track?.text || "", kind, clip.id, source].join(" ")};
        }
        return index;
    }

    function matches(text) {
        return !!text && words.every(word => text.includes(word));
    }
    function compareNames(a, b) {
        return a < b ? -1 : a > b ? 1 : 0;
    }
    readonly property var filteredClips: {
        const source = project.clipList || [];
        if (tracksTab || (!hasFilter && !hasSort && !searching))
            return source;
        const active = filter;
        const index = clipIndex;
        const rows = source.filter(clip => {
            if (active === "selected" && (!selectedTrack || String(clip.trackId) !== String(selectedTrack.id)))
                return false;
            if ((active === "fx" || active === "dry") && !!tracksById[clip.trackId]?.count !== (active === "fx"))
                return false;
            if ((active === "Audio" || active === "Notes") && clip.kind !== active)
                return false;
            if ((active === "Arrangement" || active === "Launcher") && clip.context !== active)
                return false;
            return !searching || matches(index[clip.id]?.text);
        });
        if (orderBy.currentIndex === 1)
            rows.sort((a, b) => compareNames(index[a.id]?.name, index[b.id]?.name));
        else if (orderBy.currentIndex === 2)
            rows.sort((a, b) => a.context === b.context ? (a.context === "Launcher" ? 0 : a.start - b.start)
                                                     : a.context === "Launcher" ? 1 : -1);
        else if (orderBy.currentIndex === 3)
            rows.sort((a, b) => b.length - a.length);
        return rows;
    }
    readonly property var filteredTracks: {
        const source = project.tracks || [];
        if (!tracksTab || (!hasFilter && !hasSort && !searching))
            return source;
        const active = filter;
        const rows = source.filter(track => {
            if (active === "fx" || active === "dry") {
                if (!!track.effects.length !== (active === "fx"))
                    return false;
            } else if (active && track.kind !== active)
                return false;
            return !searching || matches([tracksById[track.id]?.text, track.kind === "Group" ? "groupe" : track.kind.toLowerCase(), track.id].join(" "));
        });
        if (orderBy.currentIndex === 1)
            rows.sort((a, b) => compareNames(tracksById[a.id]?.name, tracksById[b.id]?.name));
        else if (orderBy.currentIndex === 2)
            rows.sort((a, b) => b.effects.length - a.effects.length);
        return rows;
    }
    readonly property var soundClips: filteredClips.filter(c => c.kind === "Audio")

    function clearSearch(focus) {
        search.clear();
        filterBy.currentIndex = 0;
        orderBy.currentIndex = 0;
        if (focus)
            search.forceActiveFocus(Qt.ShortcutFocusReason);
    }
    Keys.onEscapePressed: function (event) {
        event.accepted = !!results && modified && !clipMenuOpen;
        if (event.accepted)
            clearSearch(true);
    }

    function focusSearch() {
        if (!results)
            tabs.currentIndex = 0;
        search.forceActiveFocus(Qt.ShortcutFocusReason);
        search.selectAll();
    }

    // Browsing never changes selection until the musician confirms a result.
    function firstResult(activate) {
        if (!results || !results.count)
            return;
        results.forceActiveFocus(Qt.TabFocusReason);
        if (results === clips) {
            if (activate)
                clips.activate(0);
            else
                clips.moveFocus(0);
        } else {
            results.currentIndex = 0;
            results.positionViewAtBeginning();
            if (activate)
                results.activate(0);
        }
    }

    // Filter the actual models so keyboard navigation and scrolling skip
    // excluded entries, including when a project contains thousands of clips.
    component BrowserList: ListView {
        id: list
        required property bool sounds
        model: sounds ? root.soundClips : root.filteredTracks
        clip: true
        activeFocusOnTab: true
        boundsBehavior: Flickable.StopAtBounds
        keyNavigationEnabled: true
        Accessible.role: Accessible.List
        Accessible.name: sounds ? "Clips audio du projet" : "Pistes du projet"
        Accessible.description: "Parcourez la liste avec les flèches. Entrée sélectionne sans lancer la lecture. Maj+F10 ouvre les actions."
        ScrollBar.vertical: Ui.ScrollBar {
            id: scroll
        }

        function activate(index) {
            if (index < 0 || index >= count)
                return;
            currentIndex = index;
            let id = String(model[index].id);
            if (sounds)
                root.selectClip(id);
            else
                root.trackSelected(id);
        }

        function openMenu(index, point) {
            if (index < 0 || index >= count)
                return;
            const target = model[index];
            currentIndex = index;
            if (sounds)
                soundMenu.openFor(target, root.project, point.x, point.y);
            else if (currentItem)
                trackMenu.openFor(target, point, currentItem);
        }

        Keys.onReturnPressed: activate(currentIndex)
        Keys.onEnterPressed: activate(currentIndex)
        Keys.onPressed: function (event) {
            if (event.key === Qt.Key_Home)
                currentIndex = count ? 0 : -1;
            else if (event.key === Qt.Key_End)
                currentIndex = count - 1;
            else if (currentItem && (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier))))
                openMenu(currentIndex, currentItem.mapToItem(root, 0, currentItem.height));
            else {
                event.accepted = false;
                return;
            }
            event.accepted = true;
        }

        delegate: ItemDelegate {
            id: row
            required property var modelData
            required property int index
            objectName: (list.sounds ? "browserSound_" : "browserTrack_") + modelData.id
            readonly property bool selected: list.sounds ? root.selectedClip === String(modelData.id) : !!root.selectedTrack && String(root.selectedTrack.id) === String(modelData.id)
            width: list.width - (scroll.visible ? scroll.width : 0)
            height: list.sounds && !root.compact ? 46 : 36
            padding: 5
            activeFocusOnTab: false
            hoverEnabled: true
            text: list.sounds ? modelData.displayName || modelData.trackName : modelData.name
            Accessible.role: Accessible.ListItem
            Accessible.name: list.sounds ? "Clip audio " + text + ", piste " + modelData.trackName + ", sélectionner sans audition" : "Piste " + text + ", " + modelData.effects.length + " effets"
            Accessible.focused: list.activeFocus && list.currentIndex === index
            Accessible.onPressAction: list.activate(index)
            ToolTip.visible: hovered && nameLabel.truncated && !root.clipMenuOpen
            ToolTip.text: text
            ToolTip.delay: 450
            onClicked: list.activate(index)

            TapHandler {
                acceptedButtons: Qt.RightButton
                onTapped: function (point, button) {
                    list.forceActiveFocus();
                    list.openMenu(row.index, row.mapToItem(root, point.position.x, point.position.y));
                }
            }

            background: Rectangle {
                radius: root.tokens.radius
                color: row.selected ? root.tokens.surface : row.hovered ? root.tokens.panelRaised : "transparent"
                border.width: list.activeFocus && list.currentIndex === row.index ? 2 : 0
                border.color: root.tokens.accent
            }
            contentItem: RowLayout {
                spacing: 6
                Ui.Icon {
                    name: list.sounds || row.modelData.kind === "Audio" ? "wave" : row.modelData.kind === "Instrument" ? "piano" : "bus"
                    color: list.sounds ? (row.selected ? root.tokens.accent : root.tokens.muted) : row.modelData.color
                    Layout.preferredWidth: 16
                    Layout.preferredHeight: 16
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    spacing: 2
                    Label {
                        id: nameLabel
                        Layout.fillWidth: true
                        text: row.text
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        font.weight: row.selected ? Font.DemiBold : Font.Normal
                        color: root.tokens.text
                    }
                    Label {
                        Layout.fillWidth: true
                        visible: list.sounds && !root.compact
                        text: list.sounds ? clips.summary(row.modelData) : ""
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        color: root.tokens.muted
                        font.pixelSize: 11
                    }
                }
                Label {
                    visible: !list.sounds && !!row.modelData.effects?.length
                    text: list.sounds ? "" : row.modelData.effects.length + " FX"
                    font.pixelSize: 11
                    color: root.tokens.muted
                }
                Ui.IconButton {
                    objectName: (list.sounds ? "browserSoundActions_" : "browserTrackActions_") + row.modelData.id
                    Layout.preferredWidth: 28
                    Layout.preferredHeight: 28
                    padding: 3
                    iconName: "more"
                    flat: true
                    onActiveFocusChanged: if (activeFocus)
                        list.currentIndex = row.index
                    onClicked: list.openMenu(row.index, mapToItem(root, 0, height))
                    Accessible.name: (list.sounds ? "Actions sur le clip audio « " : "Actions sur la piste « ") + row.text + " »"
                    ToolTip.visible: (hovered || visualFocus) && !root.clipMenuOpen
                    ToolTip.text: Accessible.name + " · Maj+F10"
                }
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 8
        spacing: 7

        RowLayout {
            Layout.fillWidth: true
            spacing: 5
            Ui.Icon {
                visible: root.width >= 228
                name: "folder"
                color: root.tokens.accent
                Layout.preferredWidth: 16
                Layout.preferredHeight: 16
            }
            Label {
                text: "Bibliothèque"
                font.weight: Font.DemiBold
                color: root.tokens.text
                Layout.fillWidth: true
                elide: Text.ElideRight
            }
            Ui.Button {
                objectName: "browserImport"
                text: "Importer"
                horizontalPadding: 6
                implicitWidth: contentItem.implicitWidth + 16
                implicitHeight: 28
                onClicked: root.action("project.import")
                Accessible.name: "Importer un son local WAV, MP3 ou FLAC"
                ToolTip.visible: hovered
                ToolTip.text: "Importer des fichiers WAV, MP3 ou FLAC"
            }
        }

        TabBar {
            id: tabs
            objectName: "browserTabs"
            currentIndex: 0
            Layout.fillWidth: true
            implicitWidth: 180
            implicitHeight: 32
            spacing: 0
            onCurrentIndexChanged: {
                if (filterBy && orderBy) {
                    filterBy.currentIndex = 0;
                    orderBy.currentIndex = 0;
                }
            }
            background: null
            Repeater {
                model: ["Clips", "Pistes", "Sons", "Créer"]
                delegate: Ui.TabButton {
                    required property string modelData
                    required property int index
                    width: tabs.width / 4
                    horizontalPadding: 2
                    font.pixelSize: root.width < 230 ? 12 : root.tokens.fontSize
                    text: modelData
                    Accessible.name: ["Liste complète des clips au clavier", "Navigateur des pistes", "Sons du projet", "Instruments et effets"][index]
                }
            }
        }

        Ui.TextField {
            id: search
            objectName: "browserSearch"
            visible: !!root.results
            maximumLength: 256
            Layout.fillWidth: true
            leftPadding: 27
            rightPadding: (clearButton.visible ? 30 : 0) + (resultCount.visible ? resultCount.implicitWidth + 12 : 0)
            placeholderText: ["Chercher un clip", "Chercher une piste", "Chercher un son", ""][tabs.currentIndex] || ""
            Accessible.name: "Recherche locale dans le projet"
            Accessible.description: (root.results ? root.results.count : 0) + " résultats. Flèche bas pour parcourir, Entrée pour sélectionner le premier, Tab pour les filtres et Échap pour tout effacer."
            ToolTip.visible: hovered && !activeFocus
            ToolTip.delay: 450
            ToolTip.text: "Ctrl+F · Cherchez un nom, une scène ou un effet, par exemple « voix reverb ». Entrée sélectionne le premier résultat."
            KeyNavigation.tab: filterBy
            onAccepted: root.firstResult(true)
            Keys.onDownPressed: root.firstResult(false)
            Keys.onEscapePressed: function (event) {
                event.accepted = root.modified;
                if (event.accepted)
                    root.clearSearch(true);
            }
            Ui.Icon {
                anchors.left: parent.left
                anchors.leftMargin: 7
                anchors.verticalCenter: parent.verticalCenter
                width: 15
                height: 15
                name: "search"
                color: search.activeFocus ? root.tokens.accent : root.tokens.muted
            }
            Label {
                id: resultCount
                visible: !search.text || root.width >= 240
                anchors.right: clearButton.visible ? clearButton.left : parent.right
                anchors.rightMargin: 7
                anchors.verticalCenter: parent.verticalCenter
                text: root.results ? root.results.count : 0
                color: root.tokens.muted
                font.pixelSize: 11
            }
            Ui.Button {
                id: clearButton
                objectName: "browserClearSearch"
                visible: root.modified
                anchors.right: parent.right
                anchors.rightMargin: 1
                anchors.verticalCenter: parent.verticalCenter
                width: 28
                height: 28
                padding: 2
                flat: true
                text: "×"
                font.pixelSize: 18
                Accessible.name: "Effacer la recherche, les filtres et le tri"
                ToolTip.visible: hovered
                ToolTip.text: "Tout effacer (Échap)"
                onClicked: root.clearSearch(true)
            }
        }

        RowLayout {
            visible: !!root.results
            Layout.fillWidth: true
            spacing: 5
            Ui.ComboBox {
                id: filterBy
                objectName: "browserFilter"
                Layout.fillWidth: true
                Layout.preferredWidth: 105
                Layout.minimumWidth: 0
                model: root.filters
                textRole: "label"
                font.pixelSize: 12
                Binding {
                    target: filterBy.popup
                    property: "width"
                    value: Math.max(filterBy.width, 188)
                    when: target !== null
                }
                displayText: root.hasFilter ? (root.width < 260 && root.filters[currentIndex]?.shortLabel || currentText) : "Filtres"
                palette.text: root.hasFilter ? root.tokens.accent : root.tokens.muted
                Accessible.name: "Filtrer la bibliothèque"
                Accessible.description: currentText
                ToolTip.visible: (hovered || visualFocus) && !popup.visible
                ToolTip.delay: 450
                ToolTip.text: currentText + (root.hasFilter ? " · Échap réinitialise" : " · Filtrer par type, piste ou effet")
                KeyNavigation.tab: orderBy
            }
            Ui.ComboBox {
                id: orderBy
                objectName: "browserSort"
                Layout.fillWidth: true
                Layout.preferredWidth: 85
                Layout.minimumWidth: 0
                model: root.ordering
                font.pixelSize: 12
                Binding {
                    target: orderBy.popup
                    property: "width"
                    value: Math.max(orderBy.width, 188)
                    when: target !== null
                }
                displayText: !root.hasSort ? "Tri" : currentIndex === 3 ? "Durée ↓" : currentIndex === 2 && root.tracksTab ? "FX ↓" : currentText
                palette.text: root.hasSort ? root.tokens.accent : root.tokens.muted
                Accessible.name: "Trier la bibliothèque"
                Accessible.description: currentText
                ToolTip.visible: (hovered || visualFocus) && !popup.visible
                ToolTip.delay: 450
                ToolTip.text: currentText + (root.hasSort ? " · Échap réinitialise" : " · Trier les résultats")
                KeyNavigation.tab: root.results
            }
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 68
            StackLayout {
                anchors.fill: parent
                currentIndex: tabs.currentIndex
                ClipList {
                    id: clips
                    clips: root.filteredClips
                    project: root.project
                    scenes: root.project.scenes || []
                    tokens: root.tokens
                    selectedClip: root.selectedClip
                    generation: root.generation
                    compact: root.compact
                    onSelect: function (id) {
                        root.selectClip(id);
                    }
                    onClipAction: function (id, payload) {
                        root.clipAction(id, payload);
                    }
                }
                BrowserList {
                    id: trackList
                    objectName: "browserTracks"
                    sounds: false
                }
                BrowserList {
                    id: soundList
                    objectName: "browserSounds"
                    sounds: true
                }
                Ui.ScrollView {
                    id: instruments
                    ColumnLayout {
                        width: instruments.availableWidth
                        spacing: 7
                        Label {
                            text: "Instruments"
                            color: root.tokens.text
                            font.weight: Font.DemiBold
                        }
                        Ui.Button {
                            text: "Synthétiseur"
                            Layout.fillWidth: true
                            onClicked: root.action("instrument.create")
                        }
                        Ui.Button {
                            text: "Échantillonneur…"
                            Layout.fillWidth: true
                            onClicked: root.action("instrument.sampler")
                        }
                        Ui.Button {
                            text: "Drum rack…"
                            Layout.fillWidth: true
                            onClicked: root.action("instrument.drumrack")
                        }
                        Label {
                            Layout.fillWidth: true
                            text: "Chargez un WAV, MP3 ou FLAC dans l’échantillonneur ou sur un pad."
                            wrapMode: Text.Wrap
                            font.pixelSize: 12
                            color: root.tokens.muted
                        }
                        Ui.Button {
                            text: "Table de mixage…"
                            Layout.fillWidth: true
                            onClicked: root.action("track.manager")
                            ToolTip.visible: hovered || visualFocus
                            ToolTip.text: "Ouvrir la table de mixage · F8"
                        }
                    }
                }
            }

            Column {
                anchors.centerIn: parent
                width: parent.width - 12
                spacing: 6
                visible: !!root.results && root.results.count === 0
                Label {
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    text: root.searching || root.hasFilter ? "Aucun résultat" : ["Aucun clip", "Aucune piste", "Aucun son"][tabs.currentIndex] || ""
                    color: root.tokens.text
                    font.weight: Font.DemiBold
                    wrapMode: Text.Wrap
                }
                Label {
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    text: root.searching || root.hasFilter ? "Échap réinitialise la recherche et les filtres." : tabs.currentIndex === 1 ? "Ajoutez une piste audio ou un instrument." : tabs.currentIndex === 2 ? "Déposez un fichier audio ici." : "Les clips du projet apparaîtront ici."
                    font.pixelSize: 12
                    color: root.tokens.muted
                    wrapMode: Text.Wrap
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 5
            Ui.Button {
                text: "+ Audio"
                Layout.fillWidth: true
                onClicked: root.action("track.create_audio")
                Accessible.name: "Créer une piste audio vide"
                ToolTip.visible: hovered
                ToolTip.text: Accessible.name
            }
            Ui.Button {
                objectName: "addSynthButton"
                text: "+ Synthé"
                Layout.fillWidth: true
                onClicked: root.action("instrument.create")
                Accessible.name: "Créer une piste de synthétiseur et son pattern"
                ToolTip.visible: hovered
                ToolTip.text: Accessible.name
            }
        }
        Rectangle {
            visible: !!root.detail && !!root.results && root.height >= 380
            Layout.fillWidth: true
            implicitHeight: previewWave.visible ? Math.min(140, Math.max(92, root.height * 0.19)) : 54
            color: root.tokens.well
            radius: root.tokens.radius
            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 8
                spacing: 4
                Label {
                    id: previewName
                    Layout.fillWidth: true
                    text: root.detail ? root.detail.displayName || root.detail.patternName || "Clip " + root.detail.id : ""
                    color: root.tokens.text
                    font.weight: Font.DemiBold
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                    Accessible.name: "Aperçu du clip sélectionné " + text
                }
                Ui.WaveformCanvas {
                    id: previewWave
                    objectName: "browserWave"
                    waveStyle: root.waveStyle
                    source: root.detail
                    onSourceChanged: windowData = waveWindows.get(root.detail)
                    visible: peaks.length > 0 || !!root.detail?.clipFrames
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    peaks: root.detail ? root.detail.waveform || [] : []
                    waveColor: root.selectedTrack ? root.selectedTrack.color : root.tokens.accent
                    backgroundColor: root.tokens.well
                    gridColor: root.tokens.grid
                    drawGrid: false
                }
                Label {
                    id: previewInfo
                    Layout.fillWidth: true
                    text: previewWave.windowData?.failed ? "Source à vérifier" : root.detail && root.detail.sourceMetadata ? root.detail.sourceMetadata.sampleRate / 1000 + " kHz · " + (root.detail.sourceMetadata.channels === 2 ? "Stéréo" : "Mono") + " · " + root.detail.sourceMetadata.durationSeconds.toLocaleString(Qt.locale("fr_FR"), "f", 3) + " s" : root.detail ? (root.detail.kind === "Audio" ? "Audio" : "Notes") + " · " + clips.durationText(root.detail) : ""
                    color: root.tokens.muted
                    font.pixelSize: 11
                    elide: Text.ElideRight
                }
            }
            HoverHandler {
                id: previewHover
            }
            ToolTip.visible: previewHover.hovered && (previewName.truncated || previewInfo.truncated)
            ToolTip.text: previewName.text + "\n" + previewInfo.text
        }
    }

    Ui.ClipContextMenu {
        id: soundMenu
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
    Ui.ExternalAudioDropArea {
        objectName: "browserAudioDrop"
        anchors.fill: parent
        tokens: root.tokens
        project: root.project
        targetAt: function (x, y) {
            return {
                valid: true,
                track: null,
                start: 0,
                label: "Une nouvelle piste audio par fichier · début du projet"
            };
        }
        requestImport: root.requestAudioImport
    }
}
