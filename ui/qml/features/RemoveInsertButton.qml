pragma ComponentBehavior: Bound
import QtQuick

TrackAction {
    id: control
    required property var tokens
    required property string effectName
    required property string trackName
    glyph: "trash"
    text: "Retirer"
    quiet: false
    font.weight: Font.DemiBold
    horizontalPadding: 10
    ink: down ? tokens.well : hovered ? tokens.text : Qt.lighter(tokens.danger, 1.15)
    Accessible.name: "Retirer " + effectName + " de la piste " + trackName
    hint: Accessible.name + "\nL’effet sera retiré de toute la piste. Ctrl+Z pour annuler."
    background: Rectangle {
        radius: control.tokens.radius
        color: control.down ? control.tokens.danger
            : Qt.tint(control.tokens.panel, Qt.alpha(control.tokens.danger, control.hovered ? 0.26 : 0.10))
        border.width: control.visualFocus ? 2 : 1
        border.color: control.visualFocus ? control.tokens.accent
            : Qt.alpha(control.tokens.danger, control.hovered ? 1 : 0.65)
    }
}
