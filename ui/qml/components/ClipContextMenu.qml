pragma ComponentBehavior: Bound

import QtQuick
import "." as Ui

// The selection can change while the menu is open. The project revision and
// clip identity, including positions captured for a split, must stay intact.
Ui.StudioMenu {
    id: root
    objectName: "clipContextMenu"
    property var tokens
    property var project: ({})
    property var targetClip: null
    property var captured: null
    property var cuts: null
    property bool launcherControls: false
    property bool launchAvailable: false
    signal action(string id, var payload)
    signal splitRequested(var scope, real offset)
    signal cellRequested(string id, var target)
    readonly property var channel: targetClip && (project.tracks || []).find(t => String(t.id) === String(targetClip.trackId))
    readonly property bool contextCurrent: !!captured && captured.session === String(project.session)
                                           && captured.revision === String(project.revision) && clipExists(captured.clip)
    readonly property bool editable: contextCurrent && !channel?.frozen
    readonly property string displayName: targetClip ? targetClip.displayName || targetClip.patternName || targetClip.trackName || "Clip #" + targetClip.id : ""
    readonly property bool audioClip: targetClip?.kind === "Audio" || targetClip?.sourceKind === "CompAudio"
    readonly property bool notes: targetClip?.kind === "Notes"
    readonly property int links: notes ? Number(targetClip?.linkedCount || 0) : 0
    readonly property bool inScene: targetClip?.context === "Launcher"
    readonly property string scopeText: {
        if (!targetClip)
            return "";
        const scene = inScene && (project.scenes || []).find(s => String(s.id) === String(targetClip.sceneId));
        const source = inScene ? "Lanceur · " + (scene?.name || "Scène " + targetClip.sceneId) : "Arrangement";
        const kind = notes ? (links > 1 ? "Notes · " + links + " clips liés" : "Notes") : targetClip.sourceKind === "CompAudio" ? "Prise" : "Audio";
        return (channel?.frozen ? "Piste gelée" : kind) + " · " + source + " · Piste " + (Number(targetClip.trackIndex) + 1);
    }

    function clipExists(id) {
        if (channel)
            return (channel.clips || []).some(c => String(c.id) === id)
                   || (channel.launcherSlots || []).some(s => s.clip && String(s.clip.id) === id);
        return (project.clipList || []).some(c => String(c.id) === id);
    }
    function openFor(target, projection, x, y, positions = null) {
        if (!target || !projection)
            return;
        targetClip = target;
        cuts = positions;
        captured = {session: String(projection.session), revision: String(projection.revision), clip: String(target.id)};
        if (contextCurrent)
            popup(x, y);
    }
    function dispatch(id) {
        if (contextCurrent && (id === "clip.open" || editable))
            action(id, Object.assign({}, captured));
    }
    onContextCurrentChanged: if (!contextCurrent && visible)
        close()

    component ClipAction: Ui.MenuAction {
        enabled: root.editable
    }
    component CutAction: ClipAction {
        required property var point
        shown: !!point
        enabled: root.editable && !!point && point.valid
        detail: point ? (point.valid ? point.time || "" : point.label) : ""
        Accessible.description: point && !point.valid ? point.label : "Séparer le clip audio en deux parties à " + detail + ". Ctrl+Z pour annuler."
        onTriggered: if (enabled)
            root.splitRequested(root.captured, point.value)
    }

    Ui.MenuHeading {
        text: root.displayName
        glyph: root.notes ? "piano" : "wave"
        tint: root.channel?.color || root.tokens.accent
        detail: root.scopeText
    }
    CutAction {
        objectName: "clipContextSplitHere"
        text: "Couper ici"
        glyph: "scissors"
        point: root.cuts?.here || null
    }
    CutAction {
        objectName: "clipContextSplitCursor"
        text: "Couper au curseur"
        glyph: "split"
        keyHint: "S"
        point: root.cuts?.head || null
    }
    Ui.MenuAction {
        objectName: "launcherContextLaunch"
        shown: root.inScene && root.launcherControls
        text: "Lancer ce clip"
        detail: root.channel?.frozen ? "Réactiver la piste gelée d’abord" : root.launchAvailable ? "" : "Lecture indisponible ou en attente"
        glyph: "play"
        enabled: root.inScene && root.launcherControls && root.editable && root.launchAvailable
        Accessible.description: "Déclencher uniquement cette cellule à la prochaine échéance de la scène."
        onTriggered: if (enabled)
            root.cellRequested("launcher.launch", root.targetClip)
    }
    ClipAction {
        objectName: "launcherContextArrange"
        shown: root.inScene && root.launcherControls
        enabled: root.inScene && root.launcherControls && root.editable
        text: "Déplacer dans l’arrangement…"
        glyph: "send"
        Accessible.description: "Choisir la position dans l’arrangement. Ce clip quittera la scène."
        onTriggered: if (enabled)
            root.cellRequested("launcher.arrange", root.targetClip)
    }
    Ui.MenuDivider {
        shown: !!root.cuts || (root.inScene && root.launcherControls)
    }
    Ui.MenuAction {
        objectName: "clipContextOpen"
        text: root.channel?.frozen ? "Afficher le clip" : root.notes ? "Éditer les notes" : "Ouvrir l’éditeur audio"
        glyph: root.notes ? "piano" : "editor"
        enabled: root.contextCurrent
        Accessible.description: "Afficher le clip dans son éditeur sans démarrer la lecture."
        onTriggered: root.dispatch("clip.open")
    }
    ClipAction {
        objectName: "clipContextRename"
        text: "Renommer…"
        glyph: "rename"
        keyHint: "F2"
        Accessible.name: "Renommer le clip « " + root.displayName + " »"
        Accessible.description: "F2. Nom local à cette instance, sans modifier la piste ni le média."
        onTriggered: root.dispatch("clip.rename")
    }
    ClipAction {
        objectName: "clipContextDuplicate"
        text: root.inScene ? "Dupliquer au curseur" : "Dupliquer à la suite"
        glyph: "duplicate"
        keyHint: "Ctrl+D"
        detail: root.inScene ? "Copie dans l’arrangement" : ""
        Accessible.name: text + " · " + root.displayName
        Accessible.description: "Créer une copie indépendante dans l’arrangement avec les effets de sa piste."
        onTriggered: root.dispatch("clip.duplicate")
    }
    ClipAction {
        objectName: "clipContextDuplicateLinked"
        shown: root.notes
        enabled: root.notes && root.editable
        text: "Dupliquer en liant les notes"
        glyph: "link"
        detail: root.inScene ? "Dans l’arrangement, au curseur" : ""
        Accessible.name: "Dupliquer en liant les notes de « " + root.displayName + " »"
        Accessible.description: "Le nouveau clip partage les notes du motif. Ses transformations restent indépendantes."
        onTriggered: root.dispatch("clip.duplicateLinked")
    }
    ClipAction {
        objectName: "clipContextMakeIndependent"
        shown: root.notes && root.links > 1
        enabled: root.editable && root.links > 1
        text: "Délier les notes"
        glyph: "unlink"
        Accessible.name: "Détacher les notes de « " + root.displayName + " »"
        Accessible.description: "Conserver le son et les transformations. Les prochaines éditions de notes deviennent locales."
        onTriggered: root.dispatch("clip.makeIndependent")
    }
    ClipAction {
        objectName: "clipContextIsolate"
        shown: root.audioClip
        enabled: root.audioClip && root.editable
        text: "Isoler avec les effets"
        glyph: "isolate"
        detail: "Sur une nouvelle piste"
        Accessible.name: "Isoler « " + root.displayName + " » avec ses effets"
        Accessible.description: "Déplacer cette instance sur une piste dédiée avec une copie indépendante des réglages d’effets."
        onTriggered: root.dispatch("clip.isolate")
    }
    Ui.MenuDivider {}
    ClipAction {
        objectName: "clipContextRemove"
        text: "Supprimer le clip"
        glyph: "trash"
        keyHint: "Suppr"
        danger: true
        Accessible.name: "Supprimer le clip « " + root.displayName + " »"
        Accessible.description: "Suppr. Action annulable. La piste, les effets et les fichiers sources sont conservés."
        onTriggered: root.dispatch("clip.remove")
    }
}
