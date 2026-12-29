pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "projectShelf"
    required property var tokens
    required property var project
    required property var session
    signal browse()
    property string destination: ""
    property string captured: ""
    property bool saving: false
    property string problem: ""
    readonly property string currentPath: String(project.dir || "")
    readonly property bool pinned: bank.entries.some(p => p.path === currentPath)
    readonly property bool confirming: !!destination
    readonly property bool outdated: captured !== scope()
    readonly property bool ready: !outdated && !session.busy && !session.export_active && !saving
    modal: true
    title: confirming ? "Changer de projet" : "Projets favoris"
    width: Math.min(680, parent.width - 40)
    height: confirming ? 284 : Math.min(486, parent.height - 56)
    padding: 18
    background: Rectangle {
        color: root.tokens.panel
        radius: 7
        border.color: root.tokens.border
    }
    Ui.LocalLibrary {
        id: bank
        session: root.session
        effects: false
        valid: p => !!p && typeof p.path === "string" && p.path.startsWith("/") && p.path.length <= 4096
            && typeof p.name === "string" && p.name.length <= 128
    }

    function scope() {
        return String(project.session) + "/" + String(project.revision);
    }
    function showBookmarks() {
        bank.reload();
        captured = scope();
        destination = "";
        problem = "";
        open();
    }
    function request(path) {
        if (!path || saving)
            return;
        captured = scope();
        destination = path;
        problem = "";
        if (!session.dirty && ready && session.dispatch_checked("project.open", path, 0, 0)) {
            close();
            return;
        }
        if (!session.dirty && ready)
            problem = session.status;
        open();
    }
    function submit(skip) {
        if (!ready || !destination)
            return;
        problem = "";
        if (session.dirty && !skip) {
            saving = true;
            if (!session.dispatch_checked("project.save", "", 0, 0)) {
                saving = false;
                problem = session.status;
            } else {
                Qt.callLater(finishSave);
            }
            return;
        }
        const payload = {session: String(project.session), revision: String(project.revision),
                         dir: destination, skipSave: true};
        if (session.dispatch_checked(skip ? "project.openConfirmed" : "project.open",
                                     skip ? JSON.stringify(payload) : destination, 0, 0))
            close();
        else
            problem = session.status;
    }
    function finishSave() {
        if (!visible || !saving || session.busy)
            return;
        saving = false;
        if (session.dirty || outdated) {
            problem = session.status;
            return;
        }
        submit(false);
    }
    onClosed: saving = false
    Connections {
        target: root.session
        function onBusyChanged() {
            if (root.saving && !root.session.busy)
                Qt.callLater(root.finishSave);
        }
    }
    contentItem: ColumnLayout {
        spacing: 10
        RowLayout {
            Layout.fillWidth: true
            ColumnLayout {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Label {
                    Layout.fillWidth: true
                    font.weight: Font.DemiBold
                    textFormat: Text.PlainText
                    text: root.confirming ? "Ouvrir ce dossier" : root.currentPath ? root.project.name : "Aucun projet actif"
                    elide: Text.ElideRight
                }
                Label {
                    Layout.fillWidth: true
                    textFormat: Text.PlainText
                    elide: Text.ElideMiddle
                    color: root.tokens.muted
                    text: root.confirming ? root.destination : root.currentPath
                }
            }
            Ui.Button {
                objectName: "pinProject"
                visible: !root.confirming
                text: root.pinned ? "Retirer des favoris" : "Ajouter aux favoris"
                enabled: root.ready && !bank.damaged && root.currentPath.startsWith("/")
                         && (root.pinned || (root.session.can_bookmark && bank.entries.length < bank.limit))
                onClicked: bank.update(root.pinned ? bank.entries.filter(p => p.path !== root.currentPath)
                    : [{name: String(root.project.name || "").slice(0, 128), path: root.currentPath}].concat(bank.entries))
            }
        }
        Rectangle { Layout.fillWidth: true; color: root.tokens.border; implicitHeight: 1 }
        ListView {
            id: projects
            objectName: "pinnedProjects"
            visible: !root.confirming
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            activeFocusOnTab: true
            model: bank.entries
            highlightMoveDuration: 0
            ScrollBar.vertical: Ui.ScrollBar {}
            Accessible.name: "Projets favoris sur cet ordinateur"
            function activate() {
                const entry = bank.entries[currentIndex];
                if (entry && root.ready && entry.path !== root.currentPath)
                    root.request(entry.path);
            }
            Keys.onReturnPressed: activate()
            Keys.onEnterPressed: activate()
            Keys.onDeletePressed: if (currentIndex >= 0) bank.update(bank.entries.filter((p, i) => i !== currentIndex))
            delegate: ItemDelegate {
                id: row
                required property var modelData
                required property int index
                readonly property bool isCurrent: modelData.path === root.currentPath
                readonly property bool canOpen: root.ready && !isCurrent
                width: projects.width - 14
                height: 54
                hoverEnabled: true
                highlighted: ListView.isCurrentItem && projects.activeFocus
                activeFocusOnTab: false
                Accessible.name: modelData.name + " " + modelData.path + (isCurrent ? " · ouvert" : "")
                Accessible.description: "Entrée pour ouvrir. Supprimer retire le favori du menu."
                onClicked: if (canOpen) root.request(modelData.path)
                background: Rectangle {
                    color: row.highlighted ? root.tokens.selection : row.hovered ? root.tokens.surface : "transparent"
                    radius: root.tokens.radius
                }
                contentItem: RowLayout {
                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        spacing: 2
                        Label {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                            text: row.modelData.name
                            font.weight: Font.DemiBold
                        }
                        Label {
                            Layout.fillWidth: true
                            elide: Text.ElideMiddle
                            color: root.tokens.muted
                            font.pixelSize: 12
                            textFormat: Text.PlainText
                            text: row.modelData.path
                        }
                    }
                    Label { text: row.isCurrent ? "Ouvert" : "Ouvrir"; color: root.tokens.accent }
                    Ui.Button {
                        text: "Retirer"
                        quiet: true
                        activeFocusOnTab: false
                        Accessible.name: "Retirer " + row.modelData.name + " des favoris"
                        onClicked: bank.update(bank.entries.filter((p, i) => i !== row.index))
                    }
                }
            }
            Label {
                anchors.centerIn: parent
                visible: !projects.count
                color: root.tokens.muted
                text: "Ajoutez le projet actif pour le retrouver ici."
            }
        }
        Label {
            Layout.fillWidth: true
            Layout.fillHeight: root.confirming
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 4
            elide: Text.ElideRight
            color: root.confirming || root.problem || bank.error ? root.tokens.amber : root.tokens.muted
            text: root.outdated ? "Le projet a changé. Rouvrez ce dialogue." : root.problem
                || (root.saving ? "En attente de la sauvegarde sur disque…"
                : root.session.export_active ? "Terminez ou annulez l’export avant de changer de projet."
                : root.session.busy ? "Attendez la fin de l’opération en cours."
                : root.confirming ? (root.session.dirty ? "Le projet actif a des modifications non sauvegardées. Sans sauvegarde, seules les modifications déjà inscrites au journal pourront être récupérées." : "Le projet actuel sera fermé après l’ouverture du dossier.")
                : !root.session.can_bookmark && root.currentPath ? "Sauvegardez ce projet avec Ctrl+S pour pouvoir l’ajouter aux favoris."
                : bank.error || (bank.entries.length >= bank.limit ? "16 favoris. Retirez un favori pour en ajouter un autre."
                : "Les chemins restent sur cet ordinateur. Retirer un favori conserve le projet et ses médias."))
        }
        RowLayout {
            Ui.Button { text: root.confirming ? "Annuler" : "Fermer"; onClicked: root.close() }
            Item { Layout.fillWidth: true }
            Ui.Button {
                visible: !root.confirming
                text: "Parcourir…"
                onClicked: {
                    root.close();
                    root.browse();
                }
            }
            Ui.Button {
                objectName: "openWithoutSave"
                visible: root.confirming && root.session.dirty
                enabled: root.ready
                text: "Ouvrir sans sauvegarder"
                onClicked: root.submit(true)
            }
            Ui.Button {
                objectName: "saveBeforeOpen"
                visible: root.confirming
                enabled: root.ready
                text: root.session.dirty ? "Sauvegarder et ouvrir" : "Ouvrir"
                accent: true
                onClicked: root.submit(false)
            }
        }
    }
}
