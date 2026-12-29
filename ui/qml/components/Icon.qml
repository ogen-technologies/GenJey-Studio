import QtQuick

Canvas {
    id: icon
    property string name: "menu"
    property color color: "white"
    implicitWidth: 18
    implicitHeight: 18
    onNameChanged: requestPaint()
    onColorChanged: requestPaint()
    onWidthChanged: requestPaint()
    onHeightChanged: requestPaint()
    onPaint: {
        let c = getContext("2d");
        c.clearRect(0, 0, width, height);
        c.save();
        c.scale(width / 24, height / 24);
        c.strokeStyle = color;
        c.fillStyle = color;
        c.lineWidth = 1.8;
        c.lineCap = "round";
        c.lineJoin = "round";
        function line(x, y, x2, y2) {
            c.beginPath();
            c.moveTo(x, y);
            c.lineTo(x2, y2);
            c.stroke();
        }
        function circle(x, y, radius) {
            c.beginPath();
            c.arc(x, y, radius, 0, Math.PI * 2);
            c.stroke();
        }
        if (name === "up" || name === "down" || name === "left" || name === "right") {
            c.translate(12, 12);
            c.rotate((["right", "down", "left", "up"].indexOf(name)) * Math.PI / 2);
            line(-3, -6, 3, 0);
            line(3, 0, -3, 6);
        } else if (name === "rename") {
            line(4, 16, 16, 4);
            line(16, 4, 20, 8);
            line(20, 8, 8, 20);
            line(8, 20, 3, 21);
            line(3, 21, 4, 16);
            line(13, 7, 17, 11);
        } else if (name === "copy" || name === "duplicate") {
            c.strokeRect(8, 8, 12, 13);
            line(4, 16, 4, 3);
            line(4, 3, 15, 3);
            if (name === "duplicate") {
                line(11, 14.5, 17, 14.5);
                line(14, 11.5, 14, 17.5);
            }
        } else if (name === "trash") {
            line(3, 6, 21, 6);
            line(9, 3, 15, 3);
            line(6, 7, 7, 21);
            line(7, 21, 17, 21);
            line(17, 21, 18, 7);
            line(10, 10, 10, 17);
            line(14, 10, 14, 17);
        } else if (name === "paste") {
            c.strokeRect(5, 5, 14, 16);
            c.fillRect(9, 2, 6, 6);
            line(9, 12, 15, 12);
            line(9, 16, 13, 16);
        } else if (name === "settings") {
            for (let i = 0; i < 3; ++i) {
                let x = i === 1 ? 15 : 8;
                let y = 5 + i * 7;
                line(3, y, x - 2, y);
                line(x + 2, y, 21, y);
                circle(x, y, 2);
            }
        } else if (name === "fx") {
            line(4, 20, 9, 5);
            line(9, 5, 14, 5);
            line(4, 11, 11, 11);
            line(12, 19, 21, 10);
            line(14, 10, 19, 19);
        } else if (name === "link" || name === "unlink") {
            c.translate(12, 12);
            c.rotate(-Math.PI / 4);
            for (let k of [-1, 1]) {
                c.beginPath();
                c.arc(6 * k, 0, 4, k * -Math.PI / 2, k * Math.PI / 2);
                c.stroke();
                line(2 * k, 4, 6 * k, 4);
                line(2 * k, -4, 6 * k, -4);
            }
            if (name === "link")
                line(-5, 0, 5, 0);
            else
                line(0, -8, 0, 8);
        } else if (name === "group" || name === "send") {
            line(3, 5, 10, 5);
            line(3, 19, 10, 19);
            line(10, 5, 10, 19);
            line(10, 12, 21, 12);
            line(17, 8, 21, 12);
            line(17, 16, 21, 12);
        } else if (name === "isolate") {
            c.strokeRect(3, 4, 18, 7);
            c.strokeRect(12, 15, 9, 6);
            line(6, 14, 6, 18);
            line(6, 18, 9, 18);
        } else if (name === "solo" || name === "mute") {
            line(3, 10, 3, 15);
            line(3, 10, 7, 10);
            line(3, 15, 7, 15);
            line(7, 10, 12, 5);
            line(7, 15, 12, 20);
            line(12, 5, 12, 20);
            if (name === "mute") {
                line(16, 10, 21, 15);
                line(21, 10, 16, 15);
            } else {
                c.beginPath();
                c.arc(12, 12, 8, -0.85, 0.85);
                c.stroke();
            }
        } else if (name === "keyboard") {
            c.strokeRect(2, 5, 20, 14);
            for (let i of [6, 10, 14, 18])
                line(i, 9, i, 10);
            line(8, 15, 16, 15);
        } else if (name === "more") {
            for (let x of [5, 12, 19])
                circle(x, 12, 1);
        } else if (name === "freeze") {
            c.translate(12, 12);
            for (let i = 0; i < 6; ++i) {
                line(0, 0, 0, 10);
                line(-2, 6, 0, 8);
                line(2, 6, 0, 8);
                c.rotate(Math.PI / 3);
            }
        } else if (name === "bypass") {
            c.beginPath();
            c.arc(12, 13, 8, -0.92, Math.PI + 0.92);
            c.stroke();
            line(12, 2, 12, 12);
        } else if (name === "open") {
            line(11, 5, 4, 5);
            line(4, 5, 4, 20);
            line(4, 20, 19, 20);
            line(19, 20, 19, 13);
            line(10, 14, 21, 3);
            line(15, 3, 21, 3);
            line(21, 3, 21, 9);
        } else if (name === "chevronDown") {
            line(5, 9, 12, 16);
            line(12, 16, 19, 9);
        } else if (name === "windowMinimize") {
            line(5, 15, 19, 15);
        } else if (name === "windowMaximize") {
            c.strokeRect(5, 5, 14, 14);
        } else if (name === "windowRestore") {
            c.strokeRect(4, 8, 12, 12);
            line(8, 8, 8, 4);
            line(8, 4, 20, 4);
            line(20, 4, 20, 16);
            line(20, 16, 16, 16);
        } else if (name === "windowClose" || name === "close") {
            line(5, 5, 19, 19);
            line(5, 19, 19, 5);
        } else if (name === "leftPanel" || name === "rightPanel" || name === "bottomPanel") {
            c.strokeRect(2.5, 4, 19, 16);
            if (name === "bottomPanel")
                c.fillRect(5, 13, 14, 4.5);
            else
                c.fillRect(name === "leftPanel" ? 5 : 14, 6.5, 5, 11);
        } else if (name === "play") {
            c.beginPath();
            c.moveTo(7, 4);
            c.lineTo(20, 12);
            c.lineTo(7, 20);
            c.closePath();
            c.fill();
        } else if (name === "pause") {
            c.fillRect(6, 4, 4, 16);
            c.fillRect(14, 4, 4, 16);
        } else if (name === "stop") {
            c.fillRect(5, 5, 14, 14);
        } else if (name === "record") {
            c.beginPath();
            c.arc(12, 12, 8, 0, Math.PI * 2);
            c.fill();
        } else if (name === "back") {
            line(5, 4, 5, 20);
            c.beginPath();
            c.moveTo(19, 5);
            c.lineTo(7, 12);
            c.lineTo(19, 19);
            c.closePath();
            c.fill();
        } else if (name === "plus" || name === "minus") {
            line(5, 12, 19, 12);
            if (name === "plus")
                line(12, 5, 12, 19);
        } else if (name === "search") {
            c.beginPath();
            c.arc(10, 10, 6, 0, Math.PI * 2);
            c.stroke();
            line(15, 15, 21, 21);
        } else if (name === "pointer") {
            c.beginPath();
            c.moveTo(5, 3);
            c.lineTo(20, 13);
            c.lineTo(13, 14);
            c.lineTo(9, 21);
            c.closePath();
            c.stroke();
        } else if (name === "scissors" || name === "cut") {
            for (let y of [6, 18]) {
                c.beginPath();
                c.arc(6, y, 3, 0, Math.PI * 2);
                c.stroke();
            }
            line(8, 8, 21, 20);
            line(8, 16, 21, 4);
        } else if (name === "split") {
            c.strokeRect(3, 7, 6, 11);
            c.strokeRect(15, 7, 6, 11);
            line(12, 2, 12, 22);
        } else if (name === "follow") {
            line(8, 3, 8, 21);
            line(3, 12, 21, 12);
            line(16, 7, 21, 12);
            line(16, 17, 21, 12);
        } else if (name === "undo" || name === "redo") {
            if (name === "redo") {
                c.translate(24, 0);
                c.scale(-1, 1);
            }
            line(3, 10, 9, 4);
            line(3, 10, 9, 16);
            c.beginPath();
            c.moveTo(3, 10);
            c.lineTo(14, 10);
            c.quadraticCurveTo(21, 10, 21, 19);
            c.stroke();
        } else if (name === "expand") {
            for (let x of [3, 21])
                for (let y of [3, 21]) {
                    line(x, y, x < 12 ? 9 : 15, y);
                    line(x, y, x, y < 12 ? 9 : 15);
                }
        } else if (name === "wave") {
            let ys = [4, 10, 7, 16, 20, 13, 7, 16, 11];
            c.beginPath();
            for (let i = 0; i < ys.length; i++) {
                if (i === 0)
                    c.moveTo(2 + i * 2.5, ys[i]);
                else
                    c.lineTo(2 + i * 2.5, ys[i]);
            }
            c.stroke();
        } else if (name === "piano") {
            c.strokeRect(3, 4, 18, 16);
            line(9, 4, 9, 20);
            line(15, 4, 15, 20);
            c.fillRect(7, 4, 3, 9);
            c.fillRect(13, 4, 3, 9);
        } else if (name === "bus") {
            line(3, 5, 21, 5);
            line(3, 19, 21, 19);
            line(7, 5, 7, 19);
            line(17, 5, 17, 19);
        } else if (name === "mixer") {
            line(5, 4, 5, 20);
            line(12, 4, 12, 20);
            line(19, 4, 19, 20);
            c.fillRect(2, 7, 6, 4);
            c.fillRect(9, 14, 6, 4);
            c.fillRect(16, 5, 6, 4);
        } else if (name === "editor") {
            line(4, 20, 20, 20);
            c.beginPath();
            c.moveTo(5, 16);
            c.lineTo(7, 10);
            c.lineTo(17, 2);
            c.lineTo(21, 6);
            c.lineTo(11, 15);
            c.closePath();
            c.stroke();
        } else if (name === "loop") {
            c.beginPath();
            c.arc(12, 12, 8, -2.6, 0.8);
            c.stroke();
            c.beginPath();
            c.arc(12, 12, 8, 0.55, 3.6);
            c.stroke();
            line(19, 7, 19, 3);
            line(19, 3, 15, 3);
            line(5, 17, 5, 21);
            line(5, 21, 9, 21);
        } else if (name === "metronome") {
            c.beginPath();
            c.moveTo(8, 3);
            c.lineTo(16, 3);
            c.lineTo(21, 21);
            c.lineTo(3, 21);
            c.closePath();
            c.stroke();
            line(12, 16, 16, 6);
        } else if (name === "save") {
            c.strokeRect(4, 3, 16, 18);
            c.strokeRect(8, 3, 8, 6);
            c.strokeRect(8, 14, 8, 7);
        } else if (name === "export") {
            c.strokeRect(4, 10, 16, 11);
            line(12, 2, 12, 15);
            line(8, 6, 12, 2);
            line(12, 2, 16, 6);
        } else if (name === "folder") {
            c.beginPath();
            c.moveTo(3, 5);
            c.lineTo(10, 5);
            c.lineTo(12, 8);
            c.lineTo(21, 8);
            c.lineTo(21, 20);
            c.lineTo(3, 20);
            c.closePath();
            c.stroke();
        } else if (name === "check") {
            line(4, 12, 9, 18);
            line(9, 18, 20, 5);
        } else if (name === "info") {
            c.beginPath();
            c.arc(12, 12, 9, 0, Math.PI * 2);
            c.stroke();
            line(12, 11, 12, 17);
            c.fillRect(11, 6, 2, 2);
        } else {
            line(4, 6, 20, 6);
            line(4, 12, 20, 12);
            line(4, 18, 20, 18);
        }
        c.restore();
    }
}
