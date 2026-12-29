pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Rectangle {
    id: bar
    required property var manager
    readonly property var tokens: manager.tokens
    readonly property bool compact: width < 1056
    color: tokens.panelRaised
    implicitHeight: 48

    // Delegate dragging and snapping to the compositor, including on Wayland.
    MouseArea {
        objectName: "managerHeader"
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton
        cursorShape: Qt.SizeAllCursor
        onPressed: bar.forceActiveFocus(Qt.MouseFocusReason)
        onPositionChanged: if (pressed) bar.manager.startSystemMove()
        onDoubleClicked: bar.manager.toggleMaximized()
    }
    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: 14
        anchors.rightMargin: 8
        spacing: 4
        Ui.Icon {
            name: "mixer"
            color: bar.tokens.accent
        }
        Label {
            Layout.leftMargin: 4
            Layout.rightMargin: bar.compact ? 6 : 14
            text: "Pistes et effets"
            font.pixelSize: 15
            font.weight: Font.DemiBold
            color: bar.tokens.text
        }
        TrackAction {
            objectName: "managerConsoleTab"
            text: bar.compact ? "Console" : "Console   F8"
            highlighted: !bar.manager.organization && bar.manager.listShown
            ink: highlighted ? bar.tokens.accent : bar.tokens.muted
            Accessible.role: Accessible.PageTab
            Accessible.selected: highlighted
            hint: "Afficher les tranches de mixage (F8)"
            onInvoke: bar.manager.showConsole()
        }
        TrackAction {
            objectName: "managerOrganizationTab"
            text: bar.compact ? "Pistes" : "Organisation"
            highlighted: bar.manager.organization && bar.manager.listShown
            ink: highlighted ? bar.tokens.accent : bar.tokens.muted
            Accessible.role: Accessible.PageTab
            Accessible.selected: highlighted
            hint: "Rechercher et organiser les pistes (Ctrl+F)"
            onInvoke: bar.manager.showBrowser(false)
        }
        TrackAction {
            objectName: "managerToggleRight"
            glyph: "rightPanel"
            text: "Inserts"
            highlighted: bar.manager.insertsShown
            ink: highlighted ? bar.tokens.accent : bar.tokens.text
            hint: (highlighted ? "Masquer" : "Afficher") + " les réglages et les effets (F4)"
            Accessible.checkable: true
            Accessible.checked: highlighted
            onInvoke: bar.manager.toggleInserts()
        }
        Label {
            objectName: "managerStatus"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            Layout.leftMargin: 8
            Layout.rightMargin: 8
            horizontalAlignment: Text.AlignHCenter
            textFormat: Text.PlainText
            readonly property bool showPath: !!bar.manager.track && (!bar.manager.status
                || bar.manager.status === "Projet ouvert" || bar.manager.status.startsWith("Révision ") || bar.manager.status.startsWith("Transport appliqué"))
            text: showPath ? bar.manager.track.name + "  →  " + bar.manager.outputName(bar.manager.track) : bar.manager.status
            color: showPath ? bar.manager.trackTint : bar.tokens.muted
            font.pixelSize: 12
            elide: Text.ElideMiddle
            Accessible.name: showPath ? "Trajet du son, " + text : "Résultat de la commande, " + text
            HoverHandler { id: statusHover }
            ToolTip.visible: statusHover.hovered && (truncated || showPath)
            ToolTip.text: showPath ? bar.manager.effectScope() + "\n" + bar.manager.status : text
        }
        TrackAction {
            objectName: "managerTransport"
            glyph: bar.manager.playing ? "stop" : "play"
            hint: bar.manager.playing ? "Arrêter et revenir au départ de la lecture (Espace)" : "Lire depuis le curseur (Espace)"
            ink: bar.tokens.accent
            highlighted: bar.manager.playing
            onInvoke: bar.manager.routeSpace()
        }
        TrackAction {
            objectName: "managerUndo"
            glyph: "undo"
            hint: "Annuler la dernière modification (Ctrl+Z)"
            enabled: !!bar.manager.project.canUndo
            contextKey: bar.manager.editContext
            onInvoke: bar.manager.command("edit.undo", "", 0, 0)
        }
        TrackAction {
            objectName: "managerRedo"
            glyph: "redo"
            hint: "Rétablir la modification (Ctrl+Maj+Z)"
            enabled: !!bar.manager.project.canRedo
            contextKey: bar.manager.editContext
            onInvoke: bar.manager.command("edit.redo", "", 0, 0)
        }
        TrackAction {
            objectName: "managerWorkspace"
            glyph: "wave"
            text: bar.compact ? "" : "Projet"
            hint: "Ramener la fenêtre du projet au premier plan"
            onInvoke: bar.manager.workspaceRequested()
        }
        Rectangle {
            Layout.leftMargin: 4
            Layout.rightMargin: 4
            implicitHeight: 20
            implicitWidth: 1
            color: bar.tokens.border
        }
        TrackAction {
            objectName: "managerMinimize"
            glyph: "windowMinimize"
            hint: "Réduire le mixeur"
            onInvoke: bar.manager.showMinimized()
        }
        TrackAction {
            objectName: "managerMaximize"
            readonly property bool maximized: bar.manager.visibility === Window.Maximized
            glyph: maximized ? "windowRestore" : "windowMaximize"
            hint: maximized ? "Restaurer la taille du mixeur" : "Agrandir le mixeur"
            onInvoke: bar.manager.toggleMaximized()
        }
        TrackAction {
            objectName: "managerClose"
            glyph: "windowClose"
            hint: "Fermer Pistes et effets (Échap)"
            ink: hovered ? bar.tokens.danger : bar.tokens.text
            onInvoke: bar.manager.close()
        }
    }
}
