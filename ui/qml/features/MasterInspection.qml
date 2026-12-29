pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

RowLayout {
    id: root
    required property var tokens
    required property var report
    required property bool samples
    required property var project
    readonly property var list: (samples ? report?.sources : report?.tracks) || []
    readonly property var rows: list.filter(entry => !filter.text || (entry.name + " " + (entry.tracks || []).join(" ")
        + " " + (entry.effects || []).map(x => catalog.title(x.program.kind)).join(" ")).toLowerCase().includes(filter.text.trim().toLowerCase()))
    readonly property var current: rows[items.currentIndex] || rows[0] || null
    readonly property var track: !samples && current ? (project.tracks || []).find(t => String(t.id) === current.id) : null
    spacing: 14
    Layout.preferredHeight: 360
    Layout.preferredWidth: 990
    Ui.EffectPrograms { id: catalog }
    function reset() {
        filter.clear();
        items.currentIndex = 0;
        items.positionViewAtBeginning();
    }
    function num(v, digits) { return Number(v).toLocaleString(Qt.locale("fr_FR"),"f",digits ?? 1); }
    function statistics(s) {
        if (!s || s.silent) return "Silence";
        return "Crête " + num(s.peak) + " dBFS     RMS " + num(s.rms) + " dBFS     Corrélation " + num(s.correlation);
    }
    function values(program) {
        if (program.kind === "MultiEq") {
            const shapes = {Bell:"Cloche", LowShelf:"Plateau grave", HighShelf:"Plateau aigu", HighPass:"Coupe-bas", LowPass:"Coupe-haut", Notch:"Réjecteur"};
            const rows = program.bands.map((b,i) => !b ? "" : (i+1) + " · " + shapes[b.shape] + (b.enabled ? "" : " · OFF")
                + "   " + num(b.frequency_hz,0) + " Hz   Q " + num(b.q,3)
                + (["Bell","LowShelf","HighShelf"].includes(b.shape) ? "   " + num(b.gain_db) + " dB" : "")).filter(x=>x);
            return rows.length ? "\n" + rows.join("\n") : "Courbe plate";
        }
        const spec = catalog.catalog[program.kind];
        if (spec && spec.params?.length)
            return spec.params.map(p => {
                const v = program[p[0]];
                if (typeof v !== "number") return "";
                const shown = Number((v * (p[5] === "%" ? 100 : 1)).toFixed(3));
                return p[1] + " " + String(shown).replace(".",",") + (p[5] ? " " + p[5] : "");
            }).filter(x => x).join("   ·   ");
        const labels = {cutoff_hz:"Coupure (Hz)", gain_db:"Gain (dB)",frequency_hz:"Fréquence (Hz)",q:"Q",
            amount:"Dose", mix:"Mix", feedback:"Réinjection",time_ms:"Temps (ms)",threshold_db:"Seuil (dB)",
            ratio:"Ratio",attack_ms:"Attaque (ms)",release_ms:"Relâchement (ms)",makeup_db:"Gain (dB)",lookahead_ms:"Anticipation (ms)",
            room_size:"Taille", damping:"Absorption", decay_seconds:"Durée (s)",width:"Largeur"};
        return Object.keys(program).filter(k => k!=="kind").map(k => (labels[k] || k.replace(/_/g," "))
            + " " + (typeof program[k] === "number" ? Number(program[k].toFixed(4)) : JSON.stringify(program[k]))).join("   ·   ");
    }
    ColumnLayout {
        Layout.preferredWidth: 303
        Layout.fillHeight: true
        Ui.TextField {
            id: filter
            objectName: "masterSearch"
            Layout.fillWidth: true
            placeholderText: root.samples ? "Rechercher un sample…" : "Rechercher une piste ou un effet…"
            Accessible.name: placeholderText
            onTextChanged: items.currentIndex = 0
            Keys.onDownPressed: items.forceActiveFocus(Qt.TabFocusReason)
        }
        ListView {
            id: items
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 0
            model: root.rows
            clip: true
            activeFocusOnTab: true
            spacing: 4
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: Ui.ScrollBar {}
            delegate: Ui.Button {
                id: entry
                required property var modelData
                required property int index
                width: items.width - 14
                height: 48
                activeFocusOnTab: false
                highlighted: (items.currentIndex < 0 ? 0 : items.currentIndex) === index
                Accessible.name: modelData.name + " · " + root.statistics(modelData.signal)
                onClicked: items.currentIndex = index
                contentItem: ColumnLayout {
                    spacing: 2
                    Label {
                        Layout.fillWidth: true
                        text: entry.modelData.name
                        textFormat: Text.PlainText
                        font.weight: Font.DemiBold
                        elide: Text.ElideMiddle
                        color: entry.highlighted ? root.tokens.accent : root.tokens.text
                    }
                    Label {
                        Layout.fillWidth: true
                        font.pixelSize: 11
                        color: root.tokens.muted
                        elide: Text.ElideRight
                        text: (entry.modelData.muted ? "Muette" : !entry.modelData.routed ? "Hors mix" : root.samples ? entry.modelData.rate + " Hz" : (entry.modelData.effects?.length || 0) + " FX")
                            + "    ·    " + (entry.modelData.signal.silent ? "Silence" : root.num(entry.modelData.signal.peak) + " dBFS")
                    }
                }
            }
        }
    }
    ColumnLayout {
        visible: !!root.current
        Layout.preferredWidth: 640
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.minimumWidth: 0
        spacing: 7
        Label {
            text: root.current?.name || ""
            textFormat: Text.PlainText
            color: root.tokens.accent
            font.pixelSize: 17
            font.weight: Font.DemiBold
            Layout.fillWidth: true
            elide: Text.ElideMiddle
        }
        Label { text: root.statistics(root.current?.signal); color: root.tokens.text }
        MasterSpectrum {
            tokens: root.tokens
            measurement: root.current?.signal
            description: root.samples ? "Source originale · passages utilisés (Hz)" : "Après les inserts, avant le fader (Hz)"
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 108
            Layout.preferredHeight: 182
        }
        Ui.ScrollView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 40
            Layout.preferredHeight: 102
            id: scroll
            contentHeight: details.implicitHeight
            ColumnLayout {
                id: details
                width: scroll.availableWidth
                spacing: 4
                Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    color: root.tokens.muted
                    text: !root.current ? "" : root.samples
                        ? root.current.channels + " can.  ·  " + root.num(root.current.signal.frames / root.current.rate)
                         + " s analysées  ·  " + root.current.uses + (root.current.uses === 1 ? " référence  ·  " : " références  ·  ") + (root.current.tracks || []).join(", ")
                        : "Gain × " + root.num(root.current.gain,2) + "  ·  Pan " + root.num(root.current.pan,2) + "  ·  " + root.current.automation + (root.current.automation === 1 ? " courbe" : " courbes")
                          + (root.current.frozen ? "  ·  Piste gelée" : "") + (root.current.muted ? "  ·  Muette" : "")
                          + "  →  " + (root.track?.output ? (root.project.tracks || []).find(t => String(t.id) === String(root.track.output))?.name || "Master" : "Master")
                }
                Label {
                    visible: !!root.current?.signal?.overs
                    Layout.fillWidth: true
                    color: root.tokens.amber
                    wrapMode: Text.Wrap
                    text: root.samples ? "Niveau proche de la pleine échelle. Vérifiez la source si vous entendez une distorsion."
                        : "Crêtes à pleine échelle avant le fader. Vérifiez le gain des inserts et le niveau de la piste."
                }
                Repeater {
                    model: root.current?.effects || []
                    delegate: Label {
                        required property var modelData
                        required property int index
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        textFormat: Text.PlainText
                        font.pixelSize: 12
                        color: modelData.bypassed ? root.tokens.muted : root.tokens.text
                        text: (index+1) + "  " + catalog.title(modelData.program.kind) + (modelData.bypassed ? " · Bypass" : "")
                            + "    " + root.values(modelData.program)
                            + (typeof modelData.reductionDb === "number" ? "\nRéduction maximale · " + root.num(modelData.reductionDb) + " dB avant mix" : "")
                            + (modelData.sidechain ? "\nSidechain · " + modelData.sidechain.source + "   ·   "
                                + (modelData.sidechain.silent ? "Silence" : "Crête " + root.num(modelData.sidechain.peak) + " dBFS") : "")
                    }
                }
            }
        }
    }
    Label {
        visible: !root.current
        Layout.fillWidth: true
        horizontalAlignment: Text.AlignHCenter
        color: root.tokens.muted
        text: filter.text ? "Aucun résultat" : "Aucune source audio externe dans cet arrangement."
    }
}
