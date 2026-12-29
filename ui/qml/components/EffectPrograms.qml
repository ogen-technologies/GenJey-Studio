import QtQuick

QtObject {
    readonly property var kinds: ["LowPass", "Drive", "Delay", "ParametricEq", "Compressor", "Reverb2", "Reverb", "Space", "PingPong", "Chorus", "Phaser"]
    // Display ranges mirror EffectProgram. Defaults come from the same presenter as TrackManager.
    // Parameter rows specify field, label, min, max, step, unit, optional log scale.
    readonly property var mixParameter: ["mix", "Mix traité", 0, 1, 0.01, "%"]
    readonly property var rate: ["rate_hz", "Vitesse", 0.05, 8, 0.01, "Hz", true]
    readonly property var depth: ["depth", "Profondeur", 0, 1, 0.01, "%"]
    readonly property var widthControl: ["width", "Largeur", 0, 1, 0.01, "%"]
    readonly property var damping: ["damping", "Absorption", 0, 1, 0.01, "%"]
    readonly property var sizeControl: ["room_size", "Taille", 0, 1, 0.01, "%"]
    readonly property var catalog: ({
            LowPass: {
                title: "Filtre passe-bas",
                tab: "Filtre",
                hint: "Atténue les aigus au-dessus de la fréquence de coupure.",
                params: [["cutoff_hz", "Coupure", 20, 20000, 1, "Hz", true]]
            },
            Drive: {
                title: "Saturation",
                tab: "Drive",
                hint: "Enrichit le son en harmoniques et adoucit les crêtes.",
                params: [["amount", "Intensité", 1, 16, 0.1, "×"], mixParameter]
            },
            Delay: {
                title: "Delay stéréo",
                tab: "Delay",
                hint: "Ajoute des échos. Réglez le délai, les répétitions et le mix traité.",
                params: [["time_ms", "Délai", 1, 1000, 1, "ms"], ["feedback", "Répétition", 0, 0.75, 0.01, "%"], mixParameter]
            },
            ParametricEq: {
                title: "EQ paramétrique",
                tab: "EQ",
                hint: "Cliquez sur la courbe pour ajouter jusqu’à 7 points. Glissez pour régler, utilisez la molette pour le Q.",
                params: [["frequency_hz", "Fréquence", 20, 20000, 1, "Hz", true], ["q", "Facteur Q", 0.1, 18, 0.01, "", true], ["gain_db", "Gain", -24, 24, 0.1, "dB"]]
            },
            MultiEq: {
                title: "EQ paramétrique · 7 bandes",
                tab: "EQ 7",
                hint: "Cliquez dans le graphique pour ajouter une bande. La molette règle le Q du point.",
                params: [["gain_db", "Gain · 1", -24, 24, 0.1, "dB"]]
            },
            Compressor: {
                title: "Compresseur",
                tab: "Comp.",
                hint: "Réduit les écarts de niveau au-dessus du seuil choisi.",
                params: [["threshold_db", "Seuil", -60, 0, 0.1, "dB"], ["ratio", "Ratio", 1, 20, 0.1, "∶1"], ["makeup_db", "Gain", 0, 24, 0.1, "dB"], ["attack_ms", "Attaque", 0.1, 100, 0.1, "ms", true], ["release_ms", "Relâche", 10, 2000, 1, "ms", true], ["lookahead_ms", "Anticipation", 0, 20, 0.1, "ms"], mixParameter]
            },
            Reverb2: {
                title: "Reverb 2",
                tab: "Reverb 2",
                hint: "Réglez la durée de 0,2 à 20 s indépendamment de la taille de salle.",
                params: [["decay_s", "Durée", 0.2, 20, 0.01, "s", true], sizeControl,
                         ["predelay_ms", "Pré-délai", 0, 500, 1, "ms"], ["diffusion", "Diffusion", 0, 1, 0.01, "%"],
                         damping, ["early", "Réflexions", 0, 2, 0.01, "%"], ["late", "Résonance", 0, 2, 0.01, "%"], mixParameter,
                         ["low_cut_hz", "Coupe-bas", 20, 1500, 1, "Hz", true], ["high_cut_hz", "Coupe-haut", 1500, 20000, 1, "Hz", true],
                         ["bass_ratio", "Durée grave", 0.25, 2, 0.01, "×"], ["crossover_hz", "Transition", 50, 1000, 1, "Hz", true],
                         ["mod_depth", "Modulation", 0, 1, 0.01, "%"], ["mod_rate_hz", "Vitesse", 0.05, 4, 0.01, "Hz", true], widthControl]
            },
            Reverb: {
                title: "Réverbération classique",
                tab: "Réverb.",
                hint: "Crée une ambiance de salle. Dosez la taille, l’amortissement et le mix traité.",
                params: [sizeControl, damping, mixParameter]
            },
            Space: {
                title: "Réverbération Space",
                tab: "Space",
                hint: "Détache le son de la salle et filtre les graves du signal réverbéré.",
                params: [sizeControl, damping, ["predelay_ms", "Pré-délai", 0, 200, 1, "ms"],
                         ["low_cut_hz", "Coupe-bas", 20, 1500, 1, "Hz", true], widthControl, mixParameter]
            },
            PingPong: {
                title: "Delay ping-pong",
                tab: "Ping-pong",
                hint: "Alterne les échos entre les canaux et assombrit les rebonds successifs.",
                params: [["time_ms", "Délai", 1, 1000, 1, "ms"], ["feedback", "Répétition", 0, 0.85, 0.01, "%"],
                         damping, ["spread", "Écart stéréo", 0, 1, 0.01, "%"], mixParameter]
            },
            Chorus: {
                title: "Chorus stéréo",
                tab: "Chorus",
                hint: "Deux voix retardées et modulées épaississent le signal et élargissent l’image stéréo.",
                params: [rate, depth, widthControl, mixParameter]
            },
            Phaser: {
                title: "Phaser 6 étages",
                tab: "Phaser",
                hint: "Balaye le spectre en déphasant le signal. Le retour peut être positif ou négatif.",
                params: [rate, depth, ["feedback", "Retour", -0.85, 0.85, 0.01, "%"], mixParameter]
            }
        })

    readonly property var roomHints: ({
        decay_s: "Temps de décroissance de 60 dB. Cliquez sur les secondes pour saisir la durée.",
        room_size: "Espace les réflexions. Pour prolonger le son, réglez Durée.",
        predelay_ms: "Décale la réverbération par rapport au son direct pour préserver l’attaque.",
        diffusion: "Fond les réflexions en un champ plus dense.",
        damping: "Les aigus s’éteignent plus vite. À 0 %, leur durée reste entière.",
        early: "Niveau des premières réflexions. À zéro, seule la résonance subsiste.",
        late: "Niveau de la traîne. Remontez-le pour mieux entendre la fin du son.",
        low_cut_hz: "Retire les graves avant la réverbération. 20 Hz désactive le filtre.",
        high_cut_hz: "Adoucit le son envoyé dans la salle. 20 000 Hz désactive le filtre.",
        bass_ratio: "Multiplie la durée dans le grave. 2 × permet de doubler la durée.",
        crossover_hz: "Fréquence de transition entre le grave et le reste de la salle.",
        mod_depth: "Anime la résonance. De faibles valeurs réduisent le caractère métallique.",
        mod_rate_hz: "Règle la vitesse de modulation des temps de propagation.",
        width: "À 0 %, le retour est mono. À 100 %, toute la largeur est conservée.",
        mix: "À 0 %, son direct seul. À 100 %, réverbération seule, idéale sur un retour."
    })

    function hasBandGain(program) {
        if (program?.kind !== "MultiEq")
            return true;
        const band = program.bands[0];
        return !!band?.enabled && ["Bell", "LowShelf", "HighShelf"].includes(band.shape);
    }
    function fieldValue(program, field) {
        if (program?.kind === "MultiEq")
            return program.bands[0]?.[field] ?? 0;
        return program?.[field];
    }
    function withField(program, field, value) {
        const next = Object.assign({}, program);
        if (program.kind === "MultiEq") {
            if (!hasBandGain(program) || field !== "gain_db")
                return null;
            next.bands = program.bands.slice();
            next.bands[0] = Object.assign({}, program.bands[0], {gain_db: value});
        } else {
            next[field] = value;
        }
        return next;
    }
    function eqBand(frequency_hz, gain_db, q, shape) {
        return {frequency_hz, gain_db, q, shape: shape || "Bell", enabled: true};
    }
    function eqProgram(points) {
        const bands = points.slice(0,7);
        while (bands.length < 7)
            bands.push(null);
        return {kind: "MultiEq", bands};
    }
    function bandCount(program) {
        return program.bands.filter(b => b?.enabled).length;
    }
    function bandText(program) {
        const count = bandCount(program);
        return count + (count === 1 ? " bande active" : " bandes actives");
    }
    function validEq(program) {
        return Object.keys(program).length === 2 && Array.isArray(program.bands)
            && program.bands.length === 7 && program.bands.every(b => b === null
                || (b && Object.keys(b).length === 5 && typeof b.enabled === "boolean"
                    && ["Bell","LowShelf","HighShelf","HighPass","LowPass","Notch"].includes(b.shape)
                    && Number.isFinite(b.frequency_hz) && b.frequency_hz >= 20 && b.frequency_hz <= 20000
                    && Number.isFinite(b.gain_db) && Math.abs(b.gain_db) <= 24
                    && Number.isFinite(b.q) && b.q >= 0.1 && b.q <= 18));
    }
    function sameValue(a,b) {
        if (a === b)
            return true;
        if (typeof a === "number" && typeof b === "number")
            return Math.fround(a) === Math.fround(b);
        return !!a && !!b && typeof a === "object" && typeof b === "object"
            && Object.keys(a).length === Object.keys(b).length
            && Object.keys(a).every(k => sameValue(a[k], b[k]));
    }
    readonly property var compressorHints: ({
        threshold_db: "Le détecteur réduit le gain au-dessus du seuil. Glissez le premier point.",
        ratio: "Plus le ratio est élevé, plus la partie forte du signal est atténuée.",
        attack_ms: "Une attaque longue préserve le début des frappes.",
        release_ms: "Durée du retour au niveau normal. Adaptez-la au rythme.",
        makeup_db: "Gain appliqué au signal compressé avant le mélange.",
        lookahead_ms: "Anticipe les pointes en retardant le son. La latence est compensée par le moteur.",
        mix: "Mélange du signal sec et compressé. Diminuez-le pour une compression parallèle."
    })
    function controlField(insert) {
        return insert ? ({Mix: "mix", CutoffHz: "cutoff_hz", EqGainDb: "gain_db",
                         ThresholdDb: "threshold_db"})[insert.control.parameter] || "" : "";
    }
    function controlSpec(insert) {
        if (!insert)
            return null;
        const field = controlField(insert);
        return catalog[insert.program.kind].params.find(p => p[0] === field) || null;
    }
    // Step sizes belong to pointer and keyboard gestures. Text represents an
    // exact value in display units, with an optional unit (e.g. "25,5 %").
    function parseValue(text, unit, scale) {
        let s = text.trim();
        if (unit && s.endsWith(unit))
            s = s.slice(0, -unit.length).trim();
        if (!/^[+-]?(?:[0-9]+(?:[.,][0-9]*)?|[.,][0-9]+)$/.test(s))
            return NaN;
        return Number(s.replace(",", ".")) / scale;
    }
    function formatValue(value, scale, decimals) {
        // Stop as soon as the displayed decimal round-trips to the same f32.
        // This keeps 0.707 and 25.5 % readable without binary rounding noise.
        const scaled = value * scale;
        for (let digits = decimals; digits <= 8; ++digits) {
            const text = scaled.toFixed(digits);
            if (Math.fround(Number(text) / scale) === Math.fround(value))
                return text.replace(".", ",");
        }
        return scaled.toFixed(8).replace(".", ",");
    }

    function title(kind) {
        return catalog[kind] ? catalog[kind].title : "Effet absent";
    }

    // Settings affect only the program. Bypass, automation and routing belong to the insert.
    readonly property var presets: ({
        LowPass: [
            ["Sous l’eau", {cutoff_hz: 400}], ["Radio", {cutoff_hz: 3400}], ["Aigus doux", {cutoff_hz: 9600}]
        ],
        Drive: [
            ["Chaleur", {amount: 1.8, mix: 0.22}], ["Grain", {amount: 4, mix: 0.38}], ["Fuzz", {amount: 11, mix: 0.62}]
        ],
        Delay: [
            ["Slap", {time_ms: 95, feedback: 0.09, mix: 0.19}],
            ["Dub", {time_ms: 365, feedback: 0.6, mix: 0.3}],
            ["Lointain", {time_ms: 640, feedback: 0.4, mix: 0.25}]
        ],
        ParametricEq: [
            ["Clarté", {frequency_hz: 3200, q: 1.1, gain_db: 2}],
            ["Anti-boue", {frequency_hz: 310, q: 1.3, gain_db: -3}],
            ["Corps", {frequency_hz: 140, q: 0.9, gain_db: 2.5}],
            ["Voix · 4", eqProgram([eqBand(3200,2,1.1),eqBand(85,0,0.707,"HighPass"),eqBand(300,-2.5,1.25),eqBand(10000,1.5,0.707,"HighShelf")])]
        ],
        MultiEq: [
            ["Clarté", eqProgram([eqBand(3200,1.7,1.1),eqBand(310,-2,1.1),eqBand(9800,1,0.707,"HighShelf")])],
            ["Grave net", eqProgram([eqBand(98,1.5,0.85),eqBand(30,0,0.707,"HighPass"),eqBand(270,-2.4,1)])],
            ["Douceur", eqProgram([eqBand(3400,-2.2,1.4),eqBand(8100,-1.7,0.707,"HighShelf")])],
            ["Voix · 4", eqProgram([eqBand(3200,2,1.1),eqBand(85,0,0.707,"HighPass"),eqBand(300,-2.5,1.25),eqBand(10000,1.5,0.707,"HighShelf")])]
        ],
        Compressor: [
            ["Voix", {threshold_db: -20, ratio: 3, attack_ms: 9, release_ms: 115, makeup_db: 2}],
            ["Punch", {threshold_db: -16, ratio: 5, attack_ms: 26, release_ms: 90, makeup_db: 2, mix: 0.7}],
            ["Bus", {threshold_db: -12, ratio: 2, attack_ms: 30, release_ms: 250, makeup_db: 1}],
            ["Parallèle", {threshold_db: -24, ratio: 8, attack_ms: 17, release_ms: 105, makeup_db: 6, mix: 0.35}],
            ["Ducking", {threshold_db: -22, ratio: 6, attack_ms: 1, release_ms: 180, makeup_db: 0, lookahead_ms: 3}]
        ],
        Reverb2: [
            ["Pièce", {decay_s: 0.65, room_size: 0.27, predelay_ms: 6, damping: 0.5, early: 0.64, mix: 0.21}],
            ["Voix", {decay_s: 2.4, predelay_ms: 55, bass_ratio: 0.65, low_cut_hz: 210, early: 0.24, mix: 0.27}],
            ["Cathédrale", {decay_s: 12, room_size: 0.94, damping: 0.2, predelay_ms: 42, diffusion: 0.94, early: 0.27, mix: 0.45}],
            ["Immense", {decay_s: 20, room_size: 1, damping: 0, mod_depth: 0, early: 0.1, mix: 0.5}]
        ],
        Reverb: [
            ["Studio", {room_size: 0.24, damping: 0.64, mix: 0.16}],
            ["Salle", {room_size: 0.57, damping: 0.45, mix: 0.28}],
            ["Cathédrale", {room_size: 0.94, damping: 0.17, mix: 0.5}]
        ],
        Space: [
            ["Voix", {room_size: 0.55, damping: 0.45, predelay_ms: 55, width: 0.82, low_cut_hz: 210, mix: 0.24}],
            ["Scène", {room_size: 0.76, damping: 0.38, predelay_ms: 23, low_cut_hz: 110, mix: 0.3}],
            ["Orbital", {room_size: 0.98, damping: 0.15, predelay_ms: 85, low_cut_hz: 260, mix: 0.56}]
        ],
        PingPong: [
            ["Rebond", {time_ms: 190, feedback: 0.33, damping: 0.32, spread: 0.73, mix: 0.31}],
            ["Cassette", {time_ms: 370, feedback: 0.58, damping: 0.68, spread: 0.87, mix: 0.28}],
            ["Cascade", {time_ms: 485, feedback: 0.68, damping: 0.25, mix: 0.4}]
        ],
        Chorus: [
            ["Doublage", {rate_hz: 0.39, depth: 0.26, width: 0.52, mix: 0.3}],
            ["Nappe", {rate_hz: 0.24, depth: 0.73, width: 1, mix: 0.49}],
            ["Vibrant", {rate_hz: 3.8, depth: 0.42, width: 0.64, mix: 0.43}]
        ],
        Phaser: [
            ["Planant", {rate_hz: 0.15, depth: 0.87, feedback: 0.22, mix: 0.5}],
            ["Funk", {rate_hz: 1.6, depth: 0.73, feedback: 0.5, mix: 0.42}],
            ["Inverse", {rate_hz: 0.64, depth: 1, feedback: -0.61, mix: 0.55}]
        ]
    })

    // Presentation defaults for the canonical EffectProgram enum; validation is Rust.
    function create(kind) {
        switch (kind) {
        case "LowPass":
            return {
                kind: kind,
                cutoff_hz: 1200
            };
        case "Drive":
            return {
                kind: kind,
                amount: 3,
                mix: 0.5
            };
        case "Delay":
            return {
                kind: kind,
                time_ms: 250,
                feedback: 0.35,
                mix: 0.3
            };
        case "MultiEq":
            return eqProgram([eqBand(1000, 0, 0.707)]);
        case "ParametricEq":
            return {
                kind: kind,
                frequency_hz: 1000,
                q: 0.707,
                gain_db: 0
            };
        case "Compressor":
            return {
                kind: kind,
                threshold_db: -18,
                ratio: 4,
                attack_ms: 5,
                release_ms: 150,
                makeup_db: 0,
                lookahead_ms: 0,
                mix: 1
            };
        case "Reverb2":
            return {kind: kind, decay_s: 4, room_size: 0.72, predelay_ms: 24, diffusion: 0.86,
                    damping: 0.3, width: 1, low_cut_hz: 90, high_cut_hz: 16000,
                    bass_ratio: 1, crossover_hz: 300, mod_depth: 0.15, mod_rate_hz: 0.35,
                    early: 0.35, late: 1, mix: 0.36};
        case "Reverb":
            return {
                kind: kind,
                room_size: 0.5,
                damping: 0.35,
                mix: 0.25
            };
        case "Space":
            return {kind: kind, room_size: 0.85, damping: 0.25, predelay_ms: 30, width: 1, low_cut_hz: 150, mix: 0.35};
        case "PingPong":
            return {kind: kind, time_ms: 375, feedback: 0.44, damping: 0.28, spread: 1, mix: 0.35};
        case "Chorus":
            return {kind: kind, rate_hz: 0.7, depth: 0.55, width: 0.85, mix: 0.36};
        case "Phaser":
            return {kind: kind, rate_hz: 0.35, depth: 0.8, feedback: 0.35, mix: 0.5};
        }
        return null;
    }
}
