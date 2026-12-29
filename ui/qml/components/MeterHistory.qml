import QtQuick

// The owner survives scrolling and closing the console. Samples belong
// to the source ID and scope, never to the lifetime of a strip delegate.
QtObject {
    required property bool master
    property var meters: null
    property var last: null
    property var entries: Object.create(null)
    onMetersChanged: {
        const same = meters && last && meters.scope === last.scope;
        if (same && meters.serial === last.serial)
            return;
        const next = Object.create(null);
        const levels = meters ? (master ? {
                master: meters.master
            } : meters.tracks) : null;
        if (levels) {
            for (let id in levels) {
                const pair = levels[id];
                if (!pair || !Number.isFinite(pair[0]) || !Number.isFinite(pair[1]) || pair[0] < 0 || pair[1] < 0)
                    continue;
                const old = same && entries[id];
                if (old && old.left === pair[0] && old.right === pair[1] && old.peakLeft >= pair[0] && old.peakRight >= pair[1]) {
                    next[id] = old;
                    continue;
                }
                next[id] = {
                    left: pair[0],
                    right: pair[1],
                    peakLeft: Math.max(old ? old.peakLeft : 0, pair[0]),
                    peakRight: Math.max(old ? old.peakRight : 0, pair[1])
                };
            }
        }
        last = meters;
        entries = next;
    }
    function resetAll() {
        const next = Object.create(null);
        for (let id in entries) {
            const current = entries[id];
            next[id] = {left: current.left, right: current.right, peakLeft: 0, peakRight: 0};
        }
        entries = next;
    }
    function reset(id) {
        const current = entries[id];
        if (!current)
            return;
        const next = Object.assign(Object.create(null), entries);
        next[id] = {
            left: current.left,
            right: current.right,
            peakLeft: 0,
            peakRight: 0
        };
        entries = next;
    }
}
