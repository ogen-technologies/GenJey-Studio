pragma ComponentBehavior: Bound
import QtQuick
import "../components" as Ui

// Track names are user data in both the current value and the open list.
Ui.ComboBox {
    textRole: "name"
}
