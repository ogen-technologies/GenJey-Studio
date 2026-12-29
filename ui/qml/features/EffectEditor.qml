pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Popup {
    id: root
    objectName: "effectEditor"
    required property var tokens
    required property var project
    property var meters: null
    required property var session
    required property var track
    required property var gestureState
    required property var mixGestures
    signal returnRequested(var effect)
    signal chainsRequested()
    signal manageRequested()
    parent: Overlay.overlay
    modal: false
    focus: true
    closePolicy: Popup.NoAutoClose
    width: Math.min(eq || compressor ? 968 : room ? 892 : 792, parent.width - 24)
    height: eq || compressor ? Math.min(eq ? 612 : 638, parent.height - 16) : reverb2 ? Math.min(580, parent.height - 16) : 532
    padding: 1
    property real offsetX: 0
    property real offsetY: 0
    x: Math.round(Math.max(4, Math.min(parent.width - width - 4, (parent.width - width) / 2 + offsetX)))
    y: Math.round(Math.max(4, Math.min(parent.height - height - 4, (parent.height - height) / 2 + offsetY)))
    background: Rectangle {
        color: root.tokens.panel
        radius: 8
        border.color: Qt.tint(root.tokens.border, Qt.alpha(root.ink, 0.35))
    }
    Ui.EffectPrograms { id: programs }
    Binding {
        target: root.mixGestures
        property: "editorEq"
        value: root.visible && root.eq ? root.device : ""
    }
    Shortcut {
        sequence: "Escape"
        enabled: root.visible && root.activeFocus && !addMenu.visible && !graph.editing
        onActivated: root.close()
    }

    readonly property string scope: track ? project.session + "/" + track.id : ""
    readonly property string revision: String(project.revision)
    readonly property var chain: track ? track.effects : []
    readonly property string chosen: mixGestures.deviceId
    readonly property int index: Math.max(0, chain.findIndex(e => String(e.id) === chosen))
    readonly property var insert: chain[index] || null
    readonly property string device: insert ? String(insert.id) : ""
    readonly property var program: insert ? insert.program : null
    readonly property string kind: program ? program.kind : ""
    readonly property var description: programs.catalog[kind] || null
    property bool colorPage: false
    readonly property bool reverb2: kind === "Reverb2"
    readonly property bool eq: kind === "ParametricEq" || kind === "MultiEq"
    readonly property bool compressor: kind === "Compressor"
    readonly property var params: !description || eq ? [] : !reverb2 ? description.params
        : colorPage ? description.params.slice(8).concat([programs.mixParameter]) : description.params.slice(0, 8)
    readonly property var displayProgram: draft || program
    readonly property string roomHelp: {
        const p = displayProgram;
        if (!p || p.kind !== "Reverb2")
            return "";
        if (p.mix === 0 && !reading)
            return "Mix à zéro · Augmentez le mix pour entendre la réverbération.";
        if (p.late === 0)
            return "Résonance à zéro · Augmentez-la pour entendre la traîne.";
        if (wet)
            return "Retour traité à 100 % · Dosez l’envoi depuis la piste.";
        return colorPage ? "Durée du grave sous " + Math.round(p.crossover_hz) + " Hz ≈ "
              + Number((p.decay_s * p.bass_ratio).toFixed(2)).toString().replace(".", ",") + " s"
            : "Pour prolonger le son, augmentez la durée. La taille règle l’espacement des réflexions.";
    }
    readonly property var defaults: programs.create(kind)
    readonly property bool echo: kind === "Delay" || kind === "PingPong"
    readonly property bool room: reverb2 || kind === "Reverb" || kind === "Space"
    readonly property var variants: ({Delay: "PingPong", PingPong: "Delay", Reverb: "Space", Space: "Reverb"})
    readonly property color ink: room ? "#bba7ff" : echo ? "#65d6ff" : kind === "Phaser" || kind === "Chorus" ? "#ffac82" : tokens.accent
    readonly property bool current: visible && !!track && !track.frozen && boundScope === scope
    readonly property bool bypassed: !!insert && insert.bypassed
    readonly property bool wet: !!track && track.kind === "Bus" && !!program && program.mix === 1
    readonly property string parameter: insert ? insert.control.parameter : ""
    readonly property string liveField: programs.controlField(insert)
    readonly property bool reading: mixGestures.reading(track, parameter, insert)
    readonly property bool canPreview: current && mixGestures.eligible(track, parameter, insert)
    readonly property string previewHint: {
        const field = activeField || liveField;
        const spec = params.find(p => p[0] === field);
        return (spec ? spec[1] + " · " : "") + mixGestures.hint(track, field === liveField ? parameter : "", insert);
    }
    readonly property var bank: banks[device] || null
    readonly property string side: {
        if (!bank)
            return "A";
        if (same(program, bank.A) && !same(program, bank.B))
            return "A";
        if (same(program, bank.B) && !same(program, bank.A))
            return "B";
        return bank.side;
    }
    readonly property var presets: programs.presets[kind] || []
    readonly property real tempo: Number(project.tempo) || 120
    property string boundScope: ""
    property string activeField: ""
    property string notice: ""
    property var banks: ({})
    property var draft: null
    property string listening: ""
    property double lastTap: 0
    property var taps: []
    onScopeChanged: if (visible && boundScope !== scope) close()
    onCurrentChanged: if (visible && !current) close()
    onRevisionChanged: if (visible) {
        cancelEdits();
        Qt.callLater(syncBank);
    }
    onKindChanged: colorPage = false
    onDeviceChanged: {
        colorPage = false;
        cancelEdits();
        lastTap = 0;
        notice = "";
    }
    Connections {
        target: root.mixGestures
        function onAborted(key) {
            if (root.listening === key)
                root.cancelEdits();
        }
    }
    onAboutToHide: {
        cancelEdits();
        addMenu.close();
        banks = {};
    }

    function present(target) {
        if (!track || track.frozen)
            return;
        cancelEdits();
        notice = "";
        colorPage = false;
        boundScope = scope;
        if (target)
            mixGestures.selectInsert(track.id, target);
        lastTap = 0;
        open();
        contentItem.forceActiveFocus(Qt.ShortcutFocusReason);
    }
    function address() {
        return {session: String(project.session), track: String(track.id), revision: revision};
    }
    function send(action, request) {
        if (!current)
            return false;
        notice = "";
        if (session.dispatch_checked(action, JSON.stringify(request), 0, 0))
            return true;
        notice = session.status;
        return false;
    }
    function add(kindToAdd) {
        if (!current || chain.length >= 4)
            return;
        const slot = chain.length;
        const request = Object.assign(address(), {program: programs.create(kindToAdd)});
        if (send("effect.add", request))
            mixGestures.selectAdded(request.track, slot);
    }
    function route(source, tap) {
        if (!compressor || !current || mixGestures.armed)
            return;
        send("effect.sidechain", Object.assign(address(), {
            device, source: String(source), gain: insert.sidechain.gain, tap
        }));
    }
    function toggle() {
        if (current && insert)
            send("effect.bypass", Object.assign(address(), {device: device, bypassed: !bypassed}));
    }
    function same(a, b) {
        return programs.sameValue(a, b);
    }
    function apply(next) {
        if (!current || !insert || !next)
            return false;
        if (same(program, next))
            return true;
        return send("effect.set", Object.assign(address(), {device: device, program: next, bypassed: bypassed}));
    }
    // A captures the untouched sound. From the first change B is the working copy.
    // The active side always follows the real insert, including undo and redo.
    function syncBank() {
        if (current && program && bank && (bank.side !== side || !same(bank[side], program)))
            remember(device, side, program, bank[side === "A" ? "B" : "A"]);
    }
    function remember(key, active, value, alternate) {
        let copy = Object.assign({}, banks);
        copy[key] = active === "A" ? {side: active, A: value, B: alternate}
                                  : {side: active, B: value, A: alternate};
        banks = copy;
    }
    function edit(next, token, value) {
        if (same(program, next)) {
            mixGestures.cancel(token);
            return;
        }
        const initial = program;
        const key = device;
        const active = bank ? side : "B";
        const alternate = bank ? bank[active === "A" ? "B" : "A"] : initial;
        const success = token ? mixGestures.commit(token, value, () => root.apply(next)) : apply(next);
        if (success)
            remember(key, active, next, alternate);
        else
            notice = session.status;
    }
    function compare(target) {
        if (!program || target === side)
            return;
        const previous = program;
        const key = device;
        const next = bank ? bank[target] : previous;
        if (apply(next))
            remember(key, target, next, previous);
    }
    function factory(values) {
        const next = Object.assign(programs.create(values.kind || kind), values);
        if (wet)
            next.mix = 1;
        return next;
    }
    function convert(target) {
        const next = programs.create(target || variants[kind]);
        if (!next)
            return;
        for (const field of Object.keys(next)) {
            if (field !== "kind" && field in program)
                next[field] = program[field];
        }
        if (target === "Reverb2")
            next.decay_s = 12;
        edit(next);
    }
    function change(field, value, token) {
        if (!program || !(field in program)) {
            mixGestures.cancel(token);
            return;
        }
        const next = Object.assign({}, program);
        next[field] = value;
        edit(next, token, value);
    }
    function audition(field, value) {
        if (!current || !program || !(field in program))
            return;
        notice = "";
        activeField = field;
        const next = Object.assign({}, program);
        next[field] = value;
        draft = next;
        if (!listening)
            listening = mixGestures.begin(track, field === liveField ? parameter : "", value, insert);
        else if (mixGestures.update(listening, value))
            return;
        if (!listening) {
            notice = session.status;
            cancelEdits();
        }
    }
    function clearDraft() {
        mixGestures.cancel(listening);
        listening = "";
        activeField = "";
        draft = null;
    }
    function cancelEdits() {
        if (graph)
            graph.cancel();
        clearDraft();
        if (knobs) {
            for (let i = 0; i < knobs.count; ++i) {
                const knob = knobs.itemAt(i) as Ui.FxKnob;
                if (knob && knob.editing)
                    knob.cancel();
            }
        }
    }
    function tap() {
        const now = Date.now();
        const interval = now - lastTap;
        lastTap = now;
        if (interval < 50 || interval > 1000) {
            taps = [];
            notice = "Tapez à nouveau dans la seconde pour régler le délai.";
            return;
        }
        notice = "";
        taps = taps.slice(-3).concat([interval]);
        change("time_ms", Math.round(taps.reduce((sum, n) => sum + n, 0) / taps.length));
    }

    component ActionButton: Ui.Button {
        property string tip: ""
        signal invoke()
        readonly property string contextKey: [root.scope, root.revision, root.device, root.kind].join("/")
        property string captured: ""
        onPressed: captured = contextKey
        onCanceled: captured = ""
        onContextKeyChanged: captured = ""
        onClicked: {
            const valid = captured === contextKey && visible && enabled && root.current;
            captured = "";
            if (valid)
                invoke();
        }
        font.pixelSize: 12
        palette.highlight: root.ink
        implicitHeight: 30
        implicitWidth: Math.max(34, contentItem.implicitWidth + 18)
        horizontalPadding: 8
        ToolTip.visible: tip !== "" && (hovered || visualFocus)
        ToolTip.text: tip
        ToolTip.delay: 450
    }
    component Caption: Label {
        color: root.tokens.muted
        font.pixelSize: 12
        textFormat: Text.PlainText
        elide: Text.ElideRight
    }

    contentItem: ColumnLayout {
        spacing: 0

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 54
            color: root.tokens.well
            radius: 7
            MouseArea {
                id: handle
                objectName: "fxHeader"
                anchors.fill: parent
                cursorShape: pressed ? Qt.ClosedHandCursor : Qt.OpenHandCursor
                property point origin
                onPressed: mouse => origin = Qt.point(mouse.x, mouse.y)
                onPositionChanged: mouse => {
                    if (pressed) {
                        root.offsetX = root.x + mouse.x - origin.x - (root.parent.width - root.width) / 2;
                        root.offsetY = root.y + mouse.y - origin.y - (root.parent.height - root.height) / 2;
                    }
                }
                onDoubleClicked: {
                    root.offsetX = 0;
                    root.offsetY = 0;
                }
            }
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 20
                anchors.rightMargin: 12
                spacing: 12
                Row {
                    spacing: 3
                    Repeater {
                        model: [12, 24, 17, 8]
                        delegate: Rectangle {
                            required property int modelData
                            width: 3
                            height: modelData
                            y: 12 - modelData / 2
                            color: root.ink
                            radius: 2
                        }
                    }
                }
                Label {
                    objectName: "fxTitle"
                    color: root.tokens.text
                    font.pixelSize: 19
                    font.weight: Font.DemiBold
                    text: root.description ? root.description.title : "Ajouter un effet"
                }
                Caption {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    text: root.track ? "  /   " + (root.track.kind === "Bus" ? "Bus  " : "Piste  ") + root.track.name : ""
                    font.pixelSize: 13
                }
                ActionButton {
                    objectName: "fxBypass"
                    visible: !!root.insert
                    text: root.bypassed ? "Bypass" : "Actif"
                    palette.buttonText: root.bypassed ? root.tokens.amber : root.tokens.success
                    highlighted: !root.bypassed
                    tip: root.bypassed ? "Réactiver cet effet" : "Contourner cet effet pour écouter le son sans traitement"
                    Accessible.name: tip
                    onInvoke: root.toggle()
                }
                ActionButton {
                    objectName: "fxClose"
                    text: "×"
                    quiet: true
                    font.pixelSize: 22
                    tip: "Fermer l’éditeur (Échap)"
                    Accessible.name: tip
                    onInvoke: root.close()
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: 18
            Layout.rightMargin: 18
            Layout.topMargin: 12
            spacing: 5
            Repeater {
                model: root.chain.length
                delegate: ActionButton {
                    required property int index
                    readonly property var effect: root.chain[index]
                    objectName: "fxSlot_" + index
                    text: effect ? (index + 1) + "   " + programs.catalog[effect.program.kind].tab : ""
                    font.strikeout: !!effect && effect.bypassed
                    highlighted: root.index === index
                    palette.buttonText: highlighted ? root.ink : root.tokens.text
                    tip: effect ? programs.title(effect.program.kind) + (effect.bypassed ? " · Bypass" : "") : ""
                    onInvoke: root.mixGestures.selectInsert(root.track.id, effect.id)
                }
            }
            ActionButton {
                objectName: "fxAdd"
                visible: root.chain.length > 0
                enabled: root.chain.length < 4
                text: enabled ? "+ Effet" : "4 / 4"
                tip: enabled ? "Ajouter un effet à la suite" : "Quatre effets maximum par piste"
                onInvoke: addMenu.popup(0, height + 4)
                Ui.StudioMenu {
                    id: addMenu
                    width: 224
                    Instantiator {
                        model: programs.kinds
                        delegate: Ui.MenuAction {
                            glyph: "fx"
                            required property string modelData
                            objectName: "fxAdd_" + modelData
                            text: programs.title(modelData)
                            onTriggered: root.add(modelData)
                        }
                        onObjectAdded: (index, object) => addMenu.insertItem(index, object)
                        onObjectRemoved: (index, object) => addMenu.removeItem(object)
                    }
                }
            }
            Caption {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                text: root.chain.length ? "" : "Choisissez le premier effet de cette piste."
            }
            ActionButton {
                objectName: "fxChains"
                text: "Chaînes    F6"
                quiet: true
                tip: "Enregistrer la chaîne ou charger des effets groupés"
                onInvoke: root.chainsRequested()
            }
            ActionButton {
                objectName: "fxManage"
                text: "Gérer…"
                tip: "Déplacer ou supprimer un effet, gérer les pistes et les entrées latérales"
                onInvoke: root.manageRequested()
            }
        }
        GridLayout {
            visible: !root.insert
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.margins: 18
            columns: 2
            columnSpacing: 10
            rowSpacing: 7
            Repeater {
                model: programs.kinds
                delegate: ActionButton {
                    required property string modelData
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.preferredWidth: 1
                    text: "+   " + programs.title(modelData)
                    objectName: "fxFirst_" + modelData
                    tip: programs.catalog[modelData].hint
                    font.pixelSize: 14
                    onInvoke: root.add(modelData)
                }
            }
        }
        ColumnLayout {
            visible: !!root.insert
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.leftMargin: 18
            Layout.rightMargin: 18
            Layout.topMargin: 12
            Layout.bottomMargin: 12
            spacing: 10
            RowLayout {
                Layout.fillWidth: true
                spacing: 5
                Caption { text: "Préréglages"; Layout.rightMargin: 6 }
                Repeater {
                    model: root.presets.length
                    delegate: ActionButton {
                        required property int index
                        readonly property var setting: root.presets[index] || ["", {}]
                        objectName: "fxPreset_" + index
                        text: setting[0]
                        highlighted: !!root.program && root.same(root.program, root.factory(setting[1]))
                        onInvoke: root.edit(root.factory(setting[1]))
                    }
                }
                Item { Layout.fillWidth: true }
                Caption { text: "Comparer"; Layout.rightMargin: 4 }
                Repeater {
                    model: ["A", "B"]
                    delegate: ActionButton {
                        required property string modelData
                        objectName: "fxCompare_" + modelData
                        text: modelData
                        accent: root.side === modelData
                        tip: "A garde le son de départ au premier réglage. Modifiez la version active ou basculez pour comparer."
                        Accessible.name: "Version " + modelData + (accent ? " active" : "")
                        onInvoke: root.compare(modelData)
                    }
                }
                ActionButton {
                    Layout.leftMargin: 8
                    objectName: "fxReset"
                    text: "Réinitialiser"
                    tip: "Rétablir les réglages par défaut de cet effet"
                    onInvoke: root.edit(root.factory({}))
                }
            }
            Ui.InteractiveEffect {
                id: graph
                visible: root.eq || root.compressor
                Layout.fillWidth: true
                Layout.fillHeight: root.eq
                Layout.minimumWidth: 0
                Layout.preferredHeight: root.eq ? 355 : 226
                Layout.minimumHeight: root.eq ? 220 : 176
                tokens: root.tokens
                accent: root.ink
                program: root.program
                displayProgram: root.displayProgram
                mixGestures: root.mixGestures
                track: root.track
                insert: root.insert
                project: root.project
                sampleRate: root.session.output_rate || 48000
                meters: root.meters
                automated: root.reading
                editable: root.current && !root.mixGestures.armed
                contextKey: [root.scope, root.revision, root.device].join("/")
                onCommitted: next => root.edit(next)
                onHint: message => root.notice = message
            }
            Ui.FxDisplay {
                visible: !root.eq && !root.compressor
                objectName: "fxDisplay"
                Layout.fillWidth: true
                Layout.preferredHeight: 110
                program: root.displayProgram
                tokens: root.tokens
                accent: root.ink
                tempo: root.tempo
                bypassed: root.bypassed
            }
            RowLayout {
                visible: root.reverb2
                Layout.fillWidth: true
                spacing: 5
                Repeater {
                    model: ["Salle", "Couleur"]
                    delegate: ActionButton {
                        required property string modelData
                        required property int index
                        text: modelData
                        objectName: "fxRoomPage_" + index
                        accent: root.colorPage === (index === 1)
                        tip: index === 0 ? "Temps, réflexions et niveaux" : "Filtres, durée des graves, modulation et largeur stéréo"
                        onInvoke: {
                            root.cancelEdits();
                            root.colorPage = index === 1;
                        }
                    }
                }
                Item { Layout.fillWidth: true }
                Caption { text: "Durée" }
                Repeater {
                    model: root.reverb2 ? [2, 6, 12, 20] : []
                    delegate: ActionButton {
                        required property int modelData
                        objectName: "fxDecay_" + modelData
                        text: modelData + " s"
                        highlighted: root.reverb2 && root.program.decay_s === modelData
                        tip: "Régler la décroissance sur " + modelData + " secondes en gardant les autres réglages"
                        Accessible.name: tip
                        onInvoke: root.change("decay_s", modelData)
                    }
                }
                Item { Layout.fillWidth: true }
                Caption { text: "Pré-délai" }
                Repeater {
                    model: root.reverb2 ? [64, 32, 16, 8] : []
                    delegate: ActionButton {
                        required property int modelData
                        readonly property int ms: Math.round(240000 / (root.tempo * modelData))
                        objectName: "fxPredivision_" + modelData
                        text: "1/" + modelData
                        enabled: ms <= 500
                        highlighted: root.reverb2 && root.program.predelay_ms === ms
                        tip: "Pré-délai de " + ms + " ms au tempo actuel" + (enabled ? " · Durée fixe" : " · Maximum 500 ms")
                        Accessible.name: text + " · " + tip
                        onInvoke: root.change("predelay_ms", ms)
                    }
                }
            }
            RowLayout {
                visible: !root.eq
                Layout.alignment: Qt.AlignHCenter
                Layout.fillHeight: true
                spacing: 0
                Repeater {
                    id: knobs
                    model: root.params.length
                    delegate: Ui.FxKnob {
                        required property int index
                        readonly property var spec: root.params[index] || ["", "", 0, 1, 0.01, ""]
                        readonly property string field: spec[0]
                        objectName: "fxKnob_" + field
                        Layout.preferredWidth: Math.min(148, (root.availableWidth - 36) / Math.max(1, knobs.count))
                        tokens: root.tokens
                        valueTools: programs
                        enabled: !root.mixGestures.armed
                        accent: root.reverb2 && (field === "decay_s" || field === "bass_ratio") ? "#65d6ff" : root.ink
                        from: spec[2]
                        to: spec[3]
                        stepSize: spec[4]
                        unit: spec[5]
                        label: spec[1]
                        hint: root.compressor ? (programs.compressorHints[field] || "") : root.reverb2 ? (programs.roomHints[field] || "") : ""
                        logarithmic: !!spec[6]
                        bipolar: from < 0 && to > 0
                        scaleFactor: unit === "%" ? 100 : 1
                        decimals: field === "q" ? 3 : stepSize * scaleFactor >= 1 ? 0 : stepSize >= 0.1 ? 1 : 2
                        defaultValue: root.defaults ? Number(root.defaults[field] ?? from) : from
                        value: root.program ? Number(root.program[field] ?? from) : from
                        onPreview: next => root.audition(field, next)
                        onCommitted: next => {
                            const token = root.listening;
                            root.listening = "";
                            if (token)
                                root.change(field, next, token);
                            root.clearDraft();
                        }
                        onCancelled: root.clearDraft()
                    }
                }
            }
            RowLayout {
                visible: root.compressor
                enabled: !root.mixGestures.armed
                Layout.fillWidth: true
                spacing: 8
                Caption { text: "Détecteur" }
                TrackDestination {
                    objectName: "fxDetector"
                    Layout.fillWidth: true
                    Layout.minimumWidth: 130
                    model: root.compressor ? [{id: "", name: "Entrée de cet insert"}].concat(
                        (root.project.tracks || []).filter(t => t.id !== root.track?.id)) : []
                    currentIndex: Math.max(0, model.findIndex(t => String(t.id) === root.insert?.sidechain?.source))
                    Accessible.name: "Source du détecteur du compresseur"
                    onActivated: index => root.route(model[index].id, root.insert.sidechain.tap)
                }
                Ui.ComboBox {
                    objectName: "fxDetectorTap"
                    model: ["Pré-fader", "Post-fader"]
                    enabled: !!root.insert?.sidechain?.source
                    currentIndex: root.insert?.sidechain?.tap === "PostFader" ? 1 : 0
                    Accessible.name: "Position du détecteur sur la source externe"
                    onActivated: index => root.route(root.insert.sidechain.source, index === 0 ? "PreFader" : "PostFader")
                }
                Caption {
                    Layout.leftMargin: 12
                    text: "Relâchement · " + Math.round(root.tempo) + " BPM"
                }
                Repeater {
                    model: root.compressor ? [16,8,4] : []
                    delegate: ActionButton {
                        required property int modelData
                        readonly property int ms: Math.round(240000 / (root.tempo * modelData))
                        objectName: "fxRelease_" + modelData
                        enabled: ms >= 10 && ms <= 2000
                        highlighted: root.compressor && root.program.release_ms === ms
                        text: "1/" + modelData
                        tip: "Régler le relâchement sur " + ms + " ms au tempo actuel. Durée fixe."
                        Accessible.name: text + " · " + tip
                        onInvoke: root.change("release_ms", ms)
                    }
                }
            }
            RowLayout {
                visible: !root.eq && !root.compressor
                Layout.fillWidth: true
                Layout.preferredHeight: 32
                spacing: 5
                Caption {
                    visible: root.echo
                    text: Number(root.tempo.toFixed(2)).toLocaleString(Qt.locale("fr_FR"), "f", Number.isInteger(root.tempo) ? 0 : 1) + " BPM"
                    Layout.rightMargin: 4
                }
                Repeater {
                    model: root.echo ? [["1/16", 0.25], ["1/8 T", 1/3], ["1/8", 0.5], ["1/8 ·", 0.75], ["1/4", 1], ["1/4 ·", 1.5], ["1/2", 2]] : []
                    delegate: ActionButton {
                        required property int index
                        required property var modelData
                        readonly property int ms: Math.round(60000 / root.tempo * modelData[1])
                        objectName: "fxDivision_" + index
                        text: modelData[0]
                        enabled: ms >= 1 && ms <= 1000
                        highlighted: root.echo && !!root.program && Math.round(root.program.time_ms) === ms
                        tip: ms + " ms" + (enabled ? " · Durée fixe au tempo actuel" : " · Maximum 1 000 ms")
                        Accessible.name: text + " · " + tip
                        onInvoke: root.change("time_ms", ms)
                    }
                }
                ActionButton {
                    visible: root.echo
                    objectName: "fxTap"
                    text: "Tap"
                    tip: "Tapez plusieurs fois pour donner le rythme. Moyenne des quatre derniers intervalles."
                    onInvoke: root.tap()
                }
                Caption {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    text: root.echo ? "" : root.reverb2 ? root.roomHelp : root.room ? (root.wet ? "Retour traité à 100 % · Dosez l’envoi depuis la piste."
                            : root.kind === "Space" ? "Le pré-délai sépare la voix des premières réflexions."
                            : "Pour une durée réglable jusqu’à 20 s, passez à Reverb 2.")
                            : root.description ? root.description.hint : ""
                    wrapMode: Text.Wrap
                }
                ActionButton {
                    visible: root.room && !root.reverb2
                    objectName: "fxUpgradeRoom"
                    text: "Reverb 2 · 12 s"
                    accent: true
                    tip: "Passer à Reverb 2 en gardant les réglages communs, le mix et l’automation. Ctrl+Z pour annuler."
                    onInvoke: root.convert("Reverb2")
                }
                ActionButton {
                    visible: !!root.variants[root.kind]
                    objectName: "fxConvert"
                    text: root.variants[root.kind] ? "Vers " + programs.catalog[root.variants[root.kind]].tab : ""
                    enabled: root.kind !== "PingPong" || (!!root.program && root.program.feedback <= 0.75)
                    tip: enabled ? "Remplacer sur le même insert en conservant les réglages communs. Ctrl+Z pour annuler."
                                 : "Réduisez la répétition à 75 % pour revenir au delay classique."
                    onInvoke: root.convert("")
                }
                ActionButton {
                    visible: root.room && !!root.track && ["Audio", "Instrument"].includes(root.track.kind)
                    enabled: !root.bypassed && root.index === root.chain.length - 1
                    text: "Retour dédié…"
                    objectName: "fxReturn"
                    tip: enabled ? "Séparer la réverbération sur un bus avec son propre volume"
                                 : "Placez la réverbération active en dernière position."
                    onInvoke: root.returnRequested(root.insert)
                }
            }
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 36
            color: root.tokens.panelRaised
            radius: 7
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 18
                anchors.rightMargin: 18
                Caption {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    color: root.notice || root.reading || root.bypassed ? root.tokens.amber : root.tokens.muted
                    text: root.notice || (root.bypassed ? "Réactivez l’effet pour l’entendre."
                        : root.reading ? "Vous réglez la valeur de base de l’insert."
                        : root.eq ? "Clic pour ajouter    ·    Glisser pour régler    ·    Molette pour le Q    ·    Clic droit pour les formes"
                        : root.compressor ? "Seuil et ratio sur la courbe    ·    Maj pour affiner    ·    Échap pour annuler"
                        : root.echo ? "T = triolet    ·    Point = note pointée    ·    Durée fixe en ms"
                        : !root.insert ? "Les effets traitent tous les clips de la piste."
                        : "Glisser pour régler    ·    Maj pour affiner    ·    Double-clic pour rétablir")
                    ToolTip.visible: truncated && footerHover.hovered
                    ToolTip.text: text
                    HoverHandler { id: footerHover }
                }
                Caption {
                    objectName: "fxPreviewState"
                    visible: !!root.insert
                    color: root.reading || root.bypassed ? root.tokens.amber : root.canPreview ? root.ink : root.tokens.muted
                    text: root.previewHint
                }
            }
        }
    }
}
