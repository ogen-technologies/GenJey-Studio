pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Rectangle {
    id: sidebar
    required property var manager
    readonly property var tokens: manager.tokens
    readonly property string query: normalize(search.text)
    readonly property var results: {
        if (!query)
            return manager.tracks;
        const words = query.split(/\s+/);
        return manager.tracks.filter(t => {
            const effects = t.effects.map(e => manager.effectName(e.program)).join(" ");
            const names = [t.name, manager.kindName(t), t.groupParent ? manager.parentName(t) : "", effects];
            const title = normalize(names.join(" "));
            return words.every(word => title.includes(word));
        });
    }
    readonly property int selectedRow: results.findIndex(t => String(t.id) === manager.selectedTrack)
    color: tokens.panel

    function normalize(text) {
        return text.trim().toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "");
    }
    function focusSearch() {
        search.forceActiveFocus(Qt.ShortcutFocusReason);
        search.selectAll();
    }
    function clearFilter() {
        search.clear();
    }
    function reveal() {
        if (visible && list.count) {
            list.currentIndex = Math.max(0, selectedRow);
            list.positionViewAtIndex(list.currentIndex, ListView.Contain);
        }
    }
    function activate(index) {
        const track = results[index];
        if (!track)
            return;
        manager.send("track.select", {track: String(track.id)});
        if (!manager.split && manager.selectedTrack === String(track.id))
            manager.showInserts();
    }
    function enterList() {
        if (list.count) {
            list.currentIndex = 0;
            list.forceActiveFocus(Qt.TabFocusReason);
        }
    }
    function summary(t) {
        if (query && t.groupParent)
            return manager.parentName(t);
        if (t.kind === "Group") {
            const count = t.groupMembers.length;
            return count + (count > 1 ? " membres" : " membre");
        }
        if (t.kind === "Bus")
            return manager.outputName(t);
        const count = manager.clipCount(t);
        return manager.kindName(t) + " · " + count + (count > 1 ? " clips" : " clip");
    }
    onResultsChanged: Qt.callLater(reveal)
    onSelectedRowChanged: Qt.callLater(reveal)
    onVisibleChanged: if (visible) Qt.callLater(reveal)

    Keys.onShortcutOverride: event => {
        if (search.text && event.key === Qt.Key_Escape)
            event.accepted = true;
    }
    Keys.onEscapePressed: event => {
        event.accepted = !!search.text;
        if (event.accepted) {
            search.clear();
            search.forceActiveFocus(Qt.ShortcutFocusReason);
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 12
        spacing: 8

        Ui.TextField {
            id: search
            objectName: "managerTrackSearch"
            Layout.fillWidth: true
            Layout.preferredHeight: 34
            placeholderText: "Chercher une piste ou un effet"
            leftPadding: 30
            rightPadding: clearSearch.visible ? 32 : 6
            Accessible.name: placeholderText
            Accessible.description: "Flèche bas pour parcourir les résultats. Entrée pour sélectionner."
            Keys.onDownPressed: sidebar.enterList()
            onAccepted: {
                sidebar.enterList();
                sidebar.activate(0);
            }
            Ui.Icon {
                name: "search"
                color: sidebar.tokens.muted
                width: 16
                height: 16
                anchors.left: parent.left
                anchors.leftMargin: 8
                anchors.verticalCenter: parent.verticalCenter
            }
            TrackAction {
                id: clearSearch
                objectName: "managerClearSearch"
                visible: !!search.text
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                glyph: "close"
                hint: "Effacer la recherche"
                onInvoke: {
                    sidebar.clearFilter();
                    search.forceActiveFocus(Qt.ShortcutFocusReason);
                }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: 4
            Label {
                text: "Pistes"
                color: sidebar.tokens.text
                font.weight: Font.DemiBold
            }
            Label {
                font.pixelSize: 12
                text: sidebar.query ? sidebar.results.length + " / " + sidebar.manager.tracks.length
                                    : sidebar.manager.tracks.length + " / " + sidebar.manager.trackCapacity
                color: sidebar.tokens.muted
                Accessible.name: sidebar.query ? sidebar.results.length + " pistes trouvées" : text + " pistes"
            }
            Item { Layout.fillWidth: true }
            Label {
                text: sidebar.width >= 444 ? "Inserts et sortie" : "Effets"
                color: sidebar.tokens.muted
                font.pixelSize: 12
            }
        }
        ListView {
            id: list
            objectName: "managerTrackList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: 2
            activeFocusOnTab: count > 0
            keyNavigationEnabled: true
            boundsBehavior: Flickable.StopAtBounds
            model: sidebar.results
            Accessible.name: "Pistes du projet"
            ScrollBar.vertical: Ui.ScrollBar { id: scroll }
            Keys.onReturnPressed: sidebar.activate(currentIndex)
            Keys.onEnterPressed: sidebar.activate(currentIndex)
            delegate: ItemDelegate {
                id: row
                required property var modelData
                required property int index
                readonly property bool selected: String(modelData.id) === sidebar.manager.selectedTrack
                readonly property int channel: sidebar.query ? sidebar.manager.tracks.findIndex(t => String(t.id) === String(modelData.id)) + 1 : index + 1
                readonly property color tint: sidebar.manager.readableColor(modelData.color)
                readonly property int depth: sidebar.query ? 0 : (modelData.groupDepth || 0)
                readonly property string statusText: modelData.muted ? "Muet" : modelData.familyMute ? "Groupe muet"
                    : modelData.solo ? "Solo" : modelData.effectiveMute ? "Hors écoute" : ""
                objectName: "managerTrack_" + modelData.id
                width: list.width - (scroll.visible ? scroll.width : 0)
                height: 46
                padding: 0
                leftPadding: 9 + depth * 10
                rightPadding: 9
                text: modelData.name
                highlighted: selected
                activeFocusOnTab: false
                hoverEnabled: true
                Accessible.name: "Sélectionner " + sidebar.manager.kindName(modelData) + " " + text
                                 + ", parent " + sidebar.manager.parentName(modelData)
                                 + ", profondeur " + (modelData.groupDepth || 0)
                                 + ", " + sidebar.manager.muteScope(modelData) + (modelData.solo ? ", solo" : "")
                Accessible.description: modelData.soundPath
                Accessible.selected: selected
                onClicked: {
                    list.currentIndex = index;
                    sidebar.activate(index);
                }
                ToolTip.visible: hovered || visualFocus
                ToolTip.delay: 500
                ToolTip.text: text + "\n" + modelData.soundPath
                background: Rectangle {
                    radius: 5
                    color: row.selected ? Qt.tint(sidebar.tokens.panel, Qt.alpha(row.tint, 0.15))
                                        : row.hovered ? sidebar.tokens.surface : "transparent"
                    border.width: 2
                    border.color: list.activeFocus && list.currentIndex === row.index ? sidebar.tokens.accent : "transparent"
                    Rectangle {
                        visible: row.depth > 0
                        x: row.leftPadding - 7
                        width: 1
                        height: parent.height
                        color: sidebar.tokens.border
                    }
                }
                contentItem: RowLayout {
                    spacing: 8
                    Label {
                        visible: row.width > 380
                        Layout.preferredWidth: 29
                        text: String(row.channel).padStart(2, "0")
                        color: row.selected ? row.tint : sidebar.tokens.muted
                        font.pixelSize: 11
                        horizontalAlignment: Text.AlignRight
                    }
                    Rectangle {
                        Layout.preferredWidth: 3
                        Layout.preferredHeight: 26
                        color: row.modelData.color
                        radius: 2
                    }
                    Ui.Icon {
                        name: sidebar.manager.kindIcon(row.modelData)
                        color: row.tint
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        spacing: 1
                        Label {
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                            text: row.text
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                            color: row.selected ? row.tint : sidebar.tokens.text
                            font.weight: Font.DemiBold
                        }
                        Label {
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                            text: row.statusText || sidebar.summary(row.modelData)
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                            color: row.modelData.muted || row.modelData.familyMute ? sidebar.tokens.danger
                                 : row.modelData.solo ? sidebar.tokens.amber : sidebar.tokens.muted
                            font.pixelSize: 11
                        }
                    }
                    Ui.Icon {
                        visible: !!row.modelData.frozen
                        name: "freeze"
                        color: sidebar.tokens.muted
                        Layout.preferredWidth: 15
                        Layout.preferredHeight: 15
                    }
                    ColumnLayout {
                        visible: row.width > 416
                        Layout.preferredWidth: Math.floor(row.width * 0.43)
                        Layout.fillWidth: false
                        Layout.minimumWidth: 0
                        spacing: 2
                        Label {
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                            text: row.modelData.effects.map(e => sidebar.manager.effectName(e.program) + (e.bypassed ? " (off)" : "")).join(" → ") || "Sans insert"
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                            color: row.modelData.effects.length ? sidebar.tokens.text : sidebar.tokens.muted
                            font.pixelSize: 12
                        }
                        Label {
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                            text: "→ " + sidebar.manager.outputName(row.modelData)
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                            color: sidebar.tokens.muted
                            font.pixelSize: 11
                        }
                    }
                    Label {
                        visible: row.width > 416 || row.modelData.effects.length > 0
                        Layout.minimumWidth: 30
                        text: row.modelData.effects.length + " FX"
                        color: row.selected ? row.tint : sidebar.tokens.muted
                        font.pixelSize: 11
                    }
                }
            }
            Label {
                anchors.centerIn: parent
                visible: !list.count
                text: sidebar.query ? "Aucune piste trouvée" : "Aucune piste"
                color: sidebar.tokens.muted
            }
        }
    }
}
