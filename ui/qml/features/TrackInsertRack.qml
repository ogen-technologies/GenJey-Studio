pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Item {
    id: root
    required property var manager
    readonly property var tokens: manager.tokens
    readonly property var track: manager.track
    readonly property var chain: track ? track.effects : []
    readonly property string device: manager.mixGestures.selectedDevice(track)
    Binding {
        target: root.manager.mixGestures
        property: "rackEq"
        value: root.visible && root.manager.visible && root.manager.visibility !== Window.Minimized
            && ["ParametricEq","MultiEq"].includes(root.insert?.program?.kind) ? root.device : ""
    }
    property int selectedBand: 0
    onDeviceChanged: selectedBand = 0
    readonly property int index: chain.findIndex(e => String(e.id) === device)
    readonly property var insert: chain[index] || null
    readonly property bool editable: visible && !!track && !track.frozen && !manager.mixGestures.armed
    readonly property string contextKey: [visible, manager.editContext, device, editable].join("/")
    readonly property bool compact: height < 380
    readonly property string reach: {
        if (!track)
            return "Aucune piste";
        if (track.kind === "Bus" || track.kind === "Group")
            return "Tous les signaux reçus";
        const n = manager.clipCount(track);
        return "Toute la piste · " + n + (n > 1 ? " clips" : " clip");
    }

    Ui.EffectPrograms { id: programs }

    function add(kind) {
        if (editable && chain.length < 4)
            manager.send("effect.add", {program: programs.create(kind)});
    }
    function select(position) {
        const effect = chain[position];
        if (!effect)
            return;
        manager.mixGestures.selectInsert(manager.selectedTrack, String(effect.id));
        const target = slots.itemAt(position) as InsertSlot;
        target?.focusName();
    }
    function focusAfterRemoval(previous) {
        if (chain.length)
            select(Math.min(previous, chain.length - 1));
        else
            choice.forceActiveFocus(Qt.ShortcutFocusReason);
    }
    function summary(effect) {
        if (effect.program.kind === "MultiEq") return programs.bandText(effect.program);
        const spec = programs.controlSpec(effect);
        if (!spec)
            return "";
        const read = manager.mixGestures.reading(track, effect.control.parameter, effect);
        const value = programs.formatValue(effect.program[spec[0]], spec[5] === "%" ? 100 : 1, 0);
        return (read ? "Read · " : "") + (spec[0] === "mix" ? "Mix " : "") + value + " " + spec[5];
    }

    component InsertSlot: Rectangle {
        id: slot
        required property int index
        readonly property var effect: root.chain[index] || null
        readonly property bool current: index === root.index
        readonly property bool bypassed: !!effect && effect.bypassed
        readonly property var spec: effect ? programs.catalog[effect.program.kind] : null
        readonly property string title: spec?.title ?? ""
        objectName: "effectInsert_" + index
        Layout.fillWidth: true
        Layout.preferredWidth: 1
        Layout.minimumWidth: 0
        implicitHeight: root.compact ? 46 : 54
        radius: root.tokens.radius
        color: current ? root.tokens.selection : root.tokens.panelRaised
        border.color: current ? root.tokens.accent : "transparent"

        function focusName() {
            nameButton.forceActiveFocus(Qt.ShortcutFocusReason);
        }

        Rectangle {
            visible: slot.index > 0
            anchors.right: parent.left
            anchors.verticalCenter: parent.verticalCenter
            width: path.spacing
            height: 2
            color: root.manager.trackTint
        }
        RowLayout {
            anchors.fill: parent
            anchors.margins: 3
            anchors.rightMargin: 6
            spacing: 3
            TrackAction {
                id: nameButton
                objectName: "selectEffect_" + slot.index
                contextKey: root.contextKey
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumWidth: 0
                highlighted: slot.current
                horizontalPadding: 6
                padding: 1
                hint: "Insert " + (slot.index + 1) + " · " + slot.title + " · " + root.summary(slot.effect)
                Accessible.name: hint
                Accessible.selected: slot.current
                Accessible.description: "Sélectionner cet insert. Flèches gauche et droite pour parcourir la chaîne."
                background: Rectangle {
                    radius: root.tokens.radius
                    color: nameButton.hovered ? Qt.alpha(root.tokens.text, 0.07) : "transparent"
                    border.color: nameButton.visualFocus ? root.tokens.accent : "transparent"
                    border.width: 2
                }
                contentItem: RowLayout {
                    spacing: 8
                    Label {
                        text: slot.index + 1
                        color: slot.current ? root.tokens.accent : root.tokens.muted
                        font.weight: Font.DemiBold
                        font.pixelSize: 16
                        Accessible.ignored: true
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        spacing: 1
                        Label {
                            id: titleLabel
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                            // Do not measure against our own implicit label width.
                            text: metrics.advanceWidth > slot.width - 96 ? slot.spec?.tab ?? "" : slot.title
                            font.weight: Font.DemiBold
                            elide: Text.ElideRight
                            color: slot.bypassed ? root.tokens.muted : root.tokens.text
                            Accessible.ignored: true
                            TextMetrics { id: metrics; text: slot.title; font: titleLabel.font }
                        }
                        Label {
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                            text: root.summary(slot.effect)
                            elide: Text.ElideRight
                            font.pixelSize: 11
                            color: slot.current ? root.tokens.text : root.tokens.muted
                            Accessible.ignored: true
                        }
                    }
                }
                onInvoke: root.manager.mixGestures.selectInsert(root.manager.selectedTrack, String(slot.effect.id))
                Keys.onLeftPressed: root.select(slot.index - 1)
                Keys.onRightPressed: root.select(slot.index + 1)
            }
            TrackAction {
                objectName: "bypassEffect_" + slot.index
                contextKey: root.contextKey
                enabled: root.editable
                implicitWidth: 42
                implicitHeight: 28
                horizontalPadding: 2
                padding: 2
                font.pixelSize: 11
                font.weight: Font.DemiBold
                text: slot.bypassed ? "OFF" : "ON"
                quiet: false
                palette.button: root.tokens.well
                palette.buttonText: slot.bypassed ? root.tokens.amber : root.tokens.accent
                hint: (slot.bypassed ? "Réactiver " : "Désactiver ") + slot.title + " · Bypass"
                Accessible.name: hint
                Accessible.checkable: true
                Accessible.checked: !slot.bypassed
                onInvoke: root.manager.send("effect.bypass", {device: String(slot.effect.id), bypassed: !slot.bypassed})
            }
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: root.compact ? 6 : 10
        RowLayout {
            Layout.fillWidth: true
            spacing: 8
            Label {
                text: "Inserts"
                font.pixelSize: 16
                font.weight: Font.DemiBold
                color: root.tokens.text
            }
            Label {
                text: root.chain.length + " / 4"
                color: root.tokens.muted
                Accessible.name: root.chain.length + " inserts sur quatre"
            }
            Label {
                objectName: "trackSignalPath"
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.leftMargin: 8
                text: root.manager.removedInsert
                    ? root.manager.removedInsert + " retiré · Ctrl+Z" : root.reach
                textFormat: Text.PlainText
                elide: Text.ElideRight
                font.pixelSize: 12
                color: root.manager.removedInsert ? root.tokens.accent : root.tokens.muted
                Accessible.name: root.track && !root.manager.removedInsert ? root.manager.effectScope() + "\n" + root.track.soundPath : text
                HoverHandler { id: scopeHover }
                ToolTip.visible: scopeHover.hovered
                ToolTip.delay: 500
                ToolTip.text: root.track && ["Bus", "Group"].includes(root.track.kind)
                    ? "Les effets s’appliquent à tous les signaux routés vers ce bus." : root.manager.effectScope()
            }
            TrackAction {
                objectName: "managerEffectLibrary"
                contextKey: root.contextKey
                enabled: root.editable
                text: "Chaînes  F6"
                quiet: false
                hint: "Ajouter ou mémoriser une chaîne d’effets · F6"
                onInvoke: root.manager.chainsRequested()
            }
            Ui.ComboBox {
                id: choice
                objectName: "newEffectKind"
                Layout.preferredWidth: 194
                Layout.minimumWidth: 145
                enabled: root.editable
                model: programs.kinds.map(kind => programs.title(kind))
                Accessible.name: "Type d’effet à ajouter"
                ToolTip.visible: hovered && !popup.visible
                ToolTip.delay: 500
                ToolTip.text: programs.catalog[programs.kinds[currentIndex]]?.hint ?? ""
            }
            TrackAction {
                objectName: "addTrackEffect"
                contextKey: root.contextKey + "/" + choice.currentIndex
                enabled: root.editable && root.chain.length < 4 && choice.currentIndex >= 0
                text: "Ajouter"
                glyph: "plus"
                accent: enabled
                hint: root.chain.length === 4 ? "Les quatre inserts sont occupés" : "Ajouter " + choice.currentText + " en fin de chaîne"
                onInvoke: root.add(programs.kinds[choice.currentIndex])
            }
        }

        RowLayout {
            id: path
            visible: root.chain.length > 0
            Layout.fillWidth: true
            spacing: 12
            Repeater {
                id: slots
                // Stable buttons keep keyboard focus as the project is republished.
                model: root.chain.length
                delegate: InsertSlot {}
            }
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 0
            color: root.tokens.panel
            radius: root.tokens.radius
            Ui.ScrollView {
                id: scroll
                objectName: "trackEffectScroll"
                anchors.fill: parent
                anchors.margins: root.compact ? 8 : 12
                ColumnLayout {
                    width: scroll.availableWidth
                    height: Math.max(scroll.availableHeight, implicitHeight)
                    // A change of address discards unfinished text, even between
                    // two devices with identical programs or across undo.
                    Repeater {
                        model: root.visible && root.insert ? [{key: root.contextKey, effect: root.insert}] : []
                        delegate: TrackInsertEditor {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            Layout.minimumWidth: 0
                            rack: root
                            catalog: programs
                        }
                    }
                    ColumnLayout {
                        visible: !root.insert
                        Layout.fillWidth: true
                        Layout.alignment: Qt.AlignVCenter
                        spacing: 10
                        Label {
                            Layout.alignment: Qt.AlignHCenter
                            text: root.track ? "Aucun effet sur cette piste" : "Sélectionnez ou créez une piste"
                            font.pixelSize: 17
                            font.weight: Font.DemiBold
                            color: root.tokens.text
                        }
                        Label {
                            Layout.alignment: Qt.AlignHCenter
                            visible: !!root.track
                            text: root.track?.frozen ? "Dégelez la piste pour ajouter un effet."
                                  : root.manager.mixGestures.armed ? "Passe d’automation armée · Console F3"
                                  : "Ajoutez un premier effet ou chargez une chaîne avec F6."
                            color: root.tokens.muted
                        }
                        RowLayout {
                            Layout.alignment: Qt.AlignHCenter
                            Layout.topMargin: 6
                            visible: root.editable
                            spacing: 8
                            Repeater {
                                model: ["ParametricEq", "Compressor", "Delay", "Reverb2"]
                                delegate: TrackAction {
                                    required property string modelData
                                    contextKey: root.contextKey
                                    objectName: "firstEffect_" + modelData
                                    text: programs.title(modelData)
                                    quiet: false
                                    glyph: "plus"
                                    hint: "Ajouter " + programs.title(modelData) + " · " + programs.catalog[modelData].hint
                                    onInvoke: root.add(modelData)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
