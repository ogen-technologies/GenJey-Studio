pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Popup {
    id: root
    objectName: "quickEffects"
    required property var tokens
    required property var session
    required property var project
    required property var track
    required property var mixGestures
    signal editEffect(string trackId, string deviceId)
    signal chainsRequested()

    property Item opener
    // A virtualized header can be reassigned to a different track while open.
    property string openerName: ""
    Connections {
        target: root.opener
        function onObjectNameChanged() {
            if (root.visible && root.opener && root.opener.objectName !== root.openerName)
                root.close();
        }
        function onVisibleChanged() {
            if (root.visible && root.opener && !root.opener.visible)
                root.close();
        }
    }
    property string captured: ""
    property string notice: ""
    readonly property string scope: track ? project.session + "/" + track.id : ""
    readonly property string context: scope + "/" + project.revision
    readonly property bool current: visible && !!track && captured === scope
    readonly property bool editable: current && !track.frozen && !mixGestures.armed
    readonly property var chain: track ? track.effects : []
    readonly property bool anyActive: chain.some(e => !e.bypassed)
    readonly property int index: chain.findIndex(e => String(e.id) === mixGestures.deviceId)
    readonly property var insert: chain[index] || null
    readonly property string reach: {
        if (!track)
            return "";
        if (track.kind === "Bus" || track.kind === "Group")
            return "Tout le signal envoyé au bus";
        const clips = track.clips.length + (track.launcherSlots || []).filter(slot => slot.kind === "Clip").length;
        return "Toute la piste · " + clips + (clips > 1 ? " clips" : " clip") + " · Arrangement et lanceur";
    }
    readonly property string status: {
        if (track && track.frozen)
            return "Piste gelée · Réactivez-la pour modifier ses effets.";
        if (mixGestures.armed)
            return "Passe d’automation armée · Réglage dans la console (F3)";
        if (notice)
            return notice;
        if (!insert)
            return "Ajoutez un effet ou choisissez une chaîne avec F6.";
        return (index + 1) + ". " + programs.catalog[insert.program.kind].tab + " · "
            + mixGestures.hint(track, insert.control.parameter, insert);
    }

    // Keep the popup attached to the real track button, including while its
    // viewport scrolls. Positive margins let Qt clamp it to the window.
    parent: opener || Overlay.overlay
    modal: false
    focus: true
    dim: false
    closePolicy: addMenu.visible || actions.visible || removal.visible ? Popup.NoAutoClose : Popup.CloseOnPressOutsideParent
    margins: 6
    padding: 9
    width: Math.min(464, (Overlay.overlay?.width ?? 476) - 12)
    height: Math.min(270, (Overlay.overlay?.height ?? 282) - 12)
    x: {
        if (!opener || !Overlay.overlay)
            return 0;
        const left = opener.mapToItem(Overlay.overlay, 0, 0).x;
        return left + opener.width + width + 14 > Overlay.overlay.width && left >= width + 14
            ? -width - 8 : opener.width + 8;
    }
    y: opener ? Math.round((opener.height - height) / 2) : 0
    background: Rectangle {
        color: root.tokens.panel
        radius: root.tokens.radius
        border.color: root.tokens.border
    }
    Ui.EffectPrograms { id: programs }
    Ui.FxRemoveDialog {
        id: removal
        catalog: programs.catalog
        tokens: root.tokens
        track: root.track
        project: root.project
        onConfirmed: device => {
            if (root.send("effect.remove", {device}))
                Qt.callLater(root.focusInsert);
        }
    }

    function present(anchor, trackId) {
        if (!anchor || !track || String(track.id) !== String(trackId))
            return;
        cancelEdits();
        notice = "";
        openerName = anchor.objectName;
        opener = anchor;
        captured = scope;
        open();
        focusInsert();
    }
    function dismiss() {
        const anchor = opener;
        close();
        if (anchor && anchor.visible && anchor.enabled)
            anchor.forceActiveFocus(Qt.ShortcutFocusReason);
    }
    function focusInsert() {
        if (!current)
            return;
        const slot = slots.itemAt(Math.max(index, 0)) as Slot;
        if (slot && editable)
            slot.focusName();
        else
            closeButton.forceActiveFocus(Qt.ShortcutFocusReason);
    }
    function cancelEdits() {
        addMenu.close();
        actions.close();
        for (let i = 0; i < slots.count; ++i) {
            const slot = slots.itemAt(i) as Slot;
            if (slot)
                slot.cancel();
        }
    }
    function send(command, fields) {
        if (!editable)
            return false;
        notice = "";
        const address = {session: String(project.session), track: String(track.id), revision: String(project.revision)};
        if (fields.device)
            mixGestures.selectInsert(track.id, fields.device);
        if (session.dispatch_checked(command, JSON.stringify(Object.assign(address, fields)), 0, 0))
            return true;
        notice = session.status;
        return false;
    }
    function add(kind) {
        const size = chain.length;
        if (size >= 4 || !send("effect.add", {program: programs.create(kind)}))
            return;
        mixGestures.selectAdded(track.id, size);
        Qt.callLater(focusInsert);
    }
    function move(direction) {
        if (!actions.current || !insert || index + direction < 0 || index + direction >= chain.length)
            return;
        const before = direction < 0 ? index - 1 : index + 2;
        if (send("effect.move", {device: String(insert.id), before: before < chain.length ? String(chain[before].id) : null}))
            Qt.callLater(focusInsert);
    }

    onScopeChanged: if (visible && captured !== scope) close()
    onOpenerChanged: if (visible && !opener) close()
    onContextChanged: if (visible) {
        cancelEdits();
        notice = "";
    }
    onClosed: opener = null
    onAboutToHide: {
        cancelEdits();
        removal.close();
    }
    Shortcut {
        sequence: "Escape"
        enabled: root.visible && root.activeFocus && !actions.visible && !addMenu.visible && !removal.visible
        onActivated: root.dismiss()
    }

    Ui.StudioMenu {
        id: addMenu
        property string key: ""
        width: 224
        Instantiator {
            model: programs.kinds
            delegate: Ui.MenuAction {
                glyph: "fx"
                required property string modelData
                objectName: "quickFxAdd_" + modelData
                text: programs.title(modelData)
                enabled: root.editable && addMenu.key === root.context && root.chain.length < 4
                onTriggered: root.add(modelData)
            }
            onObjectAdded: (index, object) => addMenu.insertItem(index, object)
            onObjectRemoved: (index, object) => addMenu.removeItem(object)
        }
    }
    Ui.StudioMenu {
        id: actions
        property string key: ""
        property string device: ""
        readonly property bool current: key === root.context && root.editable && !!root.insert
            && String(root.insert.id) === device
        Ui.MenuAction {
            glyph: "left"
            objectName: "quickFxEarlier"
            text: "Déplacer vers la gauche"
            enabled: actions.current && root.index > 0
            onTriggered: root.move(-1)
        }
        Ui.MenuAction {
            glyph: "right"
            objectName: "quickFxLater"
            text: "Déplacer vers la droite"
            enabled: actions.current && root.index + 1 < root.chain.length
            onTriggered: root.move(1)
        }
        Ui.MenuDivider {}
        Ui.MenuAction {
            glyph: "trash"
            danger: true
            objectName: "quickFxRemove"
            text: "Retirer l’effet"
            enabled: actions.current
            onTriggered: removal.request(root.insert)
        }
    }

    component CompactButton: Ui.Button {
        property string tip: ""
        property string target: ""
        property string capturedKey: ""
        readonly property string key: root.context + "/" + target
        signal invoke()
        implicitHeight: 26
        implicitWidth: Math.max(26, contentItem.implicitWidth + 12)
        padding: 3
        horizontalPadding: 4
        font.pixelSize: 12
        ToolTip.visible: tip !== "" && (hovered || visualFocus)
        ToolTip.delay: 450
        ToolTip.text: tip
        onActiveFocusChanged: if (activeFocus && target && root.current
                && (focusReason === Qt.TabFocusReason || focusReason === Qt.BacktabFocusReason))
            root.mixGestures.selectInsert(root.track.id, target)
        onPressed: capturedKey = key
        onCanceled: capturedKey = ""
        onKeyChanged: capturedKey = ""
        onClicked: {
            const valid = capturedKey === key && enabled && visible && root.current;
            capturedKey = "";
            if (valid)
                invoke();
        }
    }

    component Slot: Rectangle {
        id: column
        required property int index
        readonly property var effect: root.chain[index] || null
        readonly property string device: effect ? String(effect.id) : ""
        readonly property bool selected: !!effect && root.index === index
        readonly property var spec: programs.controlSpec(effect) || programs.mixParameter
        readonly property string field: spec[0]
        readonly property string title: effect ? programs.title(effect.program.kind) : ""
        readonly property var defaults: effect ? programs.create(effect.program.kind) : null
        color: effect ? root.tokens.panelRaised : root.tokens.well
        radius: root.tokens.radius
        Layout.fillHeight: true
        Layout.fillWidth: true
        Layout.preferredWidth: 1

        function focusName() {
            if (effect)
                nameButton.forceActiveFocus(Qt.ShortcutFocusReason);
            else
                addButton.forceActiveFocus(Qt.ShortcutFocusReason);
        }
        function cancel() {
            knob.cancel();
        }
        function setValue(next) {
            const program = programs.withField(effect.program, field, next);
            if (!program) return false;
            return root.send("effect.set", {device, program, bypassed: effect.bypassed});
        }
        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 4
            spacing: 3
            visible: !!column.effect
            CompactButton {
                id: nameButton
                objectName: "quickFxName_" + column.index
                enabled: root.editable
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.preferredWidth: 1
                target: column.device
                text: column.effect ? (column.index + 1) + ". " + programs.catalog[column.effect.program.kind].tab : ""
                highlighted: column.selected
                quiet: !highlighted
                font.weight: Font.DemiBold
                tip: "Régler " + column.title + " · F5"
                Accessible.name: "Insert " + (column.index + 1) + " · " + tip
                Accessible.selected: highlighted
                onInvoke: {
                    const trackId = String(root.track.id);
                    const device = column.device;
                    root.mixGestures.selectInsert(trackId, device);
                    root.editEffect(trackId, device);
                }
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: 3
                CompactButton {
                    objectName: "quickFxBypass_" + column.index
                    enabled: root.editable
                    Layout.fillWidth: true
                    target: column.device
                    readonly property bool bypassed: !!column.effect && column.effect.bypassed
                    text: bypassed ? "Bypass" : "Actif"
                    palette.buttonText: bypassed ? root.tokens.amber : root.tokens.success
                    tip: (bypassed ? "Réactiver " : "Contourner ") + column.title
                    Accessible.name: tip
                    Accessible.checkable: true
                    Accessible.checked: !bypassed
                    onInvoke: root.send("effect.bypass", {device: column.device, bypassed: !bypassed})
                }
                CompactButton {
                    id: more
                    objectName: "quickFxMenu_" + column.index
                    enabled: root.editable
                    target: column.device
                    text: "⋮"
                    font.pixelSize: 17
                    tip: "Déplacer ou retirer " + column.title
                    Accessible.name: tip
                    onInvoke: {
                        root.mixGestures.selectInsert(root.track.id, column.device);
                        actions.key = root.context;
                        actions.device = column.device;
                        actions.popup(more, 0, more.height);
                    }
                }
            }
            Ui.FxKnob {
                id: knob
                objectName: "quickFxKnob_" + column.index
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumWidth: 0
                Layout.preferredWidth: 1
                Layout.minimumHeight: 0
                Layout.preferredHeight: 1
                tokens: root.tokens
                valueTools: programs
                enabled: root.editable && programs.hasBandGain(column.effect?.program)
                readonly property bool reading: !!column.effect && root.mixGestures.reading(root.track, column.effect.control.parameter, column.effect)
                label: !programs.hasBandGain(column.effect?.program) ? "Bande 1 · OFF" : reading ? (column.field === "mix" ? "Mix" : column.spec[1]) + " · Read" : column.spec[1]
                from: column.spec[2]
                to: column.spec[3]
                stepSize: column.spec[4]
                unit: column.spec[5]
                logarithmic: !!column.spec[6]
                bipolar: from < 0 && to > 0
                scaleFactor: unit === "%" ? 100 : 1
                decimals: stepSize * scaleFactor >= 1 ? 0 : 1
                defaultValue: column.defaults ? Number(programs.fieldValue(column.defaults,column.field) ?? from) : from
                value: column.effect ? Number(programs.fieldValue(column.effect.program,column.field) ?? from) : from
                hint: column.effect ? (column.index + 1) + ". " + column.title + " · "
                    + root.mixGestures.hint(root.track, column.effect.control.parameter, column.effect) : ""
                property string token: ""
                onActiveFocusChanged: if (activeFocus && column.effect && root.current)
                    root.mixGestures.selectInsert(root.track.id, column.device)
                onEditingChanged: if (editing && column.effect) {
                    root.notice = "";
                    root.mixGestures.selectInsert(root.track.id, column.device);
                }
                onPreview: next => {
                    if (!token)
                        token = root.mixGestures.begin(root.track, column.effect.control.parameter, next, column.effect);
                    else if (root.mixGestures.update(token, next))
                        return;
                    if (!token) {
                        root.notice = root.session.status;
                        cancel();
                    }
                }
                onCommitted: next => {
                    const key = token;
                    token = "";
                    if (key && !root.mixGestures.commit(key, next, () => column.setValue(next)))
                        root.notice = root.session.status;
                }
                onCancelled: {
                    root.mixGestures.cancel(token);
                    token = "";
                }
                Connections {
                    target: root.mixGestures
                    function onAborted(key) {
                        if (knob.token === key)
                            knob.cancel();
                    }
                }
            }
        }
        Column {
            anchors.centerIn: parent
            visible: !column.effect
            spacing: 7
            Label {
                anchors.horizontalCenter: parent.horizontalCenter
                text: (column.index + 1) + " · Libre"
                font.pixelSize: 12
                color: root.tokens.muted
            }
            CompactButton {
                id: addButton
                objectName: visible ? "quickFxAdd" : ""
                visible: root.chain.length === column.index
                enabled: root.editable
                text: "+ Effet"
                accent: enabled
                tip: "Ajouter un effet en fin de chaîne · Insert " + (column.index + 1)
                Accessible.name: tip
                onInvoke: {
                    addMenu.key = root.context;
                    addMenu.popup(addButton, 0, addButton.height);
                }
            }
        }
    }

    contentItem: ColumnLayout {
        spacing: 5
        RowLayout {
            Layout.fillWidth: true
            spacing: 5
            Rectangle {
                implicitWidth: 4
                implicitHeight: 18
                radius: 2
                color: root.track ? root.track.color : root.tokens.accent
            }
            Label {
                objectName: "quickFxTrack"
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                text: root.track ? root.track.name : ""
                textFormat: Text.PlainText
                elide: Text.ElideRight
                font.pixelSize: 14
                font.weight: Font.DemiBold
                color: root.tokens.text
                HoverHandler { id: trackHover }
                ToolTip.visible: truncated && trackHover.hovered
                ToolTip.text: text
            }
            CompactButton {
                objectName: "quickFxChains"
                enabled: root.editable
                text: "Chaînes  F6"
                tip: "Ajouter ou mémoriser une chaîne d’effets · F6"
                Accessible.name: tip
                onInvoke: root.chainsRequested()
            }
            CompactButton {
                objectName: "quickFxBypassAll"
                enabled: root.editable && !!root.chain.length
                text: !root.chain.length || root.anyActive ? "Bypass tout" : "Activer tout"
                highlighted: !!root.chain.length && !root.anyActive
                tip: (root.anyActive ? "Désactiver" : "Activer") + " tous les effets de la piste"
                Accessible.name: tip
                onInvoke: root.send("effect.bypassAll", {bypassed: root.anyActive})
            }
            CompactButton {
                id: closeButton
                objectName: "quickFxClose"
                text: "×"
                quiet: true
                font.pixelSize: 18
                tip: "Fermer les effets rapides · Échap"
                Accessible.name: tip
                onInvoke: root.dismiss()
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Label {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                text: root.reach
                color: root.tokens.muted
                font.pixelSize: 12
                elide: Text.ElideRight
            }
            Label {
                text: root.chain.length + " / 4"
                color: root.tokens.muted
                font.pixelSize: 12
                Accessible.name: root.chain.length + " inserts sur quatre"
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 5
            Repeater {
                id: slots
                model: 4
                delegate: Slot {}
            }
        }
        Label {
            objectName: "quickFxStatus"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            text: root.status
            textFormat: Text.PlainText
            elide: Text.ElideRight
            color: root.notice || (root.insert && root.insert.bypassed) ? root.tokens.amber : root.tokens.muted
            font.pixelSize: 12
            HoverHandler { id: statusHover }
            ToolTip.visible: truncated && statusHover.hovered
            ToolTip.text: text
        }
    }
}
