pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: group
    required property var manager
    readonly property var tokens: manager.tokens
    objectName: "trackGroupDialog"
    parent: Overlay.overlay
    anchors.centerIn: parent
    title: "Regrouper les pistes"
    modal: true
    focus: true
    padding: 18
    width: Math.min(620, parent.width - 32)
    height: Math.min(600, parent.height - 70)
    background: Rectangle {
        color: group.tokens.panel
        radius: 8
        border.color: group.tokens.border
    }

    property string captured: ""
    property var chosenMembers: []
    readonly property string contextKey: [manager.project.session, manager.project.revision].join("/")
    readonly property var chosenTracks: manager.tracks.filter(t => chosenMembers.includes(String(t.id)))
    readonly property string chosenParent: chosenTracks.length ? String(chosenTracks[0].groupParent || "") : ""
    readonly property var outputs: [{id: "", name: "Master — sortie stéréo"}].concat(
        manager.tracks.filter(t => t.kind === "Bus" || t.kind === "Group"))

    function choose(id, enabled) {
        const next = chosenMembers.filter(value => value !== id);
        if (enabled)
            next.push(id);
        chosenMembers = next;
    }
    function create() {
        if (contextKey !== captured)
            return;
        manager.send("track.create_group", {
            name: groupName.text,
            members: chosenMembers,
            routing: groupRouting.currentIndex === 0 ? "Preserve" : "RouteMemberMains",
            destination: String(outputs[groupOutput.currentIndex].id)
        });
    }
    onContextKeyChanged: if (visible && contextKey !== captured) close()
    onAboutToShow: {
        captured = contextKey;
        chosenMembers = [];
        groupName.text = "Groupe";
        groupRouting.currentIndex = 0;
        groupOutput.currentIndex = 0;
        groupMembers.positionViewAtBeginning();
    }
    onOpened: {
        groupName.forceActiveFocus(Qt.ShortcutFocusReason);
        groupName.selectAll();
    }

    contentItem: ColumnLayout {
        spacing: 10
        RowLayout {
            Label {
                text: "Nom"
                color: group.tokens.muted
            }
            Ui.TextField {
                id: groupName
                objectName: "newGroupName"
                Layout.fillWidth: true
                maximumLength: 512
                Accessible.name: "Nom du nouveau groupe"
            }
        }
        Label {
            text: "Choisissez des pistes du même parent. Les sous-groupes restent intacts."
            color: group.tokens.muted
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        ListView {
            id: groupMembers
            objectName: "groupMembersList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            model: group.manager.tracks
            ScrollBar.vertical: Ui.ScrollBar { id: scroll }
            delegate: Ui.CheckBox {
                id: member
                required property var modelData
                required property int index
                objectName: "groupMember_" + modelData.id
                width: groupMembers.width - (scroll.visible ? scroll.width : 0)
                height: 36
                leftPadding: 8 + (modelData.groupDepth || 0) * 12
                text: modelData.name
                checked: group.chosenMembers.includes(String(modelData.id))
                enabled: !group.chosenTracks.length || String(modelData.groupParent || "") === group.chosenParent
                onToggled: group.choose(String(modelData.id), checked)
                onActiveFocusChanged: if (activeFocus) {
                    groupMembers.currentIndex = index;
                    groupMembers.positionViewAtIndex(index, ListView.Contain);
                }
                Accessible.name: "Inclure " + group.manager.kindName(modelData) + " " + text
                                 + ", parent " + group.manager.parentName(modelData) + ", profondeur " + (modelData.groupDepth || 0)
                Accessible.description: "Ce choix ne sélectionne ni n’arme la piste."
                ToolTip.visible: hovered && memberLabel.truncated
                ToolTip.text: text
                background: Rectangle {
                    color: member.checked ? group.tokens.selection : member.hovered ? group.tokens.surface : group.tokens.well
                    border.color: member.visualFocus ? group.tokens.accent : "transparent"
                    radius: group.tokens.radius
                }
                contentItem: RowLayout {
                    spacing: 8
                    Item { Layout.preferredWidth: member.indicator.width }
                    Ui.Icon {
                        name: group.manager.kindIcon(member.modelData)
                        color: group.manager.readableColor(member.modelData.color)
                    }
                    Label {
                        id: memberLabel
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        text: member.text
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        color: group.tokens.text
                        font.weight: Font.DemiBold
                    }
                    Label {
                        Layout.maximumWidth: 145
                        Layout.minimumWidth: 0
                        Layout.rightMargin: 8
                        text: group.manager.parentName(member.modelData)
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        color: group.tokens.muted
                        font.pixelSize: 12
                    }
                }
            }
        }
        Label {
            objectName: "groupMemberCount"
            textFormat: Text.PlainText
            Layout.fillWidth: true
            elide: Text.ElideRight
            text: group.chosenTracks.length ? group.chosenTracks.length + (group.chosenTracks.length > 1 ? " membres" : " membre")
                    + " · Parent commun " + group.manager.parentName(group.chosenTracks[0]) : "Aucune piste cochée"
            color: group.chosenTracks.length ? group.tokens.accent : group.tokens.muted
            Accessible.name: text
        }
        Ui.ComboBox {
            id: groupRouting
            objectName: "newGroupRouting"
            Layout.fillWidth: true
            model: ["Conserver les connexions audio", "Router les sorties principales vers le groupe"]
            Accessible.name: "Routage des membres du groupe"
        }
        RowLayout {
            visible: groupRouting.currentIndex === 1
            Label {
                text: "Sortie du groupe"
                color: group.tokens.muted
            }
            TrackDestination {
                id: groupOutput
                objectName: "newGroupOutput"
                Layout.fillWidth: true
                model: group.outputs
                Accessible.name: "Sortie principale du nouveau groupe, Master ou bus"
            }
        }
        Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: groupRouting.currentIndex === 0 ? "Les pistes gardent leur sortie. Les effets du groupe ne traitent que les signaux connectés à son bus."
                : "Seules les sorties des membres directs changent. Les départs et détecteurs sont conservés. Une boucle audio bloque la création."
            color: group.tokens.muted
            font.pixelSize: 12
        }
        RowLayout {
            Label {
                objectName: "groupDialogStatus"
                textFormat: Text.PlainText
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                maximumLineCount: 2
                elide: Text.ElideRight
                wrapMode: Text.Wrap
                text: group.manager.status
                color: group.tokens.muted
                font.pixelSize: 12
                Accessible.name: "Résultat du regroupement, " + text
            }
            Ui.Button {
                text: "Annuler"
                quiet: true
                onClicked: group.close()
            }
            Ui.Button {
                objectName: "applyCreateTrackGroup"
                text: "Créer le groupe"
                accent: true
                enabled: group.chosenMembers.length > 0 && !!groupName.text.trim() && groupOutput.currentIndex >= 0
                Accessible.description: "Une seule édition. La sélection musicale et l’armement restent inchangés."
                onClicked: group.create()
            }
        }
    }
}
