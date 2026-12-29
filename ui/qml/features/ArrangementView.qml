pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Window
import "../components" as Ui

FocusScope {
    id: root
    objectName: "arrangementView"
    property var project: ({})
    property var tokens
    property bool compact: false
    property string selectedClip: ""
    // Rust owns the primary selection. Only the extra arrangement identities
    // live in the view. Keep lookups constant-time when painting dense lanes.
    property var secondaryIds: []
    readonly property var selectedIds: findClip(selectedClip) ? [selectedClip].concat(secondaryIds) : []
    readonly property var selectedMembers: {
        let members = Object.create(null);
        for (let id of selectedIds)
            members[id] = true;
        return members;
    }
    required property var waveStyle
    required property var waveSession
    required property var mixGestures
    signal quickEffectsRequested(var anchor, string trackId)
    readonly property alias waves: waveWindows
    readonly property real waveDensity: Screen.devicePixelRatio || 1
    Ui.WaveWindow {
        id: waveWindows
        name: "arrangement"
        shown: root.visible && root.musicWidth > 0
        session: root.waveSession
        project: root.project
        onCollecting: targets => root.waveRequests(targets)
        readonly property real scroll: timeline.contentX
        readonly property real zoom: root.pixelsPerBeat
        readonly property real extent: root.musicWidth
        readonly property real density: root.waveDensity
        readonly property int first: root.firstLane
        readonly property int count: root.visibleLaneCount
        onScrollChanged: schedule()
        onZoomChanged: schedule()
        onExtentChanged: schedule()
        onDensityChanged: schedule()
        onFirstChanged: schedule()
        onCountChanged: schedule()
    }
    function waveRequests(targets) {
        const begin = timeline.contentX / pixelsPerBeat;
        const end = begin + musicWidth / pixelsPerBeat;
        for (let lane = firstLane; lane <= lastLane; ++lane) {
            for (const clip of visibleClips(lane, begin, end)) {
                if (!clip.clipFrames || clip.sourceKind !== "Audio")
                    continue;
                // The six-pixel pointer target of very short clips is not audio.
                const rate = clip.waveRate * 60 / (project.tempo || 120) * 1000000 / clip.stretchPpm;
                const from = (begin - clip.start) * rate;
                const to = end >= clip.start + clip.length ? clip.clipFrames : (end - clip.start) * rate;
                const request = waveWindows.request(clip, from, to, rate / (pixelsPerBeat * waveDensity), lane);
                if (request)
                    targets.push(request);
            }
        }
    }
    property string selectedTrack: ""
    readonly property string keyboardClip: root.Window.window && (root.Window.window.activeFocusItem === root || selectedClipActions.activeFocus) && findClip(selectedClip) !== null ? selectedClip : ""
    readonly property bool navigationFocus: visible && Boolean(root.Window.window) && !overview.dragging
                                            && (root.Window.window.activeFocusItem === root || horizontalScroll.activeFocus)
    property bool notesSelected: false
    property bool editorVisibleAtGestureStart: false
    property real position: 0
    property real pixelsPerBeat: 92
    property bool bladeMode: false
    property bool stretchMode: false
    property real snapBeats: 0
    property bool followPlayback: false
    property real loopStartBeat: 0
    property real loopLengthBeats: 0
    signal bladeExitRequested
    signal zoomChanged(real value)
    property var requestAudioImport: null
    property bool clipboardAvailable: false
    signal importAtRequested(string track, string generation, real start)
    signal sharedChannelRequested(var scope)
    signal command(string command, string target, real value, real second)
    signal trackCommand(string id, var payload)
    signal groupAction(string operation, var ids, real delta)
    signal clipAction(string id, var payload)
    readonly property bool clipMenuOpen: clipMenu.visible || trackMenu.visible || gridMenu.visible
    signal trackManagerRequested
    signal addTrackRequested

    readonly property var tracks: project.tracks || []
    readonly property int headerWidth: tokens.trackHeaderWidth
    readonly property int rulerHeight: tokens.rulerHeight
    property int laneHeightOverride: 0
    readonly property int rowHeight: Math.max(48, Math.min(144, laneHeightOverride || (compact ? tokens.compactLaneHeight : tokens.laneHeight)))
    readonly property real signatureBeat: 4 / Math.max(1, Number(String(project.signature || "4/4").split("/")[1]) || 4)
    readonly property real beatsPerBar: Math.max(1, Number(String(project.signature || "4/4").split("/")[0]) || 4) * signatureBeat
    readonly property real minZoom: 0.005
    readonly property real maxZoom: 1600
    // At song scale, skip whole bars by powers of two. At editing scale
    // the grid can be finer than the labels but stays bounded by the viewport.
    readonly property real beatWidth: pixelsPerBeat * signatureBeat
    readonly property real rulerStep: {
        if (beatWidth >= 20 && pixelsPerBeat * beatsPerBar >= 52)
            return signatureBeat / Math.pow(2, Math.max(0, Math.floor(Math.log2(beatWidth / 128))));
        return beatsPerBar * Math.pow(2, Math.max(0, Math.ceil(Math.log2(52 / (beatsPerBar * pixelsPerBeat)))));
    }
    // A free grid is a visual aid only. At high zoom, show subdivisions
    // without changing the snap interval or the project clock.
    readonly property real gridStep: {
        if (snapBeats > 0 && snapBeats * pixelsPerBeat >= 10)
            return snapBeats;
        return beatWidth >= 14 ? signatureBeat / Math.pow(2, Math.floor(Math.log2(beatWidth / 14))) : rulerStep;
    }
    readonly property real barWidth: Math.max(beatsPerBar, rulerStep) * pixelsPerBeat
    readonly property int firstBar: Math.max(0, Math.floor(timeline.contentX / barWidth))
    readonly property int firstGridLine: Math.max(0, Math.floor(timeline.contentX / (pixelsPerBeat * gridStep)))
    readonly property int gridLineCount: musicWidth > 0 ? Math.ceil(musicWidth / (pixelsPerBeat * gridStep)) + 2 : 0
    readonly property var clipLocations: indexClips(tracks)
    readonly property var laneIntervals: tracks.map(t => indexIntervals(t.clips || [], false))
    readonly property var takeIntervals: tracks.map(t => indexIntervals(t.regions || [], true))
    readonly property var launchNames: {
        let names = Object.create(null);
        for (let track of tracks)
            for (let slot of track.launcherSlots || [])
                if (slot.clip)
                    names[String(slot.clip.id)] = clipName(slot.clip, track.name);
        return names;
    }
    readonly property bool frozenSelection: selectedIds.some(id => {
        let item = findClip(id);
        return !!item && !!tracks[item.trackIndex].frozen;
    })
    readonly property var clipEdges: snapBeats > 0 ? indexEdges(tracks) : []
    readonly property var markers: (project.markers || []).slice().sort((a, b) => a.position - b.position)
    readonly property real lastMarkerBeat: markers.length ? markers[markers.length - 1].position : 0
    readonly property int firstMarker: lowerBound(markers, timeline.contentX / pixelsPerBeat)
    readonly property int visibleMarkerCount: Math.max(0, lowerBound(markers, (timeline.contentX + musicWidth) / pixelsPerBeat) - firstMarker)
    // The full marker list stays available for snapping. Group only the
    // labels, skipping dense runs in logarithmic time per visible flag.
    readonly property var markerFlags: groupMarkers(markers, firstMarker, visibleMarkerCount, pixelsPerBeat)
    function groupMarkers(items, begin, count, zoom) {
        const flags = [];
        const limit = Math.min(items.length, begin + count);
        for (let i = begin; i < limit; ) {
            const first = items[i];
            const next = Math.min(limit, Math.max(i + 1, lowerBound(items, first.position + 52 / zoom)));
            flags.push({marker: first, count: next - i, end: items[next - 1].position});
            i = next;
        }
        return flags;
    }
    readonly property real musicWidth: Math.max(0, timeline.width - headerWidth - verticalScroll.width)
    readonly property real musicBottom: Math.max(rulerHeight, height - horizontalScroll.height)
    readonly property real musicHeight: Math.max(0, musicBottom - rulerHeight)
    // Two lanes of vertical overscan; every preview surface is viewport-wide.
    readonly property int firstLane: Math.max(0, Math.floor(timeline.contentY / rowHeight) - 2)
    readonly property int lastLane: Math.min(tracks.length - 1, Math.ceil((timeline.contentY + musicHeight) / rowHeight) - 1 + 2)
    readonly property int visibleLaneCount: musicHeight > 0 ? Math.max(0, lastLane - firstLane + 1) : 0
    readonly property int firstBeat: Math.max(0, Math.floor(timeline.contentX / (pixelsPerBeat * rulerStep)))
    readonly property int graduationCount: musicWidth > 0 ? Math.ceil((timeline.contentX + musicWidth) / (pixelsPerBeat * rulerStep)) - firstBeat + 1 : 0
    readonly property int previewSurfaceCount: visibleLaneCount
    readonly property real maxPreviewWidth: visibleLaneCount > 0 ? musicWidth : 0
    readonly property real maxPreviewHeight: visibleLaneCount > 0 ? Math.min(rowHeight, musicHeight) : 0
    property int previewPaints: 0
    property int overviewPaints: 0

    property string focusedClip: ""
    property var gesture: null
    readonly property bool gestureActive: gesture !== null
    property var previewEdit: null
    readonly property real gesturePreview: gesture && previewEdit && previewEdit.valid ? previewEdit.start - gesture.start : 0
    property bool scrollingGesture: false
    property real dragAhead: 0
    property int pointerModifiers: Qt.NoModifier
    readonly property real handleWidth: 10
    readonly property real handleMinSpan: 36
    readonly property var hoverClip: !gestureActive && clipGesture.containsMouse ? hitClip(clipGesture.mouseX + headerWidth, clipGesture.mouseY + rulerHeight) : null
    readonly property var hoverTake: !gestureActive && clipGesture.containsMouse ? takeAt(clipGesture.mouseX, clipGesture.mouseY) : null
    readonly property string hoverMode: hoverClip ? operationAt(hoverClip, clipGesture.mouseX + headerWidth, clipGesture.mouseY + rulerHeight) : ""
    readonly property var bladeHint: !clipMenuOpen && hoverClip && hoverMode === "split" ? splitPoint(hoverClip.clip, clipGesture.mouseX, pointerModifiers) : null
    readonly property var rulerHint: !clipMenuOpen && rulerSeek.containsMouse ? resolveSnap((timeline.contentX + rulerSeek.mouseX) / pixelsPerBeat, pointerModifiers, pixelsPerBeat) : null
    readonly property real markerBeat: {
        if (gridMenu.visible && gridMenu.current)
            return gridMenu.captured.start;
        if (clipMenu.visible && clipMenu.cuts?.here?.valid)
            return clipMenu.cuts.here.cursor;
        return previewEdit ? previewEdit.cursor : bladeHint ? bladeHint.cursor : rulerHint ? rulerHint.beat : -1;
    }
    readonly property var snapGuide: previewEdit ? (previewEdit.valid ? previewEdit.guide : null) : bladeHint ? bladeHint.guide : rulerHint ? rulerHint.guide : null
    readonly property string toolHint: {
        if (markerBeat >= 0)
            return displayTime(markerBeat, true) + "  ·  " + clockText(markerBeat);
        if (hoverTake)
            return takeLabel(hoverTake) + " · " + clockText(hoverTake.start) + " → " + clockText(hoverTake.end);
        if (hoverMode === "frozen")
            return "Piste gelée · Réactiver dans l’inspecteur";
        if (selectedIds.length > 1 && !bladeMode && (!hoverMode || hoverMode === "move"))
            return selectedIds.length + " clips · Ctrl+clic ±";
        switch (hoverMode) {
        case "fadeIn":
            return "Fondu d’entrée";
        case "fadeOut":
            return "Fondu de sortie";
        case "resizeLeft":
            return "Ajuster le début";
        case "resizeRight":
            return "Ajuster la fin";
        case "stretch":
            return "Étirer · hauteur conservée";
        case "move":
            return "Déplacer · Ctrl pour copier";
        default:
            if (bladeMode)
                return "Ciseaux · Échap pour quitter";
            const selected = findClip(selectedClip);
            if (selected && selected.clip.kind === "Audio" && selected.clip.canCut && !tracks[selected.trackIndex]?.frozen)
                return "Règle puis S pour couper";
            return tracks.length + (tracks.length === 1 ? " piste" : " pistes");
        }
    }
    property var controlEdit: null
    property string knownSession: ""
    property string knownRevision: ""
    property bool initialized: false
    property bool selectingFromPointer: false
    // View navigation has its own stable anchor. A delayed resize must not
    // scroll back to an older selection after an explicit revealClip request.
    property string revealAnchor: ""
    property string pointerLaneAnchor: ""
    property int revealSerial: 0
    property int navigationSerial: 0
    property bool automaticReveal: true
    readonly property bool canFrame: musicWidth > 0 && musicHeight > 0 && !gestureActive && !overview.dragging && !navigation.panning && !overviewNavigation.panning && !verticalScroll.pressed
    // Recompute the extent when the selection changes, never during a pan.
    readonly property var selectionBounds: selectedRange()
    readonly property string selectionDirection: {
        const span = selectionBounds;
        if (!span)
            return "";
        if (span.end * pixelsPerBeat <= timeline.contentX)
            return "left";
        if (span.start * pixelsPerBeat >= timeline.contentX + musicWidth)
            return "right";
        if ((span.last + 1) * rowHeight <= timeline.contentY)
            return "up";
        if (span.first * rowHeight >= timeline.contentY + musicHeight)
            return "down";
        return "";
    }

    activeFocusOnTab: true
    Accessible.role: Accessible.Pane
    Accessible.name: "Arrangement"
    Accessible.description: (selectedIds.length > 1 ? selectedIds.length + " clips sélectionnés. " : "") + (stretchMode ? "Le bord droit étire l’audio simple. " : "") + "Glisser depuis un espace vide sélectionne un rectangle. Ctrl+clic ajoute ou retire un clip. Glisser pour déplacer la sélection, Ctrl+glisser pour la copier. Tirer les bords pour régler la durée et les coins supérieurs pour les fondus. Double-clic pour cadrer un clip. Maj suspend la grille et le magnétisme. Cliquer sur la règle place la lecture. Échap annule le geste ou quitte la sélection multiple. F1 ouvre l’aide. La liste Clips donne une alternative accessible aux aperçus."

    function snap(beat, modifiers) {
        return snapBeats > 0 && !(modifiers & Qt.ShiftModifier) ? Math.round(beat / snapBeats) * snapBeats : beat;
    }
    // Sorted once per projection. Pointer updates only inspect the neighbours
    // of each moving edge, including in the detail editor's own zoom scale.
    function indexEdges(source) {
        let edges = [];
        for (let track of source) {
            for (let clip of track.clips || []) {
                let id = String(clip.id);
                edges.push({
                    id: id,
                    position: clip.start
                }, {
                    id: id,
                    position: clip.start + clip.length
                });
            }
        }
        return edges.sort((a, b) => a.position - b.position);
    }
    function lowerBound(items, beat) {
        let low = 0, high = items.length;
        while (low < high) {
            let mid = Math.floor((low + high) / 2);
            if (items[mid].position < beat)
                low = mid + 1;
            else
                high = mid;
        }
        return low;
    }
    function nearest(items, beat) {
        let index = lowerBound(items, beat);
        let before = items[index - 1], after = items[index];
        return !after || (before && beat - before.position < after.position - beat) ? before : after;
    }
    function resolveSnap(beat, modifiers, scale, edges, length) {
        let result = {
            beat: snap(beat, modifiers),
            guide: null
        };
        if (!(snapBeats > 0) || (modifiers & Qt.ShiftModifier) || !(scale > 0))
            return result;
        // Keep musical rounding as the fallback. At song scale seven pixels
        // can span seconds, so cap the attraction to one quarter note.
        let distance = Math.min(7 / scale, 1, Math.abs(result.beat - beat));
        function consider(point, offset, label) {
            let d = Math.abs(point - (beat + offset));
            if (d <= distance + 1e-10) {
                distance = d;
                result.beat = point - offset;
                result.guide = {
                    position: point,
                    label: label
                };
            }
        }
        for (let offset of (length ? [length, 0] : [0])) {
            let edge = nearest(edges || clipEdges, beat + offset);
            let marker = nearest(markers, beat + offset);
            if (edge)
                consider(edge.position, offset, "Bord de clip");
            consider(position, offset, "Curseur");
            if (marker)
                consider(marker.position, offset, "Repère · " + marker.name);
        }
        return result;
    }
    function beatAt(x, modifiers) {
        return Math.max(0, Math.min(32000, resolveSnap((timeline.contentX + x) / pixelsPerBeat, modifiers, pixelsPerBeat).beat));
    }
    function paintSourceGrid(ctx, clip, originX, scale, left, right, top, height) {
        const hasCue = Number.isFinite(clip.cueBeat);
        if ((!hasCue && !(clip.sourceBpm > 0)) || !(scale > 0) || right <= left)
            return;
        // A manually entered BPM can precede the first explicit cue.
        let cue = originX + (hasCue ? clip.cueBeat * scale : 0);
        if (clip.sourceBpm > 0) {
            let step = scale * (project.tempo || 120) / clip.sourceBpm * (clip.stretchPpm || 1000000) / 1000000 * signatureBeat;
            let stride = Math.pow(2, Math.max(0, Math.ceil(Math.log2(10 / step))));
            let spacing = step * stride;
            let first = Math.ceil((left - cue) / spacing);
            ctx.save();
            let opacity = ctx.globalAlpha;
            ctx.fillStyle = tokens.text;
            for (let i = 0; i <= Math.ceil((right - left) / 10); ++i) {
                let x = cue + (first + i) * spacing;
                if (x >= right)
                    break;
                ctx.globalAlpha = opacity * ((first + i) * stride % (beatsPerBar / signatureBeat) === 0 ? 0.6 : 0.3);
                ctx.fillRect(Math.round(x), top, 1, height);
            }
            ctx.restore();
        }
        if (hasCue && cue >= left && cue < right) {
            ctx.fillStyle = tokens.success;
            ctx.fillRect(Math.round(cue), top, 2, height);
            ctx.fillRect(Math.round(cue), top, 7, 3);
        }
    }
    function clockText(beat) {
        let ms = Math.round(Math.max(0, beat) * 60000 / (Number(project.tempo) || 120));
        return String(Math.floor(ms / 60000)).padStart(2, "0") + ":" + String(Math.floor(ms / 1000) % 60).padStart(2, "0") + "." + String(ms % 1000).padStart(3, "0");
    }
    // A user peeking elsewhere should not fight the playhead after every
    // wheel tick. Resume following automatically after the last gesture.
    Timer {
        id: followDelay
        interval: 1500
        onTriggered: root.followCursor()
    }
    function followCursor() {
        if (!initialized || !visible || !followPlayback || gestureActive || !musicWidth || followDelay.running || timeline.moving || overview.dragging || overviewNavigation.panning || navigation.panning || rulerSeek.pressed)
            return;
        let cursor = position * pixelsPerBeat;
        if (cursor < timeline.contentX || cursor > timeline.contentX + musicWidth * 0.94) {
            navigationStarted(true);
            clampScroll(cursor - musicWidth * 0.12, timeline.contentY);
        }
    }

    function clampScroll(x, y) {
        timeline.contentX = Math.max(0, Math.min(x, Math.max(0, timeline.contentWidth - timeline.width)));
        timeline.contentY = Math.max(0, Math.min(y, Math.max(0, timeline.contentHeight - timeline.height)));
    }
    function navigationStarted(following) {
        if (followPlayback && !following)
            followDelay.restart();
        ++navigationSerial;
        automaticReveal = false;
        pointerLaneAnchor = "";
        revealAnchor = "";
        ++revealSerial;
    }
    // Bounded per-session history. Keep musical and lane coordinates so a
    // window resize or a change of density never restores stale pixel bounds.
    QtObject {
        id: framing
        property var previous: []
        property var following: []
        property string motion: ""
        readonly property Timer burst: Timer { interval: 380 }

        function capture() {
            return {session: root.knownSession, zoom: root.pixelsPerBeat, height: root.laneHeightOverride,
                    beat: timeline.contentX / root.pixelsPerBeat, lane: timeline.contentY / root.rowHeight};
        }
        function matches(view) {
            return view.zoom === root.pixelsPerBeat && view.height === root.laneHeightOverride
                && Math.abs(view.beat * view.zoom - timeline.contentX) < 0.5
                && Math.abs(view.lane * root.rowHeight - timeline.contentY) < 0.5;
        }
        function remember(start, kind = "") {
            if (!start || start.session !== root.knownSession || matches(start))
                return;
            // Continuous wheel, pan and repeated arrows form a single step.
            if (kind && motion === kind && burst.running && previous.length) {
                if (matches(previous[previous.length - 1])) {
                    previous = previous.slice(0, -1);
                    burst.stop();
                    return;
                }
            } else {
                previous = previous.slice(-23).concat([start]);
            }
            if (following.length)
                following = [];
            motion = kind;
            if (kind)
                burst.restart();
            else
                burst.stop();
        }
        function restore(forward) {
            const stack = forward ? following : previous;
            if (!stack.length || !root.canFrame)
                return;
            const target = stack[stack.length - 1];
            const current = capture();
            burst.stop();
            if (forward) {
                following = stack.slice(0, -1);
                previous = previous.concat([current]);
            } else {
                previous = stack.slice(0, -1);
                following = following.concat([current]);
            }
            timeline.cancelFlick();
            root.navigationStarted();
            root.laneHeightOverride = target.height;
            root.zoomChanged(target.zoom);
            root.clampScroll(target.beat * root.pixelsPerBeat, target.lane * root.rowHeight);
        }
        function clear() {
            burst.stop();
            previous = [];
            following = [];
        }
    }
    function panBy(dx, dy) {
        const before = framing.capture();
        navigationStarted();
        clampScroll(timeline.contentX + dx, timeline.contentY + dy);
        framing.remember(before, "pan");
    }
    // The UI owns its viewport. These methods never dispatch a musical edit.
    // x is in root coordinates, matching the public contract and native tests.
    function zoomAt(factor, x) {
        if (!Number.isFinite(x))
            return false;
        let offset = Math.max(0, Math.min(musicWidth, x - headerWidth));
        return zoomAtBeat(factor, (timeline.contentX + offset) / pixelsPerBeat, offset);
    }
    function zoomAtBeat(factor, beat, offset) {
        if (gestureActive || overview.dragging || !Number.isFinite(factor) || factor <= 0 || !Number.isFinite(beat) || !Number.isFinite(offset) || musicWidth <= 0)
            return false;
        const before = framing.capture();
        let next = Math.max(minZoom, Math.min(maxZoom, pixelsPerBeat * factor));
        navigationStarted();
        let serial = revealSerial;
        let session = String(project.session);
        zoomChanged(next);
        clampScroll(beat * pixelsPerBeat - offset, timeline.contentY);
        framing.remember(before, "zoom");
        // A layout/zoom binding can settle after this synchronous command.
        // A later gesture or selection invalidates this adjustment as well.
        Qt.callLater(function () {
            if (serial === root.revealSerial && session === String(root.project.session))
                root.clampScroll(beat * root.pixelsPerBeat - offset, timeline.contentY);
        });
        return true;
    }
    function zoomBy(factor) {
        return zoomAt(factor, headerWidth + musicWidth / 2);
    }
    function fitRange(start, end, laneIndex, initial = false, fittedHeight = 0) {
        if (gestureActive || overview.dragging || musicWidth <= 0)
            return false;
        const before = framing.capture();
        timeline.cancelFlick();
        navigationStarted();
        if (fittedHeight)
            laneHeightOverride = fittedHeight;
        let length = Math.max(0.25, end - start);
        let margin = Math.min(32, musicWidth * 0.08);
        // Whole logical pixels per beat keep beat-length pointer moves exact
        // after fitting a short clip. At song scale retain fractional zoom so
        // the overview still fills the viewport. Free moves stay unsnapped.
        const scale = Math.max(minZoom, Math.min(maxZoom, (musicWidth - 2 * margin) / length));
        zoomChanged(scale >= 64 ? Math.floor(scale) : scale);
        let x = start * pixelsPerBeat - margin;
        let y = laneIndex < 0 ? 0 : laneIndex * rowHeight - Math.max(0, (musicHeight - rowHeight) / 2);
        clampScroll(x, y);
        if (!initial)
            framing.remember(before);
        return true;
    }
    function fitContent(initial = false) {
        return fitRange(0, Math.max(4, Number(project.end) || 4, lastMarkerBeat), -1, initial);
    }
    function revealMarker(beat) {
        const before = framing.capture();
        navigationStarted();
        clampScroll(beat * pixelsPerBeat - musicWidth / 2, timeline.contentY);
        framing.remember(before);
    }
    function fitTransition(start, end, margin) {
        if (!Number.isFinite(start) || !Number.isFinite(end) || !Number.isFinite(margin) || start < 0 || end < start - 0.0000005 || margin < 0 || gestureActive || musicWidth <= 0)
            return false;
        // A butt edit has no overlap. Keep the join centred even at maximum
        // zoom, and shift the window right if the lead-in runs before zero.
        let padding = Math.min(32, musicWidth * 0.08);
        let span = Math.max(0.25, (musicWidth - 2 * padding) / maxZoom, end - start + 2 * margin);
        let left = Math.max(0, (start + end - span) / 2);
        let primary = findClip(selectedClip);
        let lane = primary ? primary.trackIndex : -1;
        let other = secondaryIds.length === 1 ? findClip(secondaryIds[0]) : null;
        if (primary && other && (Math.abs(lane - other.trackIndex) + 1) * rowHeight <= musicHeight)
            lane = (lane + other.trackIndex) / 2;
        return fitRange(left, left + span, lane);
    }
    function selectedRange() {
        let found = findClip(selectedClip);
        if (!found)
            return null;
        let start = found.clip.start, end = start + found.clip.length;
        let first = found.trackIndex, last = first;
        const lanes = Object.create(null);
        lanes[first] = true;
        for (let id of secondaryIds) {
            let member = findClip(id);
            if (!member)
                continue;
            start = Math.min(start, member.clip.start);
            end = Math.max(end, member.clip.start + member.clip.length);
            first = Math.min(first, member.trackIndex);
            last = Math.max(last, member.trackIndex);
            lanes[member.trackIndex] = true;
        }
        return {start, end, first, last, primary: found.trackIndex, lanes};
    }
    function fitSelection() {
        const span = selectionBounds;
        if (!span)
            return false;
        const count = span.last - span.first + 1;
        const center = (span.first + span.last) / 2;
        // Only shrink the lanes when the whole selection can fit legibly.
        // Otherwise keep the primary clip visible at the user's density.
        const available = Math.floor(musicHeight / count);
        const shrink = count > 1 && available >= 48 && available < rowHeight;
        return fitRange(span.start, span.end, shrink || available >= rowHeight ? center : span.primary, false, shrink ? available : 0);
    }
    function resetNavigation() {
        const before = framing.capture();
        navigationStarted();
        laneHeightOverride = 0;
        zoomChanged(18);
        clampScroll(0, 0);
        framing.remember(before);
    }
    function zoomLanes(steps, y) {
        if (gestureActive || !Number.isFinite(steps) || !Number.isFinite(y))
            return;
        let offset = Math.max(0, Math.min(musicHeight, y - rulerHeight));
        let lane = (timeline.contentY + offset) / rowHeight;
        const before = framing.capture();
        navigationStarted();
        laneHeightOverride = Math.max(48, Math.min(144, Math.round(rowHeight * Math.pow(1.2, steps))));
        clampScroll(timeline.contentX, lane * rowHeight - offset);
        framing.remember(before, "height");
    }
    function navigate(id) {
        if (gestureActive || overview.dragging)
            return false;
        if (id === "view.zoomIn")
            return zoomBy(1.25);
        if (id === "view.zoomOut")
            return zoomBy(0.8);
        if (id === "view.fitContent")
            return fitContent();
        if (id === "view.fitSelection")
            return fitSelection();
        if (id === "view.scrollLeft")
            panBy(-Math.max(48, musicWidth * 0.15), 0);
        else if (id === "view.scrollRight")
            panBy(Math.max(48, musicWidth * 0.15), 0);
        else if (id === "view.scrollUp")
            panBy(0, -rowHeight);
        else if (id === "view.scrollDown")
            panBy(0, rowHeight);
        else
            return false;
        return true;
    }

    function audioDropTarget(x, y) {
        if (x < headerWidth || x >= headerWidth + musicWidth || y < rulerHeight || y >= musicBottom)
            return {
                valid: false,
                label: "Déposez dans la timeline, à droite des noms de pistes."
            };
        let start = beatAt(x - headerWidth, Qt.NoModifier);
        let trackIndex = Math.floor((y - rulerHeight + timeline.contentY) / rowHeight);
        if (trackIndex >= tracks.length)
            return {
                valid: true,
                track: null,
                start: start,
                label: "Nouvelles pistes audio · " + clockText(start)
            };
        let track = tracks[trackIndex];
        if (track && track.frozen)
            return {
                valid: false,
                label: "Piste gelée. Réactivez-la ou déposez les fichiers sur une autre piste."
            };
        if (!track || track.kind !== "Audio")
            return {
                valid: false,
                label: "Cette piste n’accepte pas de clip audio. Choisissez une piste audio ou une zone vide."
            };
        return {
            valid: true,
            track: String(track.id),
            start: start,
            label: track.name + " · " + clockText(start) + " · fichiers à la suite"
        };
    }

    // Presentation-only identity lookup, rebuilt with the canonical projection.
    // Moving the cursor, scrolling and dragging never rebuild this index.
    function indexClips(source) {
        let indexed = Object.create(null);
        for (let trackIndex = 0; trackIndex < source.length; ++trackIndex) {
            for (let clip of source[trackIndex].clips || [])
                indexed[String(clip.id)] = {
                    clip: clip,
                    trackIndex: trackIndex
                };
        }
        return indexed;
    }
    // A balanced interval tree stored in start order. The midpoint owns the
    // maximum end for its subtree. A clip starting an hour before the viewport
    // can still cover it even when many shorter clips intervene.
    function indexIntervals(items, regions) {
        let nodes = items.map((item, rank) => ({
                    item: item,
                    rank: rank,
                    start: item.start,
                    end: regions ? item.end : item.start + item.length,
                    maxEnd: 0
                })).sort((a, b) => a.start - b.start || a.rank - b.rank);
        function build(lo, hi) {
            if (lo >= hi)
                return -Infinity;
            let mid = (lo + hi) >> 1;
            let last = Math.max(nodes[mid].end, build(lo, mid), build(mid + 1, hi));
            nodes[mid].maxEnd = last;
            return last;
        }
        let extent = build(0, nodes.length);
        return {
            nodes: nodes,
            extent: extent,
            items: items
        };
    }
    function intersecting(index, left, right, minSpan) {
        if (!index || !index.nodes.length)
            return [];
        let nodes = index.nodes;
        if (left <= nodes[0].start && right >= index.extent)
            return index.items;
        let found = [];
        function visit(lo, hi) {
            if (lo >= hi || nodes[lo].start > right)
                return;
            let mid = (lo + hi) >> 1;
            let n = nodes[mid];
            if (n.maxEnd < left && nodes[hi - 1].start + minSpan < left)
                return;
            if (n.start <= right && (n.end >= left || n.start + minSpan >= left))
                found.push(n);
            visit(lo, mid);
            if (n.start <= right)
                visit(mid + 1, hi);
        }
        visit(0, nodes.length);
        // Keep paint order identical to the project, including overlapped clips.
        return found.sort((a, b) => a.rank - b.rank).map(n => n.item);
    }
    function visibleClips(trackIndex, left, right) {
        return intersecting(laneIntervals[trackIndex], left, right, 6 / pixelsPerBeat);
    }
    function takeBand(track) {
        return track && track.regions && track.regions.length ? (rowHeight >= 64 ? 16 : 6) : 0;
    }
    function takeLabel(take) {
        let source = launchNames[String(take.clip)] || "Clip " + take.clip;
        return (take.enabled ? "" : "Off · ") + (take.clip ? "Prise · " + source : "Stop");
    }
    function clipHeight(track) {
        return rowHeight - 14 - Math.max(0, takeBand(track) - 5);
    }
    function findClip(id) {
        return clipLocations[String(id)] || null;
    }
    function clearGroup() {
        cancelGesture();
        if (secondaryIds.length)
            secondaryIds = [];
    }
    function setSelection(ids) {
        cancelGesture();
        let seen = Object.create(null);
        let extra = [];
        if (findClip(selectedClip)) {
            seen[selectedClip] = true;
            for (let value of ids) {
                let id = String(value);
                if (!seen[id] && findClip(id)) {
                    seen[id] = true;
                    extra.push(id);
                }
            }
        }
        secondaryIds = extra;
    }
    function selectAllClips() {
        let ids = Object.keys(clipLocations);
        if (ids.length && !findClip(selectedClip))
            root.command("select", ids[0], 0, 0);
        setSelection(ids);
        forceActiveFocus();
    }
    function selectFromClick(id, previous) {
        let ids = [id];
        if (previous)
            ids = previous.includes(id) ? previous.filter(member => member !== id) : [id].concat(previous);
        let primary = ids[0] || "";
        selectingFromPointer = true;
        if (primary !== selectedClip)
            root.command("select", primary, 0, 0);
        setSelection(ids);
        pointerLaneAnchor = primary === id ? id : "";
        selectingFromPointer = false;
    }
    function captureGroup() {
        // Compute legal movement and destination lanes once per press.
        let earliest = Infinity, latest = 0;
        let lanes = Object.create(null);
        for (let id of selectedIds) {
            let member = findClip(id);
            earliest = Math.min(earliest, member.clip.start);
            latest = Math.max(latest, member.clip.start);
            if (!lanes[member.trackIndex])
                lanes[member.trackIndex] = [];
            lanes[member.trackIndex].push(member.clip);
        }
        return {
            ids: selectedIds,
            frozen: frozenSelection,
            lanes: Object.keys(lanes).reduce((indexed, key) => {
                indexed[key] = indexIntervals(lanes[key], false);
                return indexed;
            }, Object.create(null)),
            minDelta: -earliest,
            maxDelta: 32000 - latest
        };
    }
    function clipName(clip, trackName) {
        if (clip.displayName)
            return clip.displayName;
        if (clip.patternName)
            return clip.patternName;
        if (clip.sourceKind === "CompAudio")
            return "Prise composite · " + clip.id;
        let path = String(clip.asset || "");
        let filename = path.split(/[\\/]/).pop();
        return filename && !/^[0-9a-f]{64}\.wav$/i.test(filename) ? filename : (trackName || "Audio") + " · " + clip.id;
    }
    function isBar(beat) {
        let at = beat / beatsPerBar;
        return Math.abs(at - Math.round(at)) < 0.00001;
    }
    function displayTime(beat, includeTicks = false) {
        // Same one-based display and 960 divisions per beat as the transport.
        let measure = Math.floor(beat / beatsPerBar);
        let within = (beat - measure * beatsPerBar) / signatureBeat;
        return (measure + 1) + "." + (Math.floor(within) + 1) + (includeTicks ? "." + (Math.floor(within % 1 * 960) + 1) : "");
    }
    function previewFor(id) {
        return gesture && (gesture.id === String(id) || (gesture.group && selectedMembers[String(id)])) ? gesturePreview : 0;
    }
    function clipViewportRect(id) {
        let found = findClip(id);
        if (!found || musicWidth <= 0)
            return Qt.rect(0, 0, 0, 0);
        let clip = found.clip;
        let edit = gestureActive && !gesture.group && gesture.id === String(id) && previewEdit && previewEdit.valid && gesture.mode !== "copy" ? previewEdit : null;
        let offset = gestureActive && gesture.group && gesture.mode === "move" ? previewFor(id) : 0;
        let left = headerWidth + (edit ? edit.start : clip.start + offset) * pixelsPerBeat - timeline.contentX;
        let right = left + Math.max(6, (edit ? edit.length : clip.length) * pixelsPerBeat);
        let top = rulerHeight + (edit ? edit.trackIndex : found.trackIndex) * rowHeight - timeline.contentY + 7;
        let bottom = top + clipHeight(tracks[edit ? edit.trackIndex : found.trackIndex]);
        left = Math.max(headerWidth, left);
        right = Math.min(headerWidth + musicWidth, right);
        top = Math.max(rulerHeight, top);
        bottom = Math.min(musicBottom, bottom);
        return right > left && bottom > top ? Qt.rect(left, top, right - left, bottom - top) : Qt.rect(0, 0, 0, 0);
    }
    function revealClip(id) {
        let found = findClip(id);
        if (!initialized || !found || musicWidth <= 0 || musicHeight <= 0)
            return;
        automaticReveal = true;
        revealAnchor = String(id);
        ++revealSerial;
        let left = found.clip.start * pixelsPerBeat;
        let span = Math.max(6, found.clip.length * pixelsPerBeat);
        let nextX = timeline.contentX;
        if (left < nextX || span > musicWidth)
            nextX = left;
        else if (left + span > nextX + musicWidth)
            nextX = left + span - musicWidth;
        timeline.contentX = Math.max(0, Math.min(nextX, Math.max(0, timeline.contentWidth - timeline.width)));
        revealLane(found.trackIndex);
    }
    function revealLane(trackIndex) {
        let top = trackIndex * rowHeight;
        let nextY = timeline.contentY;
        let laneSpace = musicHeight;
        if (top < nextY || rowHeight > laneSpace)
            nextY = top;
        else if (top + rowHeight > nextY + laneSpace)
            nextY = top + rowHeight - laneSpace;
        timeline.contentY = Math.max(0, Math.min(nextY, Math.max(0, timeline.contentHeight - timeline.height)));
    }
    function revealSelectionLater() {
        let anchor = revealAnchor || selectedClip;
        let serial = ++revealSerial;
        let session = String(project.session);
        Qt.callLater(function () {
            if (!root.gestureActive && serial === root.revealSerial && session === String(root.project.session))
                root.revealClip(anchor);
        });
    }
    function cancelGesture() {
        if (!gestureActive)
            return;
        previewEdit = null;
        gesture = null;
        dragAhead = 0;
    }
    function cancelControl() {
        const edit = controlEdit;
        controlEdit = null;
        if (edit && edit.token)
            mixGestures.cancel(edit.token);
    }
    function beginControl(id, parameter, dialTrack) {
        cancelControl();
        const token = dialTrack ? mixGestures.begin(dialTrack, "Pan", dialTrack.pan) : "";
        if (dialTrack && !token)
            return;
        controlEdit = {
            token: token,
            id: String(id),
            parameter: parameter,
            session: String(project.session),
            revision: String(project.revision)
        };
    }
    function finishControl(id, parameter, text) {
        let edit = controlEdit;
        controlEdit = null;
        if (!edit || edit.id !== String(id) || edit.parameter !== parameter || edit.session !== String(project.session) || edit.revision !== String(project.revision)) {
            if (edit && edit.token)
                mixGestures.cancel(edit.token);
            return;
        }
        let value = String(text).trim();
        let number = value === "" ? NaN : Number(value.replace(",", "."));
        let track = tracks.find(t => String(t.id) === edit.id);
        if (!track || !Number.isFinite(number) || Math.abs(number - track[parameter]) < 1e-7) {
            if (edit.token)
                mixGestures.cancel(edit.token);
            return;
        }
        const commit = () => {
            root.command("track." + parameter, edit.id, number, 0);
            return true;
        };
        if (edit.token)
            mixGestures.commit(edit.token, number, commit);
        else
            commit();
    }
    function takeAt(x, y) {
        let row = Math.floor((timeline.contentY + y) / rowHeight);
        let height = takeBand(tracks[row]);
        if (!height || timeline.contentY + y - row * rowHeight < rowHeight - height - 1)
            return null;
        let at = (timeline.contentX + x) / pixelsPerBeat;
        let parts = intersecting(takeIntervals[row], at, at, 0);
        return parts.find(r => at < r.end) || null;
    }
    function hitClip(x, y) {
        if (x < headerWidth || x >= headerWidth + musicWidth || y < rulerHeight || y >= musicBottom)
            return null;
        let trackIndex = Math.floor((y + timeline.contentY - rulerHeight) / rowHeight);
        if (trackIndex < 0 || trackIndex >= tracks.length)
            return null;
        let laneY = y + timeline.contentY - rulerHeight - trackIndex * rowHeight;
        if (laneY < 7 || laneY > 7 + clipHeight(tracks[trackIndex]))
            return null;
        let at = (x - headerWidth + timeline.contentX) / pixelsPerBeat;
        let clips = visibleClips(trackIndex, at, at);
        // Later placements are drawn last and receive the click at overlaps.
        for (let index = clips.length - 1; index >= 0; --index) {
            let clip = clips[index];
            let left = headerWidth + clip.start * pixelsPerBeat - timeline.contentX;
            if (x >= left && x <= left + Math.max(6, clip.length * pixelsPerBeat))
                return {
                    clip: clip,
                    trackIndex: trackIndex
                };
        }
        return null;
    }
    function openClipMenu(id, x, y, atPointer = false) {
        const found = findClip(id);
        if (!found || gestureActive)
            return;
        // Capture both times before the popup takes focus. Neither the selection
        // nor the transport should follow the pointer when this menu opens.
        const clip = found.clip;
        const cuts = clip.kind === "Audio" && !tracks[found.trackIndex].frozen ? {
            here: atPointer ? splitPoint(clip, x - headerWidth, pointerModifiers) : null,
            head: cutAtBeat(clip, position, null)
        } : null;
        if (cuts) {
            if (cuts.here)
                cuts.here.time = displayTime(cuts.here.cursor, true) + " · " + clockText(cuts.here.cursor);
            cuts.head.time = displayTime(cuts.head.cursor, true) + " · " + clockText(cuts.head.cursor);
        }
        clipMenu.openFor(clip, project, x, y, cuts);
    }
    function operationAt(found, x, y) {
        if (tracks[found.trackIndex].frozen)
            return "frozen";
        if (bladeMode)
            return "split";
        let clip = found.clip;
        let width = clip.length * pixelsPerBeat;
        if (clip.kind !== "Audio" || width < handleMinSpan)
            return "move";
        let local = x - headerWidth + timeline.contentX - clip.start * pixelsPerBeat;
        let top = y - rulerHeight + timeline.contentY - found.trackIndex * rowHeight - 7;
        if (local <= handleWidth)
            return top < 14 ? "fadeIn" : "resizeLeft";
        if (local >= width - handleWidth)
            return top < 14 ? "fadeOut" : stretchMode && clip.sourceKind !== "CompAudio" ? "stretch" : "resizeRight";
        return "move";
    }
    function splitPoint(clip, x, modifiers) {
        let target = resolveSnap((timeline.contentX + x) / pixelsPerBeat, modifiers, pixelsPerBeat);
        return cutAtBeat(clip, target.beat, target.guide);
    }
    function cutAtBeat(clip, cursor, guide) {
        let at = cursor - clip.start;
        let reason = "";
        if (clip.kind !== "Audio")
            reason = "Choisissez un clip audio";
        else if (clip.canCut === false)
            reason = "Coupe indisponible sur cette prise inversée";
        else if (at <= 0 || at >= clip.length)
            reason = "Visez l’intérieur du clip";
        else if (at + 0.0000005 < clip.fadeIn || at - 0.0000005 > clip.length - clip.fadeOut)
            reason = "Coupe impossible dans un fondu";
        return {
            cursor: cursor,
            guide: guide,
            value: at,
            valid: !reason,
            label: reason || "Couper"
        };
    }
    function finishRectangle(x, y) {
        let start = gesture;
        cancelGesture();
        if (start.revision !== String(project.revision) || start.session !== String(project.session) || start.primary !== selectedClip)
            return;
        let left = Math.min(start.pointerX, x);
        let right = Math.max(start.pointerX, x);
        let top = Math.min(start.pointerY, y);
        let bottom = Math.max(start.pointerY, y);
        if (right - left < 3 && bottom - top < 3) {
            if (!start.add)
                clearGroup();
            return;
        }
        let ids = start.add ? selectedIds.slice() : [];
        // Intersect visible rectangles once at release, never per pointer move.
        for (let lane = firstLane; lane <= lastLane; ++lane) {
            for (let clip of visibleClips(lane, (left - headerWidth + timeline.contentX) / pixelsPerBeat, (right - headerWidth + timeline.contentX) / pixelsPerBeat)) {
                let box = clipViewportRect(clip.id);
                if (box.width > 0 && box.x < right && box.x + box.width > left && box.y < bottom && box.y + box.height > top)
                    ids.push(String(clip.id));
            }
        }
        let primary = ids.includes(selectedClip) ? selectedClip : ids[0] || "";
        selectingFromPointer = true;
        if (primary !== selectedClip)
            root.command("select", primary, 0, 0);
        setSelection(ids);
        selectingFromPointer = false;
    }
    function beginGesture(x, y, modifiers) {
        cancelGesture();
        let found = hitClip(x, y);
        if (!found) {
            if (bladeMode || !tracks.length)
                return false;
            forceActiveFocus();
            editorVisibleAtGestureStart = notesSelected;
            gesture = {
                mode: "rectangle",
                pointerX: x,
                pointerY: y,
                session: String(project.session),
                revision: String(project.revision),
                primary: selectedClip,
                add: Boolean(modifiers & Qt.ControlModifier)
            };
            return true;
        }
        let id = String(found.clip.id);
        let mode = operationAt(found, x, y);
        let toggleFrom = mode !== "split" && (modifiers & Qt.ControlModifier) ? selectedIds : null;
        if (mode === "frozen") {
            navigationStarted();
            forceActiveFocus();
            editorVisibleAtGestureStart = notesSelected;
            selectFromClick(id, toggleFrom);
            return true;
        }
        if (mode === "move" && toggleFrom)
            mode = "copy";
        forceActiveFocus();
        editorVisibleAtGestureStart = notesSelected;
        selectingFromPointer = true;
        // A click on a member collapses the group, a drag moves it. Ctrl+click
        // toggles membership while Ctrl+drag copies the initial selection.
        // Keep the primary intact until the pointer distinguishes these cases.
        let group = (mode === "move" || mode === "copy") && selectedIds.length > 1 && selectedMembers[id] ? captureGroup() : null;
        if (!group && mode !== "copy") {
            clearGroup();
            focusedClip = id;
            root.command("select", id, 0, 0);
            // Selection notifications can be synchronous. Capture only after select.
            found = findClip(id);
            if (!found || selectedClip !== id) {
                selectingFromPointer = false;
                return false;
            }
        }
        timeline.cancelFlick();
        navigationStarted();
        pointerLaneAnchor = id;
        gesture = {
            id: id,
            primary: selectedClip,
            group: group,
            edges: snapBeats > 0 && mode !== "split" ? clipEdges.filter(edge => group ? !selectedMembers[edge.id] : edge.id !== id) : null,
            toggleFrom: toggleFrom,
            start: found.clip.start,
            mode: mode,
            session: String(project.session),
            revision: String(project.revision),
            origin: timeline.contentX,
            pointerX: x,
            pointerY: y,
            free: Boolean(modifiers & Qt.ShiftModifier),
            trackIndex: found.trackIndex
        };
        if (mode === "split")
            updateGesture(x, y, modifiers);
        selectingFromPointer = false;
        return true;
    }
    function updateGesture(x, y, modifiers) {
        if (!gestureActive)
            return;
        let edit = gesture;
        if (y === undefined)
            y = edit.pointerY;
        let found = findClip(edit.id);
        if (!found || edit.primary !== selectedClip || edit.revision !== String(project.revision) || edit.session !== String(project.session)) {
            cancelGesture();
            return;
        }
        let clip = found.clip;
        let mode = edit.mode;
        let moving = mode === "move" || mode === "copy";
        let dx = x - edit.pointerX + timeline.contentX - edit.origin;
        if (mode !== "split" && !previewEdit && Math.abs(dx) < 3 && !(moving && Math.abs(y - edit.pointerY) >= 3))
            return;
        if (edit.free)
            modifiers |= Qt.ShiftModifier;
        let delta = dx / pixelsPerBeat;
        let end = clip.start + clip.length;
        let anchor = moving || mode === "resizeLeft" ? clip.start : mode === "fadeIn" ? clip.start + clip.fadeIn : mode === "fadeOut" ? end - clip.fadeOut : end;
        let target = mode === "split" || (moving && Math.abs(dx) < 3) ? null : resolveSnap(anchor + delta, modifiers, pixelsPerBeat, edit.edges, moving ? clip.length : 0);
        let next = {
            valid: true,
            trackIndex: edit.trackIndex,
            start: clip.start,
            length: clip.length,
            fadeIn: clip.fadeIn,
            fadeOut: clip.fadeOut,
            cursor: clip.start,
            guide: target ? target.guide : null,
            label: "",
            value: 0
        };
        if (mode === "split") {
            Object.assign(next, splitPoint(clip, x - headerWidth, modifiers));
            if (next.valid && (x < headerWidth || x > headerWidth + musicWidth || y < rulerHeight || y >= musicBottom || Math.floor((y - rulerHeight + timeline.contentY) / rowHeight) !== edit.trackIndex)) {
                next.valid = false;
                next.label = "Revenez sur la piste du clip";
            }
        } else if (edit.group) {
            // Snap the grabbed clip, then apply one bounded displacement to
            // every member. A vertical pointer drift never transfers tracks.
            let shift = target ? target.beat - clip.start : 0;
            next.value = Math.max(edit.group.minDelta, Math.min(edit.group.maxDelta, shift));
            next.start = clip.start + next.value;
            next.cursor = next.start;
            next.valid = !edit.group.frozen && y >= rulerHeight && y < musicBottom;
            next.label = edit.group.frozen ? "La sélection comprend une piste gelée" : next.valid ? (mode === "copy" ? "Copier " : "Déplacer ") + edit.group.ids.length + " clips · " + clockText(next.start) : "Revenez dans l’arrangement";
        } else if (moving) {
            // A vertical transfer preserves an off-grid start until X also moves.
            next.start = target ? Math.max(0, Math.min(32000, target.beat)) : clip.start;
            next.cursor = next.start;
            next.trackIndex = Math.floor((y - rulerHeight + timeline.contentY) / rowHeight);
            let track = tracks[next.trackIndex];
            let kind = clip.kind === "Audio" ? "Audio" : "Instrument";
            next.valid = Boolean(track && !track.frozen && track.kind === kind && y >= rulerHeight && y < musicBottom);
            next.label = track && track.frozen ? "Piste gelée · choisissez une autre piste" : next.valid ? (mode === "copy" ? "Copier" : "Déplacer") + " → " + String(next.trackIndex + 1) + " · " + track.name : "Visez une piste " + (kind === "Audio" ? "audio" : "instrument");
        } else if (mode === "stretch") {
            let ratio = clip.stretchPpm || 1000000;
            let requested = Math.round(ratio * (target.beat - clip.start) / clip.length);
            next.value = Math.max(800000, Math.min(1250000, requested));
            next.length = clip.length * next.value / ratio;
            next.cursor = clip.start + next.length;
            next.label = (requested === next.value ? "Étirer " : "Limite ") + (next.value / 10000).toFixed(2) + " % · " + clockText(next.length);
        } else if (mode === "resizeLeft" || mode === "resizeRight") {
            let left = mode === "resizeLeft";
            let available = left ? Math.min(clip.start, clip.extendLeft || 0) : (clip.extendRight || 0);
            let cut = (target.beat - anchor) * (left ? 1 : -1);
            let minimum = Math.min(clip.length, 1 / pixelsPerBeat);
            next.value = Math.max(-available, Math.min(clip.length - minimum, cut));
            next.start += left ? next.value : 0;
            next.length -= next.value;
            let fades = clip.fadeIn + clip.fadeOut;
            if (fades > next.length) {
                next.fadeIn = clip.fadeIn * next.length / fades;
                next.fadeOut = next.length - next.fadeIn;
            }
            next.cursor = left ? next.start : next.start + next.length;
            next.label = cut < 0 && !available ? "Limite du média ou du projet" : (next.value < 0 ? "Restaurer" : "Rogner") + (left ? " le début" : " la fin") + " · durée " + clockText(next.length);
        } else {
            let first = mode === "fadeIn";
            let point = target.beat;
            if (first)
                next.fadeIn = Math.max(0, Math.min(clip.length - clip.fadeOut, point - clip.start));
            else
                next.fadeOut = Math.max(0, Math.min(clip.length - clip.fadeIn, end - point));
            next.cursor = first ? clip.start + next.fadeIn : end - next.fadeOut;
            next.label = (first ? "Fondu d’entrée " : "Fondu de sortie ") + clockText(first ? next.fadeIn : next.fadeOut);
        }
        if (mode !== "split" && (x < headerWidth - 20 || x > headerWidth + musicWidth + 20 || y < rulerHeight || y >= musicBottom)) {
            next.valid = false;
            next.label = "Revenez dans l’arrangement ou annulez avec Échap";
        }
        // Do not claim a snap that a media bound or group clamp prevented.
        if (target && next.guide && Math.abs(next.cursor - target.beat) * pixelsPerBeat > 0.5)
            next.guide = null;
        previewEdit = next;
    }
    function scrollDuringDrag() {
        if (!gesture || !previewEdit)
            return;
        let x = clipGesture.mouseX, y = clipGesture.mouseY;
        let mode = gesture.mode;
        let moving = mode === "move" || mode === "copy";
        let dx = x < 20 && x + headerWidth < gesture.pointerX ? -Math.min(16, (20 - x) * 0.6) : x > musicWidth - 20 && x + headerWidth > gesture.pointerX ? Math.min(16, (x - musicWidth + 20) * 0.6) : 0;
        let dy = moving && !gesture.group ? (y < 14 && y + rulerHeight < gesture.pointerY ? -6 : y > musicHeight - 14 && y + rulerHeight > gesture.pointerY ? 6 : 0) : 0;
        if (!dx && !dy)
            return;
        scrollingGesture = true;
        if (moving && dx > 0) {
            // Give the pointer room past the last clip without committing a
            // larger extent to the project. Rust still validates the drop.
            dragAhead = Math.min(32000 * pixelsPerBeat, timeline.contentX + dx + musicWidth);
        } else if ((mode === "resizeRight" || mode === "stretch") && dx > 0) {
            let clip = findClip(gesture.id).clip;
            let length = mode === "stretch" ? clip.length * 1250000 / (clip.stretchPpm || 1000000) : clip.length + (clip.extendRight || 0);
            dragAhead = Math.min((clip.start + length) * pixelsPerBeat + 20, timeline.contentX + dx + musicWidth);
        }
        clampScroll(timeline.contentX + dx, timeline.contentY + dy);
        scrollingGesture = false;
        updateGesture(x + headerWidth, y + rulerHeight, pointerModifiers);
    }
    function finishGesture() {
        let edit = gesture;
        let next = previewEdit;
        let found = edit && findClip(edit.id);
        let valid = found && edit.session === String(project.session) && edit.revision === String(project.revision) && edit.primary === selectedClip;
        let scroll = timeline.contentX;
        cancelGesture();
        if (!valid || (next && !next.valid))
            return;
        let clip = found.clip;
        let mode = edit.mode;
        if (!next) {
            if (edit.toggleFrom || edit.group)
                selectFromClick(edit.id, edit.toggleFrom);
        } else if (edit.group) {
            if (Math.abs(next.value) > 0.000001)
                root.groupAction(mode, edit.group.ids, next.value);
            clampScroll(scroll, timeline.contentY);
        } else if (mode === "split")
            root.command("clip.split", edit.id, next.value, 0);
        else if (mode === "fadeIn" || mode === "fadeOut") {
            if (next.fadeIn !== clip.fadeIn || next.fadeOut !== clip.fadeOut)
                root.command("clip.fades", edit.id, next.fadeIn, next.fadeOut);
        } else if (mode === "stretch") {
            if (next.value !== (clip.stretchPpm || 1000000))
                root.command("clip.stretch", edit.id, next.value, 0);
            clampScroll(scroll, timeline.contentY);
        } else if (mode === "resizeLeft" || mode === "resizeRight") {
            if (Math.abs(next.value) > 0.000001)
                root.command("clip.resize", edit.id, mode === "resizeLeft" ? next.value : 0, mode === "resizeRight" ? next.value : 0);
            clampScroll(scroll, timeline.contentY);
        } else {
            if (edit.trackIndex === next.trackIndex && Math.abs(next.start - clip.start) < 0.000001)
                return;
            if (mode === "copy" || edit.trackIndex !== next.trackIndex)
                root.trackCommand(mode === "copy" ? "clip.copyTo" : "clip.moveTrack", {
                    session: edit.session,
                    revision: edit.revision,
                    clip: edit.id,
                    track: String(tracks[next.trackIndex].id),
                    start: next.start
                });
            else
                root.command("clip.move", edit.id, next.start, 0);
            clampScroll(scroll, timeline.contentY);
        }
    }

    Timer {
        // Brief dwell lets a quick drop at the boundary keep its exact beat.
        property int ticks: 0
        interval: 30
        repeat: true
        running: Boolean(root.gesture && root.previewEdit && root.gesture.mode !== "split") && (clipGesture.mouseX < 20 || clipGesture.mouseX > root.musicWidth - 20 || clipGesture.mouseY < 14 || clipGesture.mouseY > root.musicHeight - 14)
        onRunningChanged: ticks = 0
        onTriggered: if (++ticks >= 6)
            root.scrollDuringDrag()
    }

    Component.onCompleted: {
        initialized = true;
        knownSession = String(project.session);
        knownRevision = String(project.revision);
        revealSelectionLater();
    }
    onProjectChanged: {
        if (!initialized)
            return;
        let generation = String(project.session);
        let revision = String(project.revision);
        if (generation !== knownSession || revision !== knownRevision) {
            overview.cancelNavigation();
            cancelGesture();
            cancelControl();
        }
        if (generation !== knownSession) {
            framing.clear();
            followDelay.stop();
            clearGroup();
            automaticReveal = true;
            revealAnchor = selectedClip;
            ++revealSerial;
            timeline.contentX = 0;
            timeline.contentY = 0;
            focusedClip = "";
            revealSelectionLater();
        }
        knownSession = generation;
        knownRevision = revision;
        if (focusedClip !== "" && !findClip(focusedClip))
            focusedClip = "";
    }
    onClipLocationsChanged: {
        if (secondaryIds.length && !findClip(selectedClip))
            clearGroup();
        else if (secondaryIds.length)
            secondaryIds = secondaryIds.filter(id => findClip(id) !== null);
    }
    onNavigationFocusChanged: if (!navigationFocus)
        cancelGesture()
    Window.onActiveChanged: if (!Window.active) {
        overview.cancelNavigation();
        cancelGesture();
    }
    onSelectedTrackChanged: cancelControl()
    onPositionChanged: followCursor()
    onFollowPlaybackChanged: {
        followDelay.stop();
        followCursor();
    }
    onBladeModeChanged: cancelGesture()
    onStretchModeChanged: cancelGesture()
    onSnapBeatsChanged: cancelGesture()
    onSelectedClipChanged: {
        overview.cancelNavigation();
        automaticReveal = true;
        revealAnchor = selectedClip;
        ++revealSerial;
        clearGroup();
        focusedClip = selectedClip;
        cancelControl();
        if (!selectingFromPointer)
            revealSelectionLater();
    }
    onFirstLaneChanged: cancelControl()
    onCompactChanged: {
        cancelGesture();
        cancelControl();
        if (automaticReveal)
            revealSelectionLater();
    }
    onVisibleChanged: {
        if (!visible) {
            overview.cancelNavigation();
            cancelGesture();
            cancelControl();
        } else if (automaticReveal)
            revealSelectionLater();
    }
    onPixelsPerBeatChanged: {
        overview.cancelNavigation();
        cancelGesture();
        if (automaticReveal)
            revealSelectionLater();
    }
    onWidthChanged: {
        cancelGesture();
        if (automaticReveal)
            revealSelectionLater();
    }
    onHeightChanged: {
        cancelGesture();
        if (automaticReveal) {
            revealSelectionLater();
        } else if (pointerLaneAnchor !== "" && pointerLaneAnchor === selectedClip) {
            // The piano roll may reduce the lane viewport after release or
            // Escape. Keep the clicked track visible without moving in time.
            let serial = revealSerial;
            Qt.callLater(function () {
                if (serial !== root.revealSerial || root.gestureActive)
                    return;
                let found = root.findClip(root.pointerLaneAnchor);
                if (found)
                    root.revealLane(found.trackIndex);
            });
        }
    }
    onVisibleLaneCountChanged: cancelControl()
    Keys.onPressed: function (event) {
        if (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier))) {
            if (root.keyboardClip !== "") {
                const rect = root.clipViewportRect(root.keyboardClip);
                root.openClipMenu(root.keyboardClip, rect.width > 0 ? rect.x : root.headerWidth, rect.height > 0 ? rect.y + rect.height : root.rulerHeight);
                event.accepted = true;
            } else if (root.navigationFocus) {
                const lane = root.tracks.findIndex(t => String(t.id) === root.selectedTrack);
                const at = Qt.point(root.headerWidth + Math.max(0, Math.min(root.musicWidth, root.position * root.pixelsPerBeat - timeline.contentX)),
                                    root.rulerHeight + Math.max(0, Math.min(root.musicHeight, (lane + 1) * root.rowHeight - timeline.contentY)));
                gridMenu.openFor(root.tracks[lane], root.position, at);
                event.accepted = true;
            } else {
                event.accepted = false;
            }
        } else {
            event.accepted = false;
        }
    }
    Keys.onReturnPressed: {
        if (focusedClip !== "" && findClip(focusedClip))
            root.command("select", focusedClip, 0, 0);
    }
    Shortcut {
        sequence: "Escape"
        enabled: root.visible && (overview.dragging || root.gestureActive || (root.navigationFocus && (root.bladeMode || root.selectedIds.length > 1) && !root.clipMenuOpen))
        onActivated: {
            if (overview.dragging)
                overview.cancelNavigation();
            else if (root.gestureActive)
                root.cancelGesture();
            else if (root.bladeMode)
                root.bladeExitRequested();
            else
                root.clearGroup();
        }
    }

    Rectangle {
        x: root.headerWidth
        y: root.rulerHeight
        width: root.musicWidth
        height: root.musicHeight
        color: root.tokens.well
        clip: true
        // One shared musical grid under the transparent lane canvases. At
        // song scale, alternate groups of bars instead of subpixel stripes.
        Repeater {
            model: root.musicWidth > 0 ? Math.ceil(root.musicWidth / root.barWidth) + 1 : 0
            delegate: Rectangle {
                required property int index
                readonly property int bar: root.firstBar + index
                x: Math.round(bar * root.barWidth - timeline.contentX)
                width: Math.round((bar + 1) * root.barWidth - timeline.contentX) - x
                height: root.musicHeight
                color: root.tokens.surface
                opacity: bar % 2 ? 0.22 : 0
                Accessible.ignored: true
            }
        }
        Repeater {
            model: root.gridLineCount
            delegate: Rectangle {
                required property int index
                readonly property real beat: (root.firstGridLine + index) * root.gridStep
                x: Math.round(beat * root.pixelsPerBeat - timeline.contentX)
                width: 1
                height: root.musicHeight
                color: root.isBar(beat) ? root.tokens.border : root.tokens.grid
                opacity: root.snapBeats > 0 || Math.abs(beat / root.signatureBeat - Math.round(beat / root.signatureBeat)) < 0.00001 ? 1 : 0.6
                Accessible.ignored: true
            }
        }
    }
    Flickable {
        id: timeline
        objectName: "timeline"
        anchors.fill: parent
        anchors.bottomMargin: horizontalScroll.height
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        interactive: !root.gestureActive
        contentWidth: root.headerWidth + verticalScroll.width + Math.max(root.dragAhead, Math.max(16, (root.project.end || 8) + 4) * root.pixelsPerBeat, root.lastMarkerBeat * root.pixelsPerBeat + Math.min(172, root.musicWidth / 2))
        contentHeight: root.rulerHeight + root.tracks.length * root.rowHeight + 44
        // A recycled delegate is never the gesture owner. Only scrolling done
        // by the edge timer can keep an edit alive across viewport changes.
        onContentXChanged: if (!root.scrollingGesture)
            root.cancelGesture()
        onContentYChanged: {
            if (!root.scrollingGesture)
                root.cancelGesture();
            root.cancelControl();
        }
        ScrollBar.vertical: ScrollBar {
            id: verticalScroll
            objectName: "arrangementVerticalScroll"
            policy: ScrollBar.AlwaysOn
            visible: timeline.contentHeight > timeline.height
            minimumSize: 0.06
            implicitWidth: 14
            padding: 3
            Accessible.name: "Défilement vertical des pistes"
            property var origin: null
            onPressedChanged: {
                if (pressed) {
                    origin = framing.capture();
                    root.navigationStarted();
                } else {
                    framing.remember(origin);
                    origin = null;
                }
            }
            contentItem: Rectangle {
                implicitWidth: 8
                implicitHeight: 42
                radius: 4
                color: verticalScroll.pressed ? root.tokens.accent : verticalScroll.hovered ? root.tokens.text : root.tokens.muted
                opacity: verticalScroll.pressed || verticalScroll.hovered ? 1 : 0.65
            }
            background: Rectangle {
                color: root.tokens.ruler
            }
        }

        Repeater {
            model: root.visibleLaneCount
            delegate: Item {
                id: lane
                required property int index
                readonly property int trackIndex: root.firstLane + index
                readonly property var track: root.tracks[trackIndex] || ({
                        clips: []
                    })
                x: timeline.contentX
                y: root.rulerHeight + trackIndex * root.rowHeight
                width: timeline.width
                height: root.rowHeight
                onTrackChanged: {
                    if (gainField)
                        gainField.text = Number(track.gain).toFixed(2);
                    if (panField)
                        panField.text = Number(track.pan).toFixed(2);
                    if (panDial)
                        panDial.value = track.pan || 0;
                    if (preview)
                        preview.requestPaint();
                }
                Rectangle {
                    anchors.fill: preview
                    readonly property bool destination: !!root.previewEdit && root.previewEdit.valid && root.previewEdit.trackIndex === lane.trackIndex
                    color: root.tokens.accent
                    opacity: destination ? 0.07 : trackHeader.selected ? 0.03 : 0
                    Accessible.ignored: true
                }
                Canvas {
                    id: preview
                    objectName: "lanePreview"
                    x: root.headerWidth
                    y: Math.min(root.rowHeight, Math.max(0, root.rulerHeight - lane.y + timeline.contentY))
                    width: root.musicWidth
                    height: Math.max(0, Math.min(root.rowHeight - y, root.musicBottom - lane.y + timeline.contentY - y))
                    Accessible.ignored: true
                    onYChanged: requestPaint()
                    onWidthChanged: requestPaint()
                    onHeightChanged: requestPaint()
                    onPaint: {
                        if (width <= 0 || height <= 0)
                            return;
                        let ctx = getContext("2d");
                        if (!ctx)
                            return;
                        ctx.clearRect(0, 0, width, height);
                        ctx.save();
                        ctx.translate(0, -y);
                        ctx.fillStyle = root.tokens.grid;
                        ctx.fillRect(0, root.rowHeight - 1, width, 1);
                        let gesture = root.gesture;
                        let edit = gesture && root.previewEdit && root.previewEdit.valid && gesture.mode !== "split" ? root.previewEdit : null;
                        let leftBeat = timeline.contentX / root.pixelsPerBeat;
                        let rightBeat = (timeline.contentX + width) / root.pixelsPerBeat;
                        let clips = root.visibleClips(lane.trackIndex, leftBeat, rightBeat);
                        let group = edit && gesture.group;
                        let destination = edit && !group && edit.trackIndex === lane.trackIndex ? root.findClip(gesture.id) : null;
                        let targets = group ? root.intersecting(group.lanes[lane.trackIndex], leftBeat - edit.value, rightBeat - edit.value, 6 / root.pixelsPerBeat) : destination ? [destination.clip] : null;
                        // Paint destinations last, even if they overlap an original.
                        for (let index = 0; index < clips.length + (targets ? targets.length : 0); ++index) {
                            let editing = index >= clips.length;
                            let clip = editing ? targets[index - clips.length] : clips[index];
                            let id = String(clip.id);
                            let selected = root.selectedMembers[id];
                            if (!editing && edit && (group ? selected : id === gesture.id) && gesture.mode !== "copy")
                                continue;
                            let bounds = editing && !group ? edit : clip;
                            let left = (bounds.start + (editing && group ? edit.value : 0)) * root.pixelsPerBeat - timeline.contentX;
                            let span = Math.max(6, bounds.length * root.pixelsPerBeat);
                            if (left >= width || left + span <= 0)
                                continue;
                            let x0 = Math.max(0, left);
                            let x1 = Math.min(width, left + span);
                            let top = 7, clipHeight = root.clipHeight(lane.track);
                            ctx.save();
                            ctx.beginPath();
                            ctx.rect(x0, top, x1 - x0, clipHeight);
                            ctx.clip();
                            let trackColor = editing ? (gesture.mode === "copy" ? root.tokens.success : root.tokens.accent) : (lane.track.color || root.tokens.accent);
                            let handles = !lane.track.frozen && clip.kind === "Audio" && span >= root.handleMinSpan;
                            // Keep the title and corner targets clear of the waveform
                            // even on a 48 px lane with a separate takes strip.
                            let titleHeight = Math.min(19, Math.max(14, Math.floor(clipHeight / 3)));
                            let previewTop = top + titleHeight + 1, previewHeight = clipHeight - titleHeight - 3;
                            ctx.globalAlpha = lane.track.effectiveMute ? 0.5 : 1;
                            ctx.fillStyle = Qt.darker(trackColor, 4.0);
                            ctx.fillRect(x0, top, x1 - x0, clipHeight);
                            ctx.fillStyle = Qt.darker(trackColor, 2.5);
                            ctx.fillRect(x0, top, x1 - x0, titleHeight);
                            let titleX = Math.max(left + (handles ? 14 : 6), 6);
                            let titleEnd = Math.min(x1, left + span - (handles ? 13 : 4));
                            ctx.font = titleHeight >= 17 ? "12px sans-serif" : "11px sans-serif";
                            if (titleEnd - titleX > 9) {
                                ctx.save();
                                ctx.beginPath();
                                ctx.rect(titleX, top, titleEnd - titleX, titleHeight);
                                ctx.clip();
                                ctx.globalAlpha = lane.track.effectiveMute ? 0.8 : 1;
                                ctx.fillStyle = root.tokens.text;
                                let title = root.clipName(clip, lane.track.name);
                                if (clip.kind === "Audio" && Math.abs(clip.gain - 1) > .0001) {
                                    const db = clip.gain > 0 ? (20 * Math.log10(clip.gain)).toFixed(1) : "−∞";
                                    title += "   " + (clip.gain > 1 ? "+" : "") + db + " dB";
                                }
                                let baseline = top + Math.floor(titleHeight / 2) + 4;
                                ctx.fillText(title, titleX, baseline);
                                if (clip.reverse && titleEnd - titleX > ctx.measureText(title).width + 55)
                                    ctx.fillText("Inversé", titleEnd - 48, baseline);
                                ctx.restore();
                            }
                            // Trimming moves the crop, never the waveform. The
                            // restored part has no peaks until Rust publishes it.
                            let resizing = editing && (gesture.mode === "resizeLeft" || gesture.mode === "resizeRight");
                            let sourceLeft = resizing ? clip.start * root.pixelsPerBeat - timeline.contentX : left;
                            let sourceSpan = (resizing ? clip.length : bounds.length) * root.pixelsPerBeat;
                            ctx.fillStyle = Qt.lighter(trackColor, 1.55);
                            if (clip.kind === "Notes") {
                                let bands = clip.notePreview || [];
                                let keyLow = 127, keyHigh = 0;
                                for (let band of bands) {
                                    keyLow = Math.min(keyLow, band[2]);
                                    keyHigh = Math.max(keyHigh, band[3]);
                                }
                                let keySpan = Math.max(12, keyHigh - keyLow + 1);
                                let keyTop = (keyHigh + keyLow + keySpan - 1) / 2;
                                for (let band of bands) {
                                    // Keep the 2 px minimum for low notes inside the
                                    // preview, clear of the lower border at every zoom.
                                    const bandHeight = Math.max(2, (band[3] - band[2] + 1) / keySpan * previewHeight);
                                    const offset = Math.min(previewHeight - bandHeight, (keyTop - band[3]) / keySpan * previewHeight);
                                    ctx.fillRect(left + band[0] * span, previewTop + offset, Math.max(1, (band[1] - band[0]) * span), bandHeight);
                                }
                            } else if (clip.sourceKind === "CompAudio") {
                                for (let band of clip.compPreview || []) {
                                    let begin = sourceLeft + band.start * sourceSpan, end = sourceLeft + band.end * sourceSpan;
                                    ctx.globalAlpha = lane.track.effectiveMute ? 0.3 : 0.85;
                                    ctx.fillStyle = root.tokens.surface;
                                    ctx.fillRect(begin, previewTop, Math.max(1, end - begin - 1), previewHeight);
                                    ctx.fillStyle = root.tokens.text;
                                    ctx.save();
                                    ctx.beginPath();
                                    ctx.rect(begin, previewTop, end - begin, previewHeight);
                                    ctx.clip();
                                    ctx.fillText(band.name, begin + 4, previewTop + 18);
                                    ctx.restore();
                                }
                            } else {
                                root.paintSourceGrid(ctx, clip, sourceLeft, sourceSpan / clip.length, x0, x1, previewTop, previewHeight);
                                const tile = waveWindows.get(clip);
                                root.waveStyle.draw(ctx, trackColor, clip, tile, sourceLeft, sourceSpan, previewTop, previewHeight, x0, x1);
                                if (tile && tile.failed && x1 - x0 > 100) {
                                    ctx.fillStyle = root.tokens.amber;
                                    ctx.fillText("Source à vérifier", x0 + 10, previewTop + 12);
                                }
                            }
                            if (clip.kind === "Audio") {
                                let startFade = bounds.fadeIn * root.pixelsPerBeat;
                                let endFade = bounds.fadeOut * root.pixelsPerBeat;
                                let bottom = top + clipHeight;
                                let mid = Math.round(previewTop + previewHeight / 2);
                                for (let side = 0; side < 2; ++side) {
                                    let edge = side === 0 ? left : left + span;
                                    let direction = side === 0 ? 1 : -1;
                                    let fade = Math.min(span, side === 0 ? startFade : endFade);
                                    if (fade > 0) {
                                        ctx.fillStyle = Qt.rgba(root.tokens.well.r, root.tokens.well.g, root.tokens.well.b, 0.55);
                                        ctx.beginPath();
                                        ctx.moveTo(edge, bottom);
                                        ctx.lineTo(edge, previewTop);
                                        ctx.lineTo(edge + direction * fade, previewTop);
                                        ctx.fill();
                                        ctx.strokeStyle = root.tokens.amber;
                                        ctx.lineWidth = 1.5;
                                        ctx.beginPath();
                                        ctx.moveTo(edge, bottom);
                                        ctx.lineTo(edge + direction * fade, previewTop);
                                        ctx.stroke();
                                    }
                                    if (handles) {
                                        // Triangle for fades, paired bars for
                                        // the edges. Shape survives desaturation.
                                        ctx.fillStyle = root.tokens.amber;
                                        ctx.beginPath();
                                        ctx.moveTo(edge + direction * 3, top + 3);
                                        ctx.lineTo(edge + direction * 11, top + 3);
                                        ctx.lineTo(edge + direction * 3, top + 11);
                                        ctx.fill();
                                        ctx.fillStyle = root.tokens.well;
                                        ctx.fillRect(edge + direction, mid - 7, direction * 8, 14);
                                        if (side === 1 && root.stretchMode && clip.sourceKind !== "CompAudio") {
                                            ctx.fillStyle = root.tokens.success;
                                            ctx.beginPath();
                                            ctx.moveTo(edge - 2, mid);
                                            ctx.lineTo(edge - 7, mid - 5);
                                            ctx.lineTo(edge - 7, mid + 5);
                                            ctx.fill();
                                        } else {
                                            ctx.fillStyle = root.tokens.muted;
                                            ctx.fillRect(edge + direction * 3, mid - 5, direction, 10);
                                            ctx.fillRect(edge + direction * 6, mid - 5, direction, 10);
                                        }
                                    }
                                }
                            }
                            ctx.strokeStyle = trackColor;
                            ctx.lineWidth = editing ? 2 : 1;
                            const inset = ctx.lineWidth / 2;
                            ctx.strokeRect(left + inset, top + inset, span - ctx.lineWidth, clipHeight - ctx.lineWidth);
                            ctx.restore();
                        }
                        // The recorded layer occupies a separate strip. It never
                        // intercepts the drag handles of the underlying material.
                        let bandHeight = root.takeBand(lane.track);
                        if (bandHeight) {
                            let takes = root.intersecting(root.takeIntervals[lane.trackIndex], leftBeat, rightBeat, 1 / root.pixelsPerBeat);
                            let top = root.rowHeight - bandHeight - 1;
                            for (let take of takes) {
                                let x = Math.max(0, take.start * root.pixelsPerBeat - timeline.contentX);
                                let end = Math.min(width, take.end * root.pixelsPerBeat - timeline.contentX);
                                let extent = Math.max(1, end - x - 1);
                                let ink = take.enabled ? (take.clip ? root.tokens.success : root.tokens.amber) : root.tokens.muted;
                                ctx.fillStyle = Qt.darker(ink, 3.4);
                                ctx.fillRect(x, top, extent, bandHeight);
                                ctx.fillStyle = ink;
                                ctx.fillRect(x, top, extent, take.enabled ? 2 : 1);
                                if (bandHeight >= 16 && extent > 26) {
                                    ctx.save();
                                    ctx.beginPath();
                                    ctx.rect(x, top, extent, bandHeight);
                                    ctx.clip();
                                    ctx.font = "11px sans-serif";
                                    ctx.fillText(root.takeLabel(take), x + 4, top + 13);
                                    ctx.restore();
                                }
                            }
                        }
                        ctx.restore();
                        root.previewPaints += 1;
                    }
                    Connections {
                        target: timeline
                        function onContentXChanged() {
                            preview.requestPaint();
                        }
                    }
                    Connections {
                        target: root
                        function onProjectChanged() {
                            preview.requestPaint();
                        }
                        function onPixelsPerBeatChanged() {
                            preview.requestPaint();
                        }
                        function onStretchModeChanged() {
                            preview.requestPaint();
                        }
                        property int lastDestination: -1
                        function onPreviewEditChanged() {
                            let edit = root.previewEdit;
                            let track = edit ? edit.trackIndex : -1;
                            let gesture = root.gesture;
                            if ((gesture && (gesture.trackIndex === lane.trackIndex || (gesture.group && gesture.group.lanes[lane.trackIndex]))) || track === lane.trackIndex || lastDestination === lane.trackIndex)
                                preview.requestPaint();
                            lastDestination = track;
                        }
                    }
                    Connections {
                        target: waveWindows
                        function onReady(lanes) {
                            if (lanes[lane.trackIndex])
                                preview.requestPaint();
                        }
                    }
                    Connections {
                        target: root.waveStyle
                        function onInvalidated() { preview.requestPaint(); }
                    }
                }
                // Independent ink for focus and selection. A selection change
                // never re-rasterises the source envelopes underneath it.
                Canvas {
                    id: outlines
                    anchors.fill: preview
                    // A dense session usually has many visible lanes and just
                    // one selected clip. Only rasterise ink on marked lanes.
                    visible: !!root.selectionBounds?.lanes[lane.trackIndex]
                        || (root.activeFocus && root.findClip(root.focusedClip)?.trackIndex === lane.trackIndex)
                    Accessible.ignored: true
                    onVisibleChanged: if (visible) requestPaint()
                    onYChanged: if (visible) requestPaint()
                    onWidthChanged: if (visible) requestPaint()
                    onHeightChanged: if (visible) requestPaint()
                    Connections {
                        target: root
                        enabled: outlines.visible
                        function onSelectedIdsChanged() { outlines.requestPaint(); }
                        function onFocusedClipChanged() { outlines.requestPaint(); }
                        function onActiveFocusChanged() { outlines.requestPaint(); }
                        function onProjectChanged() { outlines.requestPaint(); }
                        function onPixelsPerBeatChanged() { outlines.requestPaint(); }
                        function onPreviewEditChanged() { outlines.requestPaint(); }
                    }
                    Connections {
                        target: lane
                        enabled: outlines.visible
                        function onTrackIndexChanged() { outlines.requestPaint(); }
                    }
                    Connections {
                        target: timeline
                        enabled: outlines.visible
                        function onContentXChanged() { outlines.requestPaint(); }
                    }
                    onPaint: {
                        if (width <= 0 || height <= 0)
                            return;
                        const ctx = getContext("2d");
                        ctx.clearRect(0, 0, width, height);
                        const group = root.selectedIds.length > 1;
                        const h = root.clipHeight(lane.track);
                        const top = 7 - y;
                        const left = timeline.contentX / root.pixelsPerBeat;
                        const right = left + width / root.pixelsPerBeat;
                        ctx.strokeStyle = root.tokens.accent;
                        for (const clip of root.visibleClips(lane.trackIndex, left, right)) {
                            const id = String(clip.id);
                            const selected = root.selectedMembers[id];
                            const focused = root.activeFocus && root.focusedClip === id;
                            if ((!selected && !focused) || (root.previewEdit && root.previewEdit.valid && root.gesture && root.gesture.mode !== "copy" && root.gesture.mode !== "split" && (root.gesture.id === id || (root.gesture.group && selected))))
                                continue;
                            const x = clip.start * root.pixelsPerBeat - timeline.contentX;
                            const w = Math.max(6, clip.length * root.pixelsPerBeat);
                            if (selected) {
                                ctx.fillStyle = Qt.alpha(root.tokens.accent, .16);
                                ctx.fillRect(x, top, w, Math.min(19, Math.max(14, Math.floor(h / 3))));
                                ctx.lineWidth = 2;
                                ctx.strokeRect(x + 1, top + 1, w - 2, h - 2);
                                if (group) {
                                    ctx.fillStyle = root.tokens.accent;
                                    ctx.fillRect(x, top + h - 3, w, 3);
                                    if (id === root.selectedClip)
                                        ctx.fillRect(x, top + h - 6, w, 1);
                                }
                            }
                            if (focused && w > 8 && (clip.kind !== "Audio" || w < root.handleMinSpan)) {
                                ctx.lineWidth = 1;
                                ctx.strokeRect(x + 3.5, top + 3.5, w - 7, h - 7);
                            }
                        }
                    }
                }
                Rectangle {
                    id: trackHeader
                    width: root.headerWidth
                    height: lane.height
                    readonly property bool selected: root.selectedTrack === String(lane.track.id)
                    readonly property bool denseHeader: root.rowHeight < 64
                    readonly property int titleHeight: denseHeader ? 22 : 28
                    readonly property int controlHeight: denseHeader ? 22 : 26
                    readonly property int gap: Math.min(7, Math.floor((height - titleHeight - controlHeight) / 3))
                    readonly property int titleY: Math.floor((height - titleHeight - controlHeight - gap) / 2)
                    readonly property int controlY: titleY + titleHeight + gap
                    color: selected ? root.tokens.selection : root.tokens.panel

                    function showMenu(point) {
                        if (!root.gestureActive)
                            trackMenu.openFor(lane.track, point, trackFx);
                    }
                    Keys.onPressed: function (event) {
                        if (!gainField.activeFocus && !panField.activeFocus
                                && (event.key === Qt.Key_Menu || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier)))) {
                            trackHeader.showMenu(trackSelectButton.mapToItem(root, 0, trackSelectButton.height));
                            event.accepted = true;
                        } else {
                            event.accepted = false;
                        }
                    }
                    TapHandler {
                        acceptedButtons: Qt.RightButton
                        onTapped: function (point, button) {
                            const at = trackHeader.mapToItem(root, point.position.x, point.position.y);
                            trackHeader.showMenu(at);
                        }
                    }
                    Rectangle {
                        anchors.bottom: parent.bottom
                        width: parent.width
                        height: 1
                        color: root.tokens.border
                    }
                    Rectangle {
                        width: trackHeader.selected ? 4 : 3
                        height: parent.height - 1
                        color: lane.track.color || root.tokens.accent
                    }
                    Label {
                        x: 7
                        y: trackHeader.titleY
                        width: 20
                        height: trackHeader.titleHeight
                        text: String(lane.trackIndex + 1)
                        textFormat: Text.PlainText
                        color: trackHeader.selected ? root.tokens.accent : root.tokens.muted
                        font.pixelSize: 11
                        font.weight: Font.DemiBold
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        Accessible.ignored: true
                    }
                    Ui.Icon {
                        x: 29
                        y: trackHeader.titleY + Math.floor((trackHeader.titleHeight - height) / 2)
                        width: 18
                        height: width
                        name: lane.track.kind === "Audio" ? "wave" : lane.track.kind === "Instrument" ? "piano" : "bus"
                        color: lane.track.color || root.tokens.accent
                        Accessible.ignored: true
                    }
                    Ui.Button {
                        id: trackSelectButton
                        objectName: "arrangementTrack_" + lane.track.id
                        x: 49
                        y: trackHeader.titleY
                        width: trackFx.x - x - 1
                        height: trackHeader.titleHeight
                        padding: 2
                        horizontalPadding: 3
                        flat: true
                        font.weight: Font.DemiBold
                        text: (lane.track.frozen ? "Gel · " : "") + "  ".repeat(Math.min(3, lane.track.groupDepth || 0)) + (lane.track.kind === "Group" ? "▸ " : "") + (lane.track.name || "")
                        onClicked: root.trackCommand("track.select", {
                            track: String(lane.track.id)
                        })
                        Accessible.name: "Sélectionner " + lane.track.kind + " " + lane.track.name + ", profondeur " + (lane.track.groupDepth || 0) + (lane.track.groupParent ? ", parent numéro " + lane.track.groupParent : ", racine") + (lane.track.familyMute && !lane.track.muted ? ", mute hérité" : "")
                        Accessible.description: "Clic droit ou Maj+F10 pour les actions de piste. " + (lane.track.frozen ? "Piste gelée. " : "") + ((lane.track.regions || []).length ? lane.track.regions.length + " régions de prise, éditables dans le lanceur." : "")
                        ToolTip.visible: (hovered || visualFocus) && !root.clipMenuOpen
                        ToolTip.delay: 450
                        ToolTip.text: lane.track.name + " · " + lane.track.kind + "\n" + Accessible.description
                        contentItem: Text {
                            text: trackSelectButton.text
                            font: trackSelectButton.font
                            color: root.tokens.text
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                            verticalAlignment: Text.AlignVCenter
                            horizontalAlignment: Text.AlignLeft
                        }
                    }
                    Ui.Button {
                        id: trackFx
                        objectName: "arrangementFx_" + lane.track.id
                        x: trackActions.x - width - 2
                        y: trackHeader.titleY
                        width: 42
                        height: trackHeader.titleHeight
                        padding: 1
                        horizontalPadding: 1
                        font.pixelSize: 11
                        font.weight: Font.DemiBold
                        readonly property var chain: lane.track.effects || []
                        readonly property string trackKey: String(root.project.session) + "/" + String(lane.track.id)
                        property string captured: ""
                        text: chain.length ? "FX " + chain.length : "+ FX"
                        highlighted: chain.some(f => !f.bypassed)
                        palette.buttonText: highlighted ? root.tokens.accent : root.tokens.muted
                        Accessible.name: "Effets de " + lane.track.name + ", " + chain.length + " sur 4"
                        ToolTip.visible: (hovered || visualFocus) && !root.clipMenuOpen
                        ToolTip.text: Accessible.name + " · Réglages rapides"
                        onPressed: captured = trackKey
                        onCanceled: captured = ""
                        onClicked: if (captured === trackKey)
                            root.quickEffectsRequested(trackFx, String(lane.track.id))
                    }
                    Ui.IconButton {
                        id: trackActions
                        objectName: "arrangementTrackActions_" + lane.track.id
                        x: parent.width - width - 5
                        y: trackHeader.titleY
                        width: 28
                        height: trackHeader.titleHeight
                        padding: 0
                        horizontalPadding: 0
                        flat: true
                        iconName: "more"
                        Accessible.name: "Actions sur la piste " + lane.track.name
                        Accessible.description: "Effets, sortie, mixage et organisation de la piste · Maj+F10"
                        ToolTip.visible: (hovered || visualFocus) && !root.clipMenuOpen
                        ToolTip.delay: 350
                        ToolTip.text: Accessible.description
                        onClicked: trackHeader.showMenu(trackActions.mapToItem(root, 0, height))
                    }
                    Ui.Button {
                        x: 9
                        y: trackHeader.controlY
                        width: 26
                        height: trackHeader.controlHeight
                        padding: 2
                        horizontalPadding: 4
                        font.pixelSize: 12
                        font.weight: Font.DemiBold
                        objectName: "arrangementMute_" + lane.track.id
                        text: "M"
                        checkable: true
                        checked: Boolean(lane.track.muted)
                        highlighted: !!lane.track.familyMute
                        accent: checked
                        palette.highlight: root.tokens.amber
                        onClicked: root.command("track.mute", String(lane.track.id), 0, 0)
                        Accessible.name: "Mute propre de " + lane.track.name + (lane.track.kind === "Group" ? " et tous ses descendants" : lane.track.familyMute && !lane.track.muted ? ", mute parent actif" : "")
                        ToolTip.visible: hovered || visualFocus
                        ToolTip.delay: 350
                        ToolTip.text: lane.track.familyMute && !lane.track.muted ? "Mute hérité du groupe parent" : checked ? "Rétablir le son de cette piste" : "Couper le son de cette piste"
                    }
                    Ui.Button {
                        x: 38
                        y: trackHeader.controlY
                        width: 26
                        height: trackHeader.controlHeight
                        padding: 2
                        horizontalPadding: 4
                        font.pixelSize: 12
                        font.weight: Font.DemiBold
                        objectName: "arrangementSolo_" + lane.track.id
                        text: "S"
                        checkable: true
                        checked: Boolean(lane.track.solo)
                        accent: checked
                        onClicked: root.trackCommand("track.solo", {
                            track: String(lane.track.id)
                        })
                        Accessible.name: "Solo de " + lane.track.name
                        ToolTip.visible: hovered || visualFocus
                        ToolTip.delay: 350
                        ToolTip.text: "Solo · Inclut le trajet audio de la piste"
                    }
                    Label {
                        x: 68
                        y: trackHeader.controlY
                        width: 26
                        height: trackHeader.controlHeight
                        verticalAlignment: Text.AlignVCenter
                        font.pixelSize: 11
                        color: root.tokens.muted
                        text: "Gain"
                        Accessible.ignored: true
                    }
                    Ui.TextField {
                        inputMethodHints: Qt.ImhFormattedNumbersOnly
                        id: gainField
                        enabled: !root.mixGestures.armed
                        objectName: "arrangementGain_" + lane.track.id
                        x: 96
                        y: trackHeader.controlY
                        width: 43
                        height: trackHeader.controlHeight
                        leftPadding: 5
                        rightPadding: 3
                        topPadding: 2
                        bottomPadding: 2
                        font.pixelSize: 11
                        text: Number(lane.track.gain).toFixed(2)
                        selectByMouse: true
                        onActiveFocusChanged: {
                            if (activeFocus) {
                                text = String(lane.track.gain);
                                root.beginControl(lane.track.id, "gain");
                            }
                        }
                        onEditingFinished: root.finishControl(lane.track.id, "gain", text)
                        onTextEdited: {
                            if (activeFocus)
                                root.beginControl(lane.track.id, "gain");
                        }
                        Keys.onEscapePressed: {
                            root.cancelControl();
                            text = String(lane.track.gain);
                            root.forceActiveFocus();
                        }
                        Accessible.name: "Gain linéaire de " + lane.track.name
                        ToolTip.visible: hovered || activeFocus
                        ToolTip.delay: 350
                        ToolTip.text: "Gain × " + lane.track.gain + " · 1 = 0 dB · Entrée valide, Échap annule"
                    }
                    Ui.Dial {
                        id: panDial
                        enabled: !root.mixGestures.armed
                        objectName: "arrangementPanDial_" + lane.track.id
                        x: 142
                        y: trackHeader.controlY
                        width: trackHeader.controlHeight
                        height: width
                        wheelEnabled: false
                        from: -1
                        to: 1
                        stepSize: 0.01
                        value: lane.track.pan || 0
                        onPressedChanged: {
                            if (pressed)
                                root.beginControl(lane.track.id, "pan", lane.track);
                            else {
                                root.finishControl(lane.track.id, "pan", String(value));
                                value = Qt.binding(() => lane.track.pan || 0);
                            }
                        }
                        onMoved: {
                            if (pressed) {
                                const edit = root.controlEdit;
                                if (!edit || !edit.token || !root.mixGestures.update(edit.token, value)) {
                                    root.cancelControl();
                                    value = Qt.binding(() => lane.track.pan || 0);
                                }
                            } else {
                                root.beginControl(lane.track.id, "pan");
                                root.finishControl(lane.track.id, "pan", String(value));
                            }
                        }
                        Keys.onEscapePressed: {
                            root.cancelControl();
                            value = Qt.binding(() => lane.track.pan || 0);
                            root.forceActiveFocus();
                        }
                        Accessible.name: "Panoramique de " + lane.track.name
                        Accessible.description: "Moins un à gauche, zéro au centre, un à droite. " + root.mixGestures.hint(lane.track, "Pan")
                        ToolTip.visible: hovered || visualFocus || pressed
                        ToolTip.delay: pressed ? 0 : 350
                        ToolTip.text: Math.abs(value) < 0.005 ? "Panoramique · Centre" : "Panoramique · " + Math.round(Math.abs(value) * 100) + " % " + (value < 0 ? "à gauche" : "à droite")
                    }
                    Ui.TextField {
                        inputMethodHints: Qt.ImhFormattedNumbersOnly
                        id: panField
                        enabled: !root.mixGestures.armed
                        objectName: "arrangementPan_" + lane.track.id
                        x: 171
                        y: trackHeader.controlY
                        width: trackHeader.width - x - 6
                        height: trackHeader.controlHeight
                        leftPadding: 4
                        rightPadding: 3
                        topPadding: 2
                        bottomPadding: 2
                        font.pixelSize: 11
                        text: Number(lane.track.pan).toFixed(2)
                        selectByMouse: true
                        onActiveFocusChanged: {
                            if (activeFocus) {
                                text = String(lane.track.pan);
                                root.beginControl(lane.track.id, "pan");
                            }
                        }
                        onEditingFinished: root.finishControl(lane.track.id, "pan", text)
                        onTextEdited: {
                            if (activeFocus)
                                root.beginControl(lane.track.id, "pan");
                        }
                        Keys.onEscapePressed: {
                            root.cancelControl();
                            text = String(lane.track.pan);
                            root.forceActiveFocus();
                        }
                        Accessible.name: "Pan numérique moins un à un de " + lane.track.name
                        ToolTip.visible: hovered || activeFocus
                        ToolTip.delay: 350
                        ToolTip.text: "Panoramique · −1 à gauche, 0 au centre, 1 à droite"
                    }
                }
            }
        }
        Ui.Button {
            objectName: "arrangementAddTrack"
            x: timeline.contentX + 6
            y: root.rulerHeight + root.tracks.length * root.rowHeight + 5
            width: root.headerWidth - 12
            height: 32
            flat: true
            text: "+   Ajouter une piste audio"
            onClicked: root.addTrackRequested()
            Accessible.name: "Ajouter une piste audio"
        }
    }

    Rectangle {
        x: root.headerWidth
        width: root.musicWidth
        height: root.rulerHeight
        color: root.tokens.ruler
        clip: true
        // One non-interactive bracket for the full selection, including gaps
        // between clips. Leave the loop and the seek surface independent.
        Rectangle {
            objectName: "arrangementSelectionRange"
            readonly property real begin: root.selectionBounds ? root.selectionBounds.start * root.pixelsPerBeat - timeline.contentX : 0
            readonly property real end: root.selectionBounds ? root.selectionBounds.end * root.pixelsPerBeat - timeline.contentX : 0
            visible: end > 0 && begin < parent.width && end > begin
            x: Math.max(0, Math.floor(begin))
            width: Math.max(0, Math.min(parent.width, Math.ceil(end)) - x)
            height: parent.height - 5
            color: Qt.alpha(root.tokens.accent, 0.1)
            Accessible.ignored: true
            Rectangle {
                anchors.bottom: parent.bottom
                width: parent.width
                height: 2
                color: root.tokens.accent
            }
            Rectangle {
                visible: parent.begin >= 0
                anchors.bottom: parent.bottom
                width: 2
                height: 7
                color: root.tokens.accent
            }
            Rectangle {
                visible: parent.end <= root.musicWidth
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                width: 2
                height: 7
                color: root.tokens.accent
            }
        }
        Repeater {
            model: root.graduationCount
            delegate: Item {
                required property int index
                readonly property real beat: (root.firstBeat + index) * root.rulerStep
                readonly property bool major: root.isBar(beat)
                x: Math.round(beat * root.pixelsPerBeat - timeline.contentX)
                width: root.pixelsPerBeat * root.rulerStep
                height: root.rulerHeight
                Label {
                    x: 5
                    y: 1
                    width: (parent.major && parent.width < 52 ? root.barWidth : parent.width) - 7
                    textFormat: Text.PlainText
                    text: parent.major ? String(Math.round(parent.beat / root.beatsPerBar) + 1) : root.displayTime(parent.beat, root.rulerStep < root.signatureBeat)
                    visible: (parent.major || parent.width >= 52) && implicitWidth <= width
                    color: parent.major ? root.tokens.text : root.tokens.muted
                    font.pixelSize: parent.major ? 12 : 11
                    font.weight: parent.major ? Font.DemiBold : Font.Normal
                    Accessible.ignored: true
                }
                Rectangle {
                    y: parent.major ? 18 : 25
                    width: 1
                    height: root.rulerHeight - y
                    color: parent.major ? root.tokens.muted : root.tokens.border
                }
            }
        }
        Rectangle {
            anchors.bottom: parent.bottom
            width: parent.width
            height: 1
            color: root.tokens.border
        }
        Rectangle {
            objectName: "arrangementLoopRange"
            readonly property real leftEdge: root.loopStartBeat * root.pixelsPerBeat - timeline.contentX
            readonly property real rightEdge: leftEdge + root.loopLengthBeats * root.pixelsPerBeat
            visible: root.loopLengthBeats > 0 && rightEdge > 0 && leftEdge < parent.width
            x: Math.max(0, Math.min(leftEdge, parent.width))
            y: parent.height - 4
            width: Math.max(0, Math.min(parent.width - x, Math.max(1, rightEdge - x)))
            height: 3
            color: root.tokens.amber
            Accessible.role: Accessible.StaticText
            Accessible.name: "Boucle de " + root.clockText(root.loopStartBeat) + " à " + root.clockText(root.loopStartBeat + root.loopLengthBeats)
        }
        MouseArea {
            id: rulerSeek
            objectName: "arrangementRulerSeek"
            anchors.fill: parent
            acceptedButtons: Qt.LeftButton
            hoverEnabled: true
            preventStealing: true
            scrollGestureEnabled: false
            cursorShape: Qt.PointingHandCursor
            onPositionChanged: function (mouse) {
                root.pointerModifiers = mouse.modifiers;
            }
            onClicked: function (mouse) {
                root.forceActiveFocus();
                root.navigationStarted();
                root.command("transport.seek", "", root.beatAt(mouse.x, mouse.modifiers), 0);
            }
            Accessible.role: Accessible.StaticText
            Accessible.name: "Règle de lecture"
            Accessible.description: "Cliquez pour positionner la tête de lecture. Maj suspend la grille."
        }
    }
    Rectangle {
        width: root.headerWidth
        height: root.rulerHeight
        color: root.tokens.ruler
        Rectangle {
            anchors.bottom: parent.bottom
            width: parent.width
            height: 1
            color: root.tokens.border
        }
        Ui.Button {
            id: frameSelection
            objectName: "arrangementFitSelection"
            x: 5
            y: 3
            width: parent.width - 44
            height: parent.height - 6
            padding: 2
            horizontalPadding: 5
            enabled: root.canFrame
            visible: !!root.selectionBounds && (visualFocus || (root.markerBeat < 0 && !root.hoverMode && !root.hoverTake))
            highlighted: root.selectionDirection !== ""
            readonly property string countText: root.selectedIds.length + (root.selectedIds.length === 1 ? " clip" : " clips")
            readonly property string duration: root.selectionBounds ? root.clockText(root.selectionBounds.end - root.selectionBounds.start) : ""
            contentItem: Item {
                Ui.Icon {
                    width: 16
                    height: 16
                    anchors.verticalCenter: parent.verticalCenter
                    name: root.selectionDirection || "search"
                    color: root.tokens.accent
                    Accessible.ignored: true
                }
                Text {
                    x: 20
                    width: Math.max(0, spanLabel.x - x - 3)
                    anchors.verticalCenter: parent.verticalCenter
                    text: "Cadrer " + frameSelection.countText
                    color: root.tokens.text
                    elide: Text.ElideRight
                    font.pixelSize: 11
                    font.weight: Font.DemiBold
                    Accessible.ignored: true
                }
                Text {
                    id: spanLabel
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    text: frameSelection.duration
                    color: root.tokens.accent
                    font.pixelSize: 11
                    font.features: ({ "tnum": 1 })
                    Accessible.ignored: true
                }
            }
            Accessible.name: "Cadrer la sélection de l’arrangement · Maj+5"
            Accessible.description: frameSelection.countText + " · Durée de la plage " + duration
                                    + (root.selectionDirection ? " · Hors champ" : "")
                                    + (root.selectionBounds ? "\nDe " + root.clockText(root.selectionBounds.start) + " à " + root.clockText(root.selectionBounds.end) : "")
            ToolTip.visible: hovered || visualFocus
            ToolTip.delay: 350
            ToolTip.text: Accessible.name + "\n" + Accessible.description + "\n" + root.toolHint
            onClicked: {
                root.fitSelection();
                if (!visualFocus)
                    root.forceActiveFocus(Qt.MouseFocusReason);
            }
        }
        Label {
            objectName: "arrangementSelectionHint"
            visible: !frameSelection.visible
            x: 12
            anchors.verticalCenter: parent.verticalCenter
            textFormat: Text.PlainText
            text: root.toolHint
            width: parent.width - 52
            elide: Text.ElideRight
            font.pixelSize: 11
            font.weight: Font.DemiBold
            font.features: ({ "tnum": 1 })
            color: root.markerBeat >= 0 ? root.tokens.amber : root.hoverMode ? root.tokens.text : root.tokens.muted
        }
    }
    Ui.IconButton {
        id: selectedClipActions
        objectName: "arrangementClipActions"
        x: Math.max(0, root.headerWidth - width - 5)
        y: 3
        width: 28
        height: root.rulerHeight - 6
        padding: 3
        horizontalPadding: 0
        iconName: "more"
        enabled: root.findClip(root.selectedClip) !== null
        onClicked: root.openClipMenu(root.selectedClip, x, y + height)
        Accessible.name: "Actions sur le clip sélectionné dans l’arrangement"
        Accessible.description: enabled ? "Éditer, renommer, dupliquer ou supprimer ce clip · Maj+F10. Le clic droit sur un clip audio permet aussi de couper au pointeur." : "Sélectionnez un clip de l’arrangement pour ouvrir ses actions."
        ToolTip.visible: (hovered || visualFocus) && !root.clipMenuOpen
        ToolTip.delay: 350
        ToolTip.text: Accessible.description
    }
    Ui.TrackContextMenu {
        id: trackMenu
        parent: root
        project: root.project
        onTrackCommand: (id, payload) => root.trackCommand(id, payload)
        onMuteRequested: trackId => root.command("track.mute", trackId, 0, 0)
        onManagerRequested: root.trackManagerRequested()
        onQuickEffectsRequested: (anchor, trackId) => root.quickEffectsRequested(anchor, trackId)
        onSharedChannelRequested: scope => root.sharedChannelRequested(scope)
    }
    Ui.StudioMenu {
        id: gridMenu
        parent: root
        objectName: "gridContextMenu"
        property var captured: null
        readonly property var target: captured && root.tracks.find(t => String(t.id) === captured.track)
        readonly property bool current: !!captured && root.visible && !root.gestureActive
                                        && captured.session === String(root.project.session) && captured.revision === String(root.project.revision)
                                        && (!captured.track || !!target)
        function openFor(track, start, at) {
            captured = {session: String(root.project.session), revision: String(root.project.revision),
                        track: track ? String(track.id) : "", start};
            if (current)
                popup(at.x, at.y);
        }
        onCurrentChanged: if (!current && visible)
            close()

        Ui.MenuHeading {
            text: gridMenu.target?.name || "Arrangement"
            glyph: "pointer"
            tint: gridMenu.target?.color || root.tokens.accent
            detail: gridMenu.current ? root.displayTime(gridMenu.captured.start, true) + " · " + root.clockText(gridMenu.captured.start) : ""
        }
        Ui.MenuAction {
            objectName: "gridContextSeek"
            text: "Placer la tête de lecture ici"
            glyph: "follow"
            enabled: gridMenu.current
            onTriggered: if (enabled)
                root.command("transport.seek", "", gridMenu.captured.start, 0)
        }
        Ui.MenuAction {
            objectName: "gridContextPaste"
            text: "Coller à cette position"
            detail: root.clipboardAvailable ? "Sur les pistes d’origine" : "Copier d’abord un ou plusieurs clips"
            glyph: "paste"
            enabled: gridMenu.current && root.clipboardAvailable
            onTriggered: if (enabled)
                root.groupAction("paste", [], gridMenu.captured.start)
        }
        Ui.MenuAction {
            objectName: "gridContextImport"
            shown: !gridMenu.target || gridMenu.target.kind === "Audio"
            text: "Importer de l’audio ici…"
            detail: !gridMenu.target ? "Une nouvelle piste par fichier" : gridMenu.target.frozen ? "Réactiver la piste gelée d’abord" : "Sur cette piste, à la suite"
            glyph: "folder"
            enabled: gridMenu.current && (!gridMenu.target || gridMenu.target.kind === "Audio") && !gridMenu.target?.frozen
            onTriggered: if (enabled)
                root.importAtRequested(gridMenu.captured.track, gridMenu.captured.session, gridMenu.captured.start)
        }
        Ui.MenuAction {
            objectName: "gridContextPattern"
            shown: gridMenu.target?.kind === "Instrument"
            text: "Créer un motif ici"
            detail: gridMenu.target?.frozen ? "Réactiver la piste gelée d’abord" : "Clip de notes de huit noires"
            glyph: "piano"
            enabled: gridMenu.current && gridMenu.target?.kind === "Instrument" && !gridMenu.target.frozen
            onTriggered: if (enabled)
                root.trackCommand("instrument.addClip", gridMenu.captured)
        }
        Ui.MenuDivider {}
        Ui.MenuAction {
            objectName: "gridContextAddTrack"
            text: "Ajouter une piste audio"
            glyph: "wave"
            enabled: gridMenu.current
            onTriggered: if (enabled)
                root.addTrackRequested()
        }
        Ui.MenuAction {
            objectName: "gridContextAddInstrument"
            text: "Ajouter un synthétiseur"
            glyph: "piano"
            enabled: gridMenu.current
            onTriggered: if (enabled)
                root.trackCommand("track.create_instrument", {
                    session: gridMenu.captured.session,
                    revision: gridMenu.captured.revision,
                    name: "Synthétiseur"
                })
        }
    }
    Ui.ClipContextMenu {
        id: clipMenu
        parent: root
        onSplitRequested: function (scope, offset) {
            root.command("clip.splitScoped", JSON.stringify(scope), offset, 0);
        }
        tokens: root.tokens
        project: root.project
        onAction: function (id, payload) {
            root.clipAction(id, payload);
        }
    }
    Item {
        x: root.headerWidth
        width: root.musicWidth
        height: root.musicBottom
        clip: true
        Repeater {
            model: root.markerFlags.length
            delegate: Item {
                id: flag
                required property int index
                readonly property var group: root.markerFlags[index]
                readonly property var marker: group?.marker
                readonly property var next: root.markerFlags[index + 1]?.marker
                objectName: marker ? "arrangementMarker_" + marker.id : ""
                visible: !!marker
                x: marker ? Math.round(marker.position * root.pixelsPerBeat - timeline.contentX) : 0
                width: Math.max(0, Math.min(166, (next ? next.position * root.pixelsPerBeat - timeline.contentX : parent.width) - x - 1))
                height: parent.height
                Accessible.role: Accessible.StaticText
                Accessible.name: !marker ? "" : group.count > 1
                    ? group.count + " repères de " + root.clockText(marker.position) + " à " + root.clockText(group.end)
                    : "Repère " + marker.name + " à " + root.clockText(marker.position)
                Rectangle {
                    y: 16
                    width: 1
                    height: parent.height - y
                    color: root.tokens.amber
                    opacity: 0.65
                }
                Rectangle {
                    y: 15
                    height: 13
                    width: Math.min(parent.width, markerTitle.implicitWidth + 8)
                    color: root.tokens.amber
                    radius: 2
                    HoverHandler { id: flagHover }
                    ToolTip.visible: flagHover.hovered && !root.gestureActive && !rulerSeek.pressed
                    ToolTip.delay: 450
                    ToolTip.text: flag.Accessible.name + (flag.group?.count > 1
                        ? "\nPremier repère · " + flag.marker.name + "\nCtrl+molette pour les séparer." : "")
                    Text {
                        id: markerTitle
                        x: 4
                        width: Math.max(0, parent.width - 8)
                        anchors.verticalCenter: parent.verticalCenter
                        text: !flag.marker ? "" : flag.group.count > 1 ? "×" + flag.group.count : flag.marker.name
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        font.pixelSize: 11
                        font.bold: true
                        color: root.tokens.well
                        Accessible.ignored: true
                    }
                }
            }
        }
        Rectangle {
            objectName: "playCursor"
            x: root.position * root.pixelsPerBeat - timeline.contentX
            width: 2
            height: parent.height
            color: root.tokens.accent
            Accessible.ignored: true
            Rectangle {
                z: -1
                x: -1
                y: root.rulerHeight
                width: 4
                height: parent.height - y
                color: root.tokens.well
                opacity: 0.8
            }
            Rectangle {
                x: -3
                y: root.rulerHeight - 10
                width: 8
                height: 8
                rotation: 45
                color: root.tokens.accent
            }
            Rectangle {
                x: -5
                y: root.rulerHeight - 11
                width: 12
                height: 5
                color: root.tokens.accent
            }
        }
        // A single overlay follows the real hit target. Moving across clip
        // handles never asks any lane canvas to repaint its audio data.
        Rectangle {
            readonly property var target: root.hoverClip
            readonly property bool leftEdge: root.hoverMode === "fadeIn" || root.hoverMode === "resizeLeft"
            readonly property bool corner: root.hoverMode === "fadeIn" || root.hoverMode === "fadeOut"
            readonly property real clipTop: target ? root.rulerHeight + target.trackIndex * root.rowHeight + 7 - timeline.contentY : 0
            visible: !root.clipMenuOpen && (corner || root.hoverMode === "resizeLeft" || root.hoverMode === "resizeRight" || root.hoverMode === "stretch")
            x: target ? target.clip.start * root.pixelsPerBeat - timeline.contentX + (leftEdge ? 0 : target.clip.length * root.pixelsPerBeat - width) : 0
            y: Math.max(root.rulerHeight, clipTop + (corner ? 0 : 14))
            width: root.handleWidth
            height: target ? Math.max(0, clipTop + (corner ? 14 : root.clipHeight(root.tracks[target.trackIndex])) - y) : 0
            radius: 2
            border.color: corner ? root.tokens.amber : root.tokens.accent
            color: Qt.alpha(border.color, 0.24)
            Accessible.ignored: true
        }
        Rectangle {
            objectName: "arrangementEditMarker"
            visible: root.markerBeat >= 0
            x: Math.round(root.markerBeat * root.pixelsPerBeat - timeline.contentX)
            width: 1
            height: parent.height
            color: editHint.valid ? root.tokens.amber : root.tokens.danger
            Accessible.ignored: true
        }
        Rectangle {
            objectName: "arrangementSnapGuide"
            readonly property real beat: root.snapGuide ? root.snapGuide.position : -1
            visible: beat >= 0
            x: Math.round(beat * root.pixelsPerBeat - timeline.contentX)
            width: 2
            height: parent.height
            color: root.tokens.success
            Accessible.role: Accessible.StaticText
            Accessible.name: root.snapGuide ? "Aligné sur " + root.snapGuide.label : ""
            Rectangle {
                x: -4
                width: 10
                height: 6
                color: root.tokens.success
            }
        }
        Rectangle {
            id: editHint
            objectName: "arrangementEditHint"
            readonly property var edit: root.previewEdit || root.bladeHint
            readonly property bool valid: !edit || edit.valid
            readonly property real pointerX: clipGesture.mouseX
            readonly property real pointerY: root.rulerHeight + clipGesture.mouseY
            visible: Boolean(edit)
            x: Math.max(1, Math.min(pointerX - width / 2, parent.width - width - 1))
            y: pointerY < root.rulerHeight + height + 12 ? Math.min(pointerY + 18, parent.height - height) : pointerY - height - 12
            width: Math.max(0, Math.min(parent.width - 2, hintLabel.implicitWidth + 18))
            height: 24
            color: root.tokens.well
            border.color: valid ? root.tokens.amber : root.tokens.danger
            radius: root.tokens.radius
            Label {
                id: hintLabel
                anchors.fill: parent
                anchors.leftMargin: 9
                anchors.rightMargin: 9
                verticalAlignment: Text.AlignVCenter
                text: {
                    if (!editHint.edit)
                        return "";
                    let at = editHint.valid && root.bladeMode ? " à " + root.clockText(editHint.edit.cursor) : "";
                    return editHint.edit.label + at + (root.snapGuide ? " · " + root.snapGuide.label : "");
                }
                textFormat: Text.PlainText
                elide: Text.ElideRight
                color: editHint.valid ? root.tokens.text : root.tokens.danger
                font.pixelSize: 12
            }
        }
    }
    MouseArea {
        id: clipGesture
        objectName: "clipGesture"
        x: root.headerWidth
        y: root.rulerHeight
        width: root.musicWidth
        height: root.musicHeight
        acceptedButtons: Qt.LeftButton | Qt.RightButton
        hoverEnabled: true
        preventStealing: true
        scrollGestureEnabled: false
        cursorShape: {
            let mode = root.gesture ? root.gesture.mode : root.hoverMode;
            if (root.previewEdit && !root.previewEdit.valid)
                return Qt.ForbiddenCursor;
            if (mode === "frozen")
                return Qt.PointingHandCursor;
            if (mode === "resizeLeft" || mode === "resizeRight" || mode === "stretch")
                return Qt.SizeHorCursor;
            if (mode === "fadeIn" || mode === "fadeOut")
                return mode === "fadeIn" ? Qt.SizeBDiagCursor : Qt.SizeFDiagCursor;
            if (root.bladeMode || mode === "rectangle")
                return Qt.CrossCursor;
            if (mode === "copy" || (mode === "move" && root.pointerModifiers & Qt.ControlModifier))
                return Qt.DragCopyCursor;
            return root.gestureActive ? Qt.ClosedHandCursor : (mode ? Qt.OpenHandCursor : Qt.ArrowCursor);
        }
        ToolTip.visible: !!root.hoverTake && !root.clipMenuOpen
        ToolTip.delay: 350
        ToolTip.text: root.hoverTake ? root.toolHint + (root.hoverTake.clip ? "\nPhase initiale " + root.clockText(root.hoverTake.phase) : "") + "\nÉditer la prise dans le lanceur" : ""
        onPressed: function (mouse) {
            root.pointerModifiers = mouse.modifiers;
            if (mouse.button === Qt.RightButton) {
                const found = root.hitClip(mouse.x + x, mouse.y + y);
                if (found) {
                    root.openClipMenu(found.clip.id, mouse.x + x, mouse.y + y, true);
                } else if (!root.takeAt(mouse.x, mouse.y)) {
                    const lane = Math.floor((timeline.contentY + mouse.y) / root.rowHeight);
                    gridMenu.openFor(root.tracks[lane], root.beatAt(mouse.x, mouse.modifiers), Qt.point(x + mouse.x, y + mouse.y));
                }
            } else {
                mouse.accepted = root.beginGesture(mouse.x + x, mouse.y + y, mouse.modifiers);
                if (!mouse.accepted)
                    root.forceActiveFocus();
            }
        }
        onPositionChanged: function (mouse) {
            root.pointerModifiers = mouse.modifiers;
            if (pressed && root.gestureActive && root.gesture.mode !== "rectangle")
                root.updateGesture(mouse.x + x, mouse.y + y, mouse.modifiers);
        }
        onReleased: function (mouse) {
            if (mouse.button === Qt.LeftButton && root.gestureActive) {
                if (root.gesture.mode === "rectangle") {
                    root.finishRectangle(mouse.x + x, mouse.y + y);
                    return;
                }
                root.updateGesture(mouse.x + x, mouse.y + y, mouse.modifiers);
                root.finishGesture();
            }
        }
        onDoubleClicked: function (mouse) {
            if (mouse.button === Qt.LeftButton && !root.bladeMode && !(mouse.modifiers & Qt.ControlModifier)) {
                root.cancelGesture();
                root.fitSelection();
            } else
                mouse.accepted = false;
        }
        onCanceled: root.cancelGesture()
        Rectangle {
            visible: !!root.gesture && root.gesture.mode === "rectangle"
            readonly property real startX: visible ? root.gesture.pointerX - root.headerWidth : 0
            readonly property real startY: visible ? root.gesture.pointerY - root.rulerHeight : 0
            readonly property real endX: Math.max(0, Math.min(clipGesture.width, clipGesture.mouseX))
            readonly property real endY: Math.max(0, Math.min(clipGesture.height, clipGesture.mouseY))
            x: Math.min(startX, endX)
            y: Math.min(startY, endY)
            width: Math.abs(endX - startX)
            height: Math.abs(endY - startY)
            color: Qt.alpha(root.tokens.accent, 0.14)
            border.color: root.tokens.accent
            Accessible.ignored: true
        }
    }
    // Exclude the fixed track names and vertical bar from the time scale.
    // An attached Flickable scrollbar would include both in its thumb size.
    Rectangle {
        anchors.bottom: parent.bottom
        width: root.width
        height: 24
        color: root.tokens.ruler
        component ViewStep: Ui.IconButton {
            property bool forward: false
            width: 28
            height: 24
            flat: true
            padding: 2
            horizontalPadding: 3
            iconName: forward ? "right" : "left"
            enabled: root.canFrame && (forward ? framing.following.length > 0 : framing.previous.length > 0)
            Accessible.name: forward ? "Vue suivante de l’arrangement" : "Vue précédente de l’arrangement"
            Accessible.description: "Retrouver le zoom et la position de la vue sans modifier le projet."
            ToolTip.visible: hovered || visualFocus
            ToolTip.delay: 350
            ToolTip.text: Accessible.name + "\n" + Accessible.description
            onClicked: {
                framing.restore(forward);
                if (!visualFocus || !enabled)
                    root.forceActiveFocus(Qt.MouseFocusReason);
            }
        }
        ViewStep {
            id: previousView
            objectName: "arrangementPreviousView"
        }
        ViewStep {
            id: nextView
            objectName: "arrangementNextView"
            x: previousView.width
            forward: true
        }
        Ui.Button {
            id: centerPlayhead
            objectName: "arrangementCenterPlayhead"
            x: nextView.x + nextView.width
            width: root.headerWidth - x
            height: parent.height
            padding: 1
            horizontalPadding: 3
            flat: true
            enabled: root.canFrame
            font.pixelSize: 11
            font.features: ({ "tnum": 1 })
            text: overview.containsMouse && !overview.dragging
                  ? root.clockText(overview.pointerBeat) + "  ·  " + root.displayTime(overview.pointerBeat, true)
                  : horizontalScroll.timeRange
            contentItem: Item {
                Ui.Icon {
                    id: centerIcon
                    visible: rangeLabel.implicitWidth + width + 4 <= parent.width
                    width: 14
                    height: 14
                    anchors.verticalCenter: parent.verticalCenter
                    name: "follow"
                    color: centerPlayhead.hovered || centerPlayhead.visualFocus ? root.tokens.accent : root.tokens.muted
                    Accessible.ignored: true
                }
                Text {
                    id: rangeLabel
                    x: centerIcon.visible ? centerIcon.width + 4 : 0
                    width: parent.width - x
                    anchors.verticalCenter: parent.verticalCenter
                    horizontalAlignment: Text.AlignHCenter
                    font: centerPlayhead.font
                    text: centerPlayhead.text
                    color: root.tokens.text
                    elide: Text.ElideRight
                    Accessible.ignored: true
                }
            }
            Accessible.name: "Centrer la vue sur la tête de lecture"
            Accessible.description: "Plage visible " + horizontalScroll.timeRange
            ToolTip.visible: hovered || visualFocus
            ToolTip.delay: 350
            ToolTip.text: Accessible.name + "\n" + Accessible.description
            onClicked: {
                root.revealMarker(root.position);
                if (!visualFocus)
                    root.forceActiveFocus(Qt.MouseFocusReason);
            }
        }
        ScrollBar {
            id: horizontalScroll
            objectName: "arrangementHorizontalScroll"
            x: root.headerWidth
            width: root.musicWidth
            height: parent.height
            clip: true
            orientation: Qt.Horizontal
            policy: ScrollBar.AlwaysOn
            interactive: false // The musical viewport owns the pointer below.
            padding: 0
            minimumSize: 0
            readonly property real extent: Math.max(1, width, timeline.contentWidth - root.headerWidth - verticalScroll.width)
            readonly property real beatScale: width * root.pixelsPerBeat / extent
            readonly property string timeRange: root.clockText(timeline.contentX / root.pixelsPerBeat) + "  –  "
                                                + root.clockText((timeline.contentX + width) / root.pixelsPerBeat)
            size: width / extent
            position: Math.max(0, Math.min(1 - size, timeline.contentX / extent))
            activeFocusOnTab: true
            Accessible.name: "Vue d’ensemble de l’arrangement"
            Accessible.description: "Plage visible " + timeRange + ". Flèches pour défiler, Page haut et bas pour zoomer. Entrée cadre tout le projet."
            Accessible.onIncreaseAction: root.navigate("view.scrollRight")
            Accessible.onDecreaseAction: root.navigate("view.scrollLeft")
            Keys.onReturnPressed: root.fitContent()
            onActiveFocusChanged: if (!activeFocus)
                overview.cancelNavigation()
            onExtentChanged: if (root.initialized)
                overview.cancelNavigation()
            onWidthChanged: if (root.initialized)
                overview.cancelNavigation()
            // Only project data and geometry invalidate the miniature.
            // Neither panning nor playback repaints its clips.
            background: null
            Canvas {
                id: mapCanvas
                z: -1
                anchors.fill: parent
                Accessible.ignored: true
                onWidthChanged: requestPaint()
                onHeightChanged: requestPaint()
                Connections {
                    target: root
                    function onProjectChanged() { mapCanvas.requestPaint(); }
                }
                Connections {
                    target: horizontalScroll
                    function onBeatScaleChanged() { mapCanvas.requestPaint(); }
                }
                onPaint: {
                    const ctx = getContext("2d");
                    if (!ctx || width <= 0 || height <= 0)
                        return;
                    const scale = horizontalScroll.beatScale;
                    const lanes = root.tracks;
                    const step = Math.min(7, (height - 6) / Math.max(1, lanes.length));
                    const top = (height - lanes.length * step) / 2;
                    const band = Math.max(1, Math.floor(step) - 1);
                    ctx.fillStyle = root.tokens.well;
                    ctx.fillRect(0, 0, width, height);
                    for (let i = 0; i < lanes.length; ++i) {
                        const track = lanes[i];
                        const y = Math.round(top + i * step);
                        ctx.fillStyle = track.color || root.tokens.accent;
                        ctx.globalAlpha = track.effectiveMute ? 0.3 : 0.75;
                        for (const clip of track.clips || [])
                            ctx.fillRect(Math.floor(clip.start * scale), y, Math.max(1, Math.floor(clip.length * scale)), band);
                        for (const region of track.regions || []) {
                            ctx.fillStyle = region.enabled ? root.tokens.success : root.tokens.muted;
                            ctx.fillRect(Math.floor(region.start * scale), y + band - 1, Math.max(1, Math.floor((region.end - region.start) * scale)), 1);
                        }
                    }
                    ctx.globalAlpha = 1;
                    ctx.fillStyle = root.tokens.amber;
                    for (const mark of root.markers)
                        ctx.fillRect(Math.floor(mark.position * scale), 0, 2, 5);
                    root.overviewPaints += 1;
                }
            }
            Canvas {
                id: mapSelection
                z: -1
                anchors.fill: parent
                Accessible.ignored: true
                onWidthChanged: requestPaint()
                onHeightChanged: requestPaint()
                Connections {
                    target: root
                    function onProjectChanged() { mapSelection.requestPaint(); }
                    function onSelectedIdsChanged() { mapSelection.requestPaint(); }
                }
                Connections {
                    target: horizontalScroll
                    function onBeatScaleChanged() { mapSelection.requestPaint(); }
                }
                onPaint: {
                    if (width <= 0 || height <= 0)
                        return;
                    const ctx = getContext("2d");
                    ctx.clearRect(0, 0, width, height);
                    const scale = horizontalScroll.beatScale;
                    const step = Math.min(7, (height - 6) / Math.max(1, root.tracks.length));
                    const top = (height - root.tracks.length * step) / 2;
                    ctx.fillStyle = root.tokens.text;
                    for (const id of root.selectedIds) {
                        const current = root.findClip(id);
                        if (current)
                            ctx.fillRect(Math.floor(current.clip.start * scale), Math.round(top + current.trackIndex * step), Math.max(2, Math.floor(current.clip.length * scale)), Math.max(2, Math.floor(step) - 1));
                    }
                }
            }
            contentItem: Rectangle {
                objectName: "arrangementOverviewWindow"
                color: Qt.alpha(root.tokens.accent, overview.dragging ? 0.25 : 0.1)
                border.color: overview.containsMouse || horizontalScroll.activeFocus ? root.tokens.text : root.tokens.accent
                border.width: horizontalScroll.visualFocus || overview.dragging ? 2 : 1
                Accessible.ignored: true
                Rectangle {
                    // A subpixel viewport remains visible at sample-scale zoom.
                    visible: parent.width < width
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: 3
                    height: parent.height
                    color: root.tokens.accent
                }
            }
            Rectangle {
                visible: root.loopLengthBeats > 0
                x: Math.floor(root.loopStartBeat * horizontalScroll.beatScale)
                width: Math.max(1, Math.ceil(root.loopLengthBeats * horizontalScroll.beatScale))
                height: 2
                color: root.tokens.amber
                Accessible.ignored: true
            }
            Rectangle {
                objectName: "arrangementOverviewCursor"
                x: Math.round(root.position * horizontalScroll.beatScale)
                width: 2
                height: parent.height
                color: root.tokens.accent
                Accessible.ignored: true
            }
            MouseArea {
                id: overview
                objectName: "arrangementOverview"
                anchors.fill: parent
                enabled: !root.gestureActive
                hoverEnabled: true
                preventStealing: true
                scrollGestureEnabled: false
                property bool dragging: false
                property var origin: null
                property real grabOffset: 0
                readonly property real pointerBeat: horizontalScroll.beatScale > 0 ? mouseX / horizontalScroll.beatScale : 0
                readonly property bool hitsWindow: Math.abs(mouseX - (horizontalScroll.position + horizontalScroll.size / 2) * width) <= Math.max(8, horizontalScroll.size * width / 2)
                cursorShape: dragging ? Qt.ClosedHandCursor : hitsWindow ? Qt.OpenHandCursor : Qt.PointingHandCursor
                ToolTip.visible: containsMouse && !pressed && !overviewNavigation.panning
                ToolTip.delay: 600
                ToolTip.text: "Cliquez pour centrer la vue, glissez pour défiler. Ctrl+molette zoome. Échap annule le glissement."
                function moveTo(x) {
                    if (dragging && width > 0)
                        root.clampScroll(x * horizontalScroll.extent / width - grabOffset, timeline.contentY);
                }
                function cancelNavigation() {
                    if (!dragging)
                        return;
                    dragging = false;
                    root.clampScroll(origin.beat * root.pixelsPerBeat, timeline.contentY);
                    origin = null;
                }
                onPressed: function (mouse) {
                    timeline.cancelFlick();
                    horizontalScroll.forceActiveFocus(Qt.MouseFocusReason);
                    root.navigationStarted();
                    origin = framing.capture();
                    grabOffset = hitsWindow ? mouse.x * horizontalScroll.extent / width - timeline.contentX : width / 2;
                    dragging = true;
                    moveTo(mouse.x);
                }
                onPositionChanged: mouse => moveTo(mouse.x)
                onReleased: function (mouse) {
                    if (!dragging)
                        return;
                    moveTo(mouse.x);
                    dragging = false;
                    framing.remember(origin);
                    origin = null;
                    root.navigationStarted();
                }
                onCanceled: cancelNavigation()
            }
            Ui.ViewportNavigation {
                id: overviewNavigation
                anchors.fill: parent
                navigationEnabled: !root.gestureActive && !overview.dragging
                onPanRequested: (dx, dy) => root.panBy(dx, dy)
                onZoomRequested: function (steps, x) {
                    root.zoomAtBeat(Math.pow(1.25, steps), x / horizontalScroll.beatScale, width / 2);
                }
            }
        }
    }
    Ui.ExternalAudioDropArea {
        // Last painted: handle musical navigation before Flickable consumes it.
        // Left/right clicks and file drops still reach the existing surfaces.
        Ui.ViewportNavigation {
            id: navigation
            objectName: "arrangementNavigation"
            anchors.fill: parent
            anchors.rightMargin: verticalScroll.width
            anchors.bottomMargin: horizontalScroll.height
            navigationEnabled: !root.gestureActive
            verticalZoomEnabled: true
            onNavigated: root.navigationStarted()
            onPanRequested: function (dx, dy) {
                root.panBy(dx, dy);
            }
            onZoomRequested: function (steps, x) {
                root.zoomAt(Math.pow(1.25, steps), x);
            }
            onVerticalZoomRequested: function (steps, y) {
                root.zoomLanes(steps, y);
            }
        }
        objectName: "arrangementAudioDrop"
        anchors.fill: parent
        tokens: root.tokens
        project: root.project
        targetAt: function (x, y) {
            return root.audioDropTarget(x, y);
        }
        requestImport: root.requestAudioImport
    }
}
