import QtQuick

// A single owner for transient listening in this window. Project data always
// comes from the Rust projection. Keep only the selected IDs and gesture address.
QtObject {
    id: root
    required property var project
    required property var session
    required property var gestureState
    required property bool armed
    readonly property string generation: String(project.session)
    readonly property string revision: String(project.revision)
    readonly property string selection: session.selected_track + "/" + session.selected
    readonly property bool ready: session.playing && gestureState.previewReady === true && !armed
    readonly property string deviceId: selectedDevice(trackById(session.selected_track))
    property var selectedIds: ({})
    property int serial: 0
    property var request: null
    property bool live: false
    readonly property bool confirmed: live && !!request && gestureState.previewToken === request.token
    signal aborted(string token)

    // One observer for both windows. The full editor takes priority if the
    // detached mixer is looking at a different insert.
    property string editorEq: ""
    property string rackEq: ""
    readonly property string observedEq: session.playing ? editorEq || rackEq : ""
    property var spectrum: null
    property int emptyFrames: 0
    onObservedEqChanged: {
        spectrum = null;
        emptyFrames = 0;
        if (session)
            session.eq_spectrum(observedEq);
    }
    readonly property Timer spectrumTimer: Timer {
        interval: 48
        running: !!root.observedEq
        repeat: true
        onTriggered: {
            const data = root.session.eq_spectrum(root.observedEq);
            if (data) {
                root.spectrum = JSON.parse(data);
                root.emptyFrames = 0;
            } else if (++root.emptyFrames >= 6) {
                root.spectrum = null;
            }
        }
    }

    function trackById(id) {
        return (project.tracks || []).find(t => String(t.id) === String(id));
    }
    function selectedDevice(track) {
        if (!track || !track.effects.length)
            return "";
        const id = selectedIds[track.id];
        return track.effects.some(e => String(e.id) === id) ? id : String(track.effects[track.effects.length - 1].id);
    }
    function selectInsert(trackId, deviceId) {
        const track = trackById(trackId);
        const id = String(deviceId);
        if (!track || !track.effects.some(e => String(e.id) === id) || selectedIds[trackId] === id)
            return;
        const next = Object.assign({}, selectedIds);
        next[trackId] = id;
        selectedIds = next;
    }
    function selectAdded(trackId, previousSize) {
        const track = trackById(trackId);
        if (track && track.effects.length > previousSize)
            selectInsert(trackId, track.effects[track.effects.length - 1].id);
    }

    function reading(track, parameter, insert) {
        if (!track)
            return false;
        const lanes = insert ? track.localAutomation : track.automation;
        return (lanes || []).some(lane => lane.enabled && lane.parameter === parameter
            && (!insert || String(lane.device) === String(insert.id)));
    }
    function eligible(track, parameter, insert) {
        return ready && !!track && !!parameter && !reading(track, parameter, insert)
            && (!insert || (!track.frozen && !insert.bypassed && parameter === insert.control.parameter));
    }
    function hint(track, parameter, insert) {
        if (track && track.frozen && insert)
            return "Piste gelée · Consultation seule";
        if (armed)
            return "Passe d’automation armée";
        if (insert && insert.bypassed)
            return "Bypass · Effet désactivé";
        if (reading(track, parameter, insert))
            return "Read · La courbe prime sur la valeur de base";
        if (!eligible(track, parameter, insert))
            return "Réglage au relâchement";
        const same = request && request.track === String(track.id) && request.parameter === parameter
            && request.device === (insert ? String(insert.id) : undefined);
        if (same)
            return confirmed ? "Écoute en direct" : live ? "Écoute en attente" : "Réglage au relâchement";
        return "Écoute directe disponible";
    }

    function dispatch(address, phase, value, eq) {
        const payload = Object.assign({}, address, {phase});
        if (eq)
            payload.eq = eq;
        if (phase !== "cancel")
            payload.value = value;
        return session.dispatch_checked("mix.gesture", JSON.stringify(payload), 0, 0);
    }
    // A non-live gesture still owns a token. It can only invoke the caller's
    // normal command on release. Failed previews never fall back to a write.
    function begin(track, parameter, value, insert, eq) {
        if (!track || armed || !Number.isFinite(value) || (insert && track.frozen))
            return "";
        abort();
        const address = {session: generation, revision, track: String(track.id), parameter, token: String(++serial)};
        if (insert) {
            address.device = String(insert.id);
            selectInsert(address.track, address.device);
        }
        request = address;
        live = eligible(track, parameter, insert);
        if (live && !dispatch(address, "begin", value, eq)) {
            abort();
            return "";
        }
        return request ? address.token : "";
    }
    function update(token, value, eq) {
        if (!request || request.token !== token)
            return false;
        if (!Number.isFinite(value) || (live && !dispatch(request, "update", value, eq))) {
            abort();
            return false;
        }
        return !!request;
    }
    function commit(token, value, fallback) {
        if (!request || request.token !== token)
            return false;
        if (!Number.isFinite(value) || armed || request.session !== generation || request.revision !== revision) {
            abort();
            return false;
        }
        const address = request;
        const listening = live;
        // A successful dispatch refreshes project.revision synchronously. Take
        // the token out of the cancellation path before Rust performs the edit.
        request = null;
        live = false;
        if (!listening)
            return fallback() !== false;
        if (dispatch(address, "commit", value))
            return true;
        dispatch(address, "cancel");
        return false;
    }
    function cancel(token) {
        if (!request || request.token !== token)
            return;
        const address = request;
        const listening = live;
        request = null;
        live = false;
        if (listening && address.session === generation && address.revision === revision)
            dispatch(address, "cancel");
    }
    function abort() {
        if (!request)
            return;
        const token = request.token;
        cancel(token);
        aborted(token);
    }
    onGenerationChanged: {
        abort();
        selectedIds = {};
    }
    onRevisionChanged: abort()
    onSelectionChanged: abort()
    onArmedChanged: if (armed) abort()
    onReadyChanged: if (live && !ready) abort()
    onGestureStateChanged: if (live && request && gestureState.previewRejected === request.token) abort()
}
