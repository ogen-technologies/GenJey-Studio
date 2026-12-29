pragma ComponentBehavior: Bound

import QtQuick
import "." as Ui

// Shared by the arrangement, browser and inspector. Only opening a track
// editor needs to select the channel. The other actions address it directly.
Ui.StudioMenu {
    id: root
    objectName: "trackContextMenu"
    required property var project
    property var captured: null
    property Item fxAnchor
    property string anchorName: ""
    readonly property var target: captured && captured.session === String(project.session)
                                  && captured.revision === String(project.revision)
                                  ? (project.tracks || []).find(t => String(t.id) === captured.track) || null : null
    readonly property bool group: target?.kind === "Group"
    readonly property var siblings: target ? project.tracks.filter(t => t.groupParent === target.groupParent) : []
    readonly property int index: target ? siblings.findIndex(t => String(t.id) === captured.track) : -1
    readonly property int clipCount: target ? target.clips.length + (target.launcherSlots || []).filter(s => s.clip).length : 0
    readonly property int fxCount: target ? target.effects.length : 0
    readonly property var buses: target ? project.tracks.filter(t => (t.kind === "Bus" || t.kind === "Group") && String(t.id) !== captured.track) : []
    readonly property string typeName: target ? ({Audio: "Piste audio", Instrument: "Instrument", Bus: "Bus", Group: "Groupe"})[target.kind] : ""
    signal trackCommand(string id, var payload)
    signal muteRequested(string trackId)
    signal quickEffectsRequested(var anchor, string trackId)
    signal managerRequested()
    signal sharedChannelRequested(var scope)

    function openFor(track, at, anchor) {
        if (!track || !anchor)
            return;
        fxAnchor = anchor;
        anchorName = anchor.objectName;
        captured = {session: String(project.session), revision: String(project.revision), track: String(track.id)};
        if (target)
            popup(at.x, at.y);
    }
    function send(id, fields = {}) {
        if (target)
            trackCommand(id, Object.assign({}, captured, fields));
    }
    onTargetChanged: if (!target && visible)
        close()

    Ui.MenuHeading {
        text: root.target?.name || ""
        glyph: root.group ? "group" : root.target?.kind === "Audio" ? "wave" : root.target?.kind === "Instrument" ? "piano" : "bus"
        tint: root.target?.color || root.palette.highlight
        detail: root.typeName + (root.target?.frozen ? " gelée" : "")
                + (root.group ? " · " + (root.target?.groupMembers || []).length + " membres"
                   : root.target?.kind === "Bus" ? "" : " · " + root.clipCount + (root.clipCount > 1 ? " clips" : " clip"))
                + " · " + root.fxCount + "/4 FX"
    }
    Ui.MenuAction {
        objectName: "trackContextFx"
        text: "Effets rapides…"
        glyph: "fx"
        detail: root.target?.frozen ? "Piste gelée · Consultation seule" : ""
        enabled: !!root.target && !!root.fxAnchor && root.fxAnchor.visible && root.fxAnchor.objectName === root.anchorName
        Accessible.description: "Afficher les quatre inserts de cette piste et leurs réglages rapides."
        onTriggered: if (enabled)
            root.quickEffectsRequested(root.fxAnchor, root.captured.track)
    }
    Ui.MenuAction {
        objectName: "trackContextManage"
        text: "Table de mixage…"
        glyph: "mixer"
        keyHint: "F8"
        enabled: !!root.target
        Accessible.description: "Modifier le nom, la couleur, le mix ou le routage de cette piste."
        onTriggered: if (enabled) {
            root.send("track.select");
            root.managerRequested();
        }
    }
    component OutputAction: Ui.MenuAction {
        required property string destination
        readonly property bool routed: root.target?.output === destination
        glyph: "bus"
        checked: routed
        enabled: !!root.target && !routed
        Accessible.selected: routed
        Accessible.description: routed ? "Sortie principale actuelle" : "Envoyer la sortie principale de cette piste vers " + text
        onTriggered: if (enabled)
            root.send("routing.output", {destination})
    }
    Ui.StudioMenu {
        id: outputs
        objectName: "trackContextOutput"
        title: "Sortie de la piste"
        glyph: "send"
        detail: root.buses.find(t => String(t.id) === root.target?.output)?.name || "Master"
        Ui.MenuHeading {
            text: "Sortie principale"
            glyph: "send"
            detail: root.target?.name || ""
            tint: root.target?.color || root.palette.highlight
        }
        OutputAction {
            objectName: "trackContextMaster"
            destination: ""
            text: "Master"
        }
        Instantiator {
            model: root.buses
            delegate: OutputAction {
                required property var modelData
                objectName: "trackContextOutput_" + modelData.id
                destination: String(modelData.id)
                text: modelData.name
                detail: (modelData.kind === "Group" ? "Groupe" : "Bus") + (routed ? " · Sortie actuelle" : "")
            }
            onObjectAdded: (index, object) => outputs.insertItem(index + 2, object)
            onObjectRemoved: (index, object) => outputs.removeItem(object)
        }
        Ui.MenuDivider {}
        Ui.MenuAction {
            objectName: "trackContextShared"
            text: "Nouvelle tranche partagée…"
            glyph: "plus"
            enabled: !!root.target
            onTriggered: if (enabled)
                root.sharedChannelRequested(root.captured)
        }
    }
    Ui.MenuDivider {}
    Ui.MenuAction {
        objectName: "trackContextMute"
        text: root.target?.muted ? "Désactiver le mute" : "Couper le son"
        glyph: "mute"
        detail: root.target?.familyMute && !root.target?.muted ? "Mute hérité du groupe parent"
                : root.group ? "Groupe et pistes membres" : ""
        enabled: !!root.target
        Accessible.description: "Activer ou désactiver le mute propre de cette piste."
        onTriggered: if (enabled)
            root.muteRequested(root.captured.track)
    }
    Ui.MenuAction {
        objectName: "trackContextSolo"
        text: root.target?.solo ? "Désactiver le solo" : "Activer le solo"
        glyph: "solo"
        enabled: !!root.target
        Accessible.description: "Le solo inclut le trajet audio de la piste et conserve les autres solos."
        onTriggered: root.send("track.solo")
    }
    Ui.MenuDivider {}
    Ui.MenuAction {
        objectName: "trackContextUp"
        text: root.group ? "Monter le groupe" : "Monter la piste"
        glyph: "up"
        enabled: root.index > 0
        Accessible.description: enabled ? "Remonter d’une place dans le même groupe." : "Déjà en première position."
        onTriggered: if (enabled)
            root.send("track.move", {before: String(root.siblings[root.index - 1].id)})
    }
    Ui.MenuAction {
        objectName: "trackContextDown"
        text: root.group ? "Descendre le groupe" : "Descendre la piste"
        glyph: "down"
        enabled: root.index >= 0 && root.index < root.siblings.length - 1
        Accessible.description: enabled ? "Descendre d’une place dans le même groupe." : "Déjà en dernière position."
        onTriggered: if (enabled) {
            const next = root.siblings[root.index + 2];
            root.send("track.move", {before: next ? String(next.id) : null});
        }
    }
    Ui.MenuAction {
        objectName: "trackContextDuplicate"
        text: "Dupliquer la piste"
        glyph: "duplicate"
        shown: !root.group
        enabled: !!root.target && !root.group
        Accessible.description: "Copier les clips, les réglages et les effets sur une piste indépendante."
        onTriggered: if (enabled)
            root.send("track.duplicate")
    }
    Ui.MenuDivider {}
    Ui.MenuAction {
        objectName: "trackContextDissolve"
        shown: root.group
        enabled: !!root.target && root.group && !root.target.muted && !root.target.solo
        text: "Dissoudre le groupe"
        detail: enabled ? "Conserver le bus et ses effets" : "Désactiver le mute et le solo du groupe"
        glyph: "unlink"
        danger: true
        Accessible.description: "Faire remonter les membres d’un niveau en conservant le routage. Ctrl+Z pour annuler."
        onTriggered: if (enabled)
            root.send("track.dissolve_group")
    }
    Ui.MenuAction {
        objectName: "trackContextRemove"
        shown: !root.group
        enabled: !!root.target && !root.group && !root.target.frozen && !root.target.regions?.length
        text: "Supprimer la piste"
        detail: root.target?.frozen ? "Réactiver la piste gelée d’abord"
                : root.target?.regions?.length ? "Retirer les régions de prise d’abord"
                : root.clipCount ? "Retirer aussi " + (root.clipCount === 1 ? "son clip" : "ses " + root.clipCount + " clips") : ""
        glyph: "trash"
        danger: true
        Accessible.description: "Retirer cette piste et ses clips. Les fichiers sont conservés. Ctrl+Z pour annuler."
        onTriggered: if (enabled)
            root.send("track.remove")
    }
}
