import QtQuick

// Static sketches of the selected program. No audio or transport clock is read.
Rectangle {
    id: root
    required property var tokens
    required property var program
    required property color accent
    property real tempo: 120
    property bool bypassed: false

    implicitWidth: 650
    implicitHeight: 110
    radius: tokens.radius
    color: tokens.well
    border.color: tokens.grid
    readonly property color ink: bypassed ? tokens.muted : accent

    function decimal(value) {
        return String(Math.round(value * 100) / 100).replace(".", ",");
    }
    function percent(value) {
        return Math.round(value * 100) + " %";
    }

    readonly property var caption: {
        const p = program;
        if (!p)
            return ["Aucun effet sélectionné", ""];
        switch (p.kind) {
        case "Reverb2":
            return ["Durée  " + decimal(p.decay_s) + " s  ·  RT60",
                    "Graves ≈ " + decimal(p.decay_s * p.bass_ratio) + " s  ·  Pré-délai " + decimal(p.predelay_ms)
                    + " ms  ·  Résonance " + percent(p.late)];
        case "Reverb":
            return ["Décroissance", "Taille " + percent(p.room_size) + "  ·  Amortissement " + percent(p.damping)];
        case "Space":
            return ["Diffusion stéréo", "Pré-délai " + decimal(p.predelay_ms) + " ms  ·  Coupe-bas "
                    + decimal(p.low_cut_hz) + " Hz  ·  Largeur " + percent(p.width)];
        case "Delay":
        case "PingPong":
            return [p.kind === "Delay" ? "Échos stéréo" : "Échos alternés",
                    decimal(p.time_ms) + " ms  ·  Retour " + percent(p.feedback)
                    + (p.kind === "PingPong" ? "  ·  Diffusion " + percent(p.spread) : "")];
        case "Chorus":
            return ["Modulation stéréo", decimal(p.rate_hz) + " Hz  ·  Décalage G / D " + decimal(90 * p.width) + "°"];
        case "Phaser":
            return ["Balayage des six étages", decimal(p.rate_hz) + " Hz  ·  Retour " + percent(p.feedback)];
        case "LowPass":
            return ["Réponse du passe-bas", "Coupure " + decimal(p.cutoff_hz) + " Hz"];
        case "Drive":
            return ["Courbe de saturation", "Gain × " + decimal(p.amount)];
        default:
            return ["Aperçu indisponible", ""];
        }
    }

    Accessible.role: Accessible.Graphic
    Accessible.name: "Schéma du traitement. " + title.text
    Accessible.description: details.text

    Text {
        id: title
        x: 12
        y: 6
        font.pixelSize: root.tokens.fontSize
        font.weight: Font.DemiBold
        color: root.tokens.text
        text: root.caption[0]
        Accessible.ignored: true
    }
    Text {
        id: details
        anchors.left: title.right
        anchors.leftMargin: 12
        anchors.right: parent.right
        anchors.rightMargin: 12
        anchors.verticalCenter: title.verticalCenter
        font.pixelSize: 12
        color: root.ink
        horizontalAlignment: Text.AlignRight
        elide: Text.ElideRight
        text: (root.bypassed && root.caption[1] ? "Désactivé  ·  " : "") + root.caption[1]
              + (root.program && root.program.mix !== undefined ? "  ·  Mix " + root.percent(root.program.mix) : "")
        Accessible.ignored: true
    }

    onProgramChanged: graph.requestPaint()
    onTempoChanged: graph.requestPaint()
    onInkChanged: graph.requestPaint()
    onTokensChanged: graph.requestPaint()

    Canvas {
        id: graph
        anchors.fill: parent
        anchors.topMargin: 23
        onWidthChanged: requestPaint()
        onHeightChanged: requestPaint()
        onVisibleChanged: if (visible) requestPaint()

        // Coordinates in the plot run from 0 to 1, with the origin at bottom left.
        readonly property real span: width - 68
        readonly property real rise: height - 31
        function px(u) { return 49.5 + span * u; }
        function py(v) { return 8.5 + rise * (1 - v); }

        function line(c, u, v, endU, endV, color, weight) {
            c.beginPath();
            c.moveTo(px(u), py(v));
            c.lineTo(px(endU), py(endV));
            c.strokeStyle = color;
            c.lineWidth = weight;
            c.stroke();
        }
        function dot(c, u, v) {
            c.beginPath();
            c.arc(px(u), py(v), 3, 0, 2 * Math.PI);
            c.fillStyle = root.ink;
            c.fill();
        }
        function horizontal(c, v, label) {
            line(c, 0, v, 1, v, root.tokens.grid, 1);
            c.textAlign = "right";
            c.fillText(label, px(0) - 9, py(v));
        }
        function tick(c, u, label) {
            line(c, u, 0, u, 1, root.tokens.grid, 1);
            c.textAlign = u === 1 ? "right" : "center";
            c.fillText(label, px(u), py(0) + 13);
        }
        function timeline(c, milliseconds) {
            for (let i = 0; i <= 4; ++i) {
                const t = milliseconds * i / 4;
                tick(c, i / 4, t >= 1000 ? root.decimal(t / 1000) + " s" : root.decimal(t) + " ms");
            }
        }

        // Fill to the graph's reference level, preserving the outline at zero gain.
        function curve(c, at, baseline, start = 0) {
            c.beginPath();
            c.moveTo(px(start), py(at(start)));
            const steps = Math.ceil(span * (1 - start));
            for (let i = 1; i <= steps; ++i) {
                const u = start + (1 - start) * i / steps;
                c.lineTo(px(u), py(at(u)));
            }
            c.strokeStyle = root.ink;
            c.lineWidth = 2;
            c.stroke();
            c.lineTo(px(1), py(baseline));
            c.lineTo(px(start), py(baseline));
            c.closePath();
            const ink = root.ink;
            c.fillStyle = Qt.rgba(ink.r, ink.g, ink.b, 0.13);
            c.fill();
        }

        // Nominal slopes in dB relative to the onset of the late field.
        // The real spectrum also depends on the source, filters and modulation.
        function decay(c, p) {
            const start = p.predelay_ms / 1000;
            const bass = p.decay_s * p.bass_ratio;
            const length = start + Math.max(p.decay_s, bass);
            tick(c, 0, "0 ms");
            for (let i = 1; i <= 4; ++i) {
                const t = (length - start) * i / 4;
                tick(c, i === 4 ? 1 : (start + t) / length, root.decimal(t) + " s");
            }
            horizontal(c, 1, "0 dB");
            horizontal(c, 0.5, "−30");
            horizontal(c, 0, "−60");
            const at = start / length;
            if (at > 0)
                line(c, at, 0, at, 1, root.tokens.border, 1);
            if (p.mix === 0)
                return;
            if (p.early > 0) {
                for (let i = 0; i < 6; i++) {
                    const u = at + (0.32 + 0.88 * p.room_size) * (0.005 + i * 0.005) / length;
                    line(c, u, 0, u, Math.min(1, Math.sqrt(p.early) * (1 - 0.1 * i)), root.tokens.muted, 2);
                }
            }
            if (p.late === 0)
                return;
            if (p.damping > 0) {
                const treble = p.decay_s / (1 + 14 * Math.pow(p.damping, 3));
                line(c, at, 1, at + treble / length, 0, root.tokens.muted, 1.5);
            }
            if (p.bass_ratio !== 1)
                line(c, at, 1, at + bass / length, 0, root.bypassed ? root.tokens.muted : "#65d6ff", 2);
            curve(c, u => Math.max(0, 1 - (u * length - start) / p.decay_s), 0, at);
            dot(c, at + p.decay_s / length, 0);
        }

        function room(c, p) {
            timeline(c, 1000);
            horizontal(c, 0, "");
            horizontal(c, 0.5, "");
            horizontal(c, 1, "");
            const space = p.kind === "Space";
            const start = space ? p.predelay_ms / 1000 : 0;
            const stereo = space ? p.width : 1;
            const feedback = 0.45 + 0.43 * p.room_size;
            // A representative 40 ms reflection interval, not a measured RT60.
            const envelope = u => Math.cbrt(p.mix * Math.pow(feedback, (u - start) / 0.04));
            line(c, 0, 0, 0, Math.cbrt(1 - p.mix), root.tokens.muted, 2);
            if (start > 0)
                line(c, start, 0, start, 1, root.tokens.border, 1);
            for (let i = 1; i < 50; ++i) {
                const u = start + i / 50;
                if (u > 1)
                    break;
                const reflected = envelope(u) * Math.exp(-p.damping * (u - start) * 5);
                c.globalAlpha = 0.48;
                line(c, u, 0, u, reflected, root.ink, 1.5);
                if (stereo > 0)
                    line(c, u - 0.008 * stereo, 0, u - 0.008 * stereo, reflected * 0.7, root.ink, 1);
            }
            c.globalAlpha = 1;
            curve(c, envelope, 0, start);
        }

        function echoes(c, p) {
            // Show four to eight repeats on a grid aligned to a subdivision of the beat.
            const beat = 60000 / Math.max(1, root.tempo);
            const duration = 4 * beat * Math.pow(2, Math.ceil(Math.log2(p.time_ms / beat)));
            timeline(c, duration);
            horizontal(c, 0.5, "");
            c.textAlign = "right";
            c.fillText("G", px(0) - 9, py(0.8));
            c.fillText("D", px(0) - 9, py(0.2));
            const dry = Math.cbrt(1 - p.mix) / 2;
            line(c, 0, 0.5 + dry, 0, 0.5 - dry, root.tokens.muted, 2);
            const ping = p.kind === "PingPong";
            const spread = ping ? p.spread : 0;
            // Mono impulse through the same crossfeed matrix as the wet path.
            let left = p.mix, right = p.mix * (1 - spread);
            for (let i = 1; i <= 8 && i * p.time_ms <= duration; ++i) {
                const u = i * p.time_ms / duration;
                c.globalAlpha = ping ? 1 / (1 + p.damping * (i - 1) * 0.4) : 1;
                for (const level of [Math.cbrt(left), -Math.cbrt(right)]) {
                    if (Math.abs(level) < 0.04)
                        continue;
                    const v = 0.5 + level / 2;
                    const fade = c.globalAlpha;
                    c.globalAlpha = fade * 0.15;
                    line(c, u, 0.5, u, v, root.ink, 10);
                    c.globalAlpha = fade;
                    line(c, u, 0.5, u, v, root.ink, 2);
                    dot(c, u, v);
                }
                const cross = spread * (right - left);
                left = p.feedback * (left + cross);
                right = p.feedback * (right - cross);
            }
            c.globalAlpha = 1;
        }

        function modulation(c, p) {
            const chorus = p.kind === "Chorus";
            const seconds = Math.pow(2, Math.ceil(Math.log2(1.5 / p.rate_hz)));
            timeline(c, 1000 * seconds);
            horizontal(c, 1, chorus ? "+4 ms" : "3 040");
            horizontal(c, 0.5, chorus ? "0" : "760 Hz");
            horizontal(c, 0, chorus ? "−4 ms" : "190");
            const phase = 2 * Math.PI * p.rate_hz * seconds;
            const wave = angle => 0.5 + 0.5 * p.depth * Math.sin(angle);
            if (chorus) {
                c.globalAlpha = 0.52;
                curve(c, u => wave(phase * u + p.width * Math.PI / 2), 0.5);
                c.globalAlpha = 1;
            }
            curve(c, u => wave(phase * u), 0.5);
        }

        function lowPass(c, p) {
            const position = hz => Math.log10(hz / 20) / 3;
            for (const hz of [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000])
                tick(c, position(hz), hz >= 1000 ? hz / 1000 + " k" : hz === 20 ? "20 Hz" : String(hz));
            horizontal(c, 1, "0 dB");
            horizontal(c, 0.5, "−18");
            horizontal(c, 0, "−36");
            const response = u => {
                const r = 20 * Math.pow(1000, u) / p.cutoff_hz;
                return Math.max(0, 1 - 10 * Math.log10(1 + r * r) / 36);
            };
            const u = position(p.cutoff_hz);
            line(c, u, 0, u, 1, root.tokens.muted, 1);
            curve(c, response, 0);
            dot(c, u, response(u));
        }

        function drive(c, p) {
            for (let i = 0; i <= 4; ++i)
                tick(c, i / 4, root.decimal(i / 2 - 1));
            horizontal(c, 1, "+1");
            horizontal(c, 0.5, "0");
            horizontal(c, 0, "−1");
            line(c, 0, 0, 1, 1, root.tokens.muted, 1);
            curve(c, u => {
                const x = 2 * u - 1;
                return 0.5 + ((1 - p.mix) * x + p.mix * Math.tanh(p.amount * x)) / 2;
            }, 0.5);
        }

        onPaint: {
            const c = getContext("2d");
            c.clearRect(0, 0, width, height);
            const p = root.program;
            if (!p || span <= 0 || rise <= 0)
                return;
            c.font = "11px sans-serif";
            c.textBaseline = "middle";
            c.fillStyle = root.tokens.muted;
            switch (p.kind) {
            case "Reverb2":
                decay(c, p);
                break;
            case "Reverb":
            case "Space":
                room(c, p);
                break;
            case "Delay":
            case "PingPong":
                echoes(c, p);
                break;
            case "Chorus":
            case "Phaser":
                modulation(c, p);
                break;
            case "LowPass":
                lowPass(c, p);
                break;
            case "Drive":
                drive(c, p);
                break;
            }
        }
    }
}
