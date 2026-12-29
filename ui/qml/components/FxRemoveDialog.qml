pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "." as Ui

Dialog {
    id: root
    required property var tokens
    required property var project
    required property var track
    required property var catalog
    signal confirmed(string deviceId)
    parent: Overlay.overlay
    anchors.centerIn: parent
    width: Math.min(408, parent.width - 24)
    modal: true
    focus: true
    title: "Retirer l’effet ?"
    readonly property string context: track ? [project.session, project.revision, track.id].join("/") : ""
    property string captured: ""
    property string device: ""
    property string warning: ""
    onContextChanged: if (visible && context !== captured) close()
    onOpened: keep.forceActiveFocus(Qt.ShortcutFocusReason)

    function request(effect) {
        if (!track || track.frozen || !effect)
            return;
        const id = String(effect.id);
        const losses = [];
        if ((track.localAutomation || []).some(lane => String(lane.device) === id))
            losses.push("la courbe d’automation");
        if (effect.sidechain && effect.sidechain.source)
            losses.push("le routage sidechain");
        if (!losses.length) {
            confirmed(id);
            return;
        }
        captured = context;
        device = id;
        warning = "Retirer « " + catalog[effect.program.kind].title + " » de " + track.name
            + " supprimera aussi " + losses.join(" et ") + " de cet insert.";
        open();
    }

    background: Rectangle {
        color: root.tokens.panel
        radius: root.tokens.radius
        border.color: root.tokens.border
    }
    contentItem: ColumnLayout {
        spacing: 16
        Label {
            Layout.fillWidth: true
            color: root.tokens.text
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            text: root.warning
        }
        RowLayout {
            Layout.alignment: Qt.AlignRight
            Ui.Button {
                id: keep
                text: "Annuler"
                onClicked: root.close()
            }
            Ui.Button {
                objectName: root.visible ? "fxRemoveConfirm" : ""
                text: "Retirer l’effet"
                palette.buttonText: root.tokens.danger
                enabled: root.captured !== "" && root.context === root.captured
                onClicked: {
                    root.close();
                    if (root.context === root.captured)
                        root.confirmed(root.device);
                }
            }
        }
    }
}
