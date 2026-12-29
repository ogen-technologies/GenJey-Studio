pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "sharedChannel"
    required property var controller
    required property var project
    required property var tokens
    signal linked()
    modal: true
    focus: true
    anchors.centerIn: parent
    width: Math.min(584, parent.width - 40)
    height: Math.min(626, parent.height - 52)
    padding: 18
    title: replaceInputs ? "Entrées de la tranche" : "Relier des pistes"
    header: null
    footer: null
    background: Rectangle {
        color: root.tokens.panel
        radius: 9
        border.color: root.tokens.border
    }
    property var captured: ({})
    property var chosen: []
    property string issue: ""
    property bool replaceInputs: false
    readonly property bool stale: captured.session !== String(project.session) || captured.revision !== String(project.revision)
    readonly property var tracks: project.tracks || []
    readonly property var destinations: [{id: "+", name: "Nouvelle tranche partagée"}, {id: "", name: "Master"}]
        .concat(tracks.filter(t => t.kind === "Bus" || t.kind === "Group"))
    readonly property string destination: String(destinations[route.currentIndex]?.id ?? "")
    readonly property bool create: destination === "+"
    readonly property bool full: tracks.length >= (project.trackCapacity || 64)
    readonly property var candidates: tracks.filter(t => String(t.id) !== destination)
    readonly property var shown: candidates.filter(t => String(t.name).toLowerCase().includes(search.text.trim().toLowerCase()))
    readonly property var changes: candidates.filter(t => chosen.includes(String(t.id)) && t.output !== destination)
    readonly property var removed: replaceInputs ? candidates.filter(t => !chosen.includes(String(t.id)) && t.output === destination) : []
    readonly property string summary: {
        if (stale)
            return "Le projet a changé. Rouvrez ce panneau pour mettre à jour les pistes.";
        if (issue)
            return issue;
        if (create && full)
            return "Capacité atteinte. Choisissez une tranche existante.";
        if (replaceInputs && removed.length)
            return removed.length + " piste(s) décochée(s) reviendront au Master.";
        return "Seules les sorties principales changent. Les envois restent en place.";
    }
    function showFor(scope) {
        if (!scope || scope.session !== String(project.session) || scope.revision !== String(project.revision))
            return;
        captured = scope;
        issue = "";
        search.text = "";
        const dest = scope.destination ?? (full ? "" : "+");
        replaceInputs = !!scope.destination && scope.members?.length === 0;
        route.currentIndex = Math.max(0, destinations.findIndex(t => String(t.id) === dest));
        const count = tracks.filter(t => t.kind === "Bus").length;
        busName.text = "Bus " + (count + 1);
        chosen = replaceInputs ? tracks.filter(t => t.output === dest).map(t => String(t.id))
                               : scope.members || (scope.track ? [scope.track] : []);
        open();
        list.positionViewAtBeginning();
    }
    function setChosen(uid, checked) {
        issue = "";
        chosen = checked ? chosen.concat([uid]) : chosen.filter(id => id !== uid);
    }
    function apply() {
        if (!submit.enabled)
            return;
        const request = {
            session: captured.session,
            revision: captured.revision,
            members: chosen,
            destination: create ? "" : destination,
            replace_inputs: replaceInputs
        };
        if (create)
            request.name = busName.text.trim();
        if (!controller.dispatch_checked("routing.batch", JSON.stringify(request), 0, 0)) {
            issue = controller.status;
            return;
        }
        close();
        linked();
    }
    contentItem: ColumnLayout {
        spacing: 10
        RowLayout {
            Ui.Icon { name: "link"; color: root.tokens.accent }
            Label {
                text: root.title
                color: root.tokens.text
                font.pixelSize: 18
                font.weight: Font.DemiBold
                Layout.fillWidth: true
            }
            Ui.IconButton {
                iconName: "close"
                quiet: true
                Accessible.name: "Annuler le routage"
                onClicked: root.close()
            }
        }
        RowLayout {
            Label { text: "Destination"; color: root.tokens.muted }
            TrackDestination {
                id: route
                objectName: "sharedDestination"
                Layout.fillWidth: true
                enabled: !root.replaceInputs
                model: root.destinations
                Accessible.name: "Sortie commune des pistes cochées"
                onActivated: {
                    root.issue = "";
                    root.chosen = root.chosen.filter(id => id !== root.destination);
                }
            }
            Ui.TextField {
                id: busName
                objectName: "sharedName"
                Layout.preferredWidth: 162
                visible: root.create
                maximumLength: 80
                Accessible.name: "Nom du nouveau bus"
                placeholderText: "Nom du bus"
            }
        }
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 50
            color: Qt.alpha(root.tokens.accent, 0.06)
            radius: 5
            RowLayout {
                anchors.fill: parent
                anchors.margins: 10
                Label {
                    text: root.chosen.length + (root.chosen.length === 1 ? " piste" : " pistes")
                    font.weight: Font.DemiBold
                    color: root.tokens.text
                }
                Ui.Icon { name: "send"; color: root.tokens.muted }
                Label {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    text: root.create ? busName.text : route.displayText
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    font.weight: Font.DemiBold
                    color: root.tokens.accent
                }
                Label {
                    visible: !!root.destination
                    text: root.create ? "FX communs" : (root.destinations[route.currentIndex]?.effects?.length || 0) + " FX"
                    color: root.tokens.muted
                }
                Ui.Icon { visible: !!root.destination; name: "right"; color: root.tokens.muted }
                Label {
                    visible: !!root.destination
                    text: root.tracks.find(t => String(t.id) === root.destinations[route.currentIndex]?.output)?.name || "Master"
                    color: root.tokens.text
                    textFormat: Text.PlainText
                    Layout.maximumWidth: 135
                    elide: Text.ElideRight
                }
            }
        }
        RowLayout {
            Ui.TextField {
                id: search
                objectName: "sharedFilter"
                Layout.fillWidth: true
                placeholderText: "Filtrer les pistes"
                Accessible.name: placeholderText
            }
            TrackAction {
                objectName: "sharedSelectSources"
                text: "Toutes les sources"
                hint: "Cocher les pistes audio et instruments visibles, sans les bus ni les groupes"
                onInvoke: {
                    const ids = root.shown.filter(t => t.kind !== "Bus" && t.kind !== "Group").map(t => String(t.id));
                    root.chosen = Array.from(new Set(root.chosen.concat(ids)));
                    root.issue = "";
                }
            }
            TrackAction {
                text: "Aucune"
                onInvoke: {
                    root.chosen = [];
                    root.issue = "";
                }
            }
        }
        ListView {
            id: list
            objectName: "sharedInputs"
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 80
            clip: true
            spacing: 2
            boundsBehavior: Flickable.StopAtBounds
            model: root.shown
            ScrollBar.vertical: Ui.ScrollBar {}
            delegate: Ui.CheckBox {
                id: entry
                required property var modelData
                required property int index
                readonly property string uid: String(modelData.id)
                readonly property string output: root.tracks.find(t => String(t.id) === modelData.output)?.name || "Master"
                objectName: "sharedInput_" + uid
                width: list.width - 14
                height: 40
                leftPadding: 8
                indicator.x: 8
                checked: root.chosen.includes(uid)
                onToggled: root.setChosen(uid, checked)
                Accessible.name: "Relier " + modelData.name + " · Sortie actuelle " + output
                onActiveFocusChanged: if (activeFocus) list.positionViewAtIndex(index, ListView.Contain)
                contentItem: RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 35
                    anchors.rightMargin: 8
                    spacing: 10
                    Rectangle { implicitWidth: 3; implicitHeight: 20; color: entry.modelData.color; radius: 1 }
                    Label {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        text: entry.modelData.name
                        textFormat: Text.PlainText
                        color: root.tokens.text
                        elide: Text.ElideRight
                    }
                    Ui.Icon { name: "send"; color: root.tokens.muted; Layout.preferredWidth: 15; Layout.preferredHeight: 15 }
                    Label {
                        Layout.preferredWidth: 130
                        text: entry.output
                        textFormat: Text.PlainText
                        color: root.tokens.muted
                        elide: Text.ElideRight
                    }
                }
                background: Rectangle {
                    radius: 5
                    color: entry.checked ? Qt.alpha(root.tokens.accent, 0.085) : entry.hovered ? root.tokens.surface : root.tokens.well
                    border.color: entry.visualFocus ? root.tokens.accent : "transparent"
                }
            }
            Label {
                anchors.centerIn: parent
                visible: !list.count
                text: "Aucune piste disponible"
                color: root.tokens.muted
            }
        }
        Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            color: root.stale || root.issue || root.removed.length || (root.create && root.full) ? root.tokens.amber : root.tokens.muted
            text: root.summary
        }
        RowLayout {
            Layout.fillWidth: true
            Ui.Button { text: "Annuler"; quiet: true; onClicked: root.close() }
            Item { Layout.fillWidth: true }
            Ui.Button {
                id: submit
                objectName: "sharedApply"
                text: root.create ? "Créer et relier" : "Appliquer le routage"
                enabled: !root.stale && !!(root.changes.length || root.removed.length)
                    && (!root.create || (!root.full && !!busName.text.trim()))
                accent: true
                onClicked: root.apply()
            }
        }
    }
}
