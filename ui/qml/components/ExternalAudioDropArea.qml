pragma ComponentBehavior: Bound

import QtQuick

// Admission and media preparation remain in Rust. This surface only projects
// pointer coordinates and forwards the original local file URLs unchanged.
DropArea {
    id: root
    required property var tokens
    required property var project
    required property var targetAt
    required property var requestImport

    property string enteredSession: ""
    property string enteredRevision: ""
    property var sourceUrls: []
    property real pointerX: 0
    property real pointerY: 0
    readonly property var target: {
        const locate = targetAt;
        return typeof locate === "function" ? locate(pointerX, pointerY) : ({
                valid: false,
                label: "Import indisponible"
            });
    }
    readonly property bool contextCurrent: enteredSession === String(project.session || "") && enteredRevision === String(project.revision || "")
    readonly property bool targetValid: contextCurrent && Boolean(target && target.valid)
    readonly property string hint: !contextCurrent ? "Le projet a changé : recommencez le dépôt." : target && target.label ? target.label : "Déposez sur une piste audio ou dans une zone vide."

    enabled: typeof requestImport === "function"

    function localAudioUrls(event) {
        if (!event.hasUrls || event.urls.length < 1 || event.urls.length > 16 || !(event.supportedActions & Qt.CopyAction))
            return [];
        let urls = [];
        for (let url of event.urls) {
            let text = String(url);
            // This is a presentation filter, not a path decoder. Rust validates
            // authority, percent escapes, decoded path, bounds and file contents.
            if (text.length > 16384 || !/^file:\/\/(?:localhost)?\/[^?#]*\.(?:wav|mp3|flac)$/i.test(text))
                return [];
            urls.push(text);
        }
        return urls;
    }
    function reset() {
        enteredSession = "";
        enteredRevision = "";
        sourceUrls = [];
    }

    onEntered: function (drag) {
        reset();
        let urls = localAudioUrls(drag);
        if (urls.length === 0) {
            drag.accepted = false;
            return;
        }
        enteredSession = String(project.session || "");
        enteredRevision = String(project.revision || "");
        sourceUrls = urls;
        pointerX = drag.x;
        pointerY = drag.y;
        // Keep tracking a valid file over an incompatible lane, so the user can
        // move onto an audio lane without having to leave the entire view first.
        drag.accept(Qt.CopyAction);
    }
    onPositionChanged: function (drag) {
        pointerX = drag.x;
        pointerY = drag.y;
        if (sourceUrls.length > 0)
            drag.accept(Qt.CopyAction);
        else
            drag.accepted = false;
    }
    onExited: reset()
    onDropped: function (drop) {
        pointerX = drop.x;
        pointerY = drop.y;
        let urls = localAudioUrls(drop);
        let destination = target;
        // Default to refusal: an asynchronous preparation is not an admission.
        // The synchronous Rust controller response must accept the request first.
        drop.accepted = false;
        if (sourceUrls.length > 0 && urls.length > 0 && destination && destination.valid) {
            const submit = requestImport;
            let admitted = submit({
                session: enteredSession,
                revision: enteredRevision,
                sources: urls,
                start: destination.start,
                track: destination.track === undefined ? null : destination.track
            });
            if (admitted === true)
                drop.accept(Qt.CopyAction);
        }
        reset();
    }

    Rectangle {
        anchors.fill: parent
        anchors.margins: 2
        visible: root.containsDrag && root.sourceUrls.length > 0
        color: Qt.rgba(root.tokens.well.r, root.tokens.well.g, root.tokens.well.b, 0.84)
        border.color: root.targetValid ? root.tokens.accent : root.tokens.danger
        border.width: 2
        radius: root.tokens.radius
        Accessible.role: Accessible.StaticText
        Accessible.name: root.hint
        Accessible.description: "Import de fichiers locaux par copie. Le fichier d’origine reste intact."
        Text {
            anchors.centerIn: parent
            width: Math.max(0, parent.width - 24)
            text: (root.targetValid ? "Importer " + root.sourceUrls.length + (root.sourceUrls.length > 1 ? " sons" : " son") + "\n" : "Dépôt indisponible\n") + root.hint + "\nWAV / MP3 / FLAC · copie des médias"
            textFormat: Text.PlainText
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            color: root.targetValid ? root.tokens.text : root.tokens.danger
            font.pixelSize: root.tokens.fontSize
        }
    }
}
