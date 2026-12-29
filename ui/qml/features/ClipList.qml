pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import "../components" as Ui

ListView {
    id: root
    objectName: "clipList"
    property var clips: []
    property var scenes: []
    property var tokens
    property var project: ({})
    property string selectedClip: ""
    property string generation: ""
    property bool compact: false
    // Logical focus survives delegate destruction and model refreshes.
    property string focusedClip: ""
    readonly property string keyboardClip: activeFocus && visible && clips.some(c => String(c.id) === focusedClip) ? focusedClip : ""
    signal select(string clip)
    signal clipAction(string id, var payload)
    readonly property bool clipMenuOpen: clipMenu.visible
    readonly property int rowHeight: compact ? 36 : 52
    model: clips
    clip: true
    reuseItems: true
    activeFocusOnTab: true
    keyNavigationEnabled: false
    boundsBehavior: Flickable.StopAtBounds
    Accessible.role: Accessible.List
    Accessible.name: "Clips du projet · " + count
    Accessible.description: "Flèches, Début, Fin et les touches de page déplacent le focus. Entrée sélectionne le clip sans le lancer. Maj+F10 ouvre ses actions."
    ScrollBar.vertical: Ui.ScrollBar {}

    function accessibleRowName(index) {
        if (index < 0 || index >= clips.length)
            return "";
        let clip = clips[index];
        return "Clip " + (clip.displayName || clip.trackName) + ", piste " + clip.trackName + ", " + clip.kind + ", " + contextText(clip) + ", durée " + durationText(clip) + ", clip " + clip.id;
    }
    // Clip starts and lengths are expressed in quarter notes. The displayed
    // position uses the denominator of the current time signature.
    readonly property var meter: String(project.signature || "4/4").split("/")
    readonly property real beatsPerQuarter: Number(meter[1]) / 4
    function durationText(clip) {
        const duration = Number(clip.length) * beatsPerQuarter;
        return (duration > 0 && duration < 0.01 ? "< 0,01" : duration.toLocaleString(Qt.locale("fr_FR"), "f", duration % 1 ? 2 : 0)) + " temps";
    }
    function positionText(clip) {
        const beat = Math.floor(clip.start * beatsPerQuarter);
        const numerator = Number(meter[0]);
        return (Math.floor(beat / numerator) + 1) + "." + (beat % numerator + 1);
    }
    function contextText(clip) {
        if (clip.context !== "Launcher")
            return "Arrangement, mesure et temps " + positionText(clip);
        const scene = scenes.find(s => String(s.id) === String(clip.sceneId));
        return "Lanceur, scène " + (scene ? scene.name : clip.sceneId);
    }
    function summary(clip) {
        const source = clip.displayName && clip.displayName !== clip.trackName ? clip.trackName : clip.kind;
        if (clip.context === "Launcher")
            return source + " · " + contextText(clip);
        return positionText(clip) + " · " + durationText(clip) + " · " + source;
    }
    function openClipMenu(index, x, y) {
        if (index < 0 || index >= clips.length)
            return;
        const target = clips[index];
        moveFocus(index);
        clipMenu.openFor(target, project, x, y);
    }
    function restoreFocus() {
        let index = clips.findIndex(clip => String(clip.id) === focusedClip);
        if (index < 0)
            index = Math.min(Math.max(currentIndex, 0), clips.length - 1);
        currentIndex = index;
        focusedClip = index >= 0 ? String(clips[index].id) : "";
    }
    function moveFocus(index) {
        if (!clips.length)
            return;
        currentIndex = Math.max(0, Math.min(index, clips.length - 1));
        focusedClip = String(clips[currentIndex].id);
        positionViewAtIndex(currentIndex, ListView.Contain);
    }
    function activate(index) {
        if (index < 0 || index >= clips.length)
            return;
        forceActiveFocus();
        moveFocus(index);
        root.select(focusedClip);
    }
    onClipsChanged: Qt.callLater(restoreFocus)
    onGenerationChanged: {
        focusedClip = "";
        currentIndex = -1;
        Qt.callLater(restoreFocus);
    }
    function handleNavigation(event) {
        switch (event.key) {
        case Qt.Key_Up:
            moveFocus(currentIndex - 1);
            break;
        case Qt.Key_Down:
            moveFocus(currentIndex + 1);
            break;
        case Qt.Key_Home:
            moveFocus(0);
            break;
        case Qt.Key_End:
            moveFocus(count - 1);
            break;
        case Qt.Key_PageUp:
            moveFocus(currentIndex - Math.max(1, Math.floor(height / rowHeight)));
            break;
        case Qt.Key_PageDown:
            moveFocus(currentIndex + Math.max(1, Math.floor(height / rowHeight)));
            break;
        case Qt.Key_Menu:
            openClipMenu(currentIndex, Math.max(0, width - 44), Math.max(0, Math.min(height - rowHeight, currentIndex * rowHeight - contentY)));
            break;
        case Qt.Key_F10:
            if (!(event.modifiers & Qt.ShiftModifier)) {
                event.accepted = false;
                return;
            }
            openClipMenu(currentIndex, Math.max(0, width - 44), Math.max(0, Math.min(height - rowHeight, currentIndex * rowHeight - contentY)));
            break;
        case Qt.Key_Return:
        case Qt.Key_Enter:
            activate(currentIndex);
            break;
        default:
            event.accepted = false;
            return;
        }
        event.accepted = true;
    }

    Keys.onPressed: function (event) {
        root.handleNavigation(event);
    }

    Ui.ClipContextMenu {
        id: clipMenu
        parent: root
        tokens: root.tokens
        project: root.project
        onAction: function (id, payload) {
            root.clipAction(id, payload);
        }
    }

    delegate: ItemDelegate {
        id: row
        required property var modelData
        required property int index
        objectName: "clipListRow"
        width: root.width
        height: root.rowHeight
        activeFocusOnTab: false
        Keys.onPressed: function (event) {
            root.handleNavigation(event);
        }
        Accessible.role: Accessible.ListItem
        Accessible.name: root.accessibleRowName(index)
        Accessible.description: "Sélectionner et ouvrir le contexte de ce clip sans lancer ni armer une piste."
        Accessible.focused: root.activeFocus && root.currentIndex === index
        Accessible.onPressAction: root.activate(index)
        onClicked: root.activate(index)
        hoverEnabled: true
        ToolTip.visible: hovered && !actions.hovered && !root.clipMenuOpen
        ToolTip.delay: 650
        ToolTip.text: root.accessibleRowName(index)
        contentItem: Item {
            implicitHeight: root.rowHeight - 12
            Column {
                anchors.left: parent.left
                anchors.right: actions.left
                anchors.rightMargin: 6
                anchors.verticalCenter: parent.verticalCenter
                spacing: 3
                Text {
                    width: parent.width
                    textFormat: Text.PlainText
                    text: row.modelData.displayName || row.modelData.trackName
                    color: root.tokens.text
                    font.pixelSize: root.tokens.fontSize
                    elide: Text.ElideRight
                }
                Text {
                    width: parent.width
                    visible: !root.compact
                    textFormat: Text.PlainText
                    text: root.summary(row.modelData)
                    color: root.tokens.muted
                    font.pixelSize: 11
                    elide: Text.ElideRight
                }
            }
            Ui.IconButton {
                id: actions
                objectName: "clipListActions_" + row.modelData.id
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                width: 28
                height: 28
                padding: 3
                iconName: "more"
                flat: true
                onActiveFocusChanged: if (activeFocus)
                    root.moveFocus(row.index)
                onClicked: {
                    let at = mapToItem(root, 0, height);
                    root.openClipMenu(row.index, at.x, at.y);
                }
                Accessible.name: "Actions sur le clip « " + (row.modelData.displayName || row.modelData.trackName) + " »"
                ToolTip.visible: (hovered || visualFocus) && !root.clipMenuOpen
                ToolTip.text: Accessible.name + " · Maj+F10"
            }
        }
        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: function (point, button) {
                root.forceActiveFocus();
                let at = row.mapToItem(root, point.position.x, point.position.y);
                root.openClipMenu(row.index, at.x, at.y);
            }
        }
        background: Rectangle {
            color: root.selectedClip === String(row.modelData.id) ? root.tokens.surface : row.hovered ? root.tokens.panelRaised : root.tokens.panel
            border.width: root.activeFocus && root.currentIndex === row.index ? 2 : 0
            border.color: root.tokens.accent
            Rectangle {
                width: 3
                height: parent.height
                color: root.tokens.accent
                visible: root.selectedClip === String(row.modelData.id)
            }
        }
    }
}
