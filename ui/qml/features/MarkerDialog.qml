pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "markerDialog"
    title: "Repères de l’arrangement"
    anchors.centerIn: parent
    width: Math.min(560, parent.width - 48)
    height: Math.min(464, parent.height - 56)
    modal: true
    required property var project
    required property var tokens
    required property real cursor
    required property var controller
    signal markerReached(real beat)
    function dispatch(command, target, value = 0) {
        return controller.dispatch_checked(command, target, value, 0) ? "" : controller.status;
    }
    property string selected: ""
    property string message: ""
    property string captured: ""
    readonly property string contextKey: String(project.session) + "/" + String(project.revision)
    readonly property var markers: (project.markers || []).slice().sort((a, b) => a.position - b.position)
    onContextKeyChanged: if (visible && captured !== contextKey)
        close()
    function edit(marker) {
        selected = marker ? marker.id : "";
        markerName.text = marker ? marker.name : "Repère " + (markers.length + 1);
        at.text = (((marker ? marker.position : cursor) * 60) / project.tempo).toFixed(7);
        message = "";
        markerName.forceActiveFocus();
        markerName.selectAll();
    }
    function submit(id) {
        const pos = Number(at.text.replace(",", ".")) * project.tempo / 60;
        if (!at.text.trim() || !Number.isFinite(pos) || pos < 0) {
            message = "Position incorrecte";
            return;
        }
        let error = dispatch(id, JSON.stringify({
            session: String(project.session),
            revision: String(project.revision),
            id: selected,
            name: markerName.text.trim()
        }), pos);
        if (error)
            message = error;
        else
            close();
    }
    onOpened: {
        captured = contextKey;
        edit(null);
    }
    contentItem: ColumnLayout {
        spacing: 10
        RowLayout {
            Label {
                text: "Nom"
                color: root.tokens.muted
            }
            Ui.TextField {
                id: markerName
                objectName: "markerName"
                Layout.fillWidth: true
                maximumLength: 100
                Accessible.name: "Nom du repère"
                onAccepted: root.submit(root.selected ? "marker.update" : "marker.add")
            }
            Label {
                text: "Secondes"
                color: root.tokens.muted
            }
            Ui.TextField {
                id: at
                objectName: "markerSeconds"
                Layout.preferredWidth: 118
                maximumLength: 14
                Accessible.name: "Position en secondes"
            }
        }
        RowLayout {
            Ui.Button {
                text: "Nouveau au curseur"
                onClicked: root.edit(null)
            }
            Item {
                Layout.fillWidth: true
            }
            Ui.Button {
                text: "Supprimer"
                visible: !!root.selected
                onClicked: root.submit("marker.remove")
            }
            Ui.Button {
                objectName: "markerCommit"
                text: root.selected ? "Modifier" : "Ajouter"
                accent: true
                enabled: markerName.text.trim().length > 0
                onClicked: root.submit(root.selected ? "marker.update" : "marker.add")
            }
        }
        Label {
            text: root.message
            visible: !!text
            color: root.tokens.danger
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        Rectangle {
            Layout.fillWidth: true
            Layout.fillHeight: true
            color: root.tokens.well
            radius: 4
            Label {
                anchors.centerIn: parent
                visible: root.markers.length === 0
                color: root.tokens.muted
                text: "Ajoutez un repère pour retrouver une intro ou un refrain."
            }
            ListView {
                anchors.fill: parent
                anchors.margins: 6
                clip: true
                spacing: 3
                model: root.markers
                ScrollBar.vertical: Ui.ScrollBar {}
                delegate: RowLayout {
                    id: row
                    required property var modelData
                    width: ListView.view.width - 14
                    height: 38
                    Label {
                        Layout.preferredWidth: 92
                        color: root.tokens.accent
                        text: (row.modelData.position * 60 / root.project.tempo).toFixed(3) + " s"
                    }
                    Label {
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                        text: row.modelData.name
                    }
                    Ui.Button {
                        text: "Modifier"
                        onClicked: root.edit(row.modelData)
                    }
                    Ui.Button {
                        text: "Aller"
                        objectName: "markerGo_" + row.modelData.id
                        Accessible.name: "Aller à " + row.modelData.name
                        onClicked: {
                            let error = root.dispatch("transport.seek", "", row.modelData.position);
                            if (error)
                                root.message = error;
                            else {
                                root.markerReached(row.modelData.position);
                                root.close();
                            }
                        }
                    }
                }
            }
        }
        Ui.Button {
            Layout.alignment: Qt.AlignRight
            text: "Fermer"
            onClicked: root.close()
        }
    }
}
