pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "." as Ui

Rectangle {
    id: root
    required property var tokens
    required property bool bladeMode
    required property bool following
    required property bool expanded
    required property bool canSplit
    required property bool audioSelected
    property string syncProblem: audioSelected ? "" : "Sélectionnez le titre entrant dans l’arrangement."
    required property bool canUndo
    required property bool canRedo
    required property bool looping
    required property real beatsPerBar
    required property string hint
    property int stepIndex: 0
    property int lastGrid: 2
    readonly property real snapBeats: [0, beatsPerBar, 1, 0.5, 0.25, 0.125, 1 / 3, 1 / 6][stepIndex]
    signal action(string command)
    function toggleGrid() {
        stepIndex = stepIndex === 0 ? lastGrid : 0;
    }
    function chooseStep(i) {
        stepIndex = i;
        if (i > 0)
            lastGrid = i;
    }
    color: tokens.ruler
    implicitHeight: 36

    component Tool: Ui.IconButton {
        id: tool
        required property string explanation
        property bool stateful: false
        implicitWidth: 30
        implicitHeight: 28
        horizontalPadding: 4
        padding: 4
        flat: !accent
        iconColor: accent ? root.tokens.background : root.tokens.text
        contentItem: Item {
            Row {
                anchors.centerIn: parent
                spacing: 4
                Ui.Icon {
                    width: 18
                    height: 18
                    name: tool.iconName
                    color: tool.iconColor
                    Accessible.ignored: true
                }
                Text {
                    visible: !!tool.text
                    text: tool.text
                    textFormat: Text.PlainText
                    height: 18
                    verticalAlignment: Text.AlignVCenter
                    font: tool.font
                    color: tool.iconColor
                    Accessible.ignored: true
                }
            }
        }
        ToolTip.visible: hovered || visualFocus
        ToolTip.delay: 350
        ToolTip.text: explanation
        Accessible.name: explanation
        Accessible.checkable: stateful
        Accessible.checked: stateful && accent
    }
    component Divider: Rectangle {
        Layout.preferredHeight: 18
        Layout.leftMargin: 2
        Layout.rightMargin: 2
        implicitWidth: 1
        color: root.tokens.border
    }
    // A disabled control cannot receive hover. Keep its prerequisite available
    // on the containing item, without intercepting clicks or keyboard focus.
    component ActionSlot: Item {
        required property Ui.Button button
        implicitWidth: button.implicitWidth
        implicitHeight: button.implicitHeight
        HoverHandler {
            id: slotHover
        }
        ToolTip.visible: slotHover.hovered || button.visualFocus
        ToolTip.delay: 350
        ToolTip.text: button.Accessible.description || button.Accessible.name
    }
    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: 5
        anchors.rightMargin: 5
        spacing: root.width < 720 ? 2 : 4
        Tool {
            objectName: "moveToolButton"
            iconName: "pointer"
            text: root.width >= 884 ? "Déplacer" : ""
            implicitWidth: text ? 96 : 30
            stateful: true
            accent: !root.bladeMode
            explanation: "Déplacer les clips · Ctrl+clic pour grouper · Ctrl+glisser pour copier"
            onClicked: root.action("arrange.pointer")
        }
        Tool {
            objectName: "bladeToolButton"
            iconName: "scissors"
            text: root.width >= 640 ? "Ciseaux" : ""
            implicitWidth: text ? 85 : 30
            stateful: true
            accent: root.bladeMode
            explanation: "Ciseaux · Cliquez dans un clip audio pour le couper · B · Échap pour quitter"
            onClicked: root.action("arrange.blade")
        }
        ActionSlot {
            button: split
            Ui.Button {
                id: split
                objectName: "splitCursorButton"
                anchors.fill: parent
                implicitWidth: root.width >= 682 ? 88 : 66
                implicitHeight: 28
                horizontalPadding: 6
                text: root.width >= 682 ? "Couper · S" : "Couper"
                enabled: root.canSplit
                onClicked: root.action("clip.splitCursor")
                Accessible.name: "Couper à la tête de lecture · S"
                Accessible.description: enabled ? "" : "Sélectionnez un clip audio et cliquez sur la règle dans le clip, hors des fondus.\nAppuyez sur S pour couper à cet endroit."
            }
        }
        Divider {}
        Ui.Button {
            objectName: "toggleSnapGrid"
            visible: root.width >= 804
            implicitWidth: 54
            implicitHeight: 28
            horizontalPadding: 4
            text: "Grille"
            highlighted: root.snapBeats > 0
            flat: !highlighted
            Accessible.checkable: true
            Accessible.checked: highlighted
            Accessible.name: (highlighted ? "Désactiver" : "Réactiver") + " le magnétisme · G"
            ToolTip.visible: hovered || visualFocus
            ToolTip.delay: 350
            ToolTip.text: Accessible.name
            onClicked: root.action("arrange.snap")
        }
        Ui.ComboBox {
            id: grid
            objectName: "snapGrid"
            implicitWidth: 110
            implicitHeight: 28
            model: ["Libre", "Mesure", "Noire", "Croche", "1/16", "1/32", "Triolet 1/8", "Triolet 1/16"]
            currentIndex: root.stepIndex
            onActivated: function (index) {
                root.chooseStep(index);
            }
            Accessible.name: "Grille de montage"
            ToolTip.visible: hovered || visualFocus
            ToolTip.delay: 350
            ToolTip.text: "Magnétisme · G pour basculer · Maj pour suspendre"
        }
        Divider {}
        ActionSlot {
            button: crossfade
            Ui.Button {
                id: crossfade
                objectName: "crossfadeButton"
                anchors.fill: parent
                text: "Enchaîner"
                implicitHeight: 28
                implicitWidth: 84
                horizontalPadding: 6
                enabled: root.audioSelected
                onClicked: root.action("clip.crossfade")
                Accessible.name: "Enchaîner ce clip avec le précédent, bout à bout ou avec un fondu"
                Accessible.description: enabled ? "" : "Sélectionnez le second clip audio à enchaîner."
            }
        }
        ActionSlot {
            button: sync
            Ui.Button {
                id: sync
                objectName: "syncButton"
                anchors.fill: parent
                text: root.width >= 744 ? "Synchroniser" : "Sync"
                implicitWidth: root.width >= 744 ? 104 : 50
                implicitHeight: 28
                horizontalPadding: 6
                enabled: !root.syncProblem
                onClicked: root.action("arrange.sync")
                Accessible.name: "Synchroniser deux morceaux, caler les temps et écouter la transition"
                Accessible.description: root.syncProblem
            }
        }
        Tool {
            objectName: "loopRangeButton"
            iconName: "loop"
            stateful: true
            accent: root.looping
            enabled: root.audioSelected || root.looping
            explanation: root.looping ? "Désactiver la boucle · Ctrl+L" : "Boucler la sélection audio ou le clip · Ctrl+L"
            onClicked: root.action("transport.loopSelection")
        }
        Tool {
            objectName: "followPlaybackButton"
            iconName: "follow"
            stateful: true
            accent: root.following
            explanation: "Suivre la tête de lecture · F"
            onClicked: root.action("arrange.follow")
        }
        Label {
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            Layout.leftMargin: 4
            textFormat: Text.PlainText
            elide: Text.ElideRight
            text: width >= 225 ? root.hint : ""
            color: root.bladeMode ? root.tokens.amber : root.tokens.muted
            font.pixelSize: 12
        }
        Tool {
            objectName: "quickUndo"
            iconName: "undo"
            enabled: root.canUndo
            explanation: "Annuler · Ctrl+Z"
            onClicked: root.action("edit.undo")
        }
        Tool {
            objectName: "quickRedo"
            iconName: "redo"
            enabled: root.canRedo
            explanation: "Rétablir · Ctrl+Maj+Z"
            onClicked: root.action("edit.redo")
        }
        Divider {}
        Tool {
            objectName: "expandArrangementButton"
            iconName: "expand"
            stateful: true
            accent: root.expanded
            explanation: (root.expanded ? "Restaurer" : "Agrandir") + " l’arrangement · F4"
            onClicked: root.action("arrange.focus")
        }
    }
}
