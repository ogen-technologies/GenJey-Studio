pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import "." as Ui

Ui.Button {
    id: root
    required property var tokens
    required property var history
    required property string channelName
    property string trackId: "master"
    property bool vertical: false
    property bool mono: false

    readonly property var reading: history.entries[trackId] || null
    readonly property bool available: !!reading
    readonly property real leftDb: decibels(available ? reading.left : 0)
    readonly property real rightDb: decibels(available ? reading.right : 0)
    readonly property real peakLeft: available ? reading.peakLeft : 0
    readonly property real peakRight: available ? reading.peakRight : 0
    readonly property bool overloaded: peakLeft > 1 || peakRight > 1
    readonly property string peakText: available ? formatPeak(Math.max(peakLeft, peakRight), vertical && width < 40 ? 0 : 1) : "—"
    property string pressedId: ""
    property string pressedScope: ""

    function decibels(linear) {
        return linear > 0 ? 20 * Math.log10(linear) : -Infinity;
    }
    function offset(span, db) {
        return Math.round(span * Math.max(0, Math.min(1, (db + 60) / 66)));
    }
    function formatPeak(linear, precision) {
        if (linear === 0)
            return "−∞";
        const db = decibels(linear);
        return (db > 0 ? "+" : "") + db.toFixed(precision);
    }
    function resetPeaks() {
        history.reset(trackId);
    }
    enabled: available
    opacity: 1
    implicitHeight: vertical ? 130 : 50
    implicitWidth: vertical ? 42 : 150
    padding: 3
    horizontalPadding: 3
    onPressed: {
        pressedId = trackId;
        pressedScope = history.last.scope;
    }
    onCanceled: pressedId = ""
    onClicked: {
        if (history.last && (!pressedId || (pressedId === trackId && pressedScope === history.last.scope)))
            resetPeaks();
        pressedId = "";
    }
    Accessible.name: channelName + " · Réinitialiser les crêtes stéréo"
    Accessible.description: available ? (overloaded ? "Dépassement de 0 dBFS. " : "") + "Crête gauche " + formatPeak(peakLeft, 1) + " dBFS, droite " + formatPeak(peakRight, 1) + " dBFS." : "Mesure indisponible."
    ToolTip.delay: 400
    ToolTip.visible: hovered && available
    ToolTip.text: channelName + " · −60 à +6 dBFS\n" + Accessible.description + "\nCliquer pour remettre les crêtes à zéro."

    background: Rectangle {
        radius: root.tokens.radius
        color: root.tokens.well
        border.color: root.activeFocus ? root.tokens.accent : root.overloaded ? root.tokens.danger : root.hovered ? root.tokens.text : root.vertical ? root.tokens.border : "transparent"
    }
    contentItem: Item {
        Rectangle {
            id: caption
            width: parent.width
            height: 15
            radius: 2
            color: root.overloaded ? root.tokens.danger : "transparent"
            Text {
                id: title
                visible: !root.vertical
                anchors.left: parent.left
                anchors.leftMargin: 3
                height: parent.height
                text: root.mono ? "Mono" : root.width < 125 ? "Mix" : "Master"
                font.pixelSize: 11
                font.weight: Font.DemiBold
                color: root.overloaded ? root.tokens.well : root.mono ? root.tokens.amber : root.tokens.text
                verticalAlignment: Text.AlignVCenter
                Accessible.ignored: true
            }
            Text {
                anchors.fill: parent
                anchors.leftMargin: root.vertical ? 0 : title.width + 8
                anchors.rightMargin: root.vertical ? 0 : 3
                verticalAlignment: Text.AlignVCenter
                horizontalAlignment: root.vertical ? Text.AlignHCenter : Text.AlignRight
                font.bold: true
                font.pixelSize: root.vertical ? 10 : 11
                font.features: ({ "tnum": 1 })
                fontSizeMode: Text.HorizontalFit
                minimumPixelSize: 8
                color: root.overloaded ? root.tokens.well : root.available ? root.tokens.text : root.tokens.muted
                text: (root.overloaded ? "! " : "") + root.peakText + (!root.vertical && root.available ? " dBFS" : "")
                Accessible.ignored: true
            }
        }
        Item {
            id: bars
            readonly property bool scaled: root.vertical && root.width >= 36
            readonly property bool masterScale: !root.vertical && root.width >= 174 && root.height >= 50
            readonly property int channelLabel: 13
            anchors.top: caption.bottom
            anchors.topMargin: 2
            anchors.bottom: parent.bottom
            anchors.bottomMargin: masterScale ? 12 : 0
            width: parent.width
            Repeater {
                model: bars.masterScale ? [-60, -48, -36, -24, -12, 0, 6] : []
                delegate: Text {
                    required property int modelData
                    x: Math.min(bars.width - width, bars.channelLabel + root.offset(bars.width - bars.channelLabel, modelData) - Math.round(width / 2))
                    y: bars.height
                    text: modelData === 6 ? "+6" : String(modelData)
                    font.pixelSize: 9
                    color: modelData === 0 ? root.tokens.text : root.tokens.muted
                    Accessible.ignored: true
                }
            }
            Repeater {
                model: bars.scaled ? [0, -12, -30, -60] : []
                delegate: Text {
                    required property int modelData
                    anchors.horizontalCenter: bars.horizontalCenter
                    y: Math.min(bars.height - 13 - height, Math.round((bars.height - 13) * (6 - modelData) / 66 - height / 2))
                    text: String(modelData)
                    font.pixelSize: 9
                    color: root.tokens.muted
                    Accessible.ignored: true
                }
            }
            Repeater {
                model: 2
                delegate: Item {
                    id: side
                    required property int index
                    readonly property real db: index === 0 ? root.leftDb : root.rightDb
                    readonly property real peak: index === 0 ? root.peakLeft : root.peakRight
                    x: root.vertical ? index * (bars.width - width) : 0
                    y: root.vertical ? 0 : index * (bars.height - height)
                    width: root.vertical ? Math.floor((bars.width - (bars.scaled ? 16 : 2)) / 2) : bars.width
                    height: root.vertical ? bars.height : Math.floor((bars.height - 2) / 2)
                    Text {
                        width: root.vertical ? parent.width : 11
                        height: root.vertical ? 13 : parent.height
                        y: parent.height - height
                        text: side.index === 0 ? "G" : "D"
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        font.pixelSize: 10
                        font.bold: true
                        color: side.peak > 1 ? root.tokens.danger : root.tokens.muted
                        Accessible.ignored: true
                    }
                    Rectangle {
                        id: rail
                        x: root.vertical ? 0 : bars.channelLabel
                        width: parent.width - x
                        height: parent.height - (root.vertical ? 13 : 0)
                        color: root.tokens.border
                        readonly property real span: root.vertical ? height : width
                        readonly property int level: root.offset(span, side.db)
                        readonly property int warning: root.offset(span, -12)
                        readonly property int zero: root.offset(span, 0)
                        Repeater {
                            model: 3
                            delegate: Rectangle {
                                required property int index
                                readonly property int low: index === 0 ? 0 : index === 1 ? rail.warning : rail.zero
                                readonly property int high: Math.max(low, Math.min(rail.level, index === 0 ? rail.warning : index === 1 ? rail.zero : rail.span))
                                x: root.vertical ? 0 : low
                                y: root.vertical ? rail.height - high : 0
                                width: root.vertical ? rail.width : high - low
                                height: root.vertical ? high - low : rail.height
                                color: index === 0 ? root.tokens.success : index === 1 ? root.tokens.amber : root.tokens.danger
                            }
                        }
                        Rectangle {
                            x: root.vertical ? 0 : rail.zero
                            y: root.vertical ? rail.height - rail.zero : 0
                            width: root.vertical ? rail.width : 1
                            height: root.vertical ? 1 : rail.height
                            color: root.tokens.muted
                        }
                        Rectangle {
                            readonly property int mark: Math.max(2, root.offset(rail.span, root.decibels(side.peak)))
                            visible: side.peak >= 0.001
                            x: root.vertical ? 0 : mark - 2
                            y: root.vertical ? rail.height - mark : 0
                            width: root.vertical ? rail.width : 2
                            height: root.vertical ? 2 : rail.height
                            color: side.peak > 1 ? root.tokens.danger : root.tokens.text
                        }
                    }
                }
            }
        }
    }
}
