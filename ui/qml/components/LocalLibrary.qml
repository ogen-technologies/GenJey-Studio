import QtQuick

// A small, explicit list in local preferences. A second window can be open
// on another project, so reject stale writes instead of merging by index.
QtObject {
    id: root
    required property var session
    required property bool effects
    required property var valid
    readonly property int limit: 16
    property string original: ""
    property var entries: []
    property string error: ""
    property bool damaged: false

    function reload() {
        original = session.library(effects);
        error = "";
        damaged = false;
        try {
            const saved = JSON.parse(original || "[]");
            if (Array.isArray(saved) && saved.length <= limit && saved.every(valid)) {
                entries = saved;
                return;
            }
        } catch (e) {}
        entries = [];
        damaged = true;
        error = "Liste locale illisible. Le fichier de préférences est conservé.";
    }

    function update(next) {
        if (damaged || next.length > limit || !next.every(valid))
            return false;
        const text = JSON.stringify(next);
        if (!session.save_library(effects, original, text)) {
            reload();
            if (!damaged)
                error = "Écriture impossible ou liste modifiée ailleurs. Vérifiez la liste et réessayez.";
            return false;
        }
        original = text;
        error = "";
        entries = next;
        return true;
    }
}
