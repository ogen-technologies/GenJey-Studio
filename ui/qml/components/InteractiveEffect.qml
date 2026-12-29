pragma ComponentBehavior: Bound
import QtQuick

// F5 and the detachable mixer share both the graphs and gesture ownership.
// A release always commits the *whole* program, including frequencies and Q.
Loader {
    id: root
    required property var tokens
    required property var program
    required property var track
    required property var insert
    required property var project
    required property var mixGestures
    required property string contextKey
    property var displayProgram: program
    property var meters: null
    property int sampleRate: 48000
    property bool compact: false
    property bool automated: false
    property bool editable: false
    property color accent: tokens.accent
    property int rememberedBand: 0
    property string token: ""
    readonly property bool editing: !!item?.editing
    readonly property bool equalizer: ["ParametricEq", "MultiEq"].includes(program?.kind)
    // JACK can keep publishing silent blocks while the transport is stopped.
    // The test point owns the readout as soon as playback stops.
    readonly property var levels: visible && program?.kind === "Compressor" && mixGestures.session.playing
        ? meters?.compressors?.[String(insert?.id)] : null
    signal committed(var next)
    signal hint(string message)
    signal bandChosen(int index)

    sourceComponent: equalizer ? eqComponent : program?.kind === "Compressor" ? dynamicsComponent : null
    onLoaded: {
        if (equalizer && item && item.source[rememberedBand])
            item.setBand(rememberedBand);
    }
    function preview(value, eq) {
        if (!editable || !insert || !mixGestures.eligible(track, insert.control.parameter, insert))
            return;
        if (!token)
            token = mixGestures.begin(track, insert.control.parameter, value, insert, eq);
        else
            mixGestures.update(token, value, eq);
    }
    function clearPreview() {
        if (token) {
            const key = token;
            token = "";
            mixGestures.cancel(key);
        }
    }
    function cancel() {
        if (item)
            item.cancel();
        clearPreview();
    }
    function finish(next) {
        // Rust transfers a matching preview to the outgoing plan before the
        // new revision is projected. Release a no-op or a rejected edit here.
        const mix = mixGestures;
        const key = token;
        token = "";
        if (editable)
            committed(next);
        if (key)
            mix.cancel(key);
    }
    onContextKeyChanged: cancel()
    onEditableChanged: if (!editable) cancel()
    Component.onDestruction: clearPreview()
    Connections {
        target: root.mixGestures
        function onAborted(key) {
            if (root.token === key)
                root.cancel();
        }
    }
    Component {
        id: eqComponent
        EqGraph {
            tokens: root.tokens
            program: root.program
            accent: root.accent
            editable: root.editable
            bypassed: !!root.insert?.bypassed
            contextKey: root.contextKey
            compact: root.compact
            sampleRate: root.sampleRate
            automated: root.automated
            onCommit: next => root.finish(next)
            onSelectedChanged: root.bandChosen(selected)
            onHint: message => root.hint(message)
            spectrum: root.visible && String(root.insert?.id) === root.mixGestures.observedEq ? root.mixGestures.spectrum : null
            onPreviewBand: (slot, point) => root.preview(point.gain_db, {slot, band: point})
            onCancelPreview: root.clearPreview()
        }
    }
    Component {
        id: dynamicsComponent
        CompressorGraph {
            tokens: root.tokens
            program: root.displayProgram
            accent: root.accent
            editable: root.editable
            bypassed: !!root.insert?.bypassed
            contextKey: root.contextKey
            compact: root.compact
            sidechainName: (root.project.tracks || []).find(t => String(t.id) === root.insert?.sidechain?.source)?.name || ""
            detectorDb: root.levels?.[0] ?? NaN
            reductionDb: root.levels?.[1] ?? NaN
            onCommit: next => root.finish(next)
            onHint: message => root.hint(message)
            onPreviewThreshold: value => root.preview(value)
            onCancelPreview: root.clearPreview()
        }
    }
}
