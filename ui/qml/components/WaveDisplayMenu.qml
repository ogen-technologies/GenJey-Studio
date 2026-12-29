pragma ComponentBehavior: Bound
import QtQuick

StudioMenu {
    id: root
    required property var waveStyle
    title: "Formes d’onde"
    implicitWidth: 262
    glyph: "wave"
    MenuHeading {
        glyph: "wave"
        text: "Hauteur du tracé"
        detail: "Le niveau audio reste identique."
    }
    Instantiator {
        model: [1, 2, 4, 8]
        delegate: MenuAction {
            required property int modelData
            objectName: "waveScale" + modelData
            text: "×" + modelData + (modelData === 1 ? " · Niveau source" : "")
            checkable: true
            checked: root.waveStyle.magnification === modelData
            onTriggered: root.waveStyle.magnification = modelData
        }
        onObjectAdded: (index, object) => root.insertItem(index + 1, object)
        onObjectRemoved: (index, object) => root.removeItem(object)
    }
    MenuDivider {}
    MenuAction {
        text: "Stéréo automatique"
        checkable: true
        checked: root.waveStyle.channels === "auto"
        onTriggered: root.waveStyle.channels = "auto"
    }
    MenuAction {
        objectName: "waveCombined"
        text: "Canaux réunis"
        checkable: true
        checked: root.waveStyle.channels === "combined"
        onTriggered: root.waveStyle.channels = "combined"
    }
    MenuAction {
        objectName: "waveSplit"
        text: "Canaux séparés"
        checkable: true
        checked: root.waveStyle.channels === "split"
        onTriggered: root.waveStyle.channels = "split"
    }
    MenuDivider {}
    MenuAction {
        objectName: "waveEnergy"
        text: "Énergie RMS"
        checkable: true
        checked: root.waveStyle.energy
        onTriggered: root.waveStyle.energy = !root.waveStyle.energy
    }
    MenuAction {
        objectName: "waveReset"
        text: "Rétablir les formes d’onde"
        onTriggered: root.waveStyle.restore(null)
    }
}
