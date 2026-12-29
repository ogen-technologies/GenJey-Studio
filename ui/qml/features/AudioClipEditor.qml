pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Window
import QtQuick.Layouts
import "../components" as Ui

Rectangle {
    id: root
    objectName: "audioClipEditor"
    required property var tokens
    required property var waveStyle
    required property var waveSession
    readonly property alias waves: waveWindows
    Ui.WaveWindow {
        id: waveWindows
        name: "editor"
        shown: root.visible && root.hasClip && waveCanvas.width > 0 && !root.rawSamples
        session: root.waveSession
        project: root.project
        readonly property real extent: waveCanvas.width * (root.Screen.devicePixelRatio || 1)
        readonly property int first: root.firstFrame
        readonly property int end: root.endFrame
        readonly property string source: root.contextKey
        onExtentChanged: schedule()
        onFirstChanged: schedule()
        onEndChanged: schedule()
        onSourceChanged: schedule()
        onCollecting: function (targets) {
            const item = request(root.detail, first, end, root.nominalFramesPerBeat * root.visibleLength / extent, 0);
            if (item)
                targets.push(item);
        }
        onReady: root.repaint()
    }
    Connections {
        target: root.waveStyle
        function onInvalidated() { root.repaint(); }
    }
    property var detail: null
    property var track: null
    property var project: ({})
    property bool compact: false
    property real snapBeats: 0
    property var timelineGuides: null
    property bool stretchMode: false
    property real outputRate: 48000
    property real arrangementPosition: 0
    property bool looping: false
    readonly property bool hasClip: detail !== null && detail !== undefined && detail.kind === "Audio"
    readonly property bool arrangementClip: hasClip && detail.context !== "Launcher"
    readonly property bool frozen: hasClip && !!track && !!track.frozen
    readonly property bool canStretch: arrangementClip && !frozen && detail.sourceKind !== "CompAudio"
    readonly property bool editingStretch: canStretch && stretchMode
    readonly property real pitchCents: hasClip ? Number(detail.pitchCents || 0) : 0
    readonly property real requestedPitch: Math.round(number(transpose.text) * 100)
    readonly property bool validPitch: requestedPitch >= -1200 && requestedPitch <= 1200
    readonly property real stretchPpm: hasClip ? Number(detail.stretchPpm || 1000000) : 1000000
    readonly property real originBeat: arrangementClip ? Number(detail.start) : 0
    readonly property string contextKey: hasClip ? String(detail.session) + ":" + String(detail.revision) + ":" + String(detail.id) : ""
    readonly property var waveform: hasClip ? detail.waveform || [] : []
    readonly property real lengthBeats: hasClip ? Number(detail.length) : 0
    readonly property real visibleLength: lengthBeats > 0 ? lengthBeats / zoom : 1
    readonly property real viewEnd: viewStart + visibleLength
    readonly property var markers: arrangementClip && timelineGuides ? timelineGuides.markers : []
    readonly property int firstMarker: markers.length ? timelineGuides.lowerBound(markers, originBeat + viewStart) : 0
    readonly property int visibleMarkerCount: markers.length ? Math.max(0, timelineGuides.lowerBound(markers, originBeat + viewEnd) - firstMarker) : 0
    property var preview: null
    readonly property int frameCount: hasClip && detail.sourceMetadata ? Number(detail.clipFrames || 0) : 0
    // The preview worker reads source frames. Placement and duration fields
    // instead use the output raster, including the selected stretch ratio.
    // Use the rounded project boundaries for both pointer and waveform pixels.
    // The sample rate alone determines the resolution chosen for equal zooms.
    readonly property real framesPerBeat: frameCount && lengthBeats > 0 ? frameCount / lengthBeats : 0
    readonly property real nominalFramesPerBeat: frameCount && lengthBeats > 0 ? Number(detail.sourceMetadata.sampleRate) * secondsPerBeat * 1000000 / stretchPpm : 0
    readonly property int firstFrame: Math.max(0, Math.floor(viewStart * framesPerBeat))
    readonly property int endFrame: viewEnd >= lengthBeats ? frameCount : Math.min(frameCount, Math.ceil(viewEnd * framesPerBeat))
    // Only switch to a point trace once source samples are individually resolvable.
    readonly property string previewKey: visible && endFrame > firstFrame && endFrame - firstFrame <= Math.min(4096, waveCanvas.width + 2) ? contextKey + ":" + firstFrame + ":" + endFrame : ""
    readonly property var localPreview: preview && preview.key === previewKey ? preview : null
    readonly property bool rawSamples: !!localPreview && localPreview.raw === true
    readonly property real maximumZoom: frameCount ? Math.max(1, frameCount / 16) : Math.max(1, Math.min(4096, lengthBeats * 960000 / 16))
    Timer {
        id: requestPreview
        interval: 24
        onTriggered: if (root.previewKey && root.capturedContext === root.contextKey)
            root.command("clip.waveform", String(root.detail.id), root.firstFrame, root.endFrame)
    }
    onPreviewKeyChanged: {
        if (previewKey)
            requestPreview.restart();
        else
            requestPreview.stop();
        repaint();
    }
    onLocalPreviewChanged: repaint()
    // Detail is a temporary inspection. Keep a single reversible view,
    // independent of project history and of the selected excerpt.
    property var beforeDetail: null
    function inspectSamples() {
        if (!hasClip || rangeGesture)
            return;
        if (beforeDetail) {
            const previous = beforeDetail;
            beforeDetail = null;
            zoom = previous.zoom;
            requestedSecondsPerPixel = previous.scale;
            panTo(previous.start);
            waveCanvas.forceActiveFocus();
            return;
        }
        beforeDetail = {zoom, start: viewStart, scale: requestedSecondsPerPixel};
        let cursor = arrangementPosition - originBeat;
        let anchor = hasRange ? selectionStart : cursor >= 0 && cursor < lengthBeats ? cursor : viewStart + visibleLength / 2;
        zoom = Math.max(1, Math.min(maximumZoom, frameCount / 128));
        rememberScale();
        panTo(anchor - visibleLength / 2);
        waveCanvas.forceActiveFocus();
    }
    readonly property real secondsPerBeat: 60 / Math.max(1, Number(project.tempo) || 120)
    readonly property var meter: String(project.signature || "4/4").split("/")
    readonly property real meterUnit: 4 / Math.max(1, Number(meter[1]) || 4)
    readonly property real barLength: Math.max(1, Number(meter[0]) || 4) * meterUnit
    readonly property real engineRate: Number.isFinite(outputRate) && outputRate > 0 ? outputRate : 48000
    readonly property real unitsPerBeat: timingUnits.currentIndex === 3 ? secondsPerBeat * engineRate : timingUnits.currentIndex === 2 ? secondsPerBeat * 1000 : timingUnits.currentIndex === 1 ? secondsPerBeat : 1
    readonly property string timingUnit: timingUnits.currentIndex === 3 ? "trames à " + engineRate + " Hz" : timingUnits.currentText
    readonly property real requestedPpm: {
        let duration = timingValue(stretchDuration.text);
        if (!canStretch || !(duration > 0) || !(lengthBeats > 0))
            return 0;
        if (stretchDuration.text === timingText(lengthBeats))
            return stretchPpm;
        return Math.round(duration * stretchPpm / lengthBeats);
    }
    readonly property bool validStretch: requestedPpm >= 800000 && requestedPpm <= 1250000
    readonly property bool navigationFocus: visible && waveCanvas.activeFocus
    property string capturedContext: ""
    property string viewClipKey: ""
    // Remember the requested time scale, independently of short-clip clamps.
    // Zero retains fit-to-clip until the first manual zoom.
    property real requestedSecondsPerPixel: 0
    property string scaleSession: ""
    property real zoom: 1
    function rememberScale() {
        if (hasClip && waveCanvas.width > 0)
            requestedSecondsPerPixel = visibleLength * secondsPerBeat / waveCanvas.width;
    }
    function restoreScale(centerOnCursor) {
        if (!hasClip || !(waveCanvas.width > 0 && lengthBeats > 0))
            return;
        const cursor = arrangementPosition - originBeat;
        const anchor = centerOnCursor ? (arrangementClip && cursor >= 0 && cursor < lengthBeats ? cursor : 0)
                                     : viewStart + visibleLength / 2;
        const wanted = requestedSecondsPerPixel * waveCanvas.width;
        zoom = wanted > 0 ? Math.max(1, Math.min(maximumZoom, lengthBeats * secondsPerBeat / wanted)) : 1;
        panTo(anchor - visibleLength / 2);
    }
    property real viewStart: 0
    property real selectionStart: 0
    property real selectionEnd: 0
    property real pointerBeat: 0
    property bool rangeGesture: false
    property string gestureContext: ""
    property real previousSelectionStart: 0
    property real previousSelectionEnd: 0
    property string previousSplit: ""
    property bool secondsMode: false
    property bool updatingFields: false
    property bool validRangeInput: true
    readonly property bool hasRange: hasClip && validRangeInput && selectionEnd > selectionStart
    readonly property real rangeSpan: hasRange ? tickBeat(selectionEnd - selectionStart) : 0
    readonly property string musicalDuration: {
        if (!hasRange)
            return "";
        let bars = Math.round(rangeSpan / barLength);
        if (bars > 0 && tickBeat(bars * barLength) === rangeSpan)
            return bars + (bars === 1 ? " mesure" : " mesures");
        return shortNumber(rangeSpan / meterUnit).replace(".", ",") + " temps";
    }
    readonly property bool rangeToolsReady: arrangementClip && !rangeGesture && contextKey === capturedContext
    readonly property bool tiny: width < 640
    readonly property bool tight: width < 710
    readonly property string rangeHint: {
        if (!hasClip)
            return "Sélectionnez un clip audio.";
        if (frozen)
            return "Piste gelée. Réactivez-la pour modifier le clip.";
        if (!validRangeInput)
            return "Saisissez deux positions dans le clip.";
        if (!arrangementClip)
            return "Déplacez le clip dans l’arrangement pour le découper.";
        if (detail.canCut === false)
            return "Coupe indisponible sur cette prise inversée.";
        if (!hasRange)
            return "Glissez pour sélectionner.";
        if (selectionStart === 0 && selectionEnd === lengthBeats)
            return "Sélectionnez une partie du clip.";
        if (insideFade(selectionStart) || insideFade(selectionEnd))
            return "Placez les bords hors des fondus.";
        return "";
    }
    readonly property bool canEditRange: rangeHint === "" && !rangeGesture && contextKey === capturedContext
    readonly property bool narrow: width < 760
    readonly property bool wide: width >= 1080
    readonly property int controlHeight: height >= 244 && !compact ? 30 : 26
    readonly property color waveTone: track && track.color ? track.color : tokens.accent
    readonly property real splitBeat: tickBeat(timingValue(splitAt.text))
    readonly property real leftTrim: timingValue(trimLeft.text)
    readonly property real rightTrim: timingValue(trimRight.text)
    readonly property real localGain: number(clipGain.text)
    readonly property bool validGain: localGain >= 0 && localGain <= 4
    readonly property bool validFades: fadeFields.valid
    readonly property bool validSplit: arrangementClip && detail.canCut !== false
        && splitBeat > 0 && splitBeat < lengthBeats && !insideFade(splitBeat)
    readonly property bool validTrim: hasClip && detail.canCut !== false
        && leftTrim + rightTrim > 0 && leftTrim + rightTrim < lengthBeats
    readonly property string editHint: {
        if (!hasClip)
            return "Importer de l’audio avec Ctrl+I.";
        if (frozen || !arrangementClip || detail.canCut === false)
            return rangeHint;
        if (wavePointer.adjustingFade)
            return "Maj pour affiner · Échap annule";
        if (editingStretch)
            return !validPitch ? "Hauteur de −12 à +12 demi-tons" : validStretch ? (requestedPpm / 10000).toFixed(2) + " % · ±12 demi-tons" : "Durée de 80 à 125 %";
        if (!validTrim)
            return "Conservez une partie du clip.";
        if (!validSplit && splitAt.activeFocus)
            return "Coupez dans le clip, hors des fondus.";
        return hasRange ? rangeHint || "Glissez les bords pour ajuster." : tiny ? "Cliquez puis S pour couper." : "Cliquez sur l’onde puis S pour couper.";
    }
    property bool initialized: false
    property real fieldScale: 1
    color: tokens.panel
    signal command(string id, string target, real value, real second)
    signal action(string id)

    function number(value) {
        let text = String(value).trim();
        return text === "" ? NaN : Number(text.replace(",", "."));
    }
    function shortNumber(value) {
        return Number(value).toFixed(7).replace(/0+$/, "").replace(/\.$/, "") || "0";
    }
    function tickBeat(value) {
        return Math.round(value * 960000) / 960000;
    }
    function timingText(beat) {
        return timingUnits.currentIndex === 3 ? String(Math.round(beat * unitsPerBeat)) : shortNumber(beat * unitsPerBeat);
    }
    function timingValue(text) {
        let value = number(text);
        if (!Number.isFinite(value) || value < 0 || (timingUnits.currentIndex === 3 && !Number.isInteger(value)))
            return NaN;
        return value / unitsPerBeat;
    }
    // The timing fields to the left of the waveform share the same scale.
    // Moving the unit switch must never reinterpret an uncommitted trim.
    function refreshTiming(reset) {
        if (reset) {
            moveAt.text = arrangementClip ? timingText(originBeat) : "—";
            stretchDuration.text = canStretch ? timingText(lengthBeats) : "—";
            splitAt.text = hasClip ? timingText(Math.min(1, lengthBeats / 2)) : "—";
            trimLeft.text = hasClip ? timingText(Math.min(0.25, lengthBeats / 2)) : "—";
            trimRight.text = hasClip ? "0" : "—";
        } else {
            for (const field of [moveAt, stretchDuration, splitAt, trimLeft, trimRight]) {
                const value = number(field.text);
                if (Number.isFinite(value))
                    field.text = timingText(value / fieldScale);
            }
        }
        fieldScale = unitsPerBeat;
    }
    function nudgeMs(direction) {
        if (frozen || !arrangementClip || capturedContext !== contextKey)
            return;
        let start = tickBeat(Math.max(0, originBeat + direction * 0.001 / secondsPerBeat));
        if (start !== originBeat)
            command("clip.move", String(detail.id), start, 0);
    }
    function timeLabel(localBeat) {
        let ms = Math.round(localBeat * secondsPerBeat * 1000);
        return Math.floor(ms / 60000) + ":" + String(Math.floor(ms / 1000) % 60).padStart(2, "0") + "." + String(ms % 1000).padStart(3, "0");
    }
    function insideFade(beat) {
        return beat > 0 && beat < lengthBeats && (beat < detail.fadeIn || beat > tickBeat(lengthBeats - detail.fadeOut));
    }
    function clipName() {
        if (!hasClip)
            return "Éditeur audio";
        return detail.displayName || String(detail.asset || "").split("/").pop() || "Clip #" + detail.id;
    }
    function metadata() {
        let source = hasClip ? detail.sourceMetadata : null;
        if (!source)
            return hasClip && detail.sourceKind === "CompAudio" ? "Prise composite · aperçu agrégé" : "Aperçu agrégé · source originale conservée";
        const tile = waveWindows.get(detail);
        let type = rawSamples ? "échantillons" : localPreview?.failed || tile?.failed ? "source à vérifier"
                            : tile ? "crêtes locales" : "aperçu agrégé";
        if (waveStyle.magnification > 1)
            type += " · vue ×" + waveStyle.magnification;
        return (Number(source.sampleRate) / 1000).toLocaleString(Qt.locale("fr_FR"), "f", 1) + " kHz · " + (source.channels === 1 ? "Mono" : source.channels === 2 ? "Stéréo" : source.channels + " canaux") + " · " + type;
    }
    function resetFields() {
        if (rangeMenu.visible)
            rangeMenu.close();
        capturedContext = contextKey;
        cancelRange();
        // A left or right trim can retain the same clip ID. A range from
        // the previous source raster must not move or cut the next excerpt.
        const key = hasClip ? [detail.session, detail.id, detail.waveOffset, detail.clipFrames,
                               detail.reverse, detail.stretchPpm, detail.length].join(":") : "";
        const switched = viewClipKey !== key;
        if (hasClip && String(detail.session) !== scaleSession) {
            scaleSession = String(detail.session);
            requestedSecondsPerPixel = 0;
        }
        if (switched) {
            beforeDetail = null;
            viewClipKey = key;
            selectionStart = 0;
            selectionEnd = 0;
            restoreScale(true);
        } else {
            // Edits to another track or insert do not move the audio view.
            selectionStart = Math.min(lengthBeats, selectionStart);
            selectionEnd = Math.min(lengthBeats, selectionEnd);
            restoreScale(false);
        }
        refreshTiming(true);
        transpose.text = shortNumber(pitchCents / 100);
        clipGain.text = hasClip ? String(detail.gain) : "1";
        reverseClip.checked = hasClip && detail.reverse === true;
        refreshRangeFields();
        repaint();
    }
    function apply(id) {
        if (frozen || !hasClip || capturedContext !== contextKey)
            return;
        if (["clip.keepRange", "clip.splitRange", "clip.removeRange"].includes(id)) {
            if (canEditRange)
                command(id, String(detail.id), selectionStart, selectionEnd);
            return;
        }
        let first = 0, second = 0;
        if (id === "clip.move") {
            if (!arrangementClip)
                return;
            first = timingValue(moveAt.text);
            if (!Number.isFinite(first))
                return;
        } else if (id === "clip.pitch") {
            if (!editingStretch || !validPitch || requestedPitch === pitchCents)
                return;
            first = requestedPitch;
        } else if (id === "clip.stretch") {
            if (!editingStretch || !validStretch || requestedPpm === stretchPpm)
                return;
            first = requestedPpm;
        } else if (id === "clip.split") {
            if (!validSplit)
                return;
            first = splitBeat;
        } else if (id === "clip.trim") {
            if (!validTrim)
                return;
            first = leftTrim;
            second = rightTrim;
        } else if (id === "clip.fades") {
            if (!rangeGesture)
                fadeFields.apply();
            return;
        } else if (id === "clip.properties") {
            if (!validGain)
                return;
            first = localGain;
            second = reverseClip.checked ? 1 : 0;
        } else
            return;
        command(id, String(detail.id), first, second);
    }
    function repaint() {
        if (visible && waveCanvas)
            waveCanvas.requestPaint();
    }
    function cancelRange(restore) {
        if (restore && rangeGesture && gestureContext === contextKey && !wavePointer.adjustingFade) {
            selectRange(previousSelectionStart, previousSelectionEnd);
            splitAt.text = previousSplit;
        }
        rangeGesture = false;
        gestureContext = "";
    }
    function refreshRangeFields() {
        let scale = secondsMode ? secondsPerBeat : 1;
        updatingFields = true;
        selectionFrom.text = shortNumber(selectionStart * scale);
        selectionTo.text = shortNumber(selectionEnd * scale);
        validRangeInput = true;
        updatingFields = false;
    }
    // Keep typed text intact while editing, including a comma decimal separator.
    // Numeric input is always exact to the project tick and bypasses snap.
    function readRangeFields() {
        if (!initialized || updatingFields || !hasClip)
            return;
        let scale = secondsMode ? secondsPerBeat : 1;
        let from = tickBeat(number(selectionFrom.text) / scale);
        let to = tickBeat(number(selectionTo.text) / scale);
        validRangeInput = isFinite(from) && isFinite(to) && Math.min(from, to) >= 0 && Math.max(from, to) <= lengthBeats;
        if (validRangeInput)
            setRangeBounds(from, to);
    }
    function selectRange(from, to) {
        if (!hasClip || !isFinite(from) || !isFinite(to))
            return;
        setRangeBounds(from, to);
        refreshRangeFields();
    }
    function setRangeBounds(from, to) {
        selectionStart = Math.max(0, Math.min(lengthBeats, tickBeat(Math.min(from, to))));
        selectionEnd = Math.max(0, Math.min(lengthBeats, tickBeat(Math.max(from, to))));
        splitAt.text = timingText(selectionStart);
    }
    // Deliberately refuse a partial final bar. The canonical ruler and these
    // tools both count in quarter notes, independent of the entry field units.
    function fitsRange(start, span) {
        return rangeToolsReady && start >= 0 && span > 0 && tickBeat(start + span) <= lengthBeats;
    }
    function frameRange(start, span) {
        if (fitsRange(start, span)) {
            selectRange(start, tickBeat(start + span));
            fitSelection();
        }
    }
    function adjacentStart(step) {
        return step > 0 ? selectionEnd : tickBeat(selectionStart - rangeSpan);
    }
    // View changes never dispatch a project command or change the audio range.
    function panTo(value) {
        viewStart = Math.max(0, Math.min(Math.max(0, lengthBeats - visibleLength), value));
        repaint();
    }
    function zoomAt(factor, x) {
        if (rangeGesture || !hasClip || !Number.isFinite(factor) || !Number.isFinite(x) || factor <= 0)
            return;
        beforeDetail = null;
        let fraction = Math.max(0, Math.min(1, x / Math.max(1, waveCanvas.width)));
        let anchor = viewStart + fraction * visibleLength;
        zoom = Math.max(1, Math.min(maximumZoom, zoom * factor));
        rememberScale();
        panTo(anchor - fraction * visibleLength);
    }
    function zoomBy(factor) {
        zoomAt(factor, waveCanvas.width / 2);
    }
    function setZoom(value) {
        zoomBy(value / zoom);
    }
    function fitContent() {
        beforeDetail = null;
        requestedSecondsPerPixel = 0;
        zoom = 1;
        panTo(0);
    }
    function fitSelection() {
        beforeDetail = null;
        let span = selectionEnd - selectionStart;
        if (!hasClip || span <= 0) {
            fitContent();
            return;
        }
        zoom = Math.max(1, Math.min(maximumZoom, lengthBeats / (span * 1.08)));
        rememberScale();
        panTo(selectionStart - (visibleLength - span) / 2);
    }
    function navigate(id) {
        if (!hasClip || rangeGesture)
            return false;
        if (id === "view.zoomIn")
            zoomBy(1.25);
        else if (id === "view.zoomOut")
            zoomBy(1 / 1.25);
        else if (id === "view.fitContent")
            fitContent();
        else if (id === "view.fitSelection")
            fitSelection();
        else if (id === "view.scrollLeft")
            panTo(viewStart - visibleLength / 8);
        else if (id === "view.scrollRight")
            panTo(viewStart + visibleLength / 8);
        else
            return false;
        return true;
    }
    function rulerLabel(beat) {
        // Match transport and inspector: 960 one-based divisions per pulse.
        // Keep the 960000-tick project raster for editing, never for labels.
        let tick = Math.max(0, Math.round(beat * 960000));
        let barTicks = Math.round(barLength * 960000), unitTicks = Math.round(meterUnit * 960000);
        let within = tick % barTicks;
        let label = (Math.floor(tick / barTicks) + 1) + "." + (Math.floor(within / unitTicks) + 1);
        let remainder = within % unitTicks;
        const fraction = Math.floor(remainder * 960 / unitTicks) + 1;
        return remainder ? label + "." + String(fraction).padStart(3, "0") : label;
    }
    onContextKeyChanged: if (initialized)
        resetFields()
    onFrozenChanged: if (initialized && frozen)
        cancelRange(true)
    onWaveformChanged: repaint()
    onSnapBeatsChanged: {
        cancelRange(true);
        repaint();
    }
    onNavigationFocusChanged: if (!navigationFocus)
        cancelRange(true)
    Window.onActiveChanged: if (!Window.active)
        cancelRange(true)
    onOriginBeatChanged: repaint()
    onUnitsPerBeatChanged: if (initialized)
        refreshTiming(false)
    onTimelineGuidesChanged: repaint()
    onSecondsModeChanged: {
        refreshRangeFields();
        repaint();
    }
    onWaveToneChanged: repaint()
    onVisibleChanged: {
        if (visible)
            repaint();
        else {
            if (rangeMenu && rangeMenu.visible)
                rangeMenu.close();
            cancelRange(true);
        }
    }
    Component.onCompleted: {
        initialized = true;
        resetFields();
    }

    component RangePreset: Ui.MenuAction {
        required property int bars
        readonly property real span: bars ? bars * root.barLength : root.meterUnit
        objectName: bars ? "audioSelectBars" + bars : "audioSelectBeat"
        enabled: rangeMenu.current && root.fitsRange(rangeMenu.capturedBeat, span)
        text: (!bars ? "1 temps" : bars === 1 ? "1 mesure" : bars + " mesures")
            + (rangeMenu.insideClip && !enabled ? " · dépasse la fin" : "")
        onTriggered: if (rangeMenu.current)
            root.frameRange(rangeMenu.capturedBeat, span)
    }
    component StepRange: Ui.Button {
        required property int step
        objectName: step < 0 ? "audioStepBack" : "audioStepForward"
        visible: root.wide
        implicitWidth: 29
        implicitHeight: root.controlHeight
        padding: 3
        horizontalPadding: 3
        text: step < 0 ? "←" : "→"
        enabled: root.fitsRange(root.adjacentStart(step), root.rangeSpan)
        property string pressKey: ""
        onPressed: pressKey = root.contextKey
        onClicked: if (pressKey === root.contextKey)
            root.frameRange(root.adjacentStart(step), root.rangeSpan)
        Accessible.name: step < 0 ? "Sélectionner l’extrait précédent" : "Sélectionner l’extrait suivant"
        Accessible.description: "Conserver la durée de la sélection sans déplacer le clip."
        ToolTip.visible: hovered || visualFocus
        ToolTip.text: Accessible.name + " · " + root.musicalDuration
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 1
        spacing: 0
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: root.controlHeight + 8
            color: root.tokens.panelRaised
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 8
                anchors.rightMargin: 6
                spacing: root.narrow ? 2 : 5
                Ui.Button {
                    objectName: "audioWaveDisplay"
                    implicitWidth: 60
                    implicitHeight: root.controlHeight
                    padding: 3
                    horizontalPadding: 4
                    highlighted: root.waveStyle.magnification > 1
                    contentItem: Row {
                        spacing: 4
                        Ui.Icon {
                            name: "wave"
                            color: root.waveTone
                            width: 18
                            height: 18
                            anchors.verticalCenter: parent.verticalCenter
                            Accessible.ignored: true
                        }
                        Label {
                            text: "×" + root.waveStyle.magnification + " ▾"
                            color: root.tokens.text
                            anchors.verticalCenter: parent.verticalCenter
                            Accessible.ignored: true
                        }
                    }
                    Accessible.name: "Formes d’onde · hauteur ×" + root.waveStyle.magnification
                    ToolTip.visible: (hovered || visualFocus) && !waveMenu.visible
                    ToolTip.text: Accessible.name + " · Canaux et énergie RMS · Le son reste inchangé"
                    onClicked: waveMenu.popup(0, height + 4)
                    Ui.WaveDisplayMenu {
                        id: waveMenu
                        waveStyle: root.waveStyle
                    }
                }
                Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    Layout.minimumWidth: 36
                    Layout.maximumWidth: root.tokens.trackHeaderWidth - 82
                    text: (root.frozen ? "Gel · " : "") + root.clipName()
                    elide: Text.ElideRight
                    font.weight: Font.DemiBold
                    color: root.tokens.text
                    Accessible.name: root.hasClip ? "Clip audio " + text : text
                    HoverHandler { id: titleHover }
                    ToolTip.visible: titleHover.hovered
                    ToolTip.text: text + (root.hasClip ? "\n" + root.metadata() : "")
                }
                Rectangle {
                    Layout.preferredWidth: 1
                    Layout.preferredHeight: 18
                    color: root.tokens.border
                }
                Ui.Button {
                    objectName: "duplicateButton"
                    text: root.hasClip && !root.arrangementClip ? "Copier" : "Dupliquer"
                    horizontalPadding: 5
                    implicitWidth: root.tiny ? 74 : 80
                    implicitHeight: root.controlHeight
                    quiet: true
                    topPadding: 3
                    bottomPadding: 3
                    enabled: root.hasClip && !root.frozen
                    property string pressKey: ""
                    onPressed: pressKey = root.contextKey
                    onClicked: if (pressKey === root.contextKey)
                        root.action("clip.duplicate")
                    Accessible.name: root.arrangementClip ? "Dupliquer le clip, transformations indépendantes, effets communs sur la même piste" : "Copier dans l’arrangement au curseur, effets de piste communs"
                    ToolTip.visible: hovered
                    ToolTip.text: root.arrangementClip ? "Dupliquer ce clip · Ctrl+D. Les deux clips partagent les effets de piste." : "Copier au curseur dans l’arrangement en gardant le clip du lanceur."
                }
                Ui.Button {
                    objectName: "isolateSampleWithFx"
                    text: "Isoler + FX"
                    horizontalPadding: 5
                    implicitWidth: root.tiny ? 74 : 80
                    implicitHeight: root.controlHeight
                    quiet: true
                    topPadding: 3
                    bottomPadding: 3
                    enabled: root.hasClip && !root.frozen
                    property string pressKey: ""
                    onPressed: pressKey = root.contextKey
                    onClicked: if (pressKey === root.contextKey)
                        root.action("clip.isolate")
                    Accessible.name: "Isoler le sample sélectionné avec une copie indépendante des effets"
                    Accessible.description: "Déplacer ce clip et ses effets sur une piste dédiée en gardant sa position."
                    ToolTip.visible: hovered
                    ToolTip.text: "Isoler le clip avec ses effets sur une nouvelle piste."
                }
                Ui.Button {
                    objectName: "takeEditorButton"
                    text: "Prises"
                    horizontalPadding: 4
                    implicitWidth: root.tiny ? 48 : 56
                    implicitHeight: root.controlHeight
                    quiet: true
                    topPadding: 3
                    bottomPadding: 3
                    enabled: root.hasClip && !root.frozen
                    property string pressKey: ""
                    onPressed: pressKey = root.contextKey
                    onClicked: if (pressKey === root.contextKey)
                        root.action("take.editor")
                    Accessible.name: "Choisir les prises et assembler leurs régions"
                    ToolTip.visible: hovered || visualFocus
                    ToolTip.text: Accessible.name
                }
                Label {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    elide: Text.ElideRight
                    text: root.wide && root.hasClip ? root.metadata() : ""
                    color: root.tokens.muted
                    font.pixelSize: 11
                    Layout.leftMargin: root.wide ? 8 : 0
                }
                Label {
                    objectName: "audioLocalTime"
                    Layout.preferredWidth: root.tiny ? 68 : root.narrow ? 102 : 174
                    Layout.maximumWidth: Layout.preferredWidth
                    Layout.rightMargin: 5
                    visible: root.hasClip
                    horizontalAlignment: Text.AlignRight
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    font.pixelSize: 12
                    color: wavePointer.adjustingFade ? root.tokens.amber : !root.validRangeInput ? root.tokens.danger : root.hasRange ? root.tokens.accent : root.tokens.text
                    text: {
                        if (wavePointer.adjustingFade) {
                            const first = wavePointer.handle === 2;
                            const ms = (first ? fades.fadeIn : fades.fadeOut) * root.secondsPerBeat * 1000;
                            return (root.narrow ? (first ? "↗ " : "↘ ") : (first ? "Entrée  " : "Sortie  ")) + Number(ms.toFixed(2)) + " ms";
                        }
                        if (!root.validRangeInput)
                            return "Hors clip";
                        let hovering = wavePointer.containsMouse && !waveNavigation.panning;
                        if (hovering && wavePointer.currentTarget.guide)
                            return wavePointer.currentTarget.guide.label;
                        let offset = hovering ? wavePointer.currentBeat : root.selectionStart;
                        if (root.rawSamples) {
                            let local = Math.round(offset * root.framesPerBeat);
                            let span = Math.round(root.selectionEnd * root.framesPerBeat) - Math.round(root.selectionStart * root.framesPerBeat);
                            return "Trame " + local + (span > 0 ? "   ·   " + span + " trames" : "");
                        }
                        let position = root.timeLabel(offset);
                        if (!root.hasRange)
                            return position + (!root.narrow ? " / " + root.timeLabel(root.lengthBeats) : "");
                        return (root.narrow ? "Δ " : "Durée  ") + root.timeLabel(root.selectionEnd - root.selectionStart);
                    }
                    Accessible.name: wavePointer.adjustingFade ? text : root.hasRange ? "Durée de l’extrait " + root.musicalDuration + " · " + root.timeLabel(root.rangeSpan) : "Temps local dans le clip " + text
                    HoverHandler { id: timeHover }
                    ToolTip.visible: timeHover.hovered
                    ToolTip.text: Accessible.name + " · " + root.metadata()
                }
                Ui.IconButton {
                    iconName: "minus"
                    implicitWidth: 27
                    implicitHeight: root.controlHeight
                    enabled: root.hasClip && root.zoom > 1
                    onClicked: root.setZoom(root.zoom / 1.25)
                    Accessible.name: "Dézoomer la forme d’onde"
                    ToolTip.visible: hovered || visualFocus
                    ToolTip.text: Accessible.name + " · Page ↓"
                }
                Ui.IconButton {
                    objectName: "audioZoomIn"
                    iconName: "plus"
                    implicitWidth: 27
                    implicitHeight: root.controlHeight
                    enabled: root.hasClip && root.zoom < root.maximumZoom
                    onClicked: root.setZoom(root.zoom * 1.25)
                    Accessible.name: "Zoomer dans la forme d’onde"
                    ToolTip.visible: hovered || visualFocus
                    ToolTip.text: Accessible.name + " · Page ↑"
                }
                Ui.Button {
                    objectName: "audioSampleDetail"
                    text: root.beforeDetail ? "Retour" : "Détail"
                    checked: !!root.beforeDetail
                    horizontalPadding: 5
                    implicitWidth: 52
                    implicitHeight: root.controlHeight
                    topPadding: 3
                    bottomPadding: 3
                    enabled: root.frameCount > 0
                    onClicked: root.inspectSamples()
                    Accessible.name: root.beforeDetail ? "Revenir au cadrage précédent sans déplacer la sélection" : "Afficher les échantillons à la sélection ou au curseur"
                    ToolTip.visible: hovered
                    ToolTip.text: Accessible.name
                }
                Ui.Button {
                    objectName: "audioFitClip"
                    text: "Tout"
                    horizontalPadding: 5
                    implicitWidth: 42
                    implicitHeight: root.controlHeight
                    topPadding: 3
                    bottomPadding: 3
                    enabled: root.hasClip
                    onClicked: root.fitContent()
                    Accessible.name: "Afficher tout le clip sans changer ses limites"
                    ToolTip.visible: hovered || visualFocus
                    ToolTip.text: Accessible.name + " · Ctrl+Début"
                }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0
            Rectangle {
                Layout.preferredWidth: root.tiny ? 178 : root.tokens.trackHeaderWidth
                Layout.fillHeight: true
                color: root.tokens.panel
                Ui.ScrollView {
                    id: audioToolsScroll
                    objectName: "audioToolsScroll"
                    anchors.fill: parent
                    leftPadding: 6
                    rightPadding: ScrollBar.vertical.visible ? ScrollBar.vertical.width + 3 : 6
                    topPadding: 4
                    bottomPadding: 3
                    contentWidth: availableWidth
                    ColumnLayout {
                        width: audioToolsScroll.availableWidth
                        enabled: !root.frozen
                        spacing: root.height >= 244 && !root.compact ? 5 : 3
                        Ui.CheckBox {
                            objectName: "audioStretchMode"
                            enabled: root.canStretch
                            checked: root.editingStretch
                            text: "Étirer le bord droit"
                            onToggled: root.stretchMode = checked
                            Accessible.name: "Étirer le son en glissant le bord droit"
                            Accessible.description: !root.canStretch ? "Sélectionnez un clip audio simple de l’arrangement." : checked ? "Étirer de 80 à 125 % à hauteur constante. Désactiver pour rogner le bord droit." : "Le bord droit rogne le clip. Activer pour étirer le son sans modifier sa hauteur."
                            ToolTip.visible: hovered || visualFocus
                            ToolTip.text: Accessible.description
                        }
                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 3
                            Ui.ComboBox {
                                id: timingUnits
                                objectName: "audioTimingUnits"
                                Layout.fillWidth: true
                                Layout.preferredWidth: 80
                                implicitHeight: root.controlHeight
                                leftPadding: 5
                                font.pixelSize: 12
                                model: ["Noires", "s", "ms", "Trames"]
                                enabled: root.hasClip
                                Accessible.name: "Unité de position, coupe, rognage et durée étirée"
                                ToolTip.visible: hovered || visualFocus
                                ToolTip.text: "Placement, coupe et bords en " + root.timingUnit
                            }
                            Repeater {
                                model: 2
                                delegate: Ui.Button {
                                    required property int index
                                    property string pressKey: ""
                                    objectName: index === 0 ? "audioEarlierMs" : "audioLaterMs"
                                    implicitWidth: root.tiny ? 40 : 48
                                    implicitHeight: root.controlHeight
                                    horizontalPadding: 2
                                    verticalPadding: 2
                                    font.pixelSize: 12
                                    text: index === 0 ? "−1 ms" : "+1 ms"
                                    enabled: root.arrangementClip && (index === 1 || root.originBeat > 0)
                                    onPressed: pressKey = root.contextKey
                                    onClicked: if (pressKey === root.contextKey)
                                        root.nudgeMs(index === 0 ? -1 : 1)
                                    Accessible.name: (index === 0 ? "Avancer" : "Retarder") + " le clip principal d’une milliseconde"
                                    ToolTip.visible: hovered
                                    ToolTip.text: Accessible.name
                                }
                            }
                        }
                        GridLayout {
                            Layout.fillWidth: true
                            columns: 3
                            columnSpacing: 4
                            rowSpacing: 3
                            Label {
                                text: "Début"
                                color: root.tokens.muted
                                font.pixelSize: 12
                                Accessible.name: "Position en " + root.timingUnit
                            }
                            Ui.TextField {
                                inputMethodHints: Qt.ImhFormattedNumbersOnly
                                id: moveAt
                                objectName: "moveAt"
                                implicitHeight: root.controlHeight
                                topPadding: 3
                                bottomPadding: 3
                                Layout.fillWidth: true
                                Layout.minimumWidth: 42
                                enabled: root.arrangementClip
                                selectByMouse: true
                                onAccepted: root.apply("clip.move")
                                Accessible.name: "Position du clip en " + root.timingUnit + " depuis le début de l’arrangement"
                                color: root.arrangementClip && !Number.isFinite(root.timingValue(text)) ? root.tokens.danger : root.tokens.text
                            }
                            Ui.Button {
                                objectName: "moveButton"
                                property string pressKey: ""
                                text: "Placer"
                                horizontalPadding: 5
                                implicitWidth: 57
                                implicitHeight: root.controlHeight
                                topPadding: 3
                                bottomPadding: 3
                                enabled: root.arrangementClip
                                onPressed: pressKey = root.contextKey
                                onClicked: if (pressKey === root.contextKey)
                                    root.apply("clip.move")
                                Accessible.name: "Déplacer ce clip à la position saisie en " + root.timingUnit
                            }
                            Label {
                                visible: root.editingStretch
                                text: "Durée"
                                color: root.tokens.muted
                                font.pixelSize: 12
                            }
                            Ui.TextField {
                                inputMethodHints: Qt.ImhFormattedNumbersOnly
                                id: stretchDuration
                                objectName: "audioStretchDuration"
                                visible: root.editingStretch
                                implicitHeight: root.controlHeight
                                topPadding: 3
                                bottomPadding: 3
                                Layout.fillWidth: true
                                Layout.minimumWidth: 42
                                selectByMouse: true
                                color: root.validStretch ? root.tokens.text : root.tokens.danger
                                onAccepted: root.apply("clip.stretch")
                                Accessible.name: "Durée étirée en " + root.timingUnit
                                Accessible.description: "Entre 80 et 125 % de la durée originale, à hauteur constante."
                            }
                            Ui.Button {
                                objectName: "audioStretchApply"
                                property string pressKey: ""
                                visible: root.editingStretch
                                implicitWidth: 57
                                implicitHeight: root.controlHeight
                                horizontalPadding: 4
                                verticalPadding: 3
                                enabled: root.validStretch && root.requestedPpm !== root.stretchPpm
                                text: "Étirer"
                                onPressed: pressKey = root.contextKey
                                onClicked: if (pressKey === root.contextKey)
                                    root.apply("clip.stretch")
                                Accessible.name: "Appliquer la durée étirée à ce clip"
                            }
                            Label {
                                visible: root.editingStretch
                                text: "Demi-tons"
                                color: root.tokens.muted
                                font.pixelSize: 12
                            }
                            Ui.TextField {
                                inputMethodHints: Qt.ImhFormattedNumbersOnly
                                id: transpose
                                objectName: "audioPitch"
                                visible: root.editingStretch
                                Layout.fillWidth: true
                                Layout.minimumWidth: 42
                                implicitHeight: root.controlHeight
                                topPadding: 3
                                bottomPadding: 3
                                selectByMouse: true
                                color: root.validPitch ? root.tokens.text : root.tokens.danger
                                onAccepted: root.apply("clip.pitch")
                                Accessible.name: "Transposition de moins douze à plus douze demi-tons, par centième"
                                ToolTip.visible: hovered
                                ToolTip.text: "−12 à +12 demi-tons, sans changer la durée"
                            }
                            Ui.Button {
                                visible: root.editingStretch
                                property string pressKey: ""
                                objectName: "audioPitchApply"
                                text: "Accorder"
                                implicitWidth: 66
                                implicitHeight: root.controlHeight
                                horizontalPadding: 3
                                verticalPadding: 3
                                enabled: root.validPitch && root.requestedPitch !== root.pitchCents
                                onPressed: pressKey = root.contextKey
                                onClicked: if (pressKey === root.contextKey)
                                    root.apply("clip.pitch")
                                Accessible.name: "Appliquer la transposition au clip"
                            }
                            Label {
                                visible: !root.editingStretch
                                text: "Coupe"
                                color: root.tokens.muted
                                font.pixelSize: 12
                                Accessible.name: "Coupe depuis le début du clip en " + root.timingUnit
                            }
                            Ui.TextField {
                                inputMethodHints: Qt.ImhFormattedNumbersOnly
                                id: splitAt
                                visible: !root.editingStretch
                                objectName: "splitAt"
                                implicitHeight: root.controlHeight
                                topPadding: 3
                                bottomPadding: 3
                                Layout.fillWidth: true
                                Layout.minimumWidth: 42
                                enabled: root.arrangementClip
                                selectByMouse: true
                                onAccepted: root.apply("clip.split")
                                color: root.arrangementClip && !root.validSplit ? root.tokens.danger : root.tokens.text
                                Accessible.name: "Coupe en " + root.timingUnit + " depuis le début du clip"
                                ToolTip.visible: hovered
                                ToolTip.text: Accessible.name + ". Cliquez sur l’onde pour choisir la position."
                            }
                            Ui.Button {
                                objectName: "splitButton"
                                visible: !root.editingStretch
                                text: "Couper"
                                horizontalPadding: 5
                                implicitWidth: 57
                                implicitHeight: root.controlHeight
                                topPadding: 3
                                bottomPadding: 3
                                enabled: root.validSplit
                                property string pressKey: ""
                                onPressed: pressKey = root.contextKey
                                onClicked: if (pressKey === root.contextKey)
                                    root.apply("clip.split")
                                Accessible.name: "Découper le clip à la position relative saisie"
                            }
                        }
                        RowLayout {
                            visible: !root.editingStretch
                            Layout.fillWidth: true
                            spacing: 4
                            Label {
                                text: "G"
                                color: root.tokens.muted
                                font.pixelSize: 11
                                Accessible.name: "Bord gauche"
                            }
                            Ui.TextField {
                                inputMethodHints: Qt.ImhFormattedNumbersOnly
                                id: trimLeft
                                objectName: "trimLeft"
                                implicitHeight: root.controlHeight
                                topPadding: 3
                                bottomPadding: 3
                                Layout.fillWidth: true
                                Layout.minimumWidth: 35
                                enabled: root.hasClip
                                selectByMouse: true
                                leftPadding: 4
                                rightPadding: 4
                                onAccepted: root.apply("clip.trim")
                                color: root.hasClip && !root.validTrim ? root.tokens.danger : root.tokens.text
                                Accessible.name: "Durée à retirer du bord gauche en " + root.timingUnit
                                ToolTip.visible: hovered
                                ToolTip.text: Accessible.name
                            }
                            Label {
                                text: "D"
                                color: root.tokens.muted
                                font.pixelSize: 11
                                Accessible.name: "Bord droit"
                            }
                            Ui.TextField {
                                inputMethodHints: Qt.ImhFormattedNumbersOnly
                                id: trimRight
                                objectName: "trimRight"
                                implicitHeight: root.controlHeight
                                topPadding: 3
                                bottomPadding: 3
                                Layout.fillWidth: true
                                Layout.minimumWidth: 35
                                enabled: root.hasClip
                                selectByMouse: true
                                leftPadding: 4
                                rightPadding: 4
                                onAccepted: root.apply("clip.trim")
                                color: root.hasClip && !root.validTrim ? root.tokens.danger : root.tokens.text
                                Accessible.name: "Durée à retirer du bord droit en " + root.timingUnit
                                ToolTip.visible: hovered
                                ToolTip.text: Accessible.name
                            }
                            Ui.Button {
                                objectName: "trimButton"
                                text: "Rogner"
                                horizontalPadding: 5
                                implicitWidth: 57
                                implicitHeight: root.controlHeight
                                topPadding: 3
                                bottomPadding: 3
                                enabled: root.validTrim
                                property string pressKey: ""
                                onPressed: pressKey = root.contextKey
                                onClicked: if (pressKey === root.contextKey)
                                    root.apply("clip.trim")
                                Accessible.name: "Rogner les bords gauche et droit selon les deux durées saisies"
                            }
                        }
                        Label {
                            text: root.editHint
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                            color: root.editingStretch && (!root.validStretch || !root.validPitch) ? root.tokens.danger : root.tokens.muted
                            font.pixelSize: 11
                            elide: Text.ElideRight
                            HoverHandler { id: editHover }
                            ToolTip.visible: editHover.hovered
                            ToolTip.text: text
                        }
                    }
                }
            }
            Rectangle {
                Layout.preferredWidth: 1
                Layout.fillHeight: true
                color: root.tokens.border
            }
            ColumnLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true
                    Layout.preferredHeight: root.controlHeight + 8
                    Layout.leftMargin: 6
                    Layout.rightMargin: 6
                    spacing: root.narrow ? 3 : 4
                    Ui.Button {
                        objectName: "audioRangeMenu"
                        implicitWidth: root.tiny ? 50 : 66
                        implicitHeight: root.controlHeight
                        horizontalPadding: 2
                        verticalPadding: 3
                        text: root.tiny ? "Zone ▾" : "Extrait ▾"
                        highlighted: root.hasRange
                        font.weight: Font.DemiBold
                        enabled: root.rangeToolsReady
                        Accessible.name: "Sélection musicale au curseur, navigation et boucle"
                        Accessible.description: root.hasRange ? "Durée sélectionnée · " + root.musicalDuration : "Placez la tête de lecture dans le clip."
                        ToolTip.visible: (hovered || visualFocus) && !rangeMenu.visible
                        ToolTip.text: Accessible.name + "\n" + Accessible.description
                        property string pressKey: ""
                        onPressed: pressKey = root.contextKey
                        onClicked: if (pressKey === root.contextKey) {
                            // Playback can continue while the musician picks a
                            // duration. Always use the instant shown in the menu.
                            rangeMenu.scope = root.contextKey;
                            rangeMenu.capturedBeat = root.tickBeat(root.arrangementPosition - root.originBeat);
                            rangeMenu.popup(0, height);
                        }
                        Ui.StudioMenu {
                            id: rangeMenu
                            width: 336
                            property string scope: ""
                            property real capturedBeat: 0
                            readonly property bool current: root.rangeToolsReady && scope === root.contextKey
                            readonly property bool insideClip: capturedBeat >= 0 && capturedBeat < root.lengthBeats
                            Ui.MenuHeading {
                                glyph: "loop"
                                text: rangeMenu.insideClip
                                    ? "Depuis " + root.timeLabel(rangeMenu.capturedBeat) + " du clip · " + root.project.signature
                                    : "Placez la tête de lecture dans ce clip"
                            }
                            RangePreset { bars: 0 }
                            RangePreset { bars: 1 }
                            RangePreset { bars: 2 }
                            RangePreset { bars: 4 }
                            RangePreset { bars: 8 }
                            Ui.MenuDivider {}
                            Ui.MenuAction {
                                objectName: "audioRangeBeforeCursor"
                                glyph: "left"
                                text: "Du début au curseur"
                                enabled: rangeMenu.current && rangeMenu.capturedBeat > 0 && rangeMenu.capturedBeat <= root.lengthBeats
                                onTriggered: if (rangeMenu.current)
                                    root.frameRange(0, rangeMenu.capturedBeat)
                            }
                            Ui.MenuAction {
                                objectName: "audioRangeAfterCursor"
                                glyph: "right"
                                text: "Du curseur à la fin"
                                enabled: rangeMenu.current && rangeMenu.insideClip
                                onTriggered: if (rangeMenu.current)
                                    root.frameRange(rangeMenu.capturedBeat, root.tickBeat(root.lengthBeats - rangeMenu.capturedBeat))
                            }
                            Ui.MenuDivider {}
                            Ui.MenuAction {
                                glyph: "left"
                                objectName: "audioRangePrevious"
                                text: "Extrait précédent" + (!root.hasRange ? "" : enabled ? " · " + root.musicalDuration : " · début du clip")
                                enabled: rangeMenu.current && root.fitsRange(root.adjacentStart(-1), root.rangeSpan)
                                onTriggered: if (rangeMenu.current)
                                    root.frameRange(root.adjacentStart(-1), root.rangeSpan)
                            }
                            Ui.MenuAction {
                                glyph: "right"
                                objectName: "audioRangeNext"
                                text: "Extrait suivant" + (!root.hasRange ? "" : enabled ? " · " + root.musicalDuration : " · fin du clip")
                                enabled: rangeMenu.current && root.fitsRange(root.adjacentStart(1), root.rangeSpan)
                                onTriggered: if (rangeMenu.current)
                                    root.frameRange(root.adjacentStart(1), root.rangeSpan)
                            }
                            Ui.MenuAction {
                                objectName: "audioRangeFrame"
                                text: "Cadrer l’extrait"
                                enabled: rangeMenu.current && root.hasRange
                                onTriggered: if (rangeMenu.current && root.hasRange)
                                    root.fitSelection()
                            }
                            Ui.MenuAction {
                                glyph: "loop"
                                objectName: "audioRangeLoop"
                                text: (root.looping ? "Désactiver la boucle" : "Boucler l’extrait")
                                keyHint: "Ctrl+L"
                                enabled: rangeMenu.current && (root.hasRange || root.looping)
                                onTriggered: if (rangeMenu.current && (root.hasRange || root.looping))
                                    root.action("transport.loopSelection")
                            }
                        }
                    }
                    Ui.Button {
                        objectName: "audioRangeUnits"
                        text: root.secondsMode ? "Sec." : "Noires"
                        checked: root.secondsMode
                        horizontalPadding: 2
                        font.pixelSize: root.tiny ? 12 : 13
                        implicitWidth: root.tiny ? 46 : 52
                        implicitHeight: root.controlHeight
                        verticalPadding: 3
                        enabled: root.hasClip
                        onClicked: root.secondsMode = !root.secondsMode
                        Accessible.name: root.secondsMode ? "Bornes en secondes depuis le début du clip · Passer en noires" : "Bornes en noires depuis le début du clip · Passer en secondes"
                        ToolTip.visible: hovered
                        ToolTip.text: Accessible.name
                    }
                    Ui.TextField {
                        inputMethodHints: Qt.ImhFormattedNumbersOnly
                        id: selectionFrom
                        objectName: "audioSelectionFrom"
                        implicitHeight: root.controlHeight
                        topPadding: 3
                        bottomPadding: 3
                        Layout.preferredWidth: root.tiny ? 37 : root.tight ? 45 : root.narrow ? 52 : root.width < 820 ? 66 : 92
                        font.pixelSize: 12
                        autoScroll: activeFocus
                        ToolTip.visible: hovered || (activeFocus && !root.validRangeInput)
                        ToolTip.delay: 450
                        ToolTip.text: root.validRangeInput ? Accessible.name + " · " + text : "Saisissez une position dans le clip. Échap pour rétablir."
                        Keys.onEscapePressed: root.refreshRangeFields()
                        color: root.validRangeInput ? root.tokens.text : root.tokens.danger
                        leftPadding: 4
                        rightPadding: 4
                        enabled: root.hasClip
                        selectByMouse: true
                        onTextChanged: root.readRangeFields()
                        onAccepted: {
                            selectionTo.forceActiveFocus();
                            selectionTo.selectAll();
                        }
                        Accessible.name: "Début local de l’extrait en " + (root.secondsMode ? "secondes" : "noires")
                    }
                    Label {
                        text: "→"
                        color: root.tokens.muted
                    }
                    Ui.TextField {
                        inputMethodHints: Qt.ImhFormattedNumbersOnly
                        id: selectionTo
                        objectName: "audioSelectionTo"
                        implicitHeight: root.controlHeight
                        topPadding: 3
                        bottomPadding: 3
                        Layout.preferredWidth: root.tiny ? 37 : root.tight ? 45 : root.narrow ? 52 : root.width < 820 ? 66 : 92
                        font.pixelSize: 12
                        autoScroll: activeFocus
                        ToolTip.visible: hovered || (activeFocus && !root.validRangeInput)
                        ToolTip.delay: 450
                        ToolTip.text: root.validRangeInput ? Accessible.name + " · " + text : "Saisissez une position dans le clip. Échap pour rétablir."
                        Keys.onEscapePressed: root.refreshRangeFields()
                        color: root.validRangeInput ? root.tokens.text : root.tokens.danger
                        leftPadding: 4
                        rightPadding: 4
                        enabled: root.hasClip
                        selectByMouse: true
                        onTextChanged: root.readRangeFields()
                        onAccepted: if (root.validRangeInput)
                            root.refreshRangeFields()
                        Accessible.name: "Fin locale de l’extrait en " + (root.secondsMode ? "secondes" : "noires")
                    }
                    Ui.Button {
                        objectName: "audioFitSelection"
                        visible: !root.tight
                        text: "Voir"
                        horizontalPadding: 3
                        implicitWidth: 38
                        implicitHeight: root.controlHeight
                        topPadding: 3
                        bottomPadding: 3
                        enabled: root.hasRange
                        onClicked: {
                            root.refreshRangeFields();
                            root.fitSelection();
                        }
                        Accessible.name: "Cadrer la sélection sans rogner le son"
                        ToolTip.visible: hovered || visualFocus
                        ToolTip.text: Accessible.name + " · Maj+5"
                    }
                    StepRange { step: -1 }
                    StepRange { step: 1 }
                    Ui.IconButton {
                        objectName: "audioLoopSelection"
                        property string pressKey: ""
                        visible: root.width >= 930
                        iconName: "loop"
                        implicitWidth: 30
                        implicitHeight: root.controlHeight
                        enabled: root.rangeToolsReady && (root.hasRange || root.looping)
                        checked: root.looping
                        onPressed: pressKey = root.contextKey
                        onClicked: if (pressKey === root.contextKey)
                            root.action("transport.loopSelection")
                        Accessible.name: root.looping ? "Désactiver la boucle" : "Boucler l’extrait"
                        ToolTip.visible: hovered || visualFocus
                        ToolTip.text: Accessible.name + " · Ctrl+L"
                    }
                    Label {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        elide: Text.ElideRight
                        font.pixelSize: 11
                        color: root.validRangeInput ? root.tokens.muted : root.tokens.danger
                        text: root.wide && root.hasClip ? root.rangeHint || root.musicalDuration : ""
                        horizontalAlignment: Text.AlignHCenter
                    }
                    Repeater {
                        model: [
                            {
                                name: "audioKeepRange",
                                label: "Garder",
                                command: "clip.keepRange",
                                description: "Garder seulement l’extrait à sa position actuelle."
                            },
                            {
                                name: "audioSplitRange",
                                label: "Scinder",
                                command: "clip.splitRange",
                                description: "Découper aux bords de l’extrait et conserver toutes les parties."
                            },
                            {
                                name: "audioRemoveRange",
                                label: "Retirer",
                                command: "clip.removeRange",
                                description: "Retirer l’extrait et laisser un silence à sa place sur ce clip."
                            }
                        ]
                        delegate: Ui.Button {
                            required property var modelData
                            property string pressedContext: ""
                            objectName: modelData.name
                            text: modelData.label
                            horizontalPadding: root.narrow ? 2 : 5
                            implicitWidth: root.tight ? 52 : root.narrow ? 56 : root.width < 820 ? 59 : 64
                            implicitHeight: root.controlHeight
                            verticalPadding: 3
                            enabled: root.canEditRange
                            highlighted: enabled && modelData.command === "clip.splitRange"
                            onPressed: pressedContext = root.contextKey
                            onClicked: if (pressedContext === root.contextKey)
                                root.apply(modelData.command)
                            Accessible.name: modelData.description
                            Accessible.description: root.rangeHint
                            HoverHandler { id: actionHover }
                            ToolTip.visible: actionHover.hovered || visualFocus
                            ToolTip.text: root.rangeHint || modelData.description
                        }
                    }
                }
                Canvas {
                    id: waveCanvas
                    objectName: "audioWaveform"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.minimumHeight: 32
                    clip: true
                    readonly property real rulerHeight: Math.min(23, height / 3)
                    readonly property real plotHeight: Math.max(1, height - rulerHeight - (waveScroll.visible ? waveScroll.height : 0))
                    readonly property real leftEdge: xAt(root.selectionStart)
                    readonly property real rightEdge: xAt(root.selectionEnd)
                    function xAt(beat) {
                        return (beat - root.viewStart) / root.visibleLength * width;
                    }
                    function paintSourceGrid(ctx) {
                        if (root.timelineGuides && root.hasClip)
                            root.timelineGuides.paintSourceGrid(ctx, root.detail, xAt(0), width / root.visibleLength, 0, width, rulerHeight, plotHeight);
                    }
                    Accessible.role: Accessible.Graphic
                    Accessible.name: root.rawSamples ? "Échantillons de " + root.clipName() + ", trames " + root.firstFrame + " à " + (root.endFrame - 1) : root.hasClip ? "Forme d’onde de " + root.clipName() : "Aucun clip audio sélectionné"
                    Accessible.description: (root.hasClip && root.detail.sourceBpm > 0 ? "Source à " + root.detail.sourceBpm + " BPM. " : "") + "Cliquez pour positionner le curseur ou glissez pour sélectionner. Les bornes numériques sont locales au clip. La règle suit la position dans le projet."
                    onWidthChanged: {
                        root.cancelRange(true);
                        if (root.initialized)
                            root.restoreScale(false);
                        requestPaint();
                    }
                    onPlotHeightChanged: {
                        root.cancelRange(true);
                        requestPaint();
                    }
                    function paintSampleRuler(ctx, ruler) {
                        let span = root.visibleLength * root.framesPerBeat;
                        let step = Math.pow(2, Math.max(0, Math.ceil(Math.log2(span * 16 / Math.max(1, width)))));
                        let first = Math.ceil(root.firstFrame / step) * step;
                        let nextLabelX = 0;
                        for (let frame = first; frame < root.endFrame; frame += step) {
                            let x = Math.round(xAt(frame / root.framesPerBeat));
                            let major = frame % (4 * step) === 0;
                            ctx.fillStyle = major ? root.tokens.border : root.tokens.grid;
                            ctx.fillRect(x, ruler - (major ? 6 : 3), 1, height);
                            if (major && x >= nextLabelX) {
                                let label = "#" + frame;
                                let end = x + 5 + ctx.measureText(label).width;
                                if (end < width) {
                                    ctx.fillStyle = root.tokens.muted;
                                    ctx.fillText(label, x + 4, ruler / 2);
                                    nextLabelX = end + 10;
                                }
                            }
                        }
                    }
                    function drawSource(ctx, tile) {
                        paintSourceGrid(ctx);
                        const ink = root.waveTone;
                        root.waveStyle.draw(ctx, ink, root.detail, tile, xAt(0),
                                            width * root.lengthBeats / root.visibleLength,
                                            rulerHeight, plotHeight, 0, width);
                    }
                    onPaint: {
                        if (!root.visible || width <= 0 || height <= 0)
                            return;
                        let ctx = getContext("2d");
                        if (!ctx)
                            return;
                        ctx.clearRect(0, 0, width, height);
                        ctx.fillStyle = root.tokens.well;
                        ctx.fillRect(0, 0, width, height);
                        let ruler = rulerHeight;
                        ctx.fillStyle = root.tokens.ruler;
                        ctx.fillRect(0, 0, width, ruler);
                        ctx.font = "11px sans-serif";
                        ctx.textBaseline = "middle";
                        if (!root.hasClip) {
                            ctx.fillStyle = root.tokens.muted;
                            ctx.fillText("Sélectionnez un clip pour afficher sa forme d’onde.", 12, height / 2);
                            return;
                        }
                        if (root.rawSamples) {
                            paintSampleRuler(ctx, ruler);
                            drawSource(ctx, {raw: true, first: root.firstFrame, step: 1, points: root.localPreview.points});
                            return;
                        }
                        // Absolute musical grid, coarsened in powers of two to bound paint work.
                        let grid = root.snapBeats || 1;
                        let minStep = Math.max(1 / 960000, root.visibleLength * 12 / Math.max(1, width));
                        let step = Math.max(1 / 960000, grid * Math.pow(2, Math.ceil(Math.log(minStep / grid) / Math.LN2)));
                        let first = Math.ceil((root.originBeat + root.viewStart) / step);
                        let nextLabelX = 0;
                        for (let i = 0; i < Math.ceil(width / 12) + 1; ++i) {
                            let absolute = (first + i) * step;
                            let x = Math.round(xAt(absolute - root.originBeat));
                            if (x > width)
                                break;
                            let major = Math.abs(absolute / grid - Math.round(absolute / grid)) < 0.000001;
                            ctx.fillStyle = major ? root.tokens.border : root.tokens.grid;
                            ctx.fillRect(x, ruler - (major ? 6 : 3), 1, height);
                            if (x + 4 < nextLabelX || ((first + i) % 4 !== 0 && step < minStep * 2))
                                continue;
                            // The musical grid stays absolute. Time labels count
                            // from the clip start like the two excerpt fields.
                            const local = (absolute - root.originBeat) * root.secondsPerBeat;
                            const label = step < root.meterUnit / 960 ? "+" + Number((local * 1000).toFixed(4)) + " ms"
                                        : root.secondsMode ? "+" + root.shortNumber(local) + " s" : root.rulerLabel(absolute);
                            let labelWidth = ctx.measureText(label).width;
                            if (x + 4 + labelWidth <= width - 3) {
                                ctx.fillStyle = root.tokens.muted;
                                ctx.fillText(label, x + 4, ruler / 2);
                                nextLabelX = x + labelWidth + 14;
                            }
                        }
                        const tile = waveWindows.get(root.detail);
                        if (!root.waveform.length && (!tile || tile.failed)) {
                            ctx.fillStyle = root.tokens.muted;
                            ctx.fillText(root.detail.sourceKind === "CompAudio" ? "Ouvrez Prises pour choisir les régions." : "Aperçu indisponible. Vérifiez la source.", 12, ruler + plotHeight / 2);
                            return;
                        }
                        drawSource(ctx, tile);
                    }
                    // Overlay geometry changes independently of the cached waveform.
                    ClipFadeOverlay {
                        id: fades
                        anchors.left: parent.left
                        anchors.right: parent.right
                        y: waveCanvas.rulerHeight
                        height: waveCanvas.plotHeight
                        enabled: root.hasClip && !root.frozen && root.contextKey === root.capturedContext
                        tokens: root.tokens
                        detail: root.hasClip ? root.detail : null
                        viewStart: root.viewStart
                        span: root.visibleLength
                        fadeIn: wavePointer.adjustingFade && wavePointer.handle === 2 ? wavePointer.fadeDuration
                                : root.hasClip ? root.detail.fadeIn : 0
                        fadeOut: wavePointer.adjustingFade && wavePointer.handle === 3 ? wavePointer.fadeDuration
                                 : root.hasClip ? root.detail.fadeOut : 0
                        activeEdge: wavePointer.adjustingFade ? wavePointer.handle - 2
                                    : wavePointer.containsMouse && !root.rangeGesture ? hit(wavePointer.mouseX, wavePointer.mouseY - y) : -1
                    }
                    Repeater {
                        model: root.visibleMarkerCount
                        delegate: Rectangle {
                            id: flag
                            required property int index
                            readonly property var marker: root.markers[root.firstMarker + index]
                            readonly property var next: root.markers[root.firstMarker + index + 1]
                            objectName: marker ? "audioMarker_" + marker.id : ""
                            visible: !!marker
                            x: marker ? Math.round(waveCanvas.xAt(marker.position - root.originBeat)) : 0
                            width: 1
                            height: waveCanvas.rulerHeight + waveCanvas.plotHeight
                            color: root.tokens.amber
                            Accessible.role: Accessible.StaticText
                            Accessible.name: marker ? "Repère " + marker.name : ""
                            Rectangle {
                                height: Math.min(15, waveCanvas.rulerHeight)
                                width: Math.max(0, Math.min(158, flagText.implicitWidth + 8, (flag.next ? waveCanvas.xAt(flag.next.position - root.originBeat) : waveCanvas.width) - flag.x - 1))
                                color: root.tokens.amber
                                Text {
                                    id: flagText
                                    x: 4
                                    width: Math.max(0, parent.width - 8)
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: flag.marker ? flag.marker.name : ""
                                    textFormat: Text.PlainText
                                    elide: Text.ElideRight
                                    font.pixelSize: 10
                                    font.bold: true
                                    color: root.tokens.well
                                    Accessible.ignored: true
                                }
                            }
                        }
                    }
                    Rectangle {
                        visible: root.hasRange
                        x: Math.max(0, waveCanvas.leftEdge)
                        y: waveCanvas.rulerHeight
                        width: Math.max(0, Math.min(waveCanvas.width, waveCanvas.rightEdge) - x)
                        height: waveCanvas.plotHeight
                        color: root.tokens.accent
                        opacity: 0.15
                    }
                    Repeater {
                        model: 2
                        delegate: Rectangle {
                            required property int index
                            readonly property real edge: index === 0 ? waveCanvas.leftEdge : waveCanvas.rightEdge
                            visible: root.hasClip && root.validRangeInput && (root.hasRange || (index === 0 && root.selectionStart > 0)) && edge >= 0 && edge <= waveCanvas.width
                            x: Math.min(waveCanvas.width - width, Math.round(edge))
                            width: 2
                            y: waveCanvas.rulerHeight
                            height: waveCanvas.plotHeight
                            color: root.tokens.accent
                            Rectangle {
                                visible: root.hasRange
                                x: parent.index === 0 ? 0 : 2 - width
                                width: wavePointer.handleAt(wavePointer.mouseX, wavePointer.mouseY) === parent.index && wavePointer.containsMouse ? 10 : 7
                                height: 13
                                radius: 2
                                color: root.tokens.accent
                            }
                        }
                    }
                    Rectangle {
                        objectName: "audioPlayhead"
                        readonly property real offset: root.arrangementPosition - root.originBeat
                        visible: root.arrangementClip && offset >= root.viewStart && offset <= root.viewEnd
                        x: Math.min(waveCanvas.width - width, Math.round(waveCanvas.xAt(offset)))
                        width: 2
                        height: waveCanvas.rulerHeight + waveCanvas.plotHeight
                        color: root.tokens.amber
                        Rectangle {
                            width: 8
                            height: 5
                            anchors.horizontalCenter: parent.horizontalCenter
                            color: parent.color
                            radius: 1
                        }
                    }
                    Rectangle {
                        objectName: "audioSnapGuide"
                        readonly property bool magnetic: !!wavePointer.currentTarget.guide
                        visible: wavePointer.containsMouse && !waveNavigation.panning && fades.activeEdge < 0 && (!root.rangeGesture || magnetic)
                        x: Math.min(waveCanvas.width - 1, Math.round(waveCanvas.xAt(wavePointer.currentBeat)))
                        y: waveCanvas.rulerHeight
                        width: magnetic ? 2 : 1
                        height: waveCanvas.plotHeight
                        color: magnetic ? root.tokens.success : root.tokens.text
                    }
                    MouseArea {
                        id: wavePointer
                        anchors.fill: parent
                        acceptedButtons: Qt.LeftButton
                        enabled: root.hasClip
                        hoverEnabled: true
                        preventStealing: true
                        scrollGestureEnabled: false
                        property int modifiers: Qt.NoModifier
                        property real pressX: 0
                        // 0/1 are the range edges. 2/3 are the two fade handles.
                        property int handle: -1
                        property real fadeOffset: 0
                        property real fadeDuration: 0
                        readonly property bool adjustingFade: root.rangeGesture && handle >= 2
                        readonly property real effectiveX: adjustingFade && mouseX > 0 && mouseX < width - 1 ? mouseX + fadeOffset : mouseX
                        ToolTip.visible: containsMouse && !root.rangeGesture && fades.activeEdge >= 0 && !waveNavigation.panning
                        ToolTip.delay: 450
                        ToolTip.text: (fades.activeEdge === 0 ? "Fondu d’entrée" : "Fondu de sortie") + " · Glissez pour régler, Maj pour ignorer la grille."

                        property bool dragged: false
                        property bool free: false
                        readonly property var currentTarget: containsMouse || root.rangeGesture ? pointAt(effectiveX, modifiers) : ({
                                beat: 0,
                                guide: null
                            })
                        readonly property real currentBeat: currentTarget.beat
                        cursorShape: adjustingFade || handleAt(mouseX, mouseY) >= 0 ? Qt.SizeHorCursor : Qt.IBeamCursor
                        function handleAt(x, y) {
                            const edge = fades.hit(x, y - waveCanvas.rulerHeight);
                            if (edge >= 0)
                                return edge + 2;
                            if (!root.hasRange || y < waveCanvas.rulerHeight)
                                return -1;
                            let left = Math.abs(x - waveCanvas.leftEdge);
                            let right = Math.abs(x - waveCanvas.rightEdge);
                            return Math.min(left, right) <= 7 ? (left <= right ? 0 : 1) : -1;
                        }
                        function beatAt(x, flags) {
                            return pointAt(x, flags).beat;
                        }
                        function pointAt(x, flags) {
                            let beat = root.viewStart + x / Math.max(1, width) * root.visibleLength;
                            let guide = null;
                            if (x <= 0 && root.viewStart === 0)
                                beat = 0;
                            else if (x >= width - 1 && root.viewEnd >= root.lengthBeats)
                                beat = root.lengthBeats;
                            else if (root.snapBeats > 0 && !(flags & Qt.ShiftModifier)) {
                                if (root.arrangementClip && root.timelineGuides) {
                                    let target = root.timelineGuides.resolveSnap(root.originBeat + beat, flags, width / root.visibleLength);
                                    beat = target.beat - root.originBeat;
                                    if (beat >= 0 && beat <= root.lengthBeats)
                                        guide = target.guide;
                                } else
                                    beat = Math.round((root.originBeat + beat) / root.snapBeats) * root.snapBeats - root.originBeat;
                            } else if (root.rawSamples)
                                beat = Math.round(beat * root.framesPerBeat) / root.framesPerBeat;
                            return {
                                beat: Math.max(0, Math.min(root.lengthBeats, root.tickBeat(beat))),
                                guide: guide
                            };
                        }
                        function previewDrag(beat) {
                            if (!adjustingFade) {
                                root.selectRange(root.pointerBeat, beat);
                                return;
                            }
                            const fromLeft = handle === 2;
                            const available = root.lengthBeats - (fromLeft ? root.detail.fadeOut : root.detail.fadeIn);
                            fadeDuration = root.tickBeat(Math.max(0, Math.min(available, fromLeft ? beat : root.lengthBeats - beat)));
                        }
                        function updateRange(mouse) {
                            modifiers = mouse.modifiers | (root.rangeGesture && free ? Qt.ShiftModifier : 0);
                            if (!root.rangeGesture || root.gestureContext !== root.contextKey)
                                return;
                            dragged = dragged || Math.abs(mouse.x - pressX) >= 2;
                            if (dragged)
                                previewDrag(beatAt(effectiveX, modifiers));
                        }
                        onPressed: function (mouse) {
                            waveCanvas.forceActiveFocus();
                            root.previousSelectionStart = root.selectionStart;
                            root.previousSelectionEnd = root.selectionEnd;
                            root.previousSplit = splitAt.text;
                            root.gestureContext = root.contextKey;
                            modifiers = mouse.modifiers;
                            free = Boolean(mouse.modifiers & Qt.ShiftModifier);
                            pressX = mouse.x;
                            handle = handleAt(mouse.x, mouse.y);
                            dragged = false;
                            if (handle >= 2) {
                                fadeDuration = handle === 2 ? root.detail.fadeIn : root.detail.fadeOut;
                                fadeOffset = (handle === 2 ? fades.entry : fades.exit) - pressX;
                            } else
                                root.pointerBeat = handle === 0 ? root.selectionEnd : handle === 1 ? root.selectionStart : beatAt(mouse.x, modifiers);
                            root.rangeGesture = true;
                            if (handle < 0)
                                root.selectRange(root.pointerBeat, root.pointerBeat);
                        }
                        onPositionChanged: function (mouse) {
                            updateRange(mouse);
                        }
                        onReleased: function (mouse) {
                            updateRange(mouse);
                            const current = root.rangeGesture && root.gestureContext === root.contextKey && root.hasClip;
                            const seek = current && root.arrangementClip && !dragged && handle < 0;
                            const commitFade = current && adjustingFade && dragged && !root.frozen
                                && (fades.fadeIn !== root.detail.fadeIn || fades.fadeOut !== root.detail.fadeOut);
                            const first = fades.fadeIn, second = fades.fadeOut;
                            root.cancelRange();
                            if (commitFade)
                                root.command("clip.fades", String(root.detail.id), first, second);
                            else if (seek)
                                root.command("transport.seek", "", root.originBeat + root.pointerBeat, 0);
                        }
                        onCanceled: root.cancelRange(true)
                        Timer {
                            running: root.rangeGesture && wavePointer.dragged && root.zoom > 1 && (wavePointer.mouseX < 0 || wavePointer.mouseX > wavePointer.width)
                            interval: 30
                            repeat: true
                            onTriggered: {
                                let direction = wavePointer.mouseX < 0 ? -1 : 1;
                                root.panTo(root.viewStart + direction * root.visibleLength / 30);
                                wavePointer.previewDrag(wavePointer.currentBeat);
                            }
                        }
                    }
                    Ui.ViewportNavigation {
                        id: waveNavigation
                        objectName: "audioViewportNavigation"
                        anchors.fill: parent
                        navigationEnabled: root.hasClip && !root.rangeGesture
                        horizontalZoomEnabled: true
                        verticalZoomEnabled: false
                        onPanRequested: function (dx, dy) {
                            // A waveform has one temporal axis: ordinary vertical
                            // wheel scrolling also travels along that axis.
                            root.panTo(root.viewStart + (dx !== 0 ? dx : dy) / Math.max(1, width) * root.visibleLength);
                        }
                        onZoomRequested: function (steps, x) {
                            root.zoomAt(Math.pow(1.25, steps), x);
                        }
                        onNavigated: waveCanvas.forceActiveFocus()
                    }
                    Ui.ScrollBar {
                        id: waveScroll
                        objectName: "audioTimelineScrollBar"
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        orientation: Qt.Horizontal
                        size: root.hasClip ? Math.min(1, root.visibleLength / root.lengthBeats) : 1
                        position: root.hasClip ? root.viewStart / root.lengthBeats : 0
                        policy: ScrollBar.AsNeeded
                        onPositionChanged: if (pressed)
                            root.panTo(position * root.lengthBeats)
                        Accessible.name: "Position horizontale de la vue audio"
                    }
                    Rectangle {
                        anchors.fill: parent
                        color: "transparent"
                        border.color: root.tokens.accent
                        visible: waveCanvas.activeFocus
                    }
                    Keys.onEscapePressed: function (event) {
                        if (root.rangeGesture)
                            root.cancelRange(true);
                        else
                            root.selectRange(0, 0);
                        event.accepted = true;
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    Layout.preferredHeight: root.controlHeight + 8
                    Layout.leftMargin: 6
                    Layout.rightMargin: 6
                    enabled: !root.frozen
                    spacing: root.narrow ? 2 : 5
                    Label {
                        visible: root.width >= 880
                        text: "Fondus"
                        color: root.tokens.text
                        font.weight: Font.DemiBold
                        font.pixelSize: 12
                    }
                    ClipFadeControls {
                        id: fadeFields
                        tokens: root.tokens
                        detail: root.hasClip ? root.detail : null
                        tempo: Number(root.project.tempo) || 120
                        controlHeight: root.controlHeight
                        compact: !root.wide
                        fieldWidth: root.tight ? 35 : root.width < 830 ? 43 : 73
                        tight: root.tight
                        onCommit: (first, second) => {
                            if (root.hasClip && !root.frozen && !root.rangeGesture && root.capturedContext === root.contextKey)
                                root.command("clip.fades", String(root.detail.id), first, second);
                        }
                    }
                    Rectangle {
                        Layout.leftMargin: root.narrow ? 0 : 4
                        Layout.rightMargin: root.narrow ? 0 : 4
                        Layout.preferredWidth: 1
                        Layout.preferredHeight: 18
                        color: root.tokens.border
                    }
                    Label {
                        text: "Gain ×"
                        color: root.tokens.muted
                        font.pixelSize: 12
                    }
                    Ui.TextField {
                        inputMethodHints: Qt.ImhFormattedNumbersOnly
                        id: clipGain
                        objectName: "clipGain"
                        implicitHeight: root.controlHeight
                        topPadding: 3
                        bottomPadding: 3
                        Layout.preferredWidth: root.narrow ? 35 : root.wide ? 68 : root.width > 830 ? 56 : 43
                        autoScroll: activeFocus
                        leftPadding: 4
                        rightPadding: 4
                        enabled: root.hasClip
                        selectByMouse: true
                        onAccepted: root.apply("clip.properties")
                        color: root.validGain ? root.tokens.text : root.tokens.danger
                        Accessible.name: "Multiplicateur de gain du clip, de zéro à quatre"
                        ToolTip.visible: hovered
                        ToolTip.text: "Gain du clip de 0 à 4. La valeur 1 correspond à 0 dB."
                    }
                    Label {
                        visible: root.wide
                        Layout.preferredWidth: 68
                        color: root.validGain ? root.tokens.muted : root.tokens.danger
                        font.pixelSize: 12
                        text: !root.validGain ? "0 à 4" : root.localGain === 0 ? "−∞ dB" : (20 * Math.log10(root.localGain)).toFixed(1) + " dB"
                        Accessible.name: "Gain du clip " + text
                    }
                    Ui.CheckBox {
                        id: reverseClip
                        objectName: "reverseClip"
                        text: root.tight ? "Inv." : "Inverser"
                        font.pixelSize: root.narrow ? 12 : 13
                        spacing: 4
                        enabled: root.hasClip
                        Accessible.name: "Lecture inversée du clip"
                        ToolTip.visible: hovered
                        ToolTip.text: Accessible.name
                    }
                    Ui.IconButton {
                        objectName: "applyClipProperties"
                        property string pressKey: ""
                        iconName: "check"
                        implicitWidth: 26
                        implicitHeight: root.controlHeight
                        enabled: root.hasClip && root.validGain
                        onPressed: pressKey = root.contextKey
                        onClicked: if (pressKey === root.contextKey)
                            root.apply("clip.properties")
                        Accessible.name: "Appliquer le gain et le sens de lecture du clip"
                        ToolTip.visible: hovered || visualFocus
                        ToolTip.text: Accessible.name
                    }
                    Ui.Button {
                        objectName: "audioNormalize"
                        Layout.leftMargin: root.narrow ? 0 : 4
                        text: root.wide ? "Normaliser à −1 dB" : root.tiny ? "−1 dB" : "Normaliser"
                        implicitWidth: root.wide ? 140 : root.tiny ? 50 : root.narrow ? 70 : 82
                        font.pixelSize: root.narrow ? 12 : 13
                        horizontalPadding: root.narrow ? 1 : 4
                        implicitHeight: root.controlHeight
                        verticalPadding: 3
                        enabled: root.arrangementClip
                        property string pressKey: ""
                        onPressed: pressKey = root.contextKey
                        onClicked: if (pressKey === root.contextKey)
                            root.command("clip.normalize", String(root.detail.id), 0, 0)
                        Accessible.name: "Normaliser la crête du clip à moins un décibel pleine échelle avant fondus et effets"
                        ToolTip.visible: hovered
                        ToolTip.text: "Normaliser la crête à −1 dBFS avant fondus et effets. Gain maximal ×4."
                    }
                    Item {
                        Layout.fillWidth: true
                    }
                    Label {
                        visible: root.width > 1200
                        text: "Fondus en bas de l’onde"
                        color: root.tokens.muted
                        font.pixelSize: 11
                    }
                }
            }
        }
    }
}
