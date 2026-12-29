pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

ColumnLayout {
    id: root
    required property var rack
    required property var modelData
    required property Ui.EffectPrograms catalog
    readonly property var manager: rack.manager
    readonly property var tokens: rack.tokens
    readonly property var effect: modelData.effect
    readonly property var program: effect.program
    readonly property string device: String(effect.id)
    readonly property string kind: program.kind
    readonly property int position: rack.index
    readonly property var spec: catalog.catalog[kind]
    readonly property bool editable: rack.editable && modelData.key === rack.contextKey && device === rack.device
    property string graphHint: ""
    readonly property bool eq: kind === "ParametricEq" || kind === "MultiEq"
    readonly property bool compressor: kind === "Compressor"
    readonly property bool room: ["Reverb", "Reverb2", "Space"].includes(kind)
    readonly property bool wet: !compressor && manager.track?.kind === "Bus" && program.mix === 1
    readonly property bool reading: manager.mixGestures.reading(manager.track, effect.control.parameter, effect)
    readonly property var parameters: [first, second, third, attack, release, lookahead, mix].filter(p => p.spec)
    readonly property var invalid: parameters.find(p => !p.valid) ?? null
    readonly property bool pending: parameters.some(p => p.changed)
    readonly property var displayProgram: {
        if (!pending || invalid)
            return program;
        const draft = Object.assign({}, program);
        for (const p of parameters)
            draft[p.spec[0]] = p.value;
        return draft;
    }
    readonly property string status: {
        if (manager.track?.frozen)
            return "Piste gelée · Dégelez la piste pour modifier ses effets.";
        if (manager.mixGestures.armed)
            return "Passe d’automation armée · Réglez la piste dans la console (F3).";
        if (invalid)
            return invalid.caption + " · " + invalid.range;
        if (pending)
            return "Réglages en attente · Entrée pour appliquer, Échap pour annuler.";
        if (effect.bypassed)
            return "Bypass · Cliquez sur OFF pour réactiver cet effet.";
        if (reading)
            return catalog.controlSpec(effect)[1] + " · Read · La courbe prime sur la valeur de base.";
        if (graphHint)
            return graphHint;
        if (room && program.damping > 0.8)
            return "Réduisez l’absorption pour conserver les aigus dans la résonance.";
        if (wet)
            return "Les préréglages conservent le mix à 100 %. Dosez le retour dans la console (F3).";
        if (compressor)
            return "Le détecteur reste hors mix. Mute le coupe, Solo le conserve. Anticipation compensée même en bypass.";
        return spec.hint;
    }
    spacing: rack.compact ? 5 : 10

    function move(step) {
        if (!editable || position + step < 0 || position + step >= rack.chain.length)
            return;
        const before = rack.chain[step < 0 ? position - 1 : position + 2];
        manager.send("effect.move", {device, before: before ? String(before.id) : null});
    }
    function apply(next) {
        if (editable && next)
            manager.send("effect.set", {device, program: next, bypassed: effect.bypassed});
    }
    function commit() {
        if (invalid)
            invalid.correct();
        else if (pending)
            apply(displayProgram);
    }
    function preset(values) {
        const next = Object.assign(catalog.create(values.kind || kind), values);
        if (wet)
            next.mix = 1;
        apply(next);
    }
    function duration(seconds) {
        const next = catalog.create("Reverb2");
        for (const key of Object.keys(next)) {
            if (key !== "kind" && key in program)
                next[key] = program[key];
        }
        next.decay_s = seconds;
        apply(next);
    }

    component Action: TrackAction {
        contextKey: root?.rack?.contextKey || ""
        enabled: !!root?.editable
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: 5
        Label {
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            text: root.spec.title
            elide: Text.ElideRight
            font.weight: Font.DemiBold
            font.pixelSize: 16
            color: root.tokens.text
        }
        Action {
            objectName: "effectUp_" + root.position
            enabled: root.editable && root.position > 0
            text: "←"
            font.pixelSize: 18
            quiet: false
            hint: "Déplacer " + root.spec.title + " vers la gauche"
            Accessible.name: hint
            onInvoke: root.move(-1)
        }
        Action {
            objectName: "effectDown_" + root.position
            enabled: root.editable && root.position + 1 < root.rack.chain.length
            text: "→"
            font.pixelSize: 18
            quiet: false
            hint: "Déplacer " + root.spec.title + " vers la droite"
            Accessible.name: hint
            onInvoke: root.move(1)
        }
        Action {
            objectName: "editEffect_" + root.position
            Layout.leftMargin: 8
            text: "Éditeur  F5"
            glyph: "mixer"
            quiet: false
            hint: "Tous les réglages de " + root.spec.title + " · F5"
            Accessible.name: hint
            onInvoke: root.manager.editEffect(root.manager.selectedTrack, root.device)
        }
        RemoveInsertButton {
            objectName: "removeEffect_" + root.position
            Layout.leftMargin: 12
            tokens: root.tokens
            effectName: root.spec.title
            trackName: root.manager.track?.name ?? ""
            contextKey: root.rack.contextKey
            enabled: root.editable
            onInvoke: root.manager.requestEffectRemoval(root.effect)
        }
    }
    Ui.InteractiveEffect {
        visible: root.eq || root.compressor
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        Layout.fillHeight: true
        Layout.minimumHeight: root.eq ? 214 : 150
        Layout.preferredHeight: root.eq ? 235 : 165
        tokens: root.tokens
        accent: root.manager.trackTint
        program: root.program
        displayProgram: root.displayProgram
        track: root.manager.track
        mixGestures: root.manager.mixGestures
        insert: root.effect
        project: root.manager.project
        meters: root.manager.meters
        sampleRate: root.manager.sampleRate || 48000
        automated: root.reading
        contextKey: root.rack.contextKey
        compact: true
        editable: root.editable && !root.pending
        rememberedBand: root.rack.selectedBand
        onBandChosen: index => root.rack.selectedBand = index
        onCommitted: next => root.apply(next)
        onHint: message => root.graphHint = message
    }
    Ui.FxDisplay {
        visible: !root.eq && !root.compressor && root.rack.height >= 320
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        Layout.fillHeight: true
        Layout.minimumHeight: 86
        Layout.preferredHeight: 86
        tokens: root.tokens
        program: root.displayProgram
        bypassed: root.effect.bypassed
        tempo: Number(root.manager.project.tempo) || 120
        accent: root.manager.trackTint
    }

    // Keep the projection's native units so a group of exact values can
    // be sent as one command. The graph follows valid, unapplied changes.
    component Parameter: ColumnLayout {
        id: field
        required property string key
        required property var spec
        readonly property string caption: spec ? spec[1] : ""
        readonly property string unit: spec && spec[5] !== "%" ? spec[5] : ""
        readonly property string range: spec ? "De " + String(spec[2]).replace(".", ",") + " à "
            + String(spec[3]).replace(".", ",") + (unit ? " " + unit : "") : ""
        readonly property real value: root.manager.number(entry.text)
        readonly property bool valid: !!spec && Number.isFinite(value) && value >= spec[2] && value <= spec[3]
        readonly property bool changed: !!spec && Math.fround(value) !== Math.fround(root.program[spec[0]])
        visible: !!spec
        Layout.fillWidth: true
        Layout.preferredWidth: 1
        Layout.minimumWidth: 0
        Layout.maximumWidth: 185
        spacing: 3

        function reset() {
            entry.text = root.effect.programText[key];
        }
        function correct() {
            entry.forceActiveFocus(Qt.ShortcutFocusReason);
            entry.selectAll();
        }
        function adjust(step, fine) {
            if (valid) {
                const next = Math.min(spec[3], Math.max(spec[2], value + step * spec[4] / (fine ? 10 : 1)));
                entry.text = root.catalog.formatValue(next, 1, 0);
                entry.selectAll();
            }
        }

        Label {
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            text: field.caption
            color: root.tokens.muted
            elide: Text.ElideRight
            font.pixelSize: 12
        }
        Ui.TextField {
            inputMethodHints: Qt.ImhFormattedNumbersOnly
            id: entry
            objectName: "effect" + field.key[0].toUpperCase() + field.key.slice(1) + "_" + root.position
            enabled: root.editable
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            text: root.effect.programText[field.key] || ""
            rightPadding: suffix.implicitWidth + 10
            color: !field.valid ? root.tokens.danger : field.changed ? root.tokens.accent : root.tokens.text
            Accessible.name: root.spec.title + " · " + field.caption + " · " + field.range
            Accessible.description: "Flèches haut et bas pour régler. Maj affine le pas. Entrée applique les valeurs ensemble."
            ToolTip.visible: hovered || (activeFocus && !field.valid)
            ToolTip.delay: 450
            ToolTip.text: field.caption + " · " + field.range + "\n" + Accessible.description
            Label {
                id: suffix
                anchors.verticalCenter: parent.verticalCenter
                anchors.right: parent.right
                anchors.rightMargin: 6
                text: field.spec?.[5] === "%" && field.valid ? Math.round(field.value * 100) + " %" : field.unit
                color: root.tokens.muted
                font.pixelSize: 11
                Accessible.ignored: true
            }
            onAccepted: root.commit()
            Keys.onUpPressed: event => field.adjust(1, event.modifiers & Qt.ShiftModifier)
            Keys.onDownPressed: event => field.adjust(-1, event.modifiers & Qt.ShiftModifier)
            Keys.onShortcutOverride: event => {
                if (event.key === Qt.Key_Escape && root.pending)
                    event.accepted = true;
            }
            Keys.onEscapePressed: event => {
                event.accepted = root.pending;
                for (const p of root.parameters)
                    p.reset();
            }
        }
    }
    RowLayout {
        Layout.fillWidth: true
        visible: !root.eq
        Layout.maximumWidth: root.parameters.length * 197 + 85
        Layout.alignment: Qt.AlignLeft
        spacing: root.compressor ? 6 : 12
        Parameter { id: first; key: "first"; spec: root.eq ? null : root.spec.params[0] }
        Parameter { id: second; key: "second"; spec: !root.eq && root.spec.params.length >= 3 ? root.spec.params[1] : null }
        Parameter {
            id: third
            key: "third"
            spec: root.eq ? null : root.program.mix !== undefined && !root.compressor ? root.catalog.mixParameter : root.spec.params[2] ?? null
        }
        Parameter { id: attack; key: "attack"; spec: root.compressor ? root.spec.params[3] : null }
        Parameter { id: release; key: "release"; spec: root.compressor ? root.spec.params[4] : null }
        Parameter { id: lookahead; key: "lookahead"; spec: root.compressor ? root.spec.params[5] : null }
        Parameter { id: mix; key: "mix"; spec: root.compressor ? root.spec.params[6] : null }
        Action {
            objectName: "applyEffect_" + root.position
            Layout.alignment: Qt.AlignBottom
            text: "Appliquer"
            quiet: false
            accent: root.pending && !root.invalid
            hint: "Appliquer les paramètres de " + root.spec.title + " · Entrée"
            onInvoke: root.commit()
        }
    }

    RowLayout {
        visible: root.compressor
        enabled: root.editable
        Layout.fillWidth: true
        spacing: 8
        Label {
            text: "Détecteur"
            color: root.tokens.muted
        }
        TrackDestination {
            id: detector
            objectName: "effectDetector_" + root.position
            Layout.fillWidth: true
            Layout.minimumWidth: 130
            model: [{id: "", name: "Entrée de cet insert"}].concat(root.manager.tracks.filter(t => String(t.id) !== root.manager.selectedTrack))
            currentIndex: Math.max(0, model.findIndex(t => String(t.id) === root.effect.sidechain.source))
            Accessible.name: "Source du détecteur compresseur, séparée du mix"
        }
        Label {
            text: "Gain"
            color: root.tokens.muted
        }
        Ui.TextField {
            inputMethodHints: Qt.ImhFormattedNumbersOnly
            id: gain
            objectName: "effectDetectorGain_" + root.position
            Layout.preferredWidth: 74
            text: root.effect.sidechain.gainText
            readonly property real value: root.manager.number(text)
            readonly property bool valid: Number.isFinite(value) && value >= 0 && value <= 2
            color: valid ? root.tokens.text : root.tokens.danger
            Accessible.name: "Gain du détecteur de zéro à deux"
            ToolTip.visible: hovered || (activeFocus && !valid)
            ToolTip.text: "Gain du détecteur de 0 à 2"
            onAccepted: link.applySource()
        }
        Ui.ComboBox {
            id: tap
            objectName: "effectDetectorTap_" + root.position
            model: ["Pré-fader", "Post-fader"]
            currentIndex: root.effect.sidechain.tap === "PostFader" ? 1 : 0
            Accessible.name: "Détecteur avant ou après gain et panoramique de la source"
        }
        Action {
            id: link
            objectName: "applySidechain_" + root.position
            text: "Relier"
            quiet: false
            hint: "Appliquer la source du détecteur pour ce compresseur"
            Accessible.name: hint
            function applySource() {
                if (!root.editable || !gain.valid || detector.currentIndex < 0)
                    return;
                root.manager.send("effect.sidechain", {
                    device: root.device,
                    source: String(detector.model[detector.currentIndex].id),
                    gain: gain.value,
                    tap: tap.currentIndex === 0 ? "PreFader" : "PostFader"
                });
            }
            onInvoke: applySource()
        }
    }
    RowLayout {
        Layout.fillWidth: true
        visible: !root.compressor
        spacing: 5
        Label {
            text: root.kind === "Reverb2" ? "Durée" : "Préréglages"
            color: root.tokens.muted
            Layout.rightMargin: 5
            font.pixelSize: 12
        }
        Repeater {
            model: root.kind === "Reverb2" || root.compressor ? [] : root.kind === "Reverb"
                ? [["Pièce", {room_size: 0.38, damping: 0.42, mix: 0.2}],
                   ["Grande pièce", {room_size: 0.85, damping: 0.25, mix: 0.45}]]
                : root.catalog.presets[root.kind]
            delegate: Action {
                required property int index
                required property var modelData
                objectName: (root.kind === "Reverb" ? (index ? "reverbLong_" : "reverbShort_") : "effectPreset_" + index + "_") + root.position
                enabled: root.editable && !root.pending
                text: modelData[0]
                quiet: false
                hint: "Appliquer « " + text + " »" + (root.wet ? " en gardant le mix à 100 %" : "") + " · Ctrl+Z pour annuler"
                onInvoke: root.preset(modelData[1])
            }
        }
        Repeater {
            model: root.kind === "Reverb2" ? [2, 6, 12, 20] : []
            delegate: Action {
                required property int modelData
                objectName: "trackDecay_" + root.position + "_" + modelData
                enabled: root.editable && !root.pending
                text: modelData + " s"
                quiet: false
                highlighted: root.program.decay_s === modelData
                hint: "Régler la durée sur " + modelData + " secondes"
                onInvoke: root.duration(modelData)
            }
        }
        Item { Layout.fillWidth: true }
        Action {
            objectName: "reverbUpgrade_" + root.position
            visible: root.room && root.kind !== "Reverb2"
            enabled: root.editable && !root.pending
            text: "Reverb 2 · 12 s"
            hint: "Passer à Reverb 2 en gardant les réglages communs et le mix · Ctrl+Z pour annuler"
            onInvoke: root.duration(12)
        }
        Action {
            objectName: "reverbReturn_" + root.position
            visible: root.room && ["Audio", "Instrument"].includes(root.manager.track?.kind)
            enabled: root.editable && !root.pending && !root.effect.bypassed && root.position === root.rack.chain.length - 1
            text: "Retour dédié…"
            quiet: false
            hint: "Créer un bus de réverbération indépendant · Placez l’effet actif en fin de chaîne."
            onInvoke: root.manager.openReturn(root.effect)
        }
    }
    Label {
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        visible: root.rack.height >= 348 || root.rack.height < 320 || root.pending || !root.editable
        text: root.status
        font.pixelSize: 12
        elide: Text.ElideRight
        color: root.invalid ? root.tokens.danger : root.pending || root.effect.bypassed || root.reading || !root.editable
            ? root.tokens.amber : root.tokens.muted
        HoverHandler { id: statusHover }
        ToolTip.visible: truncated && statusHover.hovered
        ToolTip.text: text
    }
    Item {
        visible: !root.eq && !root.compressor && root.rack.height < 320
        Layout.fillHeight: true
    }
}
