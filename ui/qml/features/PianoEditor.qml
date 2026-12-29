pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Rectangle {
    id: editor
    objectName: "pianoEditor"
    required property var tokens
    property var project: ({})
    property var patternClip: null
    property real arrangementPosition: 0
    readonly property var notes: patternClip ? (patternClip.notes || []) : []
    property string selectedNote: ""
    property int firstKey: 60
    property string previousClip: ""
    property var gestureNote: null
    property real pointerOrigin: 0
    property real pointerOriginY: 0
    property int previewKey: 0
    property real previewStart: 0
    property real previewLength: 0
    property bool resizeGesture: false
    property bool gestureChanged: false
    property bool suppressClick: false
    readonly property real gridBeats: [1, 0.5, 0.25, 0.125][resolution.currentIndex]
    readonly property real contentLength: patternClip && Number(patternClip.length) > 0 ? Number(patternClip.length) : 8
    property real viewStart: 0
    property real viewLength: Math.min(8, contentLength)
    property real verticalPanRemainder: 0
    readonly property bool navigationFocus: visible && ((mode.currentIndex === 0 && piano.activeFocus) || (mode.currentIndex === 4 && curve.activeFocus))
    signal controllerEdit(string id, string payload)
    signal edit(string command, string note, real key, real velocity, real start, real length)
    signal quantize(real grid, real swing)
    signal clipEdit(string command, real first, real second)
    signal editProgram(string device, var values)
    signal editSample(string device, string pad, var values)
    color: tokens.panel
    border.color: tokens.border
    radius: tokens.radius
    function repaint() {
        if (piano)
            piano.requestPaint();
        if (curve && curve.visible)
            curve.requestPaint();
    }
    // Viewport state is local presentation state; no note is quantized or moved.
    function panTo(value) {
        viewStart = Math.max(0, Math.min(Math.max(0, contentLength - viewLength), value));
        repaint();
    }
    function panKeys(pixels) {
        verticalPanRemainder += pixels / Math.max(1, piano.height / 13);
        let keys = Math.trunc(verticalPanRemainder);
        verticalPanRemainder -= keys;
        firstKey = Math.max(0, Math.min(115, firstKey - keys));
    }
    function zoomAt(factor, x, span = Math.max(1, piano.width - 50), gutter = 50) {
        if (!patternClip || !isFinite(factor) || factor <= 0)
            return;
        let fraction = Math.max(0, Math.min(1, (x - gutter) / span));
        let anchor = viewStart + fraction * viewLength;
        viewLength = Math.max(Math.min(0.125, contentLength), Math.min(contentLength, viewLength / factor));
        panTo(anchor - fraction * viewLength);
    }
    function zoomBy(factor) {
        zoomAt(factor, 50 + Math.max(1, piano.width - 50) / 2);
    }
    function fitContent() {
        viewLength = contentLength;
        panTo(0);
    }
    function fitSelection() {
        if (mode.currentIndex === 4 && lane.selected && lane.valid) {
            viewLength = Math.min(1, contentLength);
            panTo(lane.position - viewLength / 2);
            return;
        }
        let note = mode.currentIndex === 4 ? null : notes.find(n => n.id === selectedNote);
        if (!note) {
            fitContent();
            return;
        }
        let span = Math.max(Math.min(0.125, contentLength), Math.min(contentLength, note.length * 1.5));
        viewLength = span;
        panTo(note.start - (span - note.length) / 2);
        firstKey = Math.max(0, Math.min(115, note.key - 6));
    }
    function navigate(id) {
        if (!patternClip || gestureNote !== null || lane.drawing || mode.currentIndex === 3)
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
            panTo(viewStart - viewLength / 8);
        else if (id === "view.scrollRight")
            panTo(viewStart + viewLength / 8);
        else if (id === "view.scrollUp")
            firstKey = Math.min(115, firstKey + 1);
        else if (id === "view.scrollDown")
            firstKey = Math.max(0, firstKey - 1);
        else
            return false;
        return true;
    }
    function showSynth() {
        mode.currentIndex = 3;
    }
    function cancelGesture() {
        gestureNote = null;
        gestureChanged = false;
        suppressClick = true;
        repaint();
    }
    function number(text) {
        let s = String(text).trim();
        return s === "" ? NaN : Number(s.replace(",", "."));
    }
    function selectNote(note) {
        selectedNote = note.id;
        keyField.text = String(note.key);
        velocityField.text = String(note.velocity);
        startField.text = String(note.start);
        lengthField.text = String(note.length);
        editor.repaint();
    }
    function applyClip(command) {
        if (command === "clip.move")
            editor.clipEdit(command, editor.number(clipStart.text), 0);
        else if (command === "clip.properties")
            editor.clipEdit(command, editor.number(clipGain.text), 0);
    }
    function quantify() {
        editor.quantize(editor.gridBeats, editor.number(swing.text) / 100);
    }
    function apply(command) {
        if (command === "note.remove") {
            editor.edit(command, selectedNote, 0, 0, 0, 0);
            return;
        }
        editor.edit(command, selectedNote, number(keyField.text), number(velocityField.text), number(startField.text), number(lengthField.text));
    }
    onPatternClipChanged: {
        cancelGesture();
        let selected = notes.find(n => n.id === selectedNote);
        if (selected)
            selectNote(selected);
        else
            selectedNote = "";
        let id = patternClip ? patternClip.id : "";
        if (lane && ccChannel && id !== previousClip)
            lane.reset(patternClip);
        if (id !== previousClip) {
            viewLength = Math.min(8, contentLength);
            viewStart = 0;
            verticalPanRemainder = 0;
            previousClip = id;
            let incomingNotes = patternClip ? (patternClip.notes || []) : [];
            if (incomingNotes.length)
                firstKey = Math.max(0, Math.min(115, incomingNotes.reduce((key, n) => Math.min(key, n.key), 115)));
            else if (patternClip && patternClip.pads && patternClip.pads.length) {
                firstKey = Math.min(115, patternClip.pads[0].note);
                keyField.text = String(patternClip.pads[0].note);
            }
        }
        viewLength = Math.max(Math.min(0.125, contentLength), Math.min(contentLength, viewLength));
        panTo(viewStart);
        editor.repaint();
    }
    onNotesChanged: editor.repaint()
    onFirstKeyChanged: editor.repaint()
    onVisibleChanged: if (!visible)
        cancelGesture()
    onViewStartChanged: editor.repaint()
    onViewLengthChanged: editor.repaint()
    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 8
        spacing: 4
        RowLayout {
            Layout.fillWidth: true
            spacing: 8
            Label {
                Layout.fillWidth: true
                Layout.minimumWidth: 50
                text: editor.patternClip ? (editor.patternClip.displayName || editor.patternClip.patternName || "Notes") : "Notes"
                color: editor.tokens.accent
                font.bold: true
                font.pixelSize: 12
                textFormat: Text.PlainText
                elide: Text.ElideRight
                Accessible.name: "Contenu musical " + text
            }
            Label {
                objectName: "pianoLinkedScope"
                visible: editor.patternClip && Number(editor.patternClip.linkedCount || 0) > 1
                text: "Lié · " + (editor.patternClip ? editor.patternClip.linkedCount || 0 : 0)
                color: editor.tokens.amber
                font.pixelSize: 12
                Accessible.name: "Contenu musical lié à " + (editor.patternClip ? editor.patternClip.linkedCount || 0 : 0) + " instances : " + (editor.patternClip ? (editor.patternClip.linkedClips || []).map(id => "#" + id).join(", ") : "")
                ToolTip.visible: hovered
                ToolTip.text: Accessible.name
                HoverHandler {
                    id: linkHover
                }
                readonly property bool hovered: linkHover.hovered
            }
            TabBar {
                id: mode
                objectName: "noteViewMode"
                implicitWidth: 408
                Layout.preferredWidth: Math.min(408, editor.width * 0.65)
                onCurrentIndexChanged: editor.cancelGesture()
                Ui.TabButton {
                    width: mode.width / 5
                    objectName: "pianoTab"
                    text: "Piano"
                }
                Ui.TabButton {
                    width: mode.width / 5
                    objectName: "stepsTab"
                    text: "Pas"
                }
                Ui.TabButton {
                    width: mode.width / 5
                    objectName: "listTab"
                    text: "Liste"
                }
                Ui.TabButton {
                    width: mode.width / 5
                    objectName: "synthTab"
                    text: editor.patternClip && editor.patternClip.deviceKind === "SubtractiveSynth" ? "Synthé" : "Instrument"
                }
                Ui.TabButton {
                    width: mode.width / 5
                    objectName: "controllerTab"
                    text: "CC"
                    Accessible.name: "Éditer les contrôleurs MIDI du motif"
                }
            }
            Label {
                text: mode.currentIndex === 4 ? lane.events.length + " CC" : editor.notes.length + " notes"
                color: editor.tokens.muted
                font.pixelSize: 11
            }
        }
        Flow {
            Layout.fillWidth: true
            visible: mode.currentIndex < 3
            spacing: 8
            Row {
                spacing: 4
                Label {
                    text: "Grille"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                    height: 28
                    verticalAlignment: Text.AlignVCenter
                }
                Ui.ComboBox {
                    id: resolution
                    objectName: "noteResolution"
                    model: ["1/4", "1/8", "1/16", "1/32"]
                    currentIndex: 2
                    width: 78
                    height: 28
                    onCurrentIndexChanged: editor.repaint()
                    Accessible.name: "Grille de création et quantification des notes"
                }
            }
            Row {
                spacing: 4
                Label {
                    text: "Page"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                    height: 28
                    verticalAlignment: Text.AlignVCenter
                }
                SpinBox {
                    id: page
                    objectName: "notePage"
                    from: 0
                    to: Math.max(0, Math.ceil(editor.contentLength / 8) - 1)
                    value: Math.floor(editor.viewStart / 8)
                    wheelEnabled: false
                    onValueModified: editor.panTo(value * 8)
                    width: 116
                    height: 32
                    Accessible.name: "Page de huit beats"
                }
            }
            Row {
                spacing: 4
                Label {
                    text: "Note basse"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                    height: 28
                    verticalAlignment: Text.AlignVCenter
                }
                SpinBox {
                    from: 0
                    to: 115
                    value: editor.firstKey
                    wheelEnabled: false
                    onValueModified: editor.firstKey = value
                    width: 116
                    height: 32
                    Accessible.name: "Première hauteur visible dans le piano"
                }
            }
            Row {
                spacing: 4
                Label {
                    text: "Swing %"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                    height: 28
                    verticalAlignment: Text.AlignVCenter
                }
                Ui.TextField {
                    id: swing
                    objectName: "noteSwing"
                    text: "0"
                    width: 48
                    height: 28
                    selectByMouse: true
                    Accessible.name: "Décalage swing de zéro à cent pour cent"
                }
            }
            Ui.Button {
                objectName: "quantizeNotesButton"
                text: "Quantifier"
                height: 28
                onClicked: editor.quantize(editor.gridBeats, editor.number(swing.text) / 100)
                Accessible.name: "Quantifier les notes sur la grille et le swing choisis, une étape annulable"
            }
        }
        StackLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 100
            currentIndex: mode.currentIndex
            Item {
                Canvas {
                    id: piano
                    objectName: "pianoCanvas"
                    anchors.fill: parent
                    anchors.rightMargin: 14
                    anchors.bottomMargin: 14
                    Accessible.role: Accessible.Graphic
                    Accessible.name: "Piano roll ; une liste et des champs numériques offrent les mêmes éditions"
                    onWidthChanged: requestPaint()
                    onHeightChanged: requestPaint()
                    onPaint: {
                        let ctx = getContext("2d");
                        ctx.clearRect(0, 0, width, height);
                        ctx.fillStyle = editor.tokens.background;
                        ctx.fillRect(0, 0, width, height);
                        let label = 50, span = Math.max(1, width - label), row = height / 13;
                        ctx.font = Math.min(12, Math.max(9, row - 2)) + "px sans-serif";
                        ctx.textBaseline = "middle";
                        for (let r = 0; r < 13; ++r) {
                            let key = editor.firstKey + 12 - r;
                            ctx.fillStyle = [1, 3, 6, 8, 10].indexOf(key % 12) >= 0 ? editor.tokens.surface : editor.tokens.panel;
                            ctx.fillRect(0, r * row, label, row);
                            ctx.fillStyle = editor.tokens.text;
                            ctx.fillText(["Do", "Do♯", "Ré", "Ré♯", "Mi", "Fa", "Fa♯", "Sol", "Sol♯", "La", "La♯", "Si"][key % 12] + (Math.floor(key / 12) - 1), 5, (r + 0.5) * row);
                            ctx.strokeStyle = editor.tokens.border;
                            ctx.beginPath();
                            ctx.moveTo(0, r * row);
                            ctx.lineTo(width, r * row);
                            ctx.stroke();
                        }
                        ctx.strokeStyle = editor.tokens.border;
                        // Bound drawing cost when fitting a long pattern; the edit
                        // grid itself stays unchanged, including off-grid notes.
                        let drawGrid = editor.gridBeats * Math.max(1, Math.ceil(editor.viewLength / editor.gridBeats / 512));
                        let firstGrid = Math.ceil(editor.viewStart / drawGrid) * drawGrid;
                        for (let t = firstGrid; t <= editor.viewStart + editor.viewLength + 0.00001; t += drawGrid) {
                            let x = label + (t - editor.viewStart) / editor.viewLength * span;
                            ctx.beginPath();
                            ctx.moveTo(x, 0);
                            ctx.lineTo(x, height);
                            ctx.stroke();
                        }
                        for (let note of editor.notes) {
                            let position = editor.gestureNote && editor.gestureNote.id === note.id ? editor.previewStart : note.start;
                            let length = editor.gestureNote && editor.gestureNote.id === note.id ? editor.previewLength : note.length;
                            let displayedKey = editor.gestureNote && editor.gestureNote.id === note.id ? editor.previewKey : note.key;
                            if (position + length <= editor.viewStart || position >= editor.viewStart + editor.viewLength || displayedKey < editor.firstKey || displayedKey > editor.firstKey + 12)
                                continue;
                            let start = Math.max(position, editor.viewStart), end = Math.min(position + length, editor.viewStart + editor.viewLength);
                            let x = label + (start - editor.viewStart) / editor.viewLength * span;
                            let y = (editor.firstKey + 12 - displayedKey) * row + 1;
                            ctx.globalAlpha = note.id === editor.selectedNote ? 1 : 0.45 + note.velocity / 127 * 0.55;
                            ctx.fillStyle = note.id === editor.selectedNote ? editor.tokens.text : editor.tokens.accent;
                            ctx.fillRect(x, y, Math.max(2, (end - start) / editor.viewLength * span), Math.max(2, row - 2));
                            ctx.globalAlpha = 1;
                        }
                    }
                    MouseArea {
                        anchors.fill: parent
                        acceptedButtons: Qt.LeftButton
                        function hit(mouse) {
                            if (mouse.x < 50)
                                return null;
                            let time = editor.viewStart + (mouse.x - 50) / Math.max(1, width - 50) * editor.viewLength;
                            let key = editor.firstKey + 12 - Math.min(12, Math.floor(mouse.y / Math.max(1, height) * 13));
                            return editor.notes.find(n => n.key === key && n.start <= time && n.start + n.length > time) || null;
                        }
                        onPressed: function (mouse) {
                            piano.forceActiveFocus();
                            editor.gestureChanged = false;
                            editor.suppressClick = false;
                            let note = hit(mouse);
                            if (!note)
                                return;
                            editor.selectNote(note);
                            editor.gestureNote = note;
                            editor.pointerOrigin = mouse.x;
                            editor.pointerOriginY = mouse.y;
                            editor.previewKey = note.key;
                            editor.suppressClick = true;
                            editor.previewStart = note.start;
                            editor.previewLength = note.length;
                            let edge = 50 + (note.start + note.length - editor.viewStart) / editor.viewLength * Math.max(1, width - 50);
                            editor.resizeGesture = Math.abs(mouse.x - edge) <= 7;
                        }
                        onPositionChanged: function (mouse) {
                            if (!pressed || !editor.gestureNote)
                                return;
                            let delta = (mouse.x - editor.pointerOrigin) / Math.max(1, width - 50) * editor.viewLength;
                            let note = editor.gestureNote;
                            if (editor.resizeGesture)
                                editor.previewLength = Math.max(0.001, Math.min(editor.patternClip.length - note.start, note.length + delta));
                            else {
                                let keyDelta = Math.round((editor.pointerOriginY - mouse.y) * 13 / Math.max(1, height));
                                editor.previewKey = Math.max(editor.firstKey, Math.min(editor.firstKey + 12, note.key + keyDelta));
                                editor.previewStart = Math.max(0, Math.min(editor.patternClip.length - note.length, note.start + delta));
                            }
                            editor.gestureChanged = editor.previewKey !== note.key || Math.abs(editor.previewStart - note.start) + Math.abs(editor.previewLength - note.length) > 0.000001;
                            editor.repaint();
                        }
                        onReleased: {
                            if (!editor.gestureNote)
                                return;
                            let note = editor.gestureNote, start = editor.previewStart, length = editor.previewLength, commit = editor.gestureChanged;
                            editor.gestureNote = null;
                            editor.repaint();
                            if (commit)
                                editor.edit("note.set", note.id, editor.previewKey, note.velocity, start, length);
                        }
                        onCanceled: editor.cancelGesture()
                        Shortcut {
                            sequence: "Escape"
                            enabled: editor.gestureNote !== null
                            onActivated: editor.cancelGesture()
                        }
                        onClicked: function (mouse) {
                            if (editor.suppressClick) {
                                editor.suppressClick = false;
                                editor.gestureChanged = false;
                                return;
                            }
                            if (mouse.x < 50 || !editor.patternClip)
                                return;
                            let time = editor.viewStart + (mouse.x - 50) / Math.max(1, width - 50) * editor.viewLength;
                            let key = editor.firstKey + 12 - Math.min(12, Math.floor(mouse.y / Math.max(1, height) * 13));
                            let hit = editor.notes.find(n => n.key === key && n.start <= time && n.start + n.length > time);
                            if (hit)
                                editor.selectNote(hit);
                            else {
                                let start = Math.max(0, Math.floor(time / editor.gridBeats) * editor.gridBeats);
                                editor.edit("note.add", "", key, editor.number(velocityField.text), start, Math.min(editor.gridBeats, editor.patternClip.length - start));
                            }
                        }
                    }
                    Ui.ViewportNavigation {
                        objectName: "pianoViewportNavigation"
                        anchors.fill: parent
                        navigationEnabled: !!editor.patternClip && editor.gestureNote === null
                        horizontalZoomEnabled: true
                        verticalZoomEnabled: false
                        onPanRequested: function (dx, dy) {
                            editor.panTo(editor.viewStart + dx / Math.max(1, width - 50) * editor.viewLength);
                            editor.panKeys(dy);
                        }
                        onZoomRequested: function (steps, x) {
                            editor.zoomAt(Math.pow(1.25, steps), x);
                        }
                        onNavigated: piano.forceActiveFocus()
                    }
                }
                Ui.ScrollBar {
                    objectName: "pianoTimelineScrollBar"
                    anchors.left: parent.left
                    anchors.leftMargin: 50
                    anchors.right: parent.right
                    anchors.rightMargin: 14
                    anchors.bottom: parent.bottom
                    orientation: Qt.Horizontal
                    size: Math.min(1, editor.viewLength / editor.contentLength)
                    position: editor.viewStart / editor.contentLength
                    policy: ScrollBar.AsNeeded
                    visible: size < 1
                    onPositionChanged: if (pressed)
                        editor.panTo(position * editor.contentLength)
                    Accessible.name: "Position temporelle du piano roll"
                }
                Ui.ScrollBar {
                    objectName: "pianoPitchScrollBar"
                    anchors.top: parent.top
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: 14
                    anchors.right: parent.right
                    orientation: Qt.Vertical
                    size: 13 / 128
                    position: (115 - editor.firstKey) / 128
                    policy: ScrollBar.AlwaysOn
                    onPositionChanged: if (pressed)
                        editor.firstKey = Math.max(0, Math.min(115, 115 - Math.round(position * 128)))
                    Accessible.name: "Hauteurs visibles du piano roll"
                }
            }
            GridView {
                id: stepsScroll
                objectName: "stepsView"
                clip: true
                cellWidth: width / Math.max(4, Math.min(16, Math.floor((width + 3) / 38)))
                cellHeight: 37
                // Virtualized delegates keep Fit content useful for long patterns.
                model: Math.ceil(editor.viewLength / editor.gridBeats)
                ScrollBar.vertical: Ui.ScrollBar {
                    policy: ScrollBar.AsNeeded
                }
                delegate: Ui.Button {
                    required property int index
                    property real at: editor.viewStart + index * editor.gridBeats
                    property var present: editor.notes.filter(n => n.key === editor.number(keyField.text) && n.start < at + editor.gridBeats && n.start + n.length > at)
                    width: stepsScroll.cellWidth - 3
                    height: 34
                    text: String(index + 1) + (present.length ? " •" + present.length : "")
                    highlighted: present.length > 0
                    Accessible.name: "Pas " + (index + 1) + ", " + present.length + " événements présents ou traversants"
                    ToolTip.visible: hovered
                    ToolTip.text: present.length ? "Choisir la note ; un second clic retire uniquement cette note sélectionnée" : "Ajouter une note à cette hauteur et cette position"
                    onClicked: {
                        let selected = present.find(n => n.id === editor.selectedNote);
                        if (selected)
                            editor.edit("note.remove", selected.id, selected.key, selected.velocity, selected.start, selected.length);
                        else if (present.length)
                            editor.selectNote(present[0]);
                        else if (editor.patternClip)
                            editor.edit("note.add", "", editor.number(keyField.text), editor.number(velocityField.text), at, Math.min(editor.gridBeats, editor.patternClip.length - at));
                    }
                }
            }
            ListView {
                id: noteList
                objectName: "noteList"
                clip: true
                model: editor.notes
                ScrollBar.vertical: Ui.ScrollBar {
                    policy: ScrollBar.AsNeeded
                }
                delegate: ItemDelegate {
                    required property var modelData
                    required property int index
                    objectName: index === 0 ? "firstNoteRow" : "noteRow"
                    width: noteList.width
                    height: 28
                    text: "#" + modelData.id + "  • note " + modelData.key + "  • beat " + modelData.start.toFixed(4) + "  • durée " + modelData.length.toFixed(4) + "  • vélocité " + modelData.velocity
                    highlighted: editor.selectedNote === modelData.id
                    Accessible.name: text
                    onClicked: editor.selectNote(modelData)
                    Keys.onReturnPressed: editor.selectNote(modelData)
                }
            }
            StackLayout {
                currentIndex: editor.patternClip && editor.patternClip.deviceKind === "SubtractiveSynth" ? 0 : 1
                SynthEditor {
                    tokens: editor.tokens
                    device: editor.patternClip ? editor.patternClip.device : ""
                    program: editor.patternClip ? editor.patternClip.synth : null
                    programText: editor.patternClip ? editor.patternClip.synthText : null
                    onApply: function (values) {
                        editor.editProgram(device, values);
                    }
                }
                SampleEditor {
                    tokens: editor.tokens
                    device: editor.patternClip ? editor.patternClip.device : ""
                    deviceType: editor.patternClip ? editor.patternClip.deviceKind : ""
                    sample: editor.patternClip ? editor.patternClip.sample : null
                    pads: editor.patternClip ? editor.patternClip.pads : []
                    onApply: function (pad, values) {
                        editor.editSample(device, pad, values);
                    }
                }
            }
            ColumnLayout {
                id: lane
                objectName: "controllerEditor"
                spacing: 5
                readonly property var events: editor.patternClip ? (editor.patternClip.controllers || []) : []
                readonly property int mainChannel: editor.patternClip ? editor.patternClip.channel || 1 : 1
                readonly property bool frozen: !!editor.patternClip && (editor.project.tracks || []).some(t => t.id === editor.patternClip.trackId && t.frozen)
                readonly property int channel: ccChannel.currentIndex + 1
                readonly property real number: editor.number(ccNumber.text)
                readonly property real value: editor.number(ccValue.text)
                readonly property real position: editor.number(ccAt.text)
                readonly property bool validFilter: channel >= 1 && channel <= 16 && validSeven(number)
                readonly property bool valid: validFilter && validSeven(value) && position >= 0 && position <= editor.contentLength
                readonly property var series: visible ? events.filter(c => c.channel === channel && c.controller === number) : []
                property string selected: ""
                property bool drawing: false
                property bool changed: false
                property real pressX: 0
                property real pressY: 0
                function validSeven(n) {
                    return Number.isInteger(n) && n >= 0 && n <= 127;
                }
                function choose(c, reveal) {
                    selected = c.id;
                    ccChannel.currentIndex = c.channel - 1;
                    ccNumber.text = String(c.controller);
                    ccValue.text = String(c.value);
                    ccAt.text = String(c.position);
                    if (reveal && (c.position < editor.viewStart || c.position > editor.viewStart + editor.viewLength))
                        editor.panTo(c.position - editor.viewLength / 2);
                    curve.requestPaint();
                }
                function cancel() {
                    drawing = false;
                    changed = false;
                    let current = events.find(c => c.id === selected);
                    if (current)
                        choose(current, false);
                    else
                        selected = "";
                    curve.requestPaint();
                }
                function reset(clip) {
                    drawing = false;
                    changed = false;
                    selected = "";
                    ccChannel.currentIndex = clip && clip.channel ? clip.channel - 1 : 0;
                    ccNumber.text = "64";
                    ccValue.text = "127";
                    ccAt.text = "0";
                }
                function submit(action) {
                    let clip = editor.patternClip;
                    if (!clip || frozen || (action !== "add" && !selected))
                        return;
                    let payload = {session: String(clip.session), revision: String(clip.revision), clip: String(clip.id)};
                    if (action !== "add")
                        payload.id = selected;
                    if (action !== "remove") {
                        if (!valid)
                            return;
                        payload.position = position;
                        payload.channel = channel;
                        payload.controller = number;
                        payload.value = value;
                    }
                    editor.controllerEdit(action === "remove" ? "controller.remove" : "controller.set", JSON.stringify(payload));
                }
                Component.onCompleted: reset(editor.patternClip)
                onEventsChanged: if (curve && ccChannel)
                    cancel()
                onVisibleChanged: {
                    if (!curve)
                        return;
                    if (visible)
                        curve.requestPaint();
                    else if (ccChannel)
                        cancel();
                }
                onSeriesChanged: if (curve)
                    curve.requestPaint()
                RowLayout {
                    Layout.fillWidth: true
                    Label {
                        text: "Canal"
                        color: editor.tokens.muted
                    }
                    Ui.ComboBox {
                        id: ccChannel
                        objectName: "controllerChannel"
                        Layout.preferredWidth: 68
                        model: Array.from({length: 16}, (_, i) => String(i + 1))
                        Accessible.name: "Canal MIDI du contrôleur de 1 à 16"
                    }
                    Label { text: "CC"; color: editor.tokens.muted }
                    Ui.TextField {
                        id: ccNumber
                        objectName: "controllerNumber"
                        Layout.preferredWidth: 57
                        text: "64"
                        validator: IntValidator { bottom: 0; top: 127 }
                        Accessible.name: "Numéro de contrôleur entre 0 et 127"
                    }
                    Ui.ComboBox {
                        objectName: "controllerPresets"
                        Layout.preferredWidth: 157
                        readonly property var codes: [64, 1, 7, 10, 11, 74]
                        model: ["64 · Pédale", "1 · Modulation", "7 · Volume", "10 · Pan", "11 · Expression", "74 · Brillance"]
                        currentIndex: codes.indexOf(lane.number)
                        displayText: currentIndex < 0 ? "Autre CC" : currentText
                        onActivated: ccNumber.text = String(codes[currentIndex])
                        Accessible.name: "Contrôleurs courants"
                    }
                    Label {
                        Layout.fillWidth: true
                        text: lane.channel !== lane.mainChannel ? "Canal des notes " + lane.mainChannel + " · CC conservé pour l’export" : lane.number === 64 ? "Pédale active dès 64" : "Envoyé à la sortie MIDI"
                        color: lane.channel !== lane.mainChannel ? editor.tokens.amber : editor.tokens.muted
                        elide: Text.ElideRight
                        font.pixelSize: 11
                    }
                    Ui.Button {
                        text: "Cadrer"
                        quiet: true
                        onClicked: editor.fitContent()
                        Accessible.name: "Cadrer le motif entier"
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Canvas {
                        id: curve
                        objectName: "controllerCurve"
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        Layout.minimumHeight: 65
                        Accessible.role: Accessible.Graphic
                        Accessible.name: "Courbe de contrôleur MIDI, valeurs modifiables dans la liste"
                        readonly property real span: Math.max(1, width - 49)
                        readonly property real range: Math.max(1, height - 23)
                        function pointX(t) {
                            return 40 + (t - editor.viewStart) / editor.viewLength * span;
                        }
                        function pointY(v) {
                            return 7 + (127 - v) / 127 * range;
                        }
                        onWidthChanged: requestPaint()
                        onHeightChanged: requestPaint()
                        onPaint: {
                            if (!visible || !width || !height)
                                return;
                            let ctx = getContext("2d");
                            ctx.fillStyle = editor.tokens.background;
                            ctx.fillRect(0, 0, width, height);
                            ctx.font = "11px sans-serif";
                            ctx.textBaseline = "middle";
                            for (let mark of [0, 64, 127]) {
                                let y = pointY(mark);
                                ctx.fillStyle = editor.tokens.muted;
                                ctx.fillText(String(mark), 5, y);
                                ctx.fillStyle = mark === 64 && lane.number === 64 ? editor.tokens.amber : editor.tokens.border;
                                ctx.globalAlpha = 0.6;
                                ctx.fillRect(40, y, span, 1);
                                ctx.globalAlpha = 1;
                            }
                            let step = Math.pow(2, Math.ceil(Math.log2(editor.viewLength * 62 / span)));
                            for (let t = Math.ceil(editor.viewStart / step) * step; t <= editor.viewStart + editor.viewLength; t += step) {
                                let x = pointX(t);
                                ctx.fillStyle = editor.tokens.border;
                                ctx.fillRect(x, 7, 1, range);
                                ctx.fillStyle = editor.tokens.muted;
                                ctx.fillText(String(Number(t.toFixed(4))), x - 3, height - 7);
                            }
                            let last = null, start = 40;
                            for (let c of lane.series) {
                                if (c.position < editor.viewStart) {
                                    last = c.value;
                                    continue;
                                }
                                if (c.position > editor.viewStart + editor.viewLength)
                                    break;
                                let x = pointX(c.position), y = pointY(c.value);
                                if (last !== null) {
                                    ctx.fillStyle = editor.tokens.accent;
                                    ctx.fillRect(start, pointY(last), x - start, 2);
                                    ctx.fillRect(x, Math.min(pointY(last), y), 1, Math.abs(pointY(last) - y));
                                }
                                last = c.value;
                                start = x;
                                ctx.fillStyle = c.id === lane.selected ? editor.tokens.text : editor.tokens.accent;
                                ctx.beginPath();
                                ctx.arc(x, y, c.id === lane.selected ? 6 : 4, 0, 2 * Math.PI);
                                ctx.fill();
                            }
                            if (last !== null) {
                                ctx.fillStyle = editor.tokens.accent;
                                ctx.fillRect(start, pointY(last), width - 9 - start, 2);
                            }
                            if (lane.drawing && lane.changed && lane.valid) {
                                ctx.fillStyle = editor.tokens.amber;
                                ctx.fillRect(pointX(lane.position) - 5, pointY(lane.value) - 5, 10, 10);
                            }
                        }
                        MouseArea {
                            anchors.fill: parent
                            enabled: !lane.frozen && lane.validFilter
                            preventStealing: true
                            function locate(mouse) {
                                let t = editor.viewStart + (mouse.x - 40) / curve.span * editor.viewLength;
                                let pos = mouse.modifiers & Qt.ShiftModifier ? Math.round(t / editor.gridBeats) * editor.gridBeats : t;
                                ccAt.text = String(Number(Math.max(0, Math.min(editor.contentLength, pos)).toFixed(7)));
                                ccValue.text = String(Math.round(127 * Math.max(0, Math.min(1, 1 - (mouse.y - 7) / curve.range))));
                                lane.changed = true;
                                curve.requestPaint();
                            }
                            onPressed: function (mouse) {
                                if (mouse.x < 32 || mouse.y > height - 10)
                                    return;
                                curve.forceActiveFocus();
                                let found = null, best = 100;
                                for (let c of lane.series) {
                                    let d = Math.pow(curve.pointX(c.position) - mouse.x, 2) + Math.pow(curve.pointY(c.value) - mouse.y, 2);
                                    if (d <= best) {
                                        found = c;
                                        best = d;
                                    }
                                }
                                lane.pressX = mouse.x;
                                lane.pressY = mouse.y;
                                lane.drawing = true;
                                lane.changed = false;
                                if (found)
                                    lane.choose(found, false);
                                else {
                                    lane.selected = "";
                                    locate(mouse);
                                }
                            }
                            onPositionChanged: function (mouse) {
                                if (pressed && lane.drawing && (lane.changed || Math.abs(mouse.x - lane.pressX) + Math.abs(mouse.y - lane.pressY) >= 3))
                                    locate(mouse);
                            }
                            onReleased: {
                                let commit = lane.drawing && lane.changed;
                                lane.drawing = false;
                                if (commit)
                                    lane.submit(lane.selected ? "update" : "add");
                                curve.requestPaint();
                            }
                            onCanceled: lane.cancel()
                        }
                        Shortcut {
                            sequence: "Escape"
                            enabled: lane.drawing
                            onActivated: lane.cancel()
                        }
                        Ui.ViewportNavigation {
                            anchors.fill: parent
                            navigationEnabled: !!editor.patternClip && !lane.drawing
                            onPanRequested: function (dx, dy) {
                                editor.panTo(editor.viewStart + (dx || dy) / curve.span * editor.viewLength);
                            }
                            onZoomRequested: function (steps, x) {
                                editor.zoomAt(Math.pow(1.25, steps), x, curve.span, 40);
                            }
                            onNavigated: curve.forceActiveFocus()
                        }
                    }
                    ListView {
                        id: ccList
                        objectName: "controllerList"
                        Layout.preferredWidth: Math.min(253, editor.width * 0.34)
                        Layout.fillHeight: true
                        clip: true
                        model: lane.events
                        ScrollBar.vertical: Ui.ScrollBar {}
                        delegate: ItemDelegate {
                            required property var modelData
                            required property int index
                            width: ccList.width - 12
                            height: 28
                            highlighted: lane.selected === modelData.id
                            text: "C" + modelData.channel + " · CC" + modelData.controller + " = " + modelData.value + " · " + Number(modelData.position.toFixed(5))
                            Accessible.name: "Canal " + modelData.channel + ", CC " + modelData.controller + ", valeur " + modelData.value + ", beat " + modelData.position
                            onClicked: lane.choose(modelData, true)
                            Keys.onReturnPressed: lane.choose(modelData, true)
                        }
                        Label {
                            visible: !ccList.count
                            anchors.centerIn: parent
                            width: parent.width - 12
                            text: "Cliquez dans la courbe pour ajouter un point."
                            color: editor.tokens.muted
                            wrapMode: Text.Wrap
                        }
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    enabled: !lane.frozen
                    Label { text: "Beat"; color: editor.tokens.muted }
                    Ui.TextField {
                        id: ccAt
                        objectName: "controllerPosition"
                        Layout.preferredWidth: 92
                        text: "0"
                        Accessible.name: "Position dans le motif en beats"
                    }
                    Label { text: "Valeur"; color: editor.tokens.muted }
                    Ui.TextField {
                        id: ccValue
                        objectName: "controllerValue"
                        Layout.preferredWidth: 60
                        text: "127"
                        validator: IntValidator { bottom: 0; top: 127 }
                        Accessible.name: "Valeur de 0 à 127"
                    }
                    Ui.Button {
                        objectName: "addController"
                        text: "Ajouter"
                        accent: true
                        enabled: lane.valid && !!editor.patternClip
                        onClicked: lane.submit("add")
                    }
                    Ui.Button {
                        objectName: "setController"
                        text: "Modifier"
                        enabled: lane.valid && !!lane.selected
                        onClicked: lane.submit("update")
                    }
                    Ui.Button {
                        objectName: "removeController"
                        text: "Supprimer"
                        enabled: !!lane.selected
                        onClicked: lane.submit("remove")
                    }
                    Item { Layout.fillWidth: true }
                }
                Label {
                    Layout.fillWidth: true
                    color: lane.frozen || !lane.valid ? editor.tokens.amber : editor.tokens.muted
                    font.pixelSize: 11
                    text: lane.frozen ? "Réactivez la piste pour modifier le motif." : !lane.valid ? "Saisissez un beat dans le motif, un numéro et une valeur CC de 0 à 127." : "Glisser pour déplacer · Maj pour suivre la grille · Échap pour annuler · Ctrl+molette pour zoomer"
                    elide: Text.ElideRight
                    Accessible.name: text
                }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            visible: mode.currentIndex < 3
            spacing: 6
            ColumnLayout {
                Layout.preferredWidth: 64
                spacing: 2
                Label {
                    text: "Note MIDI"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: keyField
                    objectName: "noteKey"
                    text: "60"
                    Layout.fillWidth: true
                    selectByMouse: true
                    Accessible.name: "Hauteur MIDI zéro à cent vingt-sept"
                }
            }
            ColumnLayout {
                Layout.preferredWidth: 64
                spacing: 2
                Label {
                    text: "Vélocité"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: velocityField
                    objectName: "noteVelocity"
                    text: "100"
                    Layout.fillWidth: true
                    selectByMouse: true
                    Accessible.name: "Vélocité un à cent vingt-sept"
                }
            }
            ColumnLayout {
                Layout.preferredWidth: 84
                spacing: 2
                Label {
                    text: "Début · beat"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: startField
                    objectName: "noteStart"
                    text: "0"
                    Layout.fillWidth: true
                    selectByMouse: true
                    Accessible.name: "Début relatif de note en beats"
                }
            }
            ColumnLayout {
                Layout.preferredWidth: 84
                spacing: 2
                Label {
                    text: "Durée · beats"
                    color: editor.tokens.muted
                    font.pixelSize: 11
                }
                Ui.TextField {
                    id: lengthField
                    objectName: "noteLength"
                    text: "0.25"
                    Layout.fillWidth: true
                    selectByMouse: true
                    Accessible.name: "Durée de note en beats"
                }
            }
            Ui.Button {
                objectName: "addNoteButton"
                text: "Ajouter"
                Layout.alignment: Qt.AlignBottom
                enabled: editor.patternClip !== null
                onClicked: editor.apply("note.add")
            }
            Ui.Button {
                objectName: "setNoteButton"
                text: "Modifier"
                Layout.alignment: Qt.AlignBottom
                enabled: editor.selectedNote !== ""
                onClicked: editor.apply("note.set")
                Accessible.name: "Modifier la note sélectionnée numéro " + editor.selectedNote
            }
            Ui.Button {
                objectName: "removeNoteButton"
                text: "Supprimer"
                Layout.alignment: Qt.AlignBottom
                enabled: editor.selectedNote !== ""
                onClicked: editor.apply("note.remove")
            }
            Item {
                Layout.fillWidth: true
            }
        }
        RowLayout {
            Layout.fillWidth: true
            visible: mode.currentIndex < 3
            spacing: 6
            Label {
                text: "Clip · beat"
                color: editor.tokens.muted
                font.pixelSize: 11
            }
            Ui.TextField {
                id: clipStart
                objectName: "musicalClipStart"
                enabled: editor.patternClip && editor.patternClip.context !== "Launcher"
                text: editor.patternClip && editor.patternClip.context !== "Launcher" ? String(editor.patternClip.start) : "—"
                Layout.preferredWidth: 68
                selectByMouse: true
                Accessible.name: "Position du clip musical dans l'arrangement, indisponible dans le lanceur"
            }
            Ui.Button {
                objectName: "musicalClipMove"
                text: "Déplacer"
                enabled: editor.patternClip && editor.patternClip.context !== "Launcher"
                onClicked: editor.clipEdit("clip.move", editor.number(clipStart.text), 0)
                Accessible.name: "Déplacer le clip au beat saisi"
            }
            Ui.Button {
                text: editor.patternClip && editor.patternClip.context === "Launcher" ? "Copier au curseur" : "Dupliquer"
                enabled: editor.patternClip !== null
                onClicked: editor.clipEdit("clip.duplicate", editor.patternClip.context === "Launcher" ? editor.arrangementPosition : editor.patternClip.start + editor.patternClip.length, 0)
                Accessible.name: editor.patternClip && editor.patternClip.context === "Launcher" ? "Copier le pattern dans l’arrangement au curseur, " + editor.arrangementPosition + " beats" : "Copier le pattern avec des notes indépendantes"
            }
            Label {
                text: "Gain clip"
                color: editor.tokens.muted
                font.pixelSize: 11
            }
            Ui.TextField {
                id: clipGain
                objectName: "musicalClipGain"
                text: editor.patternClip ? String(editor.patternClip.gain) : "1"
                Layout.preferredWidth: 58
                selectByMouse: true
                Accessible.name: "Gain local du clip musical"
            }
            Ui.Button {
                objectName: "applyMusicalGainButton"
                text: "Appliquer"
                enabled: editor.patternClip !== null
                onClicked: editor.clipEdit("clip.properties", editor.number(clipGain.text), 0)
                Accessible.name: "Appliquer le gain local du clip musical"
            }
            Item {
                Layout.fillWidth: true
            }
        }
        Label {
            Layout.fillWidth: true
            visible: mode.currentIndex < 3
            text: "Ctrl+molette : zoom · Maj+molette : temps · clic central : naviguer · glisser une note : déplacer · Échap : annuler"
            color: editor.tokens.muted
            font.pixelSize: 11
            elide: Text.ElideRight
            Accessible.name: text
        }
    }
}
