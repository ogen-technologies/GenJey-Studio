import QtQuick

// A view has a single coalesced request. Replies are small independent batches.
// The project, transport, selection and undo stack never own these buffers.
Timer {
    id: view
    objectName: name + "Waves"
    required property string name
    required property var session
    required property var project
    signal collecting(var targets)
    required property bool shown
    property int serial: 0
    property int completions: 0
    property var visibleTiles: ({})
    property var pending: ({})
    property string lastRequest: ""
    property string generation: String(project.session || "")
    signal ready(var lanes)
    interval: 24
    onTriggered: updateView()
    onShownChanged: {
        if (!shown)
            lastRequest = "";
        schedule();
    }
    onProjectChanged: schedule()
    onGenerationChanged: {
        pending = {};
        visibleTiles = {};
        lastRequest = "";
        schedule();
    }
    function schedule() {
        if (!running)
            start();
    }
    function key(clip) {
        return [generation, clip.asset, clip.waveOffset, clip.clipFrames, clip.reverse].join("/");
    }
    function get(clip) {
        // Batches are inserted in place to avoid copying all the other peaks.
        // Reading completions also refreshes labels bound to the current tile.
        if (!completions)
            return null;
        const item = clip && visibleTiles[clip.id];
        return item && item.source === key(clip) ? item : null;
    }
    // Pixel density affects the level but not the source clock. Page the
    // requested edges so small pans can reuse the previous window immediately.
    function request(clip, start, end, frameDensity, lane) {
        if (!clip || clip.sourceKind !== "Audio" || !clip.clipFrames || !(end > start) || !(frameDensity > 0))
            return null;
        const from = Math.max(0, Math.floor(start));
        const to = Math.min(clip.clipFrames, Math.ceil(end));
        if (to <= from)
            return null;
        const level = Math.max(0, Math.floor(Math.log2(frameDensity)), Math.ceil(Math.log2((to - from) / 7680)));
        const step = Math.pow(2, Math.min(30, level));
        const page = step * 128;
        return {id: String(clip.id), source: key(clip), asset: clip.asset, lane: lane, step: step,
                from: Math.floor(from / page) * page,
                to: Math.min(clip.clipFrames, Math.ceil(to / page) * page)};
    }
    function updateView() {
        if (!generation || project.revision === undefined)
            return;
        const targets = [];
        if (shown)
            collecting(targets);
        const keep = {};
        const wanted = {};
        const groups = new Map();
        const revision = String(project.revision);
        let count = 0;
        for (const t of targets)
            count += Math.ceil((t.to - t.from) / t.step);
        // Pathological fully overlapping edits get a common coarser level.
        const factor = Math.pow(2, Math.max(0, Math.ceil(Math.log2(Math.max(1, count / 131072)))));
        for (const t of targets)
            t.step = Math.min(1073741824, t.step * factor);
        // Compare the entire viewport. A partially answered batch must not
        // restart while panning inside the same source pages.
        const signature = revision + "/" + JSON.stringify(targets);
        if (lastRequest === signature)
            return;
        lastRequest = signature;
        for (const t of targets) {
            const old = visibleTiles[t.id];
            if (old && old.source === t.source) {
                keep[t.id] = old;
                if (!old.failed && old.step === t.step && old.from <= t.from && old.to >= t.to)
                    continue;
            }
            wanted[t.id] = t;
            // Keep each media file hot when many edits alternate sources.
            if (!groups.has(t.asset))
                groups.set(t.asset, []);
            groups.get(t.asset).push({id:t.id, from:t.from, to:t.to, width:Math.ceil((t.to - t.from) / t.step), step:t.step});
        }
        const items = [];
        for (const group of groups.values())
            items.push(...group);
        visibleTiles = keep;
        const cancel = Object.keys(pending).length > 0;
        pending = wanted;
        if (!items.length && !cancel)
            return;
        ++serial;
        if (!session.request_wave_views(JSON.stringify({session:generation, revision:revision, view:name, serial:serial, items:items}))) {
            accept({session:generation, revision:revision, serial:serial,
                    items:items.map(t => ({id:t.id, failed:true}))});
        }
    }
    function accept(batch) {
        if (batch.serial !== serial || batch.session !== generation || batch.revision !== String(project.revision) || !shown)
            return;
        const lanes = {};
        for (const item of batch.items) {
            const t = pending[item.id];
            if (!t)
                continue;
            item.source = t.source;
            visibleTiles[item.id] = item;
            delete pending[item.id];
            lanes[t.lane] = true;
        }
        if (Object.keys(lanes).length) {
            ++completions;
            ready(lanes);
        }
    }
}
