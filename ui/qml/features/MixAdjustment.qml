pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import "../components" as Ui

Ui.Slider {
    id: control
    required property var desk
    required property string targetKey
    required property real original
    required property var channel
    required property string parameter
    property var effect: null
    property string token: ""
    readonly property string listening: desk.mixGestures.hint(channel, parameter, effect)
    property string writeKey: ""
    readonly property bool writing: desk.armed && writeKey !== "" && desk.writer.mixerKey === writeKey
    property real gestureValue: value
    property bool capturedWrite: false
    enabled: !desk.armed || (writing && desk.writer.playing)
    opacity: enabled ? 1 : 0.6
    signal commit(real next)
    readonly property string contextKey: desk.editContext + "/" + targetKey + "/" + (writing ? writeKey : "base")
    property string captured: ""
    activeFocusOnTab: true
    value: original
    snapMode: Slider.SnapAlways
    function restore() {
        if (!captured)
            value = Qt.binding(() => control.original);
    }
    function cancel() {
        desk.mixGestures.cancel(token);
        token = "";
        const release = capturedWrite;
        capturedWrite = false;
        captured = "";
        if (release && desk.armed)
            desk.writer.releaseWriter();
        restore();
    }
    onPressedChanged: {
        if (pressed) {
            forceActiveFocus();
            captured = contextKey;
            capturedWrite = writing;
            if (capturedWrite)
                desk.writer.mixerMoved(gestureValue);
            else {
                token = desk.mixGestures.begin(channel, parameter, gestureValue, effect);
                if (!token)
                    cancel();
            }
            return;
        }
        if (capturedWrite || desk.armed || captured !== contextKey || !visible || !enabled
                || !activeFocus || Math.abs(value - original) <= 1e-7) {
            cancel();
            return;
        }
        const next = value;
        const key = token;
        captured = "";
        token = "";
        desk.mixGestures.commit(key, gestureValue, () => control.commit(next));
        restore();
    }
    onMoved: {
        if (capturedWrite && captured === contextKey && writing)
            desk.writer.mixerMoved(gestureValue);
        else if (token && !desk.mixGestures.update(token, gestureValue))
            cancel();
    }
    Connections {
        target: control.desk.mixGestures
        function onAborted(key) {
            if (key === control.token)
                control.cancel();
        }
    }
    Component.onDestruction: if (token) desk.mixGestures.cancel(token)
    // Escape releases pressed before the native mouse grab. The final mouse
    // event can still snap the thumb, even though its transaction is over.
    onValueChanged: if (!captured && Math.abs(value - original) > 1e-7)
        Qt.callLater(restore)
    onContextKeyChanged: if (captured)
        cancel()
    onVisibleChanged: if (!visible && captured)
        cancel()
    onActiveFocusChanged: {
        if (activeFocus)
            desk.revealKeyboardTarget(control);
        else if (captured)
            cancel();
    }
    Keys.onShortcutOverride: event => {
        if (captured && (event.key === Qt.Key_Escape || event.matches(StandardKey.Undo)))
            event.accepted = true;
    }
    Keys.onPressed: event => {
        if (captured && (event.key === Qt.Key_Escape || event.matches(StandardKey.Undo))) {
            event.accepted = true;
            if (desk.armed)
                desk.writer.finishPass(false);
            cancel();
        }
    }
}
