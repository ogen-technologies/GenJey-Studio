pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../components" as Ui

Ui.Button {
    id: control
    property string glyph: ""
    property string hint: text
    property color ink: accent ? palette.highlightedText : palette.buttonText
    property string contextKey: ""
    property string captured: ""
    signal invoke()

    quiet: true
    implicitWidth: Math.max(32, contentItem.implicitWidth + 2 * horizontalPadding)
    implicitHeight: 32
    padding: 4
    horizontalPadding: 7
    Accessible.name: text || hint
    Accessible.description: hint
    ToolTip.visible: !!hint && (hovered || visualFocus)
    ToolTip.delay: 500
    ToolTip.text: hint

    // A held button must never edit the next selection or a newer revision.
    onPressed: captured = contextKey
    onCanceled: captured = ""
    onContextKeyChanged: captured = ""
    onClicked: {
        const valid = captured === contextKey && enabled && visible;
        captured = "";
        if (valid)
            invoke();
    }
    contentItem: Item {
        implicitWidth: caption.implicitWidth
        implicitHeight: caption.implicitHeight
        RowLayout {
            id: caption
            anchors.centerIn: parent
            width: Math.min(implicitWidth, parent.width)
            spacing: 5
            Ui.Icon {
                visible: !!control.glyph
                name: control.glyph
                Layout.preferredWidth: 17
                Layout.preferredHeight: 17
                color: control.ink
            }
            Text {
                visible: !!control.text
                Layout.minimumWidth: 0
                Layout.fillWidth: true
                text: control.text
                textFormat: Text.PlainText
                font: control.font
                color: control.ink
                elide: Text.ElideRight
            }
        }
    }
}
