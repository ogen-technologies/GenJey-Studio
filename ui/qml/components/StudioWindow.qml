pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import "." as Ui

// A single input policy and frame for the native top-level surfaces.
// The transport event filter calls routeSpace on the receiving window only.
ApplicationWindow {
    id: window
    flags: Qt.Window | Qt.FramelessWindowHint
    required property var designTokens
    readonly property bool fieldMenuVisible: fieldMenu.visible
    color: designTokens.background
    palette.window: designTokens.panel
    palette.base: designTokens.background
    palette.button: designTokens.surface
    palette.buttonText: designTokens.text
    palette.text: designTokens.text
    palette.windowText: designTokens.text
    palette.placeholderText: designTokens.muted
    palette.highlight: designTokens.accent
    palette.highlightedText: "#071116"
    palette.mid: designTokens.border
    palette.dark: designTokens.well
    palette.toolTipBase: designTokens.surface
    palette.toolTipText: designTokens.text
    palette.light: designTokens.panelRaised
    palette.alternateBase: designTokens.surface
    font.pixelSize: designTokens.fontSize

    function bringForward() {
        if (visibility === Window.Minimized)
            showNormal();
        else if (!visible)
            show();
        if (Qt.platform.pluginName === "xcb")
            raise();
        requestActivate();
    }
    function toggleMaximized() {
        if (visibility === Window.Maximized)
            showNormal();
        else
            showMaximized();
    }
    readonly property bool editingText: activeFocusItem instanceof TextInput || activeFocusItem instanceof TextEdit
    readonly property bool handlesTransportSpace: {
        const input = activeFocusItem as TextInput;
        const editor = activeFocusItem as TextEdit;
        const numeric = input && (input.inputMethodHints & (Qt.ImhDigitsOnly | Qt.ImhFormattedNumbersOnly));
        return (!input || input.readOnly || !!numeric) && (!editor || editor.readOnly);
    }
    function showTextCommands(field, position) {
        const at = field.mapToItem(window.contentItem, position);
        field.forceActiveFocus(Qt.MouseFocusReason);
        fieldMenu.field = field;
        fieldMenu.popup(at.x, at.y);
    }
    Ui.StudioMenu {
        id: fieldMenu
        objectName: "fieldMenu"
        property TextInput field: null
        readonly property bool canEdit: !!field && !field.readOnly && field.enabled && field.visible
        readonly property bool selection: !!field && !!field.selectedText && field.echoMode === TextInput.Normal
        implicitWidth: 232
        onClosed: field = null
        Ui.MenuAction {
            text: "Annuler la saisie"
            keyHint: "Ctrl+Z"
            glyph: "undo"
            enabled: fieldMenu.canEdit && fieldMenu.field.canUndo
            onTriggered: fieldMenu.field?.undo()
        }
        Ui.MenuAction {
            text: "Rétablir"
            glyph: "redo"
            enabled: fieldMenu.canEdit && fieldMenu.field.canRedo
            onTriggered: fieldMenu.field?.redo()
        }
        Ui.MenuDivider {}
        Ui.MenuAction {
            text: "Couper"
            glyph: "cut"
            keyHint: "Ctrl+X"
            enabled: fieldMenu.canEdit && fieldMenu.selection
            onTriggered: fieldMenu.field?.cut()
        }
        Ui.MenuAction {
            text: "Copier"
            glyph: "copy"
            keyHint: "Ctrl+C"
            enabled: fieldMenu.selection
            onTriggered: fieldMenu.field?.copy()
        }
        Ui.MenuAction {
            text: "Coller"
            glyph: "paste"
            keyHint: "Ctrl+V"
            enabled: fieldMenu.canEdit && fieldMenu.field.canPaste
            onTriggered: fieldMenu.field?.paste()
        }
        Ui.MenuDivider {}
        Ui.MenuAction {
            objectName: "fieldSelectAll"
            text: "Tout sélectionner"
            glyph: "expand"
            keyHint: "Ctrl+A"
            enabled: !!fieldMenu.field?.length
            onTriggered: fieldMenu.field?.selectAll()
        }
    }
    Ui.WindowFrame {
        anchors.fill: parent
        host: window
        z: 5
    }
}
