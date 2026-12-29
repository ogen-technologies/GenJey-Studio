pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Dialog {
    id: root
    objectName: "masteringDialog"
    required property var tokens
    required property var project
    required property var studio
    required property var launcher
    readonly property var report: JSON.parse(studio.master_state || "{}")
    readonly property var preview: JSON.parse(studio.transition_state || "{}")
    readonly property bool previewing: player.playing
    readonly property bool original: player.original
    readonly property real anchor: player.anchor
    readonly property real position: player.position
    readonly property bool looping: player.looping
    readonly property real loopStart: player.loopStart
    readonly property real loopEnd: player.loopEnd
    readonly property bool busy: studio.export_active
    readonly property real progress: studio.export_progress
    readonly property var targets: [-24,-23,-20,-18,-16,-15,-14,-13,-12,-11,-10,-9,-8]
    readonly property var ceilings: [-3,-2,-1.5,-1,-0.5]
    readonly property var rates: [44100,48000,88200,96000,176400,192000]
    readonly property var profiles: ["Natural","Balanced","Dense"]
    readonly property var options: ({rate:rates[rate.currentIndex],profile:profiles[styleBox.currentIndex],
        target:targets[target.currentIndex],ceiling:ceilings[ceiling.currentIndex]})
    readonly property bool current: !!report.id && report.session === String(project.session)
        && report.revision === String(project.revision) && report.mixRate === studio.output_rate
    readonly property bool ready: current && report.profile === options.profile && report.rate === options.rate
        && report.target === options.target && report.ceiling === options.ceiling
    readonly property bool compact: height < 745
    readonly property bool liveLauncher: (launcher.tracks || []).some(t => ["Launcher","LauncherSilent"].includes(t.authority))
    property int page: 0
    property bool exporting: false
    property bool interacted: false
    property string commandError: ""
    property string lastSession: ""
    signal browse()
    function setDestination(path) { filePath.text = path; }
    onClosed: player.stop()
    onReadyChanged: {
        commandError = "";
        if (!ready && visible)
            player.stop();
        else if (ready && opened && !filePath.activeFocus)
            Qt.callLater(player.focusTimeline);
    }
    onPageChanged: inspector.reset()
    onOpened: {
        if (lastSession !== String(project.session)) {
            filePath.clear();
            lastSession = String(project.session);
        }
        page = 0;
        commandError = "";
        interacted = false;
        player.listening = false;
        if (busy) {
            exporting = studio.master_stage === 2;
            interacted = true;
        } else if (!current && project.tracks?.length)
            analyze();
        else if (ready)
            player.focusTimeline();
    }
    function send(command, extra) {
        const scope = {session: String(project.session), revision: String(project.revision), id: report.id || null};
        if (command === "listen") {
            interacted = true;
            exporting = false;
        }
        const ok = studio.dispatch_checked("master." + command, JSON.stringify(Object.assign(scope,extra)),0,0);
        commandError = ok ? "" : studio.status;
        return ok;
    }
    function analyze() {
        exporting = false;
        interacted = true;
        player.rememberLocation();
        player.stop();
        page = 0;
        if (!send("analyze",options))
            player.pendingCue = null;
    }
    function togglePreview() {
        interacted = true;
        player.toggle();
    }
    function publish() {
        const output=filePath.text.trim();
        if (!output || !ready || busy) return;
        player.stop();
        interacted = true;
        exporting = true;
        send("export",{output: /\.wav$/i.test(output) ? output : output+".wav",
            encoding:["Pcm16","Pcm24","Float32"][encoding.currentIndex],dither:dither.enabled && dither.checked});
    }
    function number(value, digits) {
        return typeof value === "number" ? value.toLocaleString(Qt.locale("fr_FR"), "f", digits ?? 1) : "—";
    }
    function signed(value) {return (value>0?"+":"") + number(value);}
    readonly property string notice: {
        if (busy) {
            if (!studio.master_stage) return studio.status;
            const stage = studio.master_stage === 2 ? "Export du master" : progress < 0.15 ? "Analyse des samples"
                : progress < 0.575 ? "Mesure du mix et des pistes" : "Traitement et vérification du master";
            return stage + "   ·   " + Math.floor(progress*100) + " %";
        }
        if (commandError) return commandError;
        if (interacted && exporting && ready) return studio.status;
        if (player.listening && preview.error) return preview.error;
        if (ready && report.previewError) return report.previewError + " L’export reste disponible.";
        if (previewing) return (original ? "A   ·   Mix d’origine" : "B   ·   Master traité")
            + "     ·     A et B pour comparer sans interrompre la lecture     ·     Espace pour revenir au point de départ";
        if (current && !ready) return "Réglages modifiés. Relancez l’analyse pour actualiser le master.";
        if (!project.tracks?.length) return "Ajoutez un clip dans l’arrangement pour commencer.";
        if (interacted && !ready)
            return studio.status;
        if (liveLauncher) return "Le master suit l’arrangement. Enregistrez les lancements de scènes pour les inclure.";
        if (!ready) return "Le mix a changé. Relancez l’analyse.";
        if (report.after.lufs < report.target - 0.5) return "Cible réduite pour préserver les transitoires et respecter le plafond.";
        if (report.hotSources > 0) return "Crêtes proches de 0 dBFS sur " + report.hotSources + " source(s). Vérifiez les samples avant diffusion.";
        if (report.before.correlation < 0) return "Phase opposée entre les canaux. Vérifiez le mix en mono avant diffusion.";
        return "Mix complet et résonances naturelles  ·  Crêtes inter-échantillons estimées avant encodage";
    }
    modal: true
    focus: true
    title: "Mastering automatique"
    width: Math.min(1184,parent.width - 28)
    height: Math.min(834,parent.height - 24)
    padding: compact ? 14 : 18
    closePolicy: Popup.CloseOnEscape
    header: null
    footer: null
    background: Rectangle { color: root.tokens.panel; radius: 9; border.color: root.tokens.border }

    component Metric: Rectangle {
        id: metric
        required property string label
        required property string unit
        required property string key
        property int decimals: 1
        color: root.tokens.well
        radius: 5
        Layout.fillWidth: true
        Layout.preferredWidth: 200
        Layout.preferredHeight: root.compact ? 54 : 62
        Column {
            anchors.verticalCenter: parent.verticalCenter
            x: 13
            spacing: 4
            Label { text: metric.label + "  ·  " + metric.unit; color: root.tokens.muted; font.pixelSize: 12 }
            Row {
                spacing: 11
                Label { text: root.number(root.report.before?.[metric.key],metric.decimals); color:"#c5b0ff"; font.pixelSize: 18 }
                Label { text: "→"; color: root.tokens.muted; font.pixelSize: 18 }
                Label { text: root.number(root.report.after?.[metric.key],metric.decimals); color:root.tokens.accent; font.pixelSize: 18; font.weight: Font.DemiBold }
            }
        }
    }
    component Treatment: RowLayout {
        id: treatment
        required property string name
        required property string value
        required property string hint
        Layout.fillWidth: true
        Label {
            text: treatment.name
            color: root.tokens.muted
            font.pixelSize: 12
            Layout.fillWidth: true
            elide: Text.ElideRight
        }
        Label {
            text: treatment.value
            font.weight: Font.DemiBold
            font.pixelSize: 12
            color: root.tokens.text
            HoverHandler {id: hover}
            ToolTip.visible: hover.hovered
            ToolTip.text: treatment.hint
        }
    }
    contentItem: ColumnLayout {
        spacing: root.compact ? 7 : 10
        RowLayout {
            Layout.fillWidth: true
            spacing: 12
            Ui.Icon { name: "wave"; color: root.tokens.accent; Layout.preferredWidth: 24; Layout.preferredHeight: 24 }
            Label { text: root.title; font.pixelSize: 20; font.weight: Font.DemiBold }
            Label {
                Layout.fillWidth: true
                elide: Text.ElideMiddle
                text: root.project.name || "Arrangement"
                textFormat: Text.PlainText
                color: root.tokens.muted
            }
            Label {
                text: "Les pistes et leurs effets restent intacts"
                color: root.tokens.muted
                font.pixelSize: 12
            }
            Ui.IconButton {
                objectName: "masterClose"
                iconName: "windowClose"
                quiet: true
                Accessible.name: "Fermer le mastering · Échap"
                onClicked: root.close()
            }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: 10
            ColumnLayout {
                Layout.fillWidth: true
                Label {text:"Profil";color:root.tokens.muted}
                Ui.ComboBox {
                    id: styleBox
                    Layout.fillWidth: true
                    objectName: "masterProfile"
                    model: ["Naturel","Équilibré","Dense"]
                    currentIndex: 1
                    enabled: !root.busy
                    Accessible.name: "Profil de mastering"
                    onActivated: index => target.currentIndex = [4,6,9][index]
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                Label {text:"Niveau cible";color:root.tokens.muted}
                Ui.ComboBox {
                    id: target
                    Layout.fillWidth: true
                    objectName: "masterTarget"
                    model: root.targets.map(v => v + " LUFS")
                    currentIndex: 6
                    enabled: !root.busy
                    Accessible.name: "Niveau intégré visé en LUFS"
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                Label {text:"Plafond";color:root.tokens.muted}
                Ui.ComboBox {
                    id: ceiling
                    Layout.fillWidth: true
                    model: root.ceilings.map(v => root.number(v) + " dBTP")
                    currentIndex: 3
                    enabled: !root.busy
                    Accessible.name: "Plafond de crête estimée en dBTP"
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                Label {text:"Fréquence WAV";color:root.tokens.muted}
                Ui.ComboBox {
                    id: rate
                    objectName: "masterRate"
                    Layout.fillWidth: true
                    model: root.rates.map(v => root.number(v / 1000,v % 1000 ? 1 : 0) + " kHz")
                    currentIndex: 1
                    enabled: !root.busy
                    Accessible.name: "Fréquence d’analyse et de sortie"
                }
            }
            Ui.Button {
                objectName: "masterAnalyze"
                Layout.alignment: Qt.AlignBottom
                Layout.preferredWidth: 152
                text: root.busy ? "Annuler" : root.ready ? "Réanalyser" : "Analyser le mix"
                ToolTip.visible: hovered && !root.busy
                ToolTip.text: "Analyser l’arrangement et préparer la comparaison sur tout le morceau."
                enabled: root.busy ? !!root.studio.master_stage : !!root.project.tracks?.length
                accent: !root.ready && !root.busy
                onClicked: root.busy ? root.studio.dispatch("project.cancelExport","",0,0) : root.analyze()
            }
        }
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: root.busy ? 3 : 1
            color: root.tokens.border
            Rectangle {
                height: parent.height
                color: root.tokens.accent
                width: parent.width * (root.busy ? root.progress : 0)
            }
        }
        MasterPlayer {
            id: player
            visible: root.current
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            tokens: root.tokens
            compact: root.compact
            report: root.report
            preview: root.preview
            ready: root.ready && !root.busy
            arrangementPlaying: root.studio.playing
            shortcutsEnabled: root.opened && !styleBox.popup.visible && !target.popup.visible
                && !ceiling.popup.visible && !rate.popup.visible && !encoding.popup.visible
            controller: root
            onStopRequested: root.studio.dispatch("sync.stop","",0,0)
            onStopArrangement: root.studio.dispatch("transport.space","",0,0)
        }
        ColumnLayout {
            visible: root.current
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 0
            spacing: 8
            RowLayout {
                Ui.Button {objectName: "masterSummary"; text:"Master"; highlighted: root.page===0; onClicked: root.page=0}
                Ui.Button {objectName: "masterTracks"; text:"Pistes  ·  " + (root.report.tracks?.length || 0); highlighted: root.page===1; onClicked: root.page=1}
                Ui.Button {objectName: "masterSources"; text:"Samples  ·  " + (root.report.sources?.length || 0); highlighted: root.page===2; onClicked: root.page=2}
                Item { Layout.fillWidth: true }
                Label {
                    color: root.tokens.muted
                    text: (root.report.active || 0) + " inserts actifs   ·   " + (root.report.bypassed || 0) + " en bypass"
                }
            }
            ColumnLayout {
                visible: root.page === 0
                Layout.fillHeight: true
                Layout.minimumHeight: 0
                Layout.fillWidth: true
                spacing: 8
                RowLayout {
                    spacing: 8
                    Metric {label:"Niveau intégré"; key:"lufs";unit:"LUFS"}
                    Metric {label:"Crête estimée";key:"tp";unit:"dBTP"}
                    Metric {label:"Facteur de crête"; key:"crest";unit:"dB"}
                    Metric {label:"Corrélation"; key:"correlation";unit:"L / R";decimals:2}
                }
                RowLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.minimumHeight: 0
                    spacing: 8
                    MasterSpectrum {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        Layout.minimumWidth: 0
                        Layout.minimumHeight: 124
                        tokens: root.tokens
                        measurement: root.report.before
                        comparison: root.report.after
                        description: "Équilibre spectral · énergie relative (Hz)"
                    }
                    Rectangle {
                        Layout.preferredWidth: 378
                        Layout.fillHeight: true
                        Layout.minimumHeight: 162
                        radius: 5
                        color: root.tokens.well
                        ColumnLayout {
                            anchors.fill: parent
                            anchors.margins: root.compact ? 8 : 12
                            spacing: 2
                            Label { text: "Traitements appliqués"; font.weight: Font.DemiBold; color: root.tokens.accent }
                            Treatment {
                                name: "Coupe-bas"
                                value: root.report.cut ? root.report.cut + " Hz" : "Désactivé"
                                hint: "Filtre à 12 dB par octave uniquement si le sous-grave est important."
                            }
                            Treatment {
                                name: "EQ · 95 / 340 / 5 500 Hz"
                                value: (root.report.eq || []).map(x=>root.signed(x)).join("  /  ") + " dB"
                                hint:"Corrections larges et modérées du grave, du bas-médium et de la présence."
                            }
                            Treatment {
                                name:"Largeur stéréo"
                                value:root.number(root.report.width*100,0) + " %"
                                hint:"La composante latérale est réduite si la corrélation est faible."
                            }
                            Treatment {
                                name:"Compression · réduction max."
                                value: root.number(root.report.ratio,2) + "∶1   ·   " + root.number(root.report.compression) + " dB"
                                hint:"Seuil " + root.number(root.report.threshold) + " dBFS · Attaque 24 ms · Relâchement 175 ms"
                            }
                            Treatment {
                                name:"Gain avant limiteur"
                                value:root.signed(root.report.drive) + " dB"
                                hint:"Gain adapté à la cible et aux transitoires."
                            }
                            Treatment {
                                name:"Limiteur · réduction max."
                                value:root.number(root.report.limiting) + " dB"
                                hint:"Limiteur stéréo lié, anticipation de 4 ms."
                            }
                            Treatment {
                                name:"Ajustement final"
                                value:root.signed(root.report.trim) + " dB"
                                hint:"Correction après mesure des crêtes et du niveau du master."
                            }
                        }
                    }
                }
            }
            MasterInspection {
                id: inspector
                visible: root.page !== 0
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumHeight: 0
                tokens: root.tokens
                report: root.report
                samples: root.page === 2
                project: root.project
            }
        }
        Rectangle {
            visible: !root.current
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 0
            color: root.tokens.well
            radius: 5
            ColumnLayout {
                anchors.centerIn: parent
                width: parent.width - 64
                spacing: 18
                Ui.Icon { name: "wave"; color: root.tokens.accent; Layout.alignment: Qt.AlignHCenter; Layout.preferredWidth: 52; Layout.preferredHeight: 52 }
                Label {
                    Layout.fillWidth: true
                    text: root.busy ? root.notice : "Mastering du mix stéréo"
                    horizontalAlignment: Text.AlignHCenter
                    font.pixelSize: 20
                    font.weight: Font.DemiBold
                }
                Label {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    color: root.tokens.muted
                    text: root.busy ? "Mesure de l’arrangement, des effets et des résonances. Vous pouvez fermer cette fenêtre."
                        : "Choisissez un profil et lancez l’analyse pour comparer votre mix au master."
                }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Ui.ComboBox {
                id: encoding
                model: ["PCM 16 bits","PCM 24 bits","Float 32 bits"]
                currentIndex: 1
                Layout.preferredWidth: 132
                enabled: !root.busy
                Accessible.name: "Encodage WAV du master"
                onActivated: index => dither.checked = index === 0
            }
            Ui.CheckBox {
                id: dither
                text:"Dither"
                enabled: encoding.currentIndex !== 2 && !root.busy
                checked: false
                Accessible.description: "Dither triangulaire pour la quantification en PCM."
            }
            Ui.TextField {
                id: filePath
                objectName: "masterPath"
                Layout.fillWidth: true
                placeholderText: "Nouveau fichier WAV…"
                Accessible.name: "Destination du master WAV"
                enabled: !root.busy
                onAccepted: root.publish()
            }
            Ui.Button { text:"Parcourir…"; enabled:!root.busy; onClicked:root.browse() }
            Ui.Button {
                objectName: "masterExport"
                accent: true
                text:"Exporter le master"
                enabled:root.ready && !root.busy && !!filePath.text.trim()
                onClicked:root.publish()
            }
        }
        Label {
            objectName: "masterNotice"
            Layout.fillWidth: true
            text: root.notice
            textFormat: Text.PlainText
            elide: Text.ElideMiddle
            font.pixelSize: 12
            color: root.busy ? root.tokens.accent : !!root.commandError || !root.ready || root.report.previewError || (player.listening && root.preview.error)
                || root.report.after?.lufs < root.options.target-0.5 ? root.tokens.amber : root.tokens.muted
            HoverHandler { id: statusHover }
            ToolTip.visible: statusHover.hovered && truncated
            ToolTip.text: text
        }
    }
}
