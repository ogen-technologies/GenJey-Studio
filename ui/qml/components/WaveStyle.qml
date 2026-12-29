import QtQuick

// All heights refer to source full scale. These options never reach the mixer.
QtObject {
    id: style
    property int magnification: 1
    property string channels: "auto"
    property bool energy: true
    signal invalidated()
    onMagnificationChanged: invalidated()
    onChannelsChanged: invalidated()
    onEnergyChanged: invalidated()

    function restore(p) {
        magnification = p && [1, 2, 4, 8].includes(p.scale) ? p.scale : 1;
        channels = p && ["split", "combined"].includes(p.channels) ? p.channels : "auto";
        energy = !p || p.energy !== false;
    }
    function split(count, height) {
        return count === 2 && (channels === "split" || (channels === "auto" && height >= 56));
    }
    // A tile starts on the immutable media raster. Its first cell may start
    // before the clip. Crop it in place instead of stretching it to fit.
    function draw(ctx, ink, clip, tile, origin, span, top, height, left, right) {
        left = Math.max(left, origin);
        right = Math.min(right, origin + span);
        if (!(right > left && height > 0))
            return;
        const detailed = tile && !tile.failed && tile.points.length > 0;
        const stereo = clip.waveChannels === 2;
        const separate = detailed && split(clip.waveChannels, height);
        const bands = separate ? 2 : 1;
        const band = height / bands;
        const color = Qt.tint(ink, "#58ffffff");
        const amp = Math.max(1, band * .5 - 2);
        const scale = amp * magnification;
        const limit = v => Math.max(-amp, Math.min(amp, v * scale));
        const frameWidth = span / Math.max(1, clip.clipFrames || 1);
        ctx.save();
        ctx.beginPath();
        ctx.rect(left, top, right - left, height);
        ctx.clip();
        for (let lane = 0; lane < bands; ++lane) {
            const middle = top + (lane + .5) * band;
            ctx.fillStyle = Qt.alpha(color, .31);
            ctx.fillRect(left, Math.floor(middle), right - left, 1);
            if (detailed && tile.step === 1) {
                // In combined mode trace both channels. A sum would erase
                // anti-phase stereo. No interpolation of aggregated peaks.
                const lastChannel = !separate && stereo ? 1 : lane;
                for (let ch = lane; ch <= lastChannel; ++ch) {
                    ctx.strokeStyle = ctx.fillStyle = ch === 1 && !separate ? Qt.alpha(color, .65) : color;
                    ctx.lineWidth = 1.25;
                    ctx.beginPath();
                    for (let i = 0; i < tile.points.length; ++i) {
                        const x = origin + (tile.first + i) * frameWidth;
                        const y = middle - limit(tile.points[i][tile.raw ? ch : ch * 3]);
                        if (i === 0)
                            ctx.moveTo(x, y);
                        else
                            ctx.lineTo(x, y);
                        if (frameWidth >= 4 || tile.points.length === 1)
                            ctx.fillRect(x - 1.5, y - 1.5, 3, 3);
                    }
                    ctx.stroke();
                }
                continue;
            }

            // The common coarse overview fills newly exposed edges while
            // scrolling. Never spread a previous window over a new time range.
            const peaks = clip.waveform || [];
            const coarse = (a, b) => {
                if (!peaks.length || b <= a)
                    return;
                const dx = span / peaks.length;
                const start = Math.max(0, Math.floor((a - origin) / dx));
                const end = Math.min(peaks.length, Math.ceil((b - origin) / dx));
                ctx.fillStyle = Qt.alpha(color, .79);
                for (let i = start; i < end; ++i) {
                    const x = Math.max(a, origin + i * dx);
                    const w = Math.min(b, origin + (i + 1) * dx) - x;
                    const p = peaks[i];
                    if (w <= 0 || p[0] === 0 && p[1] === 0)
                        continue;
                    const high = limit(p[1]);
                    ctx.fillRect(x, middle - high, Math.max(1, w), Math.max(1, high - limit(p[0])));
                }
            };
            if (!detailed) {
                coarse(left, right);
                continue;
            }
            const bins = tile.points;
            const dx = frameWidth * tile.step;
            const start = origin + tile.first * frameWidth;
            coarse(left, Math.min(right, start));
            coarse(Math.max(left, start + bins.length * dx), right);
            const first = Math.max(0, Math.floor((left - start) / dx));
            const end = Math.min(bins.length, Math.ceil((right - start) / dx));
            const j = lane * 3;
            const both = !separate && stereo;
            const rms = energy && tile.step > 1;
            // Rectangles retain isolated impulses, offsets and single-frame
            // min == max. The energy core stays inside the true signed peaks.
            // Filling a single path containing thousands of overlapping
            // rectangles forces a costly shape intersection pass in Qt.
            for (let layer = 0; layer <= (rms ? 1 : 0); ++layer) {
                ctx.fillStyle = layer || !rms ? color : Qt.alpha(ink, .88);
                for (let i = first; i < end; ++i) {
                    const p = bins[i];
                    let lo = both ? Math.min(p[0], p[3]) : p[j];
                    let hi = both ? Math.max(p[1], p[4]) : p[j + 1];
                    if (hi === 0 && lo === 0)
                        continue;
                    if (layer) {
                        const level = both ? Math.sqrt((p[2] * p[2] + p[5] * p[5]) * .5) : p[j + 2];
                        lo = Math.max(-level, lo);
                        hi = Math.min(level, hi);
                        if (lo > hi)
                            continue;
                    }
                    const x = Math.floor(start + i * dx);
                    const w = Math.max(1, Math.floor(start + (i + 1) * dx) - x);
                    const high = limit(hi);
                    ctx.fillRect(x, middle - high, w, Math.max(1, high - limit(lo)));
                }
            }
        }
        ctx.restore();
    }
}
