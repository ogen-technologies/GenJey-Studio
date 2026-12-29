pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "effectLibrary"
    required property var tokens
    required property var session
    required property var project
    required property var track
    required property var mixGestures
    modal: true
    title: "Chaînes d’effets"
    width: Math.min(780, parent.width - 40)
    height: Math.min(474, parent.height - 44)
    padding: 18
    header: Item {}
    background: Rectangle {
        color: root.tokens.panel
        radius: 7
        border.color: root.tokens.border
    }
    property string captured: ""
    property string feedback: ""
    property string saved: ""
    onNewNameChanged: saved = ""
    property bool removing: false
    property int chosen: 0
    readonly property string scope: track ? [project.session, project.revision, track.id].join("/") : ""
    readonly property bool current: !!track && !track.frozen && scope === captured
    readonly property int freeSlots: track ? 4 - track.effects.length : 0
    readonly property bool personal: tabs.currentIndex === 1
    readonly property var choices: personal ? bank.entries : factory
    readonly property var choice: choices[chosen] || null
    readonly property int delayMs: Math.round(60000 / (Number(project.tempo) || 120)
                                               * [0.25, 1 / 3, 0.5, 0.75, 1][division.currentIndex])
    readonly property bool hasDelay: !personal && !!choice && choice.effects.some(e => ["Delay", "PingPong"].includes(e.program.kind))
    readonly property bool overTime: hasDelay && delayMs > 1000
    readonly property bool canApply: current && !!choice && !overTime && choice.effects.length <= freeSlots
    readonly property string newName: nameInput.text.trim()
    readonly property bool duplicate: bank.entries.some(p => p.name.toLocaleLowerCase() === newName.toLocaleLowerCase())
    readonly property bool canStore: current && track.effects.length > 0 && !bank.damaged && newName.length > 0
                                     && !duplicate && bank.entries.length < bank.limit

    Ui.EffectPrograms { id: programs }
    Ui.LocalLibrary {
        id: bank
        session: root.session
        effects: true
        valid: entry => !!entry && typeof entry.name === "string" && entry.name.trim().length > 0
            && entry.name.length <= 48 && Array.isArray(entry.effects) && entry.effects.length >= 1
            && entry.effects.length <= 4 && entry.effects.every(e => {
                if (!e || !e.program || typeof e.bypassed !== "boolean")
                    return false;
                if (e.program.kind === "MultiEq")
                    return programs.validEq(e.program);
                const shape = programs.create(e.program.kind);
                return shape !== null && Object.keys(shape).length === Object.keys(e.program).length
                    && Object.keys(shape).every(k => k === "kind" || Number.isFinite(e.program[k]));
            })
    }
    function insert(kind, values) {
        return {program: Object.assign(programs.create(kind), values), bypassed: false};
    }
    // Time is committed in ms. Changing the project tempo later never silently retunes an insert.
    readonly property var factory: [
        {name: "Écho et espace", hint: "Répétitions au tempo, puis une pièce courte.", effects: [
            insert("Delay", {time_ms: delayMs, feedback: 0.28, mix: 0.22}),
            insert("Reverb", {room_size: 0.38, damping: 0.48, mix: 0.14})]},
        {name: "Voix en avant", hint: "Compression légère et présence dans le médium.", effects: [
            insert("Compressor", {threshold_db: -16, ratio: 2.5, attack_ms: 12, mix: 0.8}),
            insert("ParametricEq", {frequency_hz: 3200, q: 0.85, gain_db: 1.8})]},
        {name: "Batterie parallèle", hint: "Préserve les attaques et densifie les frappes.", effects: [
            insert("Compressor", {threshold_db: -22, ratio: 6, attack_ms: 18, release_ms: 90, mix: 0.4}),
            insert("Drive", {amount: 2.2, mix: 0.12})]},
        {name: "Basse ronde", hint: "Harmoniques douces et atténuation des aigus.", effects: [
            insert("Drive", {amount: 2.5, mix: 0.16}), insert("LowPass", {cutoff_hz: 4400})]},
        {name: "Écho au tempo", hint: "Un seul delay calé sur la pulsation du projet.", effects: [
            insert("Delay", {time_ms: delayMs, feedback: 0.38, mix: 0.24})]},
        {name: "Réverbération longue", hint: "Reverb 2 · Une traîne claire de 12 secondes pour les sons courts.", effects: [
            insert("Reverb2", programs.presets.Reverb2[2][1])]},
        {name: "Voix large", hint: "Doublage subtil puis réverbération décalée, sans encombrer les graves.", effects: [
            insert("Chorus", {depth: 0.28, mix: 0.2}), insert("Space", {predelay_ms: 52, low_cut_hz: 210, mix: 0.23})]},
        {name: "Rebonds stéréo", hint: "Échos alternés au tempo dans une salle lumineuse.", effects: [
            insert("PingPong", {time_ms: delayMs, feedback: 0.42, mix: 0.32}), insert("Space", {mix: 0.18})]},
        {name: "Mouvement analogique", hint: "Saturation et balayage lent du phaser.", effects: [
            insert("Drive", {amount: 2, mix: 0.14}), insert("Phaser", {rate_hz: 0.25, mix: 0.42})]}
    ]
    function summary(p) {
        const mix = " · Mix " + Math.round(100 * (p.mix || 0)) + " %";
        switch (p.kind) {
        case "Chorus":
        case "Phaser": return p.rate_hz + " Hz · Profondeur " + Math.round(p.depth * 100) + " %" + mix;
        case "Space": return "Taille " + Math.round(p.room_size * 100) + " % · Pré-délai " + Math.round(p.predelay_ms) + " ms" + mix;
        case "PingPong":
        case "Delay": return Math.round(p.time_ms) + " ms · Répétition " + Math.round(p.feedback * 100) + " %" + mix;
        case "Reverb2": return "Durée " + Number(p.decay_s.toFixed(2)).toLocaleString(Qt.locale("fr_FR"), "f", 2) + " s · Pré-délai " + Math.round(p.predelay_ms) + " ms" + mix;
        case "Reverb": return "Taille " + Math.round(p.room_size * 100) + " % · Amorti " + Math.round(p.damping * 100) + " %" + mix;
        case "Compressor": return p.threshold_db + " dB · Ratio " + p.ratio + "∶1" + mix;
        case "MultiEq": return programs.bandText(p) + " · 1 insert";
        case "ParametricEq": return p.frequency_hz + " Hz · Q " + p.q + " · " + p.gain_db + " dB";
        case "Drive": return "Intensité × " + p.amount + mix;
        case "LowPass": return "Coupure " + p.cutoff_hz + " Hz";
        }
        return "";
    }
    function choose(index) {
        feedback = "";
        saved = "";
        removing = false;
        chosen = index;
    }
    function apply() {
        if (!canApply)
            return;
        const request = {session: String(project.session), revision: String(project.revision),
                         track: String(track.id), effects: choice.effects};
        const count = track.effects.length;
        if (session.dispatch_checked("effect.appendChain", JSON.stringify(request), 0, 0)) {
            mixGestures.selectAdded(request.track, count);
            close();
        } else
            feedback = session.status;
    }
    function store() {
        if (!canStore)
            return;
        const item = {name: newName, effects: track.effects.map(e => ({program: e.program, bypassed: e.bypassed}))};
        if (bank.update([item].concat(bank.entries))) {
            nameInput.clear();
            tabs.currentIndex = 1;
            choose(0);
            saved = "« " + item.name + " » mémorisée sur cet ordinateur.";
        }
    }
    onOpened: {
        captured = scope;
        bank.reload();
        nameInput.clear();
        tabs.currentIndex = 0;
        division.currentIndex = 2;
        choose(0);
        list.forceActiveFocus(Qt.ShortcutFocusReason);
    }
    contentItem: ColumnLayout {
        spacing: 12
        RowLayout {
            Label {
                text: root.title
                font.pixelSize: 19
                font.weight: Font.DemiBold
            }
            Label {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                text: root.track ? "Piste · " + root.track.name : "Sélectionnez une piste"
                textFormat: Text.PlainText
                elide: Text.ElideRight
                horizontalAlignment: Text.AlignRight
                color: root.tokens.accent
            }
        }
        RowLayout {
            spacing: 16
            Layout.fillHeight: true
            ColumnLayout {
                Layout.preferredWidth: root.width < 750 ? 210 : 232
                Layout.maximumWidth: root.width < 750 ? 210 : 232
                Layout.fillHeight: true
                TabBar {
                    id: tabs
                    Layout.fillWidth: true
                    background: Item {}
                    onCurrentIndexChanged: root.choose(0)
                    Ui.TabButton { text: "Studio" }
                    Ui.TabButton { text: "Mes chaînes"; objectName: "personalFxTab" }
                }
                ListView {
                    id: list
                    objectName: "chainChoices"
                    Layout.fillHeight: true
                    Layout.fillWidth: true
                    model: root.choices
                    clip: true
                    activeFocusOnTab: true
                    keyNavigationEnabled: false
                    boundsBehavior: Flickable.StopAtBounds
                    currentIndex: root.chosen
                    highlightMoveDuration: 0
                    ScrollBar.vertical: Ui.ScrollBar {}
                    Accessible.name: "Chaînes d’effets, flèches pour parcourir, Entrée pour ajouter"
                    Keys.onUpPressed: root.choose(Math.max(0, root.chosen - 1))
                    Keys.onDownPressed: if (count) root.choose(Math.min(count - 1, root.chosen + 1))
                    Keys.onReturnPressed: root.apply()
                    Keys.onEnterPressed: root.apply()
                    delegate: ItemDelegate {
                        id: preset
                        required property int index
                        required property var modelData
                        objectName: "fxPreset_" + index
                        width: list.width - 10
                        height: 34
                        activeFocusOnTab: false
                        highlighted: root.chosen === index
                        Accessible.name: modelData.name
                        Accessible.role: Accessible.ListItem
                        Accessible.selected: highlighted
                        onClicked: {
                            list.forceActiveFocus();
                            root.choose(index);
                        }
                        background: Rectangle {
                            color: preset.highlighted ? root.tokens.selection : preset.hovered ? root.tokens.surface : "transparent"
                            border.color: preset.highlighted && list.activeFocus ? root.tokens.accent : "transparent"
                            radius: root.tokens.radius
                        }
                        contentItem: Label {
                            text: preset.modelData.name
                            textFormat: Text.PlainText
                            verticalAlignment: Text.AlignVCenter
                            elide: Text.ElideRight
                        }
                    }
                    Label {
                        visible: !list.count
                        width: list.width - 12
                        anchors.verticalCenter: parent.verticalCenter
                        wrapMode: Text.Wrap
                        color: root.tokens.muted
                        text: "Mémorisez les effets de la piste ci-dessous pour les réutiliser dans un autre projet."
                    }
                }
            }
            Rectangle { Layout.fillHeight: true; implicitWidth: 1; color: root.tokens.border }
            ColumnLayout {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.fillHeight: true
                spacing: 6
                RowLayout {
                    Label {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        text: root.choice?.name || "Mes chaînes"
                        textFormat: Text.PlainText
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                        font.pixelSize: 16
                    }
                    Ui.Button {
                        visible: root.personal && !!root.choice
                        objectName: "removeSavedFx"
                        text: root.removing ? "Confirmer le retrait" : "Oublier"
                        quiet: true
                        palette.buttonText: root.tokens.danger
                        onClicked: {
                            if (!root.removing)
                                root.removing = true;
                            else {
                                bank.update(bank.entries.filter((_, index) => index !== root.chosen));
                                root.choose(0);
                            }
                        }
                    }
                }
                Label {
                    Layout.fillWidth: true
                    color: root.tokens.muted
                    text: root.personal ? "Programmes et bypass copiés, sans automation ni sidechain." : root.choice?.hint || ""
                    wrapMode: Text.Wrap
                }
                Repeater {
                    model: root.choice?.effects || []
                    delegate: Rectangle {
                        required property int index
                        required property var modelData
                        Layout.fillWidth: true
                        implicitHeight: 40
                        color: root.tokens.well
                        radius: root.tokens.radius
                        RowLayout {
                            anchors.fill: parent
                            anchors.margins: 7
                            Label { text: index + 1; color: root.tokens.accent }
                            Label {
                                text: programs.title(modelData.program.kind) + (modelData.bypassed ? " · OFF" : "")
                                font.weight: Font.DemiBold
                            }
                            Label {
                                Layout.fillWidth: true
                                Layout.minimumWidth: 0
                                elide: Text.ElideRight
                                text: root.summary(modelData.program)
                                HoverHandler { id: previewHover }
                                ToolTip.visible: truncated && previewHover.hovered
                                ToolTip.text: text
                                color: root.tokens.muted
                                font.pixelSize: 12
                                horizontalAlignment: Text.AlignRight
                            }
                        }
                    }
                }
                RowLayout {
                    visible: root.hasDelay
                    Label { text: root.project.tempo + " BPM" }
                    Ui.ComboBox {
                        id: division
                        objectName: "chainDelayDivision"
                        Layout.preferredWidth: 172
                        Accessible.name: "Division du delay au tempo actuel"
                        model: ["Double croche", "Croche de triolet", "Croche", "Croche pointée", "Noire"]
                        currentIndex: 2
                        onActivated: root.feedback = ""
                    }
                    Label {
                        text: root.delayMs + " ms"
                        color: root.overTime ? root.tokens.amber : root.tokens.accent
                    }
                }
                Label {
                    visible: root.hasDelay
                    text: "La durée en millisecondes reste fixe après l’ajout."
                    color: root.tokens.muted
                    font.pixelSize: 12
                }
                Item { Layout.fillHeight: true }
            }
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: root.tokens.border }
        ColumnLayout {
            Layout.fillWidth: true
            visible: !!root.track?.effects.length
            spacing: 3
            RowLayout {
                Layout.fillWidth: true
                Label { text: "Effets de la piste" }
                Ui.TextField {
                    id: nameInput
                    objectName: "chainNameInput"
                    Layout.fillWidth: true
                    maximumLength: 48
                    placeholderText: "Nom pour réutiliser ces réglages"
                    Accessible.name: "Nom de la chaîne à mémoriser"
                    Accessible.description: saveState.text
                    onAccepted: root.store()
                }
                Ui.Button {
                    objectName: "saveFxChain"
                    text: "Mémoriser la chaîne"
                    enabled: root.canStore
                    onClicked: root.store()
                    Accessible.description: "Conserve les programmes et le bypass de la piste, sans automation ni sidechain."
                }
            }
            Label {
                id: saveState
                objectName: "chainSaveStatus"
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                textFormat: Text.PlainText
                elide: Text.ElideRight
                font.pixelSize: 12
                visible: text !== ""
                color: root.saved && !bank.error && root.current ? root.tokens.success : root.tokens.amber
                text: !root.current ? "" : bank.error || (root.duplicate ? "Ce nom existe déjà. Choisissez un autre nom."
                    : bank.entries.length >= bank.limit && root.newName ? "16 chaînes enregistrées. Retirez une chaîne pour en ajouter une."
                    : root.saved)
                HoverHandler { id: saveHover }
                ToolTip.visible: truncated && saveHover.hovered
                ToolTip.text: text
            }
        }
        RowLayout {
            Label {
                objectName: "chainApplyStatus"
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                maximumLineCount: 2
                elide: Text.ElideRight
                color: !root.canApply || root.feedback ? root.tokens.amber : root.tokens.muted
                text: !root.current ? "La piste a changé. Rouvrez les chaînes."
                    : root.overTime ? "Delay au-delà de 1 000 ms. Choisissez une division plus courte."
                    : !root.choice ? (bank.error || "Aucune chaîne enregistrée.")
                    : !root.canApply ? "Places disponibles sur cette piste · " + root.freeSlots + " sur 4. La chaîne demande "
                        + root.choice.effects.length + (root.choice.effects.length > 1 ? " places." : " place.")
                    : root.feedback || "Après ajout sur toute la piste · " + (4 - root.freeSlots + root.choice.effects.length) + " inserts sur 4"
            }
            Ui.Button { text: "Fermer"; onClicked: root.close() }
            Ui.Button {
                objectName: "applyFxChain"
                text: "Ajouter à la piste"
                accent: true
                enabled: root.canApply
                onClicked: root.apply()
            }
        }
    }
}
