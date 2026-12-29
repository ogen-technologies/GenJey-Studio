pragma ComponentBehavior: Bound
import QtQuick

Item {
    id: root
    property int symbolSize: 30
    readonly property bool ready: mark.status === Image.Ready && lettering.status === Image.Ready
    implicitWidth: symbolSize + Math.round(symbolSize / 6) + lettering.width
    implicitHeight: symbolSize
    Accessible.role: Accessible.Graphic
    Accessible.name: Qt.application.name

    Image {
        id: mark
        anchors.verticalCenter: parent.verticalCenter
        width: root.symbolSize
        height: width
        source: "../brand/genjey.svg"
        sourceSize: Qt.size(width, height)
        Accessible.ignored: true
    }
    Image {
        id: lettering
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: Math.round(root.symbolSize / 24)
        width: Math.round(root.symbolSize * 5.05)
        height: Math.round(width * 56 / 430)
        source: "../brand/genjey-wordmark.svg"
        sourceSize: Qt.size(width, height)
        fillMode: Image.PreserveAspectFit
        Accessible.ignored: true
    }
}
