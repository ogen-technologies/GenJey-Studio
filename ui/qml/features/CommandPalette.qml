pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "commandPalette"
    required property var commands
    required property var tokens
    required property var controller
    signal execute(string command)

    modal: true
    width: Math.min(646, parent.width - 40)
    height: Math.min(484, parent.height - 40)
    title: "Commandes"
    padding: 14
    header: Item {}
    background: Rectangle {
        color: root.tokens.panel
        radius: 8
        border.color: root.tokens.border
    }
    function normalize(value) {
        return value.trim().toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "");
    }
    readonly property string query: normalize(search.text)
    readonly property var matches: {
        if (!query || !visible)
            return commands;
        const words = query.split(/\s+/);
        let direct = [], related = [];
        for (const command of commands) {
            const name = normalize(command.label);
            const key = normalize(command.shortcut);
            const details = normalize(command.category + " " + command.explanation);
            if (name.includes(query) || key === query)
                direct.push(command);
            else if (words.every(word => name.includes(word) || details.includes(word) || key.includes(word)))
                related.push(command);
        }
        return direct.concat(related);
    }
    function select(delta) {
        if (matches.length) {
            results.currentIndex = Math.max(0, Math.min(matches.length - 1, results.currentIndex + delta));
            results.positionViewAtIndex(results.currentIndex, ListView.Contain);
        }
    }
    function run(command) {
        if (!command || !controller.available(command.id))
            return;
        const id = command.id;
        close();
        execute(id);
    }
    onOpened: {
        search.clear();
        results.currentIndex = -1;
        results.positionViewAtBeginning();
        search.forceActiveFocus(Qt.ShortcutFocusReason);
    }

    contentItem: ColumnLayout {
        spacing: 10
        RowLayout {
            Layout.fillWidth: true
            Ui.TextField {
                id: search
                objectName: "commandSearch"
                Layout.fillWidth: true
                implicitHeight: 38
                placeholderText: "Rechercher une commande ou un raccourci…"
                Accessible.name: "Recherche de commande"
                Accessible.description: "Flèches pour parcourir, Entrée pour lancer et Échap pour fermer."
                onAccepted: root.run(root.matches[results.currentIndex])
                Keys.onUpPressed: root.select(-1)
                Keys.onDownPressed: root.select(1)
                Keys.onPressed: function (event) {
                    if (event.key === Qt.Key_PageUp || event.key === Qt.Key_PageDown) {
                        root.select(event.key === Qt.Key_PageUp ? -6 : 6);
                        event.accepted = true;
                    }
                }
            }
            Ui.Button {
                text: "Fermer"
                quiet: true
                onClicked: root.close()
                Accessible.name: "Fermer les commandes · Échap"
            }
        }
        ListView {
            id: results
            objectName: "commandResults"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: root.matches
            boundsBehavior: Flickable.StopAtBounds
            highlightMoveDuration: 0
            ScrollBar.vertical: Ui.ScrollBar {}
            onModelChanged: {
                currentIndex = root.query && root.matches.length ? 0 : -1;
                positionViewAtBeginning();
            }
            delegate: ItemDelegate {
                id: row
                required property var modelData
                required property int index
                width: results.width - 16
                height: 54
                objectName: modelData.id === "clip.properties" ? "clipPropertiesCommand"
                    : modelData.id === "clip.move" ? "clipMoveCommand"
                    : modelData.id.indexOf("device.") === 0 ? "command_" + modelData.id : "commandRow"
                enabled: root.controller.available(modelData.id)
                opacity: enabled ? 1 : 0.62
                highlighted: ListView.isCurrentItem
                hoverEnabled: true
                Accessible.name: modelData.label + " " + modelData.shortcut
                Accessible.description: modelData.explanation
                onClicked: root.run(modelData)
                background: Rectangle {
                    radius: root.tokens.radius
                    color: row.highlighted ? root.tokens.selection : row.hovered ? root.tokens.surface : "transparent"
                    border.color: row.visualFocus ? root.tokens.accent : "transparent"
                }
                contentItem: RowLayout {
                    spacing: 12
                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        spacing: 2
                        Label {
                            Layout.fillWidth: true
                            font.weight: Font.DemiBold
                            text: row.modelData.label
                            elide: Text.ElideRight
                        }
                        Label {
                            Layout.fillWidth: true
                            font.pixelSize: 12
                            color: root.tokens.muted
                            text: row.modelData.category + "  ·  " + row.modelData.explanation
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                        }
                    }
                    Label {
                        visible: text.length > 0
                        color: root.tokens.accent
                        text: row.modelData.shortcut
                    }
                }
                ToolTip.visible: hovered
                ToolTip.delay: 700
                ToolTip.text: modelData.explanation
            }
            Label {
                anchors.centerIn: parent
                visible: !results.count
                color: root.tokens.muted
                text: "Aucune commande trouvée"
            }
        }
        Label {
            color: root.tokens.muted
            font.pixelSize: 12
            text: results.count + (results.count > 1 ? " commandes" : " commande") + "    ·    ↑ ↓ Parcourir    ·    Entrée Exécuter    ·    Échap Fermer"
        }
    }
}
