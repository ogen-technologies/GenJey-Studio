pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "automationDialog"
    title: compact ? "" : "Automation"
    modal: false
    focus: true
    dim: false
    property bool compact: false
    closePolicy: Popup.CloseOnEscape
    width: Math.max(320, Math.min(900, parent.width - 40))
    height: compact ? 208 : Math.max(420, Math.min(650, parent.height - 40))
    x: Math.round((parent.width - width) / 2)
    y: compact ? 10 : Math.round((parent.height - height) / 2)
    font.pixelSize: tokens.fontSize

    required property var project
    required property var track
    required property var tokens
    required property string status
    property var gestureState: ({})
    property string selectedClip: ""
    property var owners: []
    property int ownerIndex: 0
    readonly property var owner: owners[ownerIndex] || ({})
    readonly property var pinned: (project.tracks || []).find(t => String(t.id) === capturedTrack) || null
    readonly property bool insert: !!owner.device
    readonly property bool local: !!owner.clip
    readonly property string targetParameter: insert ? owner.control.parameter : parameter
    readonly property string controlField: ({CutoffHz: "cutoff_hz", EqGainDb: "gain_db", ThresholdDb: "threshold_db", Mix: "mix"})[targetParameter] || targetParameter
    readonly property string parameterLabel: ({Gain: "Gain", Pan: "Panoramique", CutoffHz: "Coupure (Hz)", EqGainDb: "Gain EQ · bande 1 (dB)", ThresholdDb: "Seuil (dB)", Mix: "Dosage"})[targetParameter] || targetParameter
    readonly property string mixerKey: !armed || !capture.live || ending || local ? "" : insert ? "insert/" + owner.device + "/" + controlField : "track/" + capturedTrack + "/" + parameter
    property real playhead: 0
    property bool playing: false
    signal togglePlayback
    signal command(string id, string target, real first, real second)

    property string parameter: "Gain"
    property string capturedSession: ""
    property string capturedRevision: ""
    property string capturedTrack: ""
    property string capturedName: ""
    property bool loaded: false
    property bool gainDirty: false
    property bool panDirty: false
    readonly property bool dirty: gainDirty || panDirty
    property bool gainEnabled: true
    property bool panEnabled: true
    property string gainInterpolation: "Linear"
    property string panInterpolation: "Linear"
    property bool gainExists: false
    property bool panExists: false
    property int draftVersion: 0
    property int focusGeneration: 0
    property var activeEditor: null
    property int editingIndex: -1
    property string localStatus: ""
    readonly property var pointsModel: parameter === "Gain" ? gainPoints : panPoints
    readonly property bool curveEnabled: parameter === "Gain" ? gainEnabled : panEnabled
    readonly property string interpolation: parameter === "Gain" ? gainInterpolation : panInterpolation
    readonly property bool curveExists: parameter === "Gain" ? gainExists : panExists
    readonly property real minimum: insert ? owner.control.min : parameter === "Gain" ? 0 : -1
    readonly property real maximum: insert ? owner.control.max : parameter === "Gain" ? 4 : 1
    readonly property bool stale: loaded && (capturedSession !== String(project.session) || capturedRevision !== String(project.revision) || !pinned)
    readonly property int ticksPerBeat: 960000
    readonly property real lastTick: Math.round((local ? owner.length : Number(project.tempo || 120) * 60) * ticksPerBeat)
    readonly property int pointLimit: availablePoints()
    property bool replacing: false
    readonly property string validationMessage: replacing ? "" : validateDraft()
    readonly property bool editable: loaded && !replacing && !stale && !armed
    readonly property bool canApply: editable && capturedTrack !== "" && validationMessage === ""

    readonly property var modes: ["Read", "Touch", "Latch", "Write"]
    property string captureMode: "Read"
    property var capture: null
    property bool engaged: false
    property int serial: 0
    property bool ending: false
    property bool acknowledged: false
    readonly property bool live: armed && capture.live
    readonly property bool canWrite: canApply && !(local && owner.start === null) && !owner.bypassed
    readonly property real writeValue: writer.value
    readonly property bool armed: capture !== null
    readonly property bool writing: armed && playing && (captureMode === "Write" || engaged)

    ListModel {
        id: gainPoints
    }
    ListModel {
        id: panPoints
    }

    function number(text) {
        const value = String(text).trim();
        return value === "" ? NaN : Number(value.replace(",", "."));
    }
    function touch() {
        if (parameter === "Gain")
            gainDirty = true;
        else
            panDirty = true;
        localStatus = "";
        draftVersion++;
    }
    function targetOptions(current) {
        const choices = [{label: "Piste entière"}];
        if (!current || current.frozen)
            return choices;
        const effects = { LowPass: "Filtre", Drive: "Saturation", Delay: "Delay", Reverb: "Réverbération", Reverb2: "Reverb 2", ParametricEq: "EQ", MultiEq: "EQ · bande 1", Compressor: "Compresseur",
                          Space: "Space", PingPong: "Ping-pong", Chorus: "Chorus", Phaser: "Phaser" };
        const clips = (current.clips || []).concat((current.launcherSlots || []).map(s => s.clip)).filter(c => c && c.kind === "Audio");
        for (const clip of clips) {
            const here = String(clip.id) === selectedClip;
            const label = (here ? "Sélection · " : "") + (clip.start === null ? "Lanceur" : "Clip à " + Number(clip.start).toFixed(2)) + " · " + clip.displayName;
            const option = {clip:String(clip.id), start:clip.start, label:label, gain:clip.gain, length:clip.length};
            choices.splice(here ? 1 : choices.length, 0, option);
        }
        let index = 0;
        const firstInsert = choices[1] && choices[1].clip === selectedClip ? 2 : 1;
        let position = firstInsert;
        for (const fx of current.effects || []) {
            index++;
            if (fx.control)
                choices.splice(position++, 0, {
                    label: "FX " + index + " · " + effects[fx.program.kind] + (fx.bypassed ? " · bypass" : ""),
                    device: String(fx.id), control: fx.control, bypassed: fx.bypassed
                });
        }
        return choices;
    }
    function laneMatches(lane, which) {
        return lane.clip === owner.clip && lane.device === owner.device && lane.parameter === (insert ? owner.control.parameter : which);
    }
    function loadOwner(index) {
        if (armed || !owners[index])
            return;
        ownerIndex = index;
        parameter = "Gain";
        focusGeneration++;
        activeEditor = null;
        editingIndex = -1;
        replacing = true;
        loadCurve("Gain", gainPoints);
        if (!insert)
            loadCurve("Pan", panPoints);
        else
            panPoints.clear();
        replacing = false;
        gainDirty = false;
        panDirty = false;
        localStatus = "";
        draftVersion++;
        pointList.positionViewAtBeginning();
    }
    function initialValue(which) {
        if (insert)
            return owner.control.base;
        if (local)
            return which === "Gain" ? owner.gain : 0;
        const fallback = which === "Gain" ? 1 : 0;
        const value = pinned ? number(which === "Gain" ? pinned.gain : pinned.pan) : NaN;
        const low = which === "Gain" ? 0 : -1;
        const high = which === "Gain" ? 4 : 1;
        return Number.isFinite(value) && value >= low && value <= high ? value : fallback;
    }
    function loadCurve(which, model) {
        model.clear();
        const lane = pinned ? ((local || insert ? pinned.localAutomation : pinned.automation) || []).find(item => laneMatches(item, which)) : null;
        if (which === "Gain") {
            gainExists = !!lane;
            gainEnabled = lane ? lane.enabled : true;
            gainInterpolation = lane ? lane.interpolation : "Linear";
        } else {
            panExists = !!lane;
            panEnabled = lane ? lane.enabled : true;
            panInterpolation = lane ? lane.interpolation : "Linear";
        }
        if (lane) {
            for (const point of lane.points || []) {
                model.append({
                    pointId: String(point.id),
                    positionInput: String(point.position),
                    valueInput: String(point.value)
                });
            }
        } else if (pinned) {
            const value = String(initialValue(which));
            model.append({
                pointId: "",
                positionInput: "0",
                valueInput: value
            });
            model.append({
                pointId: "",
                positionInput: String(Math.min(4, lastTick / ticksPerBeat)),
                valueInput: value
            });
        }
    }
    function reload() {
        finishPass(false);
        loaded = false;
        focusGeneration++;
        activeEditor = null;
        editingIndex = -1;
        capturedSession = project.session === undefined ? "" : String(project.session);
        capturedRevision = project.revision === undefined ? "" : String(project.revision);
        capturedTrack = track ? String(track.id) : "";
        capturedName = track ? String(track.name) : "Aucune piste sélectionnée";
        owners = targetOptions(track);
        loadOwner(0);
        loaded = capturedSession !== "" && capturedRevision !== "" && capturedTrack !== "";
    }
    function availablePoints() {
        // The published lane at this address is replaced, not added twice.
        let lanes = 0;
        let available = 100000;
        let hidden = 0;
        for (const t of project.tracks || []) {
            for (const lane of (t.automation || []).concat(t.localAutomation || [])) {
                available -= Number(lane.hidden || 0);
                if (String(t.id) === capturedTrack && laneMatches(lane, parameter)) {
                    hidden = Number(lane.hidden || 0);
                    continue;
                }
                lanes++;
                available -= lane.points.length;
            }
        }
        return lanes >= 128 ? 0 : Math.max(0, Math.min(4096 - hidden, available));
    }
    function validateDraft() {
        // A single bounded scan on an edit; delegates never each scan the curve.
        const version = draftVersion;
        const model = pointsModel;
        if (!loaded || capturedTrack === "")
            return "Sélectionnez une piste puis rechargez l’éditeur.";
        if (model.count === 0)
            return "Ajoutez au moins un point, ou supprimez la courbe existante.";
        if (model.count > pointLimit)
            return "Limite du projet atteinte. Cette courbe peut contenir " + pointLimit + " points.";
        let previous = -1;
        for (let index = 0; index < model.count; index++) {
            const point = model.get(index);
            const position = number(point.positionInput);
            const value = number(point.valueInput);
            if (!Number.isFinite(position) || position < 0)
                return "Point " + (index + 1) + " : temps positif ou nul requis, en noires.";
            const tick = Math.round(position * ticksPerBeat);
            if (tick > lastTick)
                return "Point " + (index + 1) + (local ? " au-delà de la fin du clip." : " au-delà de la durée maximale d’une heure.");
            if (tick <= previous)
                return "Point " + (index + 1) + " : les temps doivent être distincts et croissants. Utilisez Trier.";
            if (!Number.isFinite(value) || value < minimum || value > maximum)
                return "Point " + (index + 1) + " : valeur attendue de " + minimum + " à " + maximum + ".";
            previous = tick;
        }
        return "";
    }
    function editPoint(index, role, text) {
        if (!editable || index < 0 || index >= pointsModel.count)
            return;
        pointsModel.setProperty(index, role, String(text));
        touch();
    }
    function addPoint() {
        if (!editable || pointsModel.count >= pointLimit)
            return;
        const last = pointsModel.count > 0 ? pointsModel.get(pointsModel.count - 1) : null;
        const position = last ? number(last.positionInput) : -1;
        const value = last ? number(last.valueInput) : initialValue(parameter);
        if (Math.round(position * ticksPerBeat) >= lastTick) {
            localStatus = "Avancez le dernier point avant d’en ajouter un autre.";
            return;
        }
        pointsModel.append({
            pointId: "",
            positionInput: String(Number.isFinite(position) ? Math.min(lastTick / ticksPerBeat, Math.max(0, position + 1)) : 0),
            valueInput: String(Number.isFinite(value) && value >= minimum && value <= maximum ? value : initialValue(parameter))
        });
        touch();
        pointList.currentIndex = pointsModel.count - 1;
        pointList.positionViewAtEnd();
        focusPoint(pointList.currentIndex, false);
    }
    function removePoint(index) {
        if (!editable || index < 0 || index >= pointsModel.count)
            return;
        pointsModel.remove(index);
        touch();
        pointList.currentIndex = Math.min(index, pointsModel.count - 1);
        focusList();
    }
    function focusList() {
        // A ListView is a focus scope: entering it alone restores its last
        // editor. Explicitly leave that editor before offering list shortcuts.
        focusGeneration++;
        const index = editingIndex;
        if (activeEditor)
            activeEditor.focus = false;
        activeEditor = null;
        editingIndex = -1;
        if (index >= 0 && index < pointsModel.count)
            pointList.currentIndex = index;
        pointList.forceActiveFocus();
    }
    function focusPoint(index, valueField) {
        if (index < 0 || index >= pointsModel.count)
            return;
        pointList.currentIndex = index;
        pointList.positionViewAtIndex(index, ListView.Contain);
        const generation = ++focusGeneration;
        Qt.callLater(function () {
            const item = pointList.itemAtIndex(index);
            if (root.visible && generation === root.focusGeneration && item)
                item.focusField(valueField);
        });
    }
    function sortPoints() {
        if (!editable)
            return;
        const sorted = [];
        for (let index = 0; index < pointsModel.count; index++) {
            const point = pointsModel.get(index);
            if (!Number.isFinite(number(point.positionInput))) {
                localStatus = "Corrigez les temps non numériques avant de trier.";
                return;
            }
            sorted.push({
                pointId: point.pointId,
                positionInput: point.positionInput,
                valueInput: point.valueInput
            });
        }
        sorted.sort((a, b) => number(a.positionInput) - number(b.positionInput));
        replacePoints(sorted);
    }
    function replacePoints(rows) {
        replacing = true;
        pointsModel.clear();
        for (const row of rows)
            pointsModel.append(row);
        replacing = false;
        touch();
    }

    // Work in integer BeatTime ticks. A pass never mutates the ListModel on
    // transport notifications. The original draft remains available to Read.
    function readAt(source, tick) {
        let low = 0;
        let high = source.length;
        while (low < high) {
            const mid = Math.floor((low + high) / 2);
            if (source[mid].tick <= tick)
                low = mid + 1;
            else
                high = mid;
        }
        const left = source[Math.max(0, low - 1)];
        if (low === 0 || low === source.length || interpolation === "Step")
            return left.value;
        const right = source[low];
        return left.value + (right.value - left.value) * (tick - left.tick) / (right.tick - left.tick);
    }
    function chooseMode(mode) {
        if (mode === captureMode)
            return;
        finishPass(true);
        if (mode === "Read" || !canWrite || armed)
            return;
        const tick = currentTick();
        if (!Number.isFinite(tick) || tick >= lastTick) {
            modePicker.currentIndex = 0;
            localStatus = local ? "Placez la tête avant la fin du clip." : "Placez la tête dans la première heure du projet.";
            return;
        }
        const source = [];
        for (let i = 0; i < pointsModel.count; i++) {
            const row = pointsModel.get(i);
            source.push({
                tick: Math.round(number(row.positionInput) * ticksPerBeat),
                value: number(row.valueInput),
                row: {
                    pointId: row.pointId,
                    positionInput: row.positionInput,
                    valueInput: row.valueInput
                }
            });
        }
        localStatus = "";
        focusGeneration++;
        activeEditor = null;
        editingIndex = -1;
        writer.value = readAt(source, tick);
        captureMode = mode;
        modePicker.currentIndex = modes.indexOf(mode);
        capture = {
            id: String(++serial),
            live: !!gestureState.ready,
            source: source,
            samples: [],
            head: tick,
            pending: null
        };
        if (live) {
            if (!sendGesture("automation.arm", {mode: mode})) {
                complete(false, status);
                return;
            }
            if (playing && mode === "Write")
                writerMoved();
        }
    }
    function currentTick() {
        return Math.max(0, Math.round((playhead - (local ? Number(owner.start) : 0)) * ticksPerBeat));
    }
    function sendGesture(id, fields = {}) {
        if (!live || stale)
            return false;
        acknowledged = false;
        command(id, JSON.stringify(Object.assign(scope(), {pass: capture.id}, fields)), 0, 0);
        return acknowledged;
    }
    function receiveGesture() {
        if (!live || gestureState.pass !== capture.id)
            return;
        if (gestureState.phase === "error") {
            finishPass(false, gestureState.message);
        } else if (gestureState.phase === "done") {
            capture.samples = gestureState.samples;
            capture.spacing = gestureState.spacing;
            sendGesture("automation.cancel");
            complete(true, "");
        } else if (!ending && !writer.pressed) {
            engaged = gestureState.value !== null && gestureState.value !== undefined;
            if (engaged)
                writer.value = gestureState.value;
        }
    }
    function mixerMoved(value) {
        if (live && playing && !ending) {
            writer.value = value;
            writerMoved();
        }
    }
    function releaseWriter() {
        if (!armed || ending || captureMode !== "Touch")
            return;
        engaged = false;
        if (live)
            sendGesture("automation.gesture");
    }
    function writerMoved() {
        if (!armed || !playing || ending)
            return;
        if (live) {
            engaged = true;
            if (!sendGesture("automation.gesture", {value: writer.value}))
                finishPass(false, status);
            return;
        }
        if (captureMode === "Latch")
            engaged = true;
        // A short click or keyboard step may fall between two UI updates.
        // Keep it for one interval, but never invent motion at a stationary head.
        const samples = capture.samples;
        if (captureMode === "Touch" && (!samples.length || samples[samples.length - 1].tick < capture.head))
            capture.pending = writer.value;
    }
    function advancePass() {
        const pass = capture;
        if (!pass || !playing || stale)
            return;
        if (live) {
            if (!ending && captureMode === "Touch" && !engaged)
                writer.value = readAt(pass.source, currentTick());
            return;
        }
        // Offline numerical rehearsal uses the observed cursor. Once armed,
        // never switch a native pass to the UI clock on a missing receipt.
        const tick = Number.isFinite(playhead) ? Math.min(lastTick, currentTick()) : NaN;
        if (!Number.isFinite(tick) || tick < pass.head) {
            finishPass(true, "Boucle ou retour de la tête.");
            return;
        }
        if (tick === pass.head)
            return;
        if (writing || pass.pending !== null) {
            const value = writing ? writer.value : pass.pending;
            const samples = pass.samples;
            const n = samples.length;
            const previous = samples[n - 1];
            if (!previous || previous.tick < pass.head) {
                samples.push({
                    tick: pass.head,
                    value: value,
                    start: true
                });
            } else if (!previous.start && previous.value === value && samples[n - 2].value === value) {
                // Retain both ends of a hold so a later move cannot turn it
                // into a ramp. Long stationary Latch and Write stay bounded.
                samples.pop();
            }
            samples.push({
                tick: tick,
                value: value,
                start: false
            });
            pass.pending = null;
            if (samples.length > pointLimit) {
                finishPass(false, "Limite de points atteinte. Passe abandonnée, brouillon conservé.");
                return;
            }
        } else {
            writer.value = readAt(pass.source, tick);
        }
        pass.head = tick;
        if (tick === lastTick)
            finishPass(true, "Durée maximale d’une heure atteinte.");
    }
    function mergePass(pass) {
        const source = pass.source;
        const samples = pass.samples;
        const rows = [];
        let cursor = 0;
        let end = -1;
        // Preserve untouched rows verbatim. Return points one source or
        // output frame outside a gesture restore linear slopes and plateaus.
        const spacing = pass.spacing || 1;
        function append(tick, value, keepEarlier) {
            while (cursor < source.length && source[cursor].tick < tick) {
                const previous = rows.length ? Math.round(number(rows[rows.length - 1].positionInput) * ticksPerBeat) : -spacing;
                if (keepEarlier && (!local || (source[cursor].tick <= tick - spacing && source[cursor].tick >= previous + spacing)))
                    rows.push(source[cursor].row);
                cursor++;
            }
            const match = cursor < source.length && source[cursor].tick === tick ? source[cursor++].row : null;
            rows.push(match && value === null ? match : {
                pointId: match ? match.pointId : "",
                positionInput: String(tick / ticksPerBeat),
                valueInput: String(value === null ? readAt(source, tick) : value)
            });
        }
        for (const sample of samples) {
            if (sample.start && sample.tick >= spacing && (end < 0 || sample.tick >= end + 2 * spacing)) {
                if (end >= 0)
                    append(end + spacing, null, false);
                if (end < 0 || sample.tick >= end + 3 * spacing)
                    append(sample.tick - spacing, null, true);
            }
            append(sample.tick, sample.value, sample.start);
            end = sample.tick;
        }
        if (end + spacing <= lastTick) {
            end += spacing;
            append(end, null, false);
        }
        while (cursor < source.length) {
            if (!local || source[cursor].tick >= end + spacing)
                rows.push(source[cursor].row);
            cursor++;
        }
        return rows;
    }
    function finishPass(keep, reason = "") {
        if (!armed)
            return;
        if (live && !stale) {
            if (keep) {
                if (ending)
                    return;
                ending = true;
                if (sendGesture("automation.end"))
                    return;
                reason = status;
                keep = false;
            }
            sendGesture("automation.cancel");
        }
        complete(keep, reason);
    }
    function complete(keep, reason) {
        const pass = capture;
        if (!pass)
            return;
        capture = null;
        ending = false;
        compact = false;
        engaged = false;
        captureMode = "Read";
        modePicker.currentIndex = 0;
        if (!keep || stale || !pass.samples.length) {
            localStatus = reason || (keep ? "Aucune saisie pendant la lecture." : "Passe abandonnée, brouillon conservé.");
            return;
        }
        const rows = mergePass(pass);
        if (rows.length > pointLimit) {
            localStatus = "La passe dépasse la limite de " + pointLimit + " points. Brouillon précédent conservé.";
            return;
        }
        replacePoints(rows);
        localStatus = (reason ? reason + " " : "") + "Passe ajoutée au brouillon. Vérifiez les points puis cliquez sur Appliquer.";
    }
    function setRead(value) {
        if (parameter === "Gain")
            gainEnabled = value;
        else
            panEnabled = value;
        touch();
    }
    function setInterpolation(value) {
        if (parameter === "Gain")
            gainInterpolation = value;
        else
            panInterpolation = value;
        touch();
    }
    function scope() {
        return {
            session: capturedSession,
            revision: capturedRevision,
            track: capturedTrack,
            parameter: targetParameter,
            clip: owner.clip,
            device: owner.device
        };
    }
    function applyDraft() {
        if (!canApply)
            return;
        const payload = scope();
        payload.enabled = curveEnabled;
        payload.interpolation = interpolation;
        payload.points = [];
        for (let index = 0; index < pointsModel.count; index++) {
            const point = pointsModel.get(index);
            payload.points.push({
                id: point.pointId === "" ? null : point.pointId,
                position: number(point.positionInput),
                value: number(point.valueInput)
            });
        }
        localStatus = "";
        command("automation.set", JSON.stringify(payload), 0, 0);
    }
    function removeCurve() {
        if (!editable || !curveExists)
            return;
        localStatus = "";
        command("automation.remove", JSON.stringify(scope()), 0, 0);
    }
    function acceptCommand(id) {
        // Only called after Rust synchronously accepts this scoped edit and
        // publishes its canonical revision. External edits still make us stale.
        if (id !== "automation.set" && id !== "automation.remove") {
            acknowledged = true;
            return;
        }
        if (!loaded || String(project.session) !== capturedSession || !pinned)
            return;
        focusGeneration++;
        activeEditor = null;
        editingIndex = -1;
        capturedRevision = String(project.revision);
        replacing = true;
        loadCurve(parameter, pointsModel);
        replacing = false;
        if (parameter === "Gain")
            gainDirty = false;
        else
            panDirty = false;
        draftVersion++;
        localStatus = id === "automation.remove" ? "Courbe supprimée ; autre brouillon conservé." : "Courbe appliquée ; autre brouillon conservé.";
    }
    function previewEnd() {
        const version = draftVersion;
        let end = local ? owner.length : 4;
        for (let index = 0; index < pointsModel.count; index++) {
            const position = number(pointsModel.get(index).positionInput);
            if (Number.isFinite(position))
                end = Math.max(end, position);
        }
        return end;
    }

    onOpened: {
        compact = false;
        reload();
    }
    onClosed: finishPass(false)
    onGestureStateChanged: if (live)
        Qt.callLater(receiveGesture)
    onStaleChanged: if (stale)
        finishPass(false)
    onPlayheadChanged: advancePass()
    onPlayingChanged: if (armed) {
        if (!playing)
            finishPass(true, "Lecture arrêtée.");
        else {
            const tick = currentTick();
            if (!Number.isFinite(tick) || tick >= lastTick)
                finishPass(false, "Départ hors de la plage de la courbe. Passe abandonnée.");
            else {
                capture.head = tick;
                if (live && captureMode === "Write")
                    writerMoved();
            }
        }
    }
    onDraftVersionChanged: preview.requestPaint()
    onParameterChanged: {
        finishPass(false);
        focusGeneration++;
        activeEditor = null;
        editingIndex = -1;
        // Qt6.10.2 can reuse a row with the new index but roles from the former
        // ListModel. Flush that pool at this model boundary only; scrolling
        // continues to recycle rows within each draft.
        pointList.reuseItems = false;
        pointList.model = null;
        pointList.model = parameter === "Gain" ? gainPoints : panPoints;
        pointList.forceLayout();
        pointList.reuseItems = true;
        pointList.positionViewAtBeginning();
        preview.requestPaint();
    }
    Shortcut {
        sequence: "Ctrl+Return"
        enabled: root.visible && root.canApply
        onActivated: root.applyDraft()
    }

    contentItem: ColumnLayout {
        spacing: Math.min(7, root.tokens.spacing)
        RowLayout {
            Layout.fillWidth: true
            Label {
                objectName: "automationTarget"
                Layout.fillWidth: true
                Layout.preferredWidth: 0
                text: root.capturedName + " · " + (root.compact ? root.parameterLabel : root.dirty || root.armed ? "brouillon" : "rév. " + root.capturedRevision)
                textFormat: Text.PlainText
                color: root.tokens.accent
                font.bold: true
                elide: Text.ElideRight
                Accessible.name: text
            }
            Ui.ComboBox {
                objectName: "automationOwner"
                Layout.preferredWidth: 244
                model: root.owners
                textRole: "label"
                currentIndex: root.ownerIndex
                enabled: !root.armed && !root.dirty && !root.stale
                onActivated: root.loadOwner(currentIndex)
                Accessible.name: "Cible de la courbe"
                Accessible.description: "Appliquez ou rechargez le brouillon avant de changer de cible."
                ToolTip.visible: hovered && !popup.visible
                ToolTip.delay: 600
                ToolTip.text: currentText
            }
            Ui.Button {
                objectName: "automationLearn"
                visible: root.live
                enabled: !root.ending
                text: root.gestureState.learning ? "Attente CC" : root.gestureState.cc || "Apprendre CC"
                highlighted: !!root.gestureState.learning || !!root.gestureState.cc
                onClicked: root.sendGesture(root.gestureState.learning || root.gestureState.cc ? "automation.unlearn" : "automation.learn")
                Accessible.description: "Apprendre le prochain contrôleur MIDI. Un second clic retire la liaison. En Touch le geste se termine après 250 ms sans mouvement."
                ToolTip.visible: hovered
                ToolTip.text: root.gestureState.cc ? "Retirer cette liaison MIDI" : "Envoyez un CC avec l’entrée MIDI active. En Touch, relâchement après 250 ms."
            }
            Ui.Button {
                objectName: "automationCompact"
                text: root.compact ? "Développer" : "Réduire"
                onClicked: root.compact = !root.compact
                Accessible.description: "Laisser les faders de la console visibles pendant la passe."
            }
        }
        RowLayout {
            visible: !root.compact
            Label {
                text: "Paramètre"
                color: root.tokens.muted
            }
            Ui.ComboBox {
                objectName: "automationParameter"
                Layout.preferredWidth: 150
                model: root.insert ? [root.parameterLabel] : ["Gain", "Panoramique"]
                enabled: !root.armed && !root.insert
                currentIndex: root.parameter === "Gain" ? 0 : 1
                onActivated: root.parameter = currentIndex === 0 ? "Gain" : "Pan"
                Accessible.name: "Paramètre automatisé, " + root.parameterLabel
                ToolTip.visible: hovered
                ToolTip.text: "Les brouillons Gain et Pan restent conservés séparément. Appliquer agit sur le paramètre affiché."
            }
            Ui.CheckBox {
                objectName: "automationRead"
                text: "Lire la courbe (Read)"
                checked: root.curveEnabled
                enabled: root.editable
                onToggled: root.setRead(checked)
                Accessible.description: "Activé : l’enveloppe remplace la valeur de base. Désactivé : bypass de la courbe, points conservés."
            }
            Item {
                Layout.fillWidth: true
            }
            Ui.ComboBox {
                objectName: "automationInterpolation"
                model: ["Linéaire", "Paliers"]
                currentIndex: root.interpolation === "Linear" ? 0 : 1
                enabled: root.editable
                onActivated: root.setInterpolation(currentIndex === 0 ? "Linear" : "Step")
                Accessible.name: "Interpolation entre les points, linéaire ou par paliers"
            }
        }
        Label {
            Layout.fillWidth: true
            visible: !root.compact
            text: {
                const help = root.insert ? root.parameterLabel + " de " + root.minimum + " à " + root.maximum + "." : root.parameter === "Gain" ? "Gain linéaire de 0 à 4. Le niveau d’origine vaut 1." : "Panoramique de −1 à +1. Le centre vaut 0.";
                if (root.local)
                    return help + " Temps en noires depuis le début du clip." + (root.owner.start === null ? " Saisie numérique dans le lanceur." : "");
                return help + " Temps en noires depuis le début du projet." + (root.owner.bypassed ? " Réactivez l’effet pour l’écouter." : "");
            }
            color: root.tokens.muted
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
        }
        RowLayout {
            Layout.fillWidth: true
            Label {
                text: "Saisie"
                color: root.tokens.muted
            }
            Ui.ComboBox {
                id: modePicker
                objectName: "automationMode"
                model: root.modes
                Layout.preferredWidth: 96
                enabled: !root.ending && (root.armed || root.canWrite)
                onActivated: root.chooseMode(currentText)
                Accessible.name: "Mode de saisie d’automation"
                Accessible.description: modeHint.text
            }
            Ui.Button {
                objectName: "automationPlayback"
                Layout.preferredWidth: 82
                text: root.playing ? "Pause" : "Lecture"
                onClicked: root.togglePlayback()
                Accessible.description: "La pause termine la passe sans appliquer le brouillon."
            }
            Ui.Slider {
                id: writer
                objectName: "automationWriter"
                Layout.fillWidth: true
                from: root.minimum
                to: root.maximum
                stepSize: root.targetParameter === "CutoffHz" ? 1 : 0.01
                activeFocusOnTab: true
                enabled: root.armed && !root.ending && (root.playing || root.captureMode === "Write")
                opacity: enabled ? 1 : 0.45
                onPressedChanged: {
                    if (root.armed && root.playing) {
                        if (pressed)
                            root.engaged = true;
                        else
                            root.releaseWriter();
                    }
                }
                onMoved: root.writerMoved()
                Accessible.name: "Saisir " + root.parameterLabel
                Accessible.description: modeHint.text + " Flèches gauche et droite par pas de " + stepSize + "."
            }
            Label {
                Layout.preferredWidth: 64
                text: root.armed ? writer.value.toFixed(root.targetParameter === "CutoffHz" ? 0 : 2) : "—"
                color: root.writing ? root.tokens.amber : root.tokens.text
                horizontalAlignment: Text.AlignHCenter
            }
            Ui.Button {
                objectName: "automationFinish"
                text: "Terminer"
                enabled: root.armed && !root.ending
                onClicked: root.finishPass(true)
                Accessible.description: "Retour à Read. Garder la passe dans le brouillon sans arrêter la lecture."
            }
            Ui.Button {
                objectName: "automationDiscard"
                text: "Abandonner"
                enabled: root.armed
                onClicked: root.finishPass(false)
                Accessible.description: "Abandonner la passe en cours et retrouver le brouillon précédent."
            }
        }
        Label {
            id: modeHint
            objectName: "automationWriteStatus"
            Layout.fillWidth: true
            readonly property string instruction: root.captureMode === "Touch" ? "Maintenez le curseur pour écrire. Relâchez pour revenir à la courbe." : root.captureMode === "Latch" ? "Touchez le curseur pour écrire. La dernière valeur reste maintenue jusqu’à la fin de la passe." : root.captureMode === "Write" ? "La valeur du curseur remplace toute la plage parcourue en lecture." : "Sélectionnez Touch, Latch ou Write pour saisir une passe pendant la lecture."
            text: root.ending ? "Attente du dernier accusé audio…" : root.armed ? (root.live ? root.writing ? "Écriture en direct" : "Armée" : "Hors connexion") + " · " + root.playhead.toFixed(3) + " noires · " + instruction : instruction
            color: root.writing ? root.tokens.amber : root.armed ? root.tokens.accent : root.tokens.muted
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            Accessible.name: text
        }
        Rectangle {
            Layout.fillWidth: true
            visible: !root.compact
            Layout.preferredHeight: root.height < 630 ? 50 : 80
            color: root.tokens.well
            border.color: root.tokens.border
            radius: root.tokens.radius
            Canvas {
                id: preview
                objectName: "automationPreview"
                anchors.fill: parent
                anchors.margins: 10
                Accessible.role: Accessible.Graphic
                Accessible.name: "Aperçu de la courbe " + root.parameter + ". Les points et valeurs sont disponibles dans la liste."
                onWidthChanged: requestPaint()
                onHeightChanged: requestPaint()
                onPaint: {
                    const ctx = getContext("2d");
                    ctx.clearRect(0, 0, width, height);
                    const pad = 22;
                    const w = Math.max(1, width - pad * 2);
                    const h = Math.max(1, height - 22);
                    ctx.lineWidth = 1;
                    ctx.strokeStyle = root.tokens.grid;
                    ctx.beginPath();
                    for (let grid = 0; grid <= 4; grid++) {
                        const x = pad + grid * w / 4;
                        ctx.moveTo(x, 0);
                        ctx.lineTo(x, h);
                    }
                    ctx.moveTo(pad, h);
                    ctx.lineTo(pad + w, h);
                    ctx.stroke();
                    ctx.fillStyle = root.tokens.muted;
                    ctx.font = "12px sans-serif";
                    ctx.fillText(String(root.maximum), 0, 12);
                    ctx.fillText(String(root.minimum), 0, h);
                    ctx.fillText("0", pad, height - 1);
                    ctx.textAlign = "right";
                    ctx.fillText(root.previewEnd().toFixed(2) + " noires", width, height - 1);
                    ctx.textAlign = "left";
                    if (root.validationMessage !== "" || root.pointsModel.count === 0)
                        return;
                    const yFor = value => h * (1 - (value - root.minimum) / (root.maximum - root.minimum));
                    const end = root.previewEnd();
                    const first = root.pointsModel.get(0);
                    let lastY = yFor(root.number(first.valueInput));
                    ctx.strokeStyle = root.curveEnabled ? root.tokens.accent : root.tokens.muted;
                    ctx.lineWidth = 2;
                    ctx.beginPath();
                    ctx.moveTo(pad, lastY);
                    // Domain cap is 4096: one bounded path, repainted only when
                    // this draft or viewport changes, never on the audio clock.
                    for (let index = 0; index < root.pointsModel.count; index++) {
                        const point = root.pointsModel.get(index);
                        const x = pad + root.number(point.positionInput) / end * w;
                        const y = yFor(root.number(point.valueInput));
                        if (root.interpolation === "Step")
                            ctx.lineTo(x, lastY);
                        ctx.lineTo(x, y);
                        lastY = y;
                    }
                    ctx.lineTo(pad + w, lastY);
                    ctx.stroke();
                }
            }
        }
        RowLayout {
            visible: !root.compact
            Layout.fillWidth: true
            Label {
                Layout.fillWidth: true
                text: root.pointsModel.count + " / " + root.pointLimit + " points · Ctrl+↑/↓ : point précédent/suivant"
                color: root.tokens.muted
                textFormat: Text.PlainText
                elide: Text.ElideRight
            }
            Ui.Button {
                objectName: "automationNavigate"
                text: "Liste clavier"
                enabled: root.editable && root.pointsModel.count > 0
                onClicked: root.focusList()
                Accessible.description: "Quitter la saisie : flèches, Début, Fin et pages naviguent dans les points. Entrée ouvre la saisie du point sélectionné."
            }
            Ui.Button {
                objectName: "automationSortPoints"
                text: "Trier par temps"
                enabled: root.editable && root.pointsModel.count > 1
                onClicked: root.sortPoints()
                Accessible.description: "Réordonne le brouillon sans modifier les identités ou les valeurs. Les temps identiques restent à corriger."
            }
            Ui.Button {
                objectName: "automationAddPoint"
                text: "+ Point"
                enabled: root.editable && root.pointsModel.count < root.pointLimit
                onClicked: root.addPoint()
                Accessible.name: "Ajouter un point au brouillon d’automation"
            }
        }
        Rectangle {
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: !root.compact
            Layout.minimumHeight: 108
            color: root.tokens.well
            border.color: root.tokens.border
            radius: root.tokens.radius
            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 6
                spacing: 4
                RowLayout {
                    Layout.fillWidth: true
                    Label {
                        Layout.preferredWidth: 42
                        text: "Point"
                        color: root.tokens.muted
                    }
                    Label {
                        Layout.fillWidth: true
                        text: "Temps · noires"
                        color: root.tokens.muted
                    }
                    Label {
                        Layout.fillWidth: true
                        text: root.parameterLabel + " · " + root.minimum + " à " + root.maximum
                        color: root.tokens.muted
                    }
                    Item {
                        Layout.preferredWidth: 96
                    }
                }
                ListView {
                    id: pointList
                    objectName: "automationPointList"
                    enabled: !root.armed
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    reuseItems: true
                    activeFocusOnTab: true
                    keyNavigationEnabled: true
                    keyNavigationWraps: false
                    spacing: 4
                    model: gainPoints
                    onModelChanged: Qt.callLater(function () {
                        pointList.forceLayout();
                        pointList.currentIndex = 0;
                        pointList.positionViewAtBeginning();
                    })
                    boundsBehavior: Flickable.StopAtBounds
                    Accessible.role: Accessible.List
                    Accessible.name: "Points d’automation : flèches pour sélectionner, Entrée pour modifier, Suppr pour retirer. Contrôle et flèches haut ou bas naviguent pendant la saisie."
                    WheelHandler {
                        target: null
                        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
                        onWheel: function (event) {
                            if (event.modifiers !== Qt.NoModifier || (event.pixelDelta.y === 0 && event.angleDelta.y === 0)) {
                                event.accepted = false;
                                return;
                            }
                            const dy = event.pixelDelta.y !== 0 ? -event.pixelDelta.y : -event.angleDelta.y / 120 * 48;
                            pointList.cancelFlick();
                            pointList.contentY = Math.max(0, Math.min(Math.max(0, pointList.contentHeight - pointList.height), pointList.contentY + dy));
                            event.accepted = true;
                        }
                    }
                    Keys.onPressed: function (event) {
                        if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                            root.focusPoint(Math.max(0, currentIndex), false);
                        } else if (event.key === Qt.Key_Delete) {
                            root.removePoint(currentIndex);
                        } else if (event.key === Qt.Key_PageUp || event.key === Qt.Key_PageDown) {
                            const step = Math.max(1, Math.floor(height / 38));
                            currentIndex = Math.max(0, Math.min(count - 1, currentIndex + (event.key === Qt.Key_PageUp ? -step : step)));
                            positionViewAtIndex(currentIndex, ListView.Contain);
                        } else if (event.key === Qt.Key_Home || event.key === Qt.Key_End) {
                            currentIndex = event.key === Qt.Key_Home ? 0 : count - 1;
                            if (event.key === Qt.Key_Home)
                                positionViewAtBeginning();
                            else
                                positionViewAtEnd();
                        } else {
                            event.accepted = false;
                            return;
                        }
                        event.accepted = true;
                    }
                    ScrollBar.vertical: Ui.ScrollBar {
                        id: pointScroll
                    }
                    delegate: RowLayout {
                        id: pointRow
                        required property int index
                        required property string pointId
                        required property string positionInput
                        required property string valueInput
                        // User text is kept in the draft model. Pooled editors
                        // must reload it when their role or parameter changes.
                        function reloadFields() {
                            pointPosition.text = positionInput;
                            pointValue.text = valueInput;
                        }
                        ListView.onReused: reloadFields()
                        width: pointList.width - (pointScroll.visible ? pointScroll.width + 6 : 0)
                        height: 34
                        spacing: 6
                        Accessible.role: Accessible.ListItem
                        Accessible.name: "Point " + (index + 1) + ", temps " + positionInput + " noires, valeur " + valueInput
                        Accessible.selected: pointPosition.activeFocus || pointValue.activeFocus || (pointList.activeFocus && pointList.currentIndex === index)
                        function focusField(valueField) {
                            if (valueField)
                                pointValue.forceActiveFocus();
                            else
                                pointPosition.forceActiveFocus();
                        }
                        function moveFocus(event, valueField) {
                            if ((event.modifiers & Qt.ControlModifier) && (event.key === Qt.Key_Up || event.key === Qt.Key_Down)) {
                                root.focusPoint(index + (event.key === Qt.Key_Up ? -1 : 1), valueField);
                                event.accepted = true;
                            } else {
                                event.accepted = false;
                            }
                        }
                        Label {
                            Layout.preferredWidth: 42
                            text: String(pointRow.index + 1)
                            color: pointPosition.activeFocus || pointValue.activeFocus || (pointList.activeFocus && pointList.currentIndex === pointRow.index) ? root.tokens.accent : root.tokens.muted
                            Accessible.name: "Point " + text + (pointRow.pointId === "" ? ", nouveau" : ", identifiant " + pointRow.pointId)
                        }
                        Ui.TextField {
                            id: pointPosition
                            objectName: "automationPointPosition_" + pointRow.index
                            Layout.fillWidth: true
                            Binding {
                                target: pointPosition
                                property: "text"
                                value: pointRow.positionInput
                            }
                            enabled: root.loaded && !root.stale
                            inputMethodHints: Qt.ImhFormattedNumbersOnly
                            onTextEdited: root.editPoint(pointRow.index, "positionInput", text)
                            Keys.onPressed: event => pointRow.moveFocus(event, false)
                            onActiveFocusChanged: if (activeFocus) {
                                root.activeEditor = pointPosition;
                                root.editingIndex = pointRow.index;
                                pointList.positionViewAtIndex(pointRow.index, ListView.Contain);
                            }
                            Accessible.name: "Temps du point " + (pointRow.index + 1) + " en noires"
                            Accessible.description: "Position positive ou nulle depuis le début du " + (root.local ? "clip" : "projet") + ". Virgule ou point décimal."
                        }
                        Ui.TextField {
                            id: pointValue
                            objectName: "automationPointValue_" + pointRow.index
                            Layout.fillWidth: true
                            Binding {
                                target: pointValue
                                property: "text"
                                value: pointRow.valueInput
                            }
                            enabled: root.loaded && !root.stale
                            inputMethodHints: Qt.ImhFormattedNumbersOnly
                            onTextEdited: root.editPoint(pointRow.index, "valueInput", text)
                            Keys.onPressed: event => pointRow.moveFocus(event, true)
                            onActiveFocusChanged: if (activeFocus) {
                                root.activeEditor = pointValue;
                                root.editingIndex = pointRow.index;
                                pointList.positionViewAtIndex(pointRow.index, ListView.Contain);
                            }
                            Accessible.name: "Valeur " + root.parameter + " du point " + (pointRow.index + 1)
                            Accessible.description: "Valeur de " + root.minimum + " à " + root.maximum + ". Virgule ou point décimal."
                        }
                        Ui.Button {
                            objectName: "automationRemovePoint_" + pointRow.index
                            Layout.preferredWidth: 90
                            text: "Retirer"
                            enabled: root.loaded && !root.stale
                            onClicked: root.removePoint(pointRow.index)
                            Accessible.name: "Retirer le point " + (pointRow.index + 1) + " du brouillon"
                        }
                    }
                }
            }
        }
        Label {
            objectName: "automationValidation"
            Layout.fillWidth: true
            visible: !root.compact
            text: root.stale ? "Le projet a changé. Rechargez le brouillon avant d’appliquer ou de supprimer." : root.validationMessage !== "" ? root.validationMessage : root.dirty ? "Appliquez ou rechargez les brouillons avant de changer de cible." : !root.curveEnabled ? "Lecture désactivée. Les points sont conservés." : root.gestureState.ready ? "Les gestes sont audibles en direct. Appliquer enregistre la courbe en une seule modification." : "Le moteur audio est indisponible. Appliquer enregistre le brouillon en une seule modification."
            color: root.stale || root.validationMessage !== "" ? root.tokens.amber : root.tokens.muted
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            Accessible.name: text
        }
        Label {
            objectName: "automationStatus"
            Layout.fillWidth: true
            Layout.maximumHeight: 44
            text: root.localStatus !== "" ? root.localStatus : root.status
            visible: text !== "" && !root.compact
            color: root.tokens.muted
            textFormat: Text.PlainText
            maximumLineCount: 2
            wrapMode: Text.Wrap
            elide: Text.ElideRight
            Accessible.name: text
        }
        RowLayout {
            Layout.fillWidth: true
            Ui.Button {
                objectName: "automationRemoveCurve"
                text: "Supprimer la courbe"
                visible: !root.compact
                enabled: root.editable && root.curveExists
                onClicked: root.removeCurve()
                Accessible.description: "Une commande annulable pour le paramètre affiché. Rétablit la valeur de base, sans supprimer l’autre courbe."
            }
            Ui.Button {
                objectName: "automationReload"
                text: "Recharger"
                visible: !root.compact
                enabled: !!root.track && !root.armed
                onClicked: root.reload()
                Accessible.description: "Abandonne les deux brouillons et recharge la piste actuellement sélectionnée depuis le projet."
            }
            Item {
                Layout.fillWidth: true
            }
            Ui.Button {
                objectName: "automationClose"
                text: "Fermer"
                onClicked: root.close()
                Accessible.description: "Fermer sans appliquer les modifications restantes. Échap."
            }
            Ui.Button {
                objectName: "automationApply"
                text: "Appliquer"
                accent: true
                enabled: root.canApply
                onClicked: root.applyDraft()
                Accessible.description: "Une transaction annulable pour le paramètre affiché. Contrôle Entrée."
                ToolTip.visible: hovered
                ToolTip.text: "Appliquer " + root.parameterLabel + " · Ctrl+Entrée"
            }
        }
    }
}
