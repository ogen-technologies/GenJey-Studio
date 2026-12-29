// QTest drives the actual editor. No alternate edit logic or audio backend.
#ifndef QT_GUI_LIB
#define QT_GUI_LIB
#endif
#include "arrangement_smoke.h"
#include <QDataStream>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJSValue>
#include <QQuickItem>
#include <QQuickWindow>
#include <QTemporaryDir>
#include <QTest>
#include <QUrl>
#include <algorithm>
#include <cmath>

namespace {
QQuickItem* visual(QQuickItem* item, const QString& name) {
    if (item->objectName() == name && item->isVisible()) return item;
    for (auto* child : item->childItems())
        if (auto* result = visual(child, name)) return result;
    return nullptr;
}
bool fixture(const QString& path, int period, int seconds = 8, int rate = 8000, int channels = 1) {
    QFile f(path);
    if (!f.open(QIODevice::NewOnly | QIODevice::WriteOnly)) return false;
    QDataStream out(&f);
    out.setByteOrder(QDataStream::LittleEndian);
    const int frames = rate * seconds;
    const auto bytes = quint32(frames * channels * 2);
    out.writeRawData("RIFF", 4);
    out << quint32(bytes + 36);
    out.writeRawData("WAVEfmt ", 8);
    out << quint32(16) << quint16(1) << quint16(channels) << quint32(rate)
        << quint32(rate * channels * 2) << quint16(channels * 2) << quint16(16);
    out.writeRawData("data", 4);
    out << bytes;
    for (int i = 0; i < frames; ++i) {
        const double envelope = 0.1 + 0.7 * std::pow(1.0 - (i % (period * 100)) / (period * 100.), 2);
        const auto tone = qint16(15000. * envelope * std::sin(i * 6.283185307 / period));
        out << tone;
        if (channels == 2) out << qint16(tone / 2);
    }
    return out.status() == QDataStream::Ok;
}
}

void runStudioArrangementSmoke(QQuickWindow* w, QObject* s, const QString& shot) {
    auto item = [&](const QString& name) { return visual(w->contentItem(), name); };
    auto project = [&] { return QJsonDocument::fromJson(s->property("projection").toString().toUtf8()).object(); };
    auto rev = [&] { return project()["revision"].toString().toULongLong(); };
    auto settled = [&] {
        QElapsedTimer timer;
        timer.start();
        do {
            QTest::qWait(35);
            if (!s->property("busy").toBool()) return true;
        } while (timer.elapsed() < 15000);
        return false;
    };
    auto fail = [&](const char* reason) {
        qCritical() << "ARRANGEMENT_FAIL" << reason << rev() << s->property("status")
                    << "clips" << project()["clipList"].toArray().size();
        w->grabWindow().save(shot + ".failed.png");
        QCoreApplication::exit(3);
    };
    auto dispatch = [&](QString id, QString target = {}, double firstValue = 0., double secondValue = 0.) {
        bool ok = false;
        return QMetaObject::invokeMethod(s, "dispatch_checked", Qt::DirectConnection,
            Q_RETURN_ARG(bool, ok), Q_ARG(QString, id), Q_ARG(QString, target),
            Q_ARG(double, firstValue), Q_ARG(double, secondValue)) && ok && settled();
    };
    auto click = [&](const QString& name) {
        auto* p = item(name);
        if (!p || !p->isEnabled() || p->width() < 4 || p->height() < 4) {
            qCritical() << "Unavailable" << name;
            return false;
        }
        QTest::mouseClick(w, Qt::LeftButton, Qt::NoModifier, p->mapToScene(p->boundingRect().center()).toPoint());
        return settled();
    };
    auto drag = [&](QPoint a, QPoint b, Qt::KeyboardModifiers mods = Qt::NoModifier, bool cancel = false) {
        QTest::mousePress(w, Qt::LeftButton, mods, a);
        QTest::mouseMove(w, b, 25);
        if (cancel) QTest::keyClick(w, Qt::Key_Escape);
        QTest::mouseRelease(w, Qt::LeftButton, mods, b, 20);
        return settled();
    };
    auto getClip = [&](const QString& id) {
        for (const auto& track : project()["tracks"].toArray())
            for (const auto& c : track.toObject()["clips"].toArray())
                if (c.toObject()["id"] == id) return c.toObject();
        return QJsonObject();
    };
    auto* arr = item("arrangementView");
    auto rect = [&](const QString& id) {
        QVariant r;
        QMetaObject::invokeMethod(arr, "clipViewportRect", Q_RETURN_ARG(QVariant, r), Q_ARG(QVariant, QVariant(id)));
        return arr->mapRectToScene(r.toRectF());
    };
    auto clipCount = [&]() { return project()["clipList"].toArray().size(); };
    w->resize(1280,720);
    QTemporaryDir originals;
    const auto a = originals.filePath("Test A.wav");
    const auto b = originals.filePath("Test B.wav");
    if (!arr || !settled() || clipCount() || !originals.isValid() || !fixture(a, 29) || !fixture(b, 47)) {
        fail("initial state"); return;
    }
    auto importPair = [&](const QString& left, const QString& right) {
        const QJsonObject batch{{"session",project()["session"]}, {"revision",project()["revision"]},
            {"sources",QJsonArray{QUrl::fromLocalFile(left).toString(), QUrl::fromLocalFile(right).toString()}}, {"start",0.}};
        return dispatch("project.importFiles", QString::fromUtf8(QJsonDocument(batch).toJson()));
    };
    if (!importPair(a,b) ||
        clipCount() != 2 || project()["tracks"].toArray().size() != 2 || !click("fitArrangementButton")) {
        fail("two real local WAV files"); return;
    }
    const auto clips = project()["clipList"].toArray();
    const auto first = clips.first().toObject()["id"].toString();
    const auto second = clips.last().toObject()["id"].toString();
    if (qEnvironmentVariableIsSet("STUDIO_WAVE_BENCH")) {
        // Explicit software readback is part of this comparison. It is not
        // the presentation time of a physical monitor or a GPU benchmark.
        w->resize(1920,1080);
        if (!click("fitArrangementButton")) { fail("benchmark framing"); return; }
        QTest::qWait(500);
        const auto initial = rev();
        const auto paints = arr->property("previewPaints").toULongLong();
        const auto maps = arr->property("overviewPaints").toULongLong();
        QList<qint64> times;
        for (int i = 0; i < 80; ++i) {
            bool ok = false;
            QElapsedTimer clock;
            clock.start();
            if (!QMetaObject::invokeMethod(s, "dispatch_checked", Qt::DirectConnection,
                Q_RETURN_ARG(bool, ok), Q_ARG(QString, QStringLiteral("select")),
                Q_ARG(QString, i%2 ? first : second), Q_ARG(double, 0.), Q_ARG(double, 0.)) || !ok) {
                fail("benchmark selection"); return;
            }
            QCoreApplication::processEvents();
            if (w->grabWindow().isNull()) { fail("benchmark image"); return; }
            times.append(clock.nsecsElapsed()/1000);
            QTest::qWait(15);
        }
        if (rev()!=initial) { fail("benchmark edited project"); return; }
        std::sort(times.begin(), times.end());
        qInfo() << "WAVE_BENCH µs selection+readback p50/p95/p99" << times[39] << times[75] << times[79]
                << "lanes" << arr->property("previewPaints").toULongLong()-paints
                << "maps" << arr->property("overviewPaints").toULongLong()-maps;
        QCoreApplication::exit(0);
        return;
    }
    const auto original = project()["tracks"].toArray();
    auto undo = [&] { return dispatch("edit.undo") && project()["tracks"].toArray() == original; };
    auto* waves = arr->findChild<QObject*>("arrangementWaves");
    auto* style = w->findChild<QObject*>("waveStyle");
    auto tile = [&](const QString& id) {
        return waves ? waves->property("visibleTiles").value<QJSValue>().property(id) : QJSValue();
    };
    auto points = [&](const QString& id) { return tile(id).property("points").property("length").toInt(); };
    auto signalImage = [&](const QString& clipId) {
        auto image = w->grabWindow();
        const auto scale = image.devicePixelRatio();
        // Keep the focus border, resize handles and clip name outside the comparison.
        const auto area = rect(clipId).adjusted(16, 22, -16, -7);
        return image.copy(QTransform::fromScale(scale, scale).mapRect(area).toAlignedRect());
    };
    const auto waveRevision = rev();
    if (!waves || !style || !dispatch("select", first)
        || !QTest::qWaitFor([&] { return points(first)>128 && points(second)>128; }, 5000)
        || tile(first).property("step").toInt()!=tile(second).property("step").toInt() || !settled()) {
        qCritical() << "Wave data" << waves << style << points(first) << points(second);
        fail("equal waveform resolution on two tracks"); return;
    }
    const auto shape = signalImage(first);
    const auto paints = arr->property("previewPaints");
    const auto maps = arr->property("overviewPaints");
    if (shape.isNull() || !dispatch("select", second) || signalImage(first)!=shape
        || paints!=arr->property("previewPaints") || maps!=arr->property("overviewPaints")) {
        qCritical() << paints << arr->property("previewPaints") << maps << arr->property("overviewPaints");
        fail("selection changed signal or redrew a static layer"); return;
    }
    auto display = [&](QString option) { return click("audioWaveDisplay") && click(option); };
    if (!display("waveScale4") || style->property("magnification").toInt()!=4 || signalImage(first)==shape
        || !display("waveEnergy") || !display("waveScale1") || style->property("energy").toBool()
        || signalImage(first)==shape || !display("waveReset") || signalImage(first)!=shape || rev()!=waveRevision) {
        fail("visual gain and energy without edit"); return;
    }
    qInfo() << "WAVE_SCALE_PASS" << points(first) << points(second) << "unchanged pixels and paint counts";
    // Deliberately leave both clips outside the viewport. The minimap, fit
    // and view history may move the camera only, never the transport or edit.
    {
        auto* timeline = item("timeline");
        auto* overview = item("arrangementOverview");
        const auto cursor = s->property("position");
        if (!timeline || !overview || !w->setProperty("pixelsPerBeat", 512.) || !settled()) {
            fail("prepare detail viewport"); return;
        }
        const auto point = overview->mapToScene({overview->width() * .96, overview->height()/2}).toPoint();
        QTest::mouseClick(w, Qt::LeftButton, Qt::NoModifier, point);
        if (!settled() || arr->property("selectionDirection").toString() != "left"
            || !rect(second).isEmpty() || item("arrangementSelectionRange")
            || arr->property("rulerStep").toDouble() >= 1.) {
            fail("offscreen selection direction and ruler detail"); return;
        }
        const auto far = timeline->property("contentX").toDouble();
        if (!click("arrangementFitSelection") || !item("arrangementSelectionRange")
            || rect(second).isEmpty() || arr->property("pixelsPerBeat").toDouble() >= 512.) {
            fail("frame the offscreen selection"); return;
        }
        const auto fit = arr->property("pixelsPerBeat").toDouble();
        if (!click("arrangementPreviousView") || arr->property("pixelsPerBeat").toDouble() != 512.
            || std::abs(timeline->property("contentX").toDouble() - far) > 1.
            || !click("arrangementNextView") || arr->property("pixelsPerBeat").toDouble() != fit
            || !item("arrangementSelectionRange") || rev()!=waveRevision
            || s->property("position") != cursor || s->property("selected").toString()!=second
            || !click("fitArrangementButton")) {
            fail("view history changed document, playhead, selection or framing"); return;
        }
        qInfo() << "ARRANGEMENT_VIEW_PASS";
    }
    // Exercise both the musical clock and source duration paths with real UI actions.
    if (!dispatch("select",second) || !click("syncButton")) {fail("open assisted transition");return;}
    QElapsedTimer analysis;
    analysis.start();
    while (s->property("transition_state").toString().contains("stage") && analysis.elapsed() < 5000)
        QTest::qWait(35);
    auto setField = [&](const QString& name, const char* text) {
        auto* field=item(name);
        return field && field->setProperty("text",QString::fromLatin1(text));
    };
    if (!item("syncLength") || !item("syncLength")->setProperty("currentIndex",3)
        || !setField("syncSeconds","2") || !setField("syncBpmA","120") || !setField("syncBpmB","125")
        || !setField("syncCueA","0") || !setField("syncCueB","0") || !settled()
        || !w->grabWindow().save(shot+".sync.png")) {fail("prepare sync");return;}
    if (qEnvironmentVariableIsSet("STUDIO_TEST_PRIVATE_PREVIEW")) {
        const auto initial = rev();
        auto* player = item("syncPreview");
        if (!player || !player->isEnabled()) {fail("begin audition"); return;}
        player->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(w, Qt::Key_Space);
        QTest::qWait(2600);
        if (!s->property("transition_state").toString().contains("preview") || s->property("playing").toBool()) {
            fail("audition on test sink"); return;
        }
        QTest::keyClick(w, Qt::Key_Space);
        analysis.restart();
        while (s->property("transition_state").toString().contains("stage") && analysis.elapsed() < 5000)
            QTest::qWait(25);
        if (s->property("transition_state").toString() != "{}" || rev()!=initial ||
            project()["tracks"].toArray()!=original || s->property("playing").toBool()) {
            fail("preview changes original or fails to stop"); return;
        }
        qInfo() << "PRIVATE_PREVIEW_PASS";
    }
    if (!click("syncApply")
        || getClip(second)["stretchPpm"].toInt()!=1041667
        || getClip(second)["start"].toDouble()!=12. || !getClip(first)["powerOut"].toBool()
        || !dispatch("project.export",shot+".sync.wav") || QFile(shot+".sync.wav").size()<2000000
        || !undo() || !click("fitArrangementButton")) {
        fail("assisted 125 to 120 with export and one undo"); return;
    }
    arr->forceActiveFocus();
    QTest::keyClick(w,Qt::Key_M);
    if (!settled() || !setField("markerName","Entrée B") || !setField("markerSeconds","2")
        || !click("markerCommit") || project()["markers"].toArray().size()!=1
        || project()["markers"].toArray().first().toObject()["position"].toDouble()!=4.
        || !undo() || !project()["markers"].toArray().isEmpty()) {fail("named marker and undo");return;}
    qInfo()<<"SYNC_AND_MARKER_PASS";
    if (!dispatch("select",second) || !click("crossfadeButton")) { fail("sequence dialog"); return; }
    auto* seconds = item("crossfadeSeconds");
    const auto sequenceRevision = rev();
    if (!seconds || !seconds->setProperty("text", QString("9")) || !settled() ||
        !item("crossfadeSequence") || item("crossfadeSequence")->isEnabled() ||
        !seconds->setProperty("text", QString("1,5")) || !settled() || !click("crossfadeSequence") ||
        rev() != sequenceRevision+1 || getClip(second)["start"].toDouble()!=13. ||
        getClip(first)["fadeOut"].toDouble()!=3. || getClip(second)["fadeIn"].toDouble()!=3. ||
        !w->grabWindow().save(shot+".sequence.png") || !undo() || !click("fitArrangementButton")) {
        fail("automatic sequence and one undo from coincident clips"); return;
    }
    const int row = arr->property("rowHeight").toInt();
    const double scale = arr->property("pixelsPerBeat").toDouble();
    if (rect(first).width() < 128 || scale <= 0 || !click("moveToolButton")) {
        fail("clip viewport"); return;
    }
    QTest::keyClick(w, Qt::Key_G);
    auto before = rev();
    auto p = rect(second).center().toPoint();
    if (arr->property("snapBeats").toDouble() != 1 || !drag(p, p + QPoint(qRound(3.2 * scale),0))
        || rev() != before+1 || getClip(second)["start"].toDouble() != 3.) { fail("snap drag"); return; }
    if (!click("crossfadeButton") || !click("crossfadePair_0")
        || getClip(first)["fadeOut"].toDouble() != 13. || getClip(second)["fadeIn"].toDouble() != 13.
        || rev() != before+2 || !w->grabWindow().save(shot+".crossfade.png") ||
        !dispatch("edit.undo") || !undo() || !click("fitArrangementButton")) { fail("crossfade global undo"); return; }
    p = rect(first).center().toPoint();
    before = rev();
    if (!drag(p, p + QPoint(34,row), Qt::NoModifier, true) || rev() != before ||
        !drag(p, p + QPoint(34,row)) || rev() != before+1 ||
        getClip(first)["trackId"] != getClip(second)["trackId"] || !undo()) { fail("cancel and transfer"); return; }
    p = rect(first).center().toPoint();
    before = rev();
    if (!drag(p, p + QPoint(56,row), Qt::ControlModifier) || rev() != before+1 || clipCount() != 3 ||
        getClip(s->property("selected").toString())["trackId"] != getClip(second)["trackId"] || !undo()) {
        fail("independent Ctrl copy"); return;
    }
    auto groupSize = [&] { return w->property("multipleClips").toBool(); };
    auto key = [&](Qt::Key k, Qt::KeyboardModifiers mods = Qt::NoModifier) {
        QTest::keyClick(w,k,mods);
        return settled();
    };
    QTest::mouseClick(w,Qt::LeftButton,Qt::NoModifier,rect(first).center().toPoint());
    QTest::mouseClick(w,Qt::LeftButton,Qt::ControlModifier,rect(second).center().toPoint());
    before = rev();
    p = rect(first).center().toPoint();
    if (!settled() || !groupSize() || !drag(p,p+QPoint(qRound(2*scale),0),Qt::NoModifier,true)
        || rev()!=before || !groupSize() || !drag(p,p+QPoint(qRound(2*scale),0))
        || rev()!=before+1 || getClip(first)["start"].toDouble()!=2. || getClip(second)["start"].toDouble()!=2.
        || !groupSize() || !w->grabWindow().save(shot+".group.png") || !undo()) {
        fail("Ctrl+click, group cancellation, relative drag and undo"); return;
    }
    auto selectAll = [&] {
        arr->forceActiveFocus();
        return key(Qt::Key_A,Qt::ControlModifier) && groupSize();
    };
    before = rev();
    const auto emptyArea = rect(second).bottomRight().toPoint() + QPoint(8,3);
    if (!key(Qt::Key_Escape) || groupSize() || !drag(emptyArea,rect(first).center().toPoint(),Qt::NoModifier,true)
        || groupSize() || !drag(emptyArea,rect(first).center().toPoint()) || !groupSize()
        || rev()!=before || !key(Qt::Key_Escape) || groupSize()) {
        fail("rectangle selection and cancel without editing"); return;
    }
    if (!selectAll() || !key(Qt::Key_Right,Qt::AltModifier) || rev()!=before+1
        || getClip(first)["start"].toDouble()!=1. || getClip(second)["start"].toDouble()!=1. || !undo()) {
        fail("select all and nudge by one grid step"); return;
    }
    before = rev();
    p = rect(second).center().toPoint();
    if (!selectAll() || !drag(p,p+QPoint(qRound(3*scale),0),Qt::ControlModifier)
        || rev()!=before+1 || clipCount()!=4 || !groupSize() || !key(Qt::Key_Delete)
        || clipCount()!=2 || rev()!=before+2 || project()["tracks"].toArray()!=original
        || !dispatch("edit.undo") || clipCount()!=4 || !undo()) {
        fail("copy, remove copied selection and restore"); return;
    }
    before = rev();
    if (!selectAll() || !key(Qt::Key_D,Qt::ControlModifier) || rev()!=before+1 || clipCount()!=4
        || !groupSize() || getClip(s->property("selected").toString())["start"].toDouble()!=16.
        || !key(Qt::Key_Escape) || groupSize() || !undo() || !click("fitArrangementButton")) {
        fail("duplicate after selection and deselect"); return;
    }
    before = rev();
    if (!dispatch("transport.seek","",3.) || !selectAll() || !key(Qt::Key_C,Qt::ControlModifier)
        || rev()!=before || !key(Qt::Key_X,Qt::ControlModifier) || clipCount()!=0
        || !key(Qt::Key_V,Qt::ControlModifier) || clipCount()!=2 || rev()!=before+2
        || !groupSize() || getClip(s->property("selected").toString())["start"].toDouble()!=3.
        || !dispatch("edit.undo") || clipCount()!=0 || !undo() || !click("fitArrangementButton")) {
        fail("copy, cut, paste at playhead and recover both tracks"); return;
    }
    qInfo()<<"CLIPBOARD_PASS";
    if (!dispatch("transport.seek","",5.) || !selectAll() || !key(Qt::Key_S) || clipCount()!=4
        || getClip(first)["length"].toDouble()!=5. || getClip(second)["length"].toDouble()!=5. || !undo()
        || !dispatch("select",first) || !key(Qt::Key_Escape)) {
        fail("simultaneous split across two tracks"); return;
    }
    qInfo() << "GROUP_PASS select, rectangle, move, nudge, cancel, copy, delete, duplicate, split and undo";
    auto handle = [&](bool left, bool fade, int beats) {
        const auto box = rect(first);
        const auto at = QPointF(left ? box.left()+5 : box.right()-5, fade ? box.top()+6 : box.center().y()).toPoint();
        const auto revision = rev();
        return drag(at, at+QPoint(qRound(scale*beats),0)) && rev()==revision+1;
    };
    if (!handle(true,false,2) || getClip(first)["start"].toDouble() != 2. ||
        !handle(true,false,-2) || project()["tracks"].toArray() != original ||
        !handle(false,false,-2) || getClip(first)["length"].toDouble() != 14. ||
        !handle(false,false,2) || project()["tracks"].toArray() != original) { fail("trim and extend original"); return; }
    if (!handle(true,true,2) || getClip(first)["fadeIn"].toDouble() != 2. || !undo()
        || !handle(false,true,-2) || getClip(first)["fadeOut"].toDouble() != 2. || !undo()) {
        fail("fade handles"); return;
    }
    auto* ruler = item("arrangementRulerSeek");
    if (!ruler) { fail("ruler"); return; }
    before = rev();
    QTest::mouseClick(w,Qt::LeftButton,Qt::NoModifier,ruler->mapToScene(QPointF(scale*5,10)).toPoint());
    QTest::keyClick(w,Qt::Key_S);
    if (!settled() || s->property("position").toDouble()!=5. || rev()!=before+1 ||
        getClip(first)["length"].toDouble()!=5. || !undo()) { fail("ruler seek and keyboard split"); return; }
    auto splitByMenu = [&](const QString& action, double expected) {
        QTest::mouseClick(w, Qt::RightButton, Qt::NoModifier, rect(first).center().toPoint());
        QTest::qWait(70);
        if (!w->grabWindow().save(shot+".clip-menu.png")) return false;
        return click(action) && clipCount() == 3 && getClip(first)["length"].toDouble() == expected
            && s->property("position").toDouble() == 5. && undo();
    };
    if (!splitByMenu("clipContextSplitCursor", 5.) || !splitByMenu("clipContextSplitHere", 8.)) {
        fail("split at playhead and pointer from clip menu"); return;
    }
    const auto targetTrack = getClip(second)["trackId"].toString();
    auto* header = item("arrangementTrack_" + targetTrack);
    if (!header) { fail("target track header"); return; }
    QTest::mouseClick(w, Qt::RightButton, Qt::NoModifier, header->mapToScene(header->boundingRect().center()).toPoint());
    QTest::qWait(70);
    if (!w->grabWindow().save(shot + ".track-menu.png") || !click("trackContextOutput")
        || !click("trackContextShared")) { fail("open shared strip from track menu"); return; }
    auto* dialog = w->findChild<QObject*>("sharedChannel");
    auto* checked = item("sharedInput_" + targetTrack);
    if (!dialog || !dialog->property("visible").toBool() || !checked || !checked->property("checked").toBool()
        || !QMetaObject::invokeMethod(dialog, "close")) { fail("capture clicked track for shared strip"); return; }
    QTest::qWait(80);
    QTest::mouseClick(w, Qt::RightButton, Qt::NoModifier, header->mapToScene(header->boundingRect().center()).toPoint());
    QTest::qWait(70);
    if (!click("trackContextRemove")
        || project()["tracks"].toArray().size() != 1 || clipCount() != 1 || getClip(first).isEmpty()
        || !getClip(second).isEmpty() || !QFileInfo::exists(b) || !undo()
        || !dispatch("select", first) || !click("fitArrangementButton")) {
        fail("right click unselected track, remove and undo"); return;
    }
    qInfo() << "CONTEXT_TRACK_SPLIT_PASS";
    if (!click("bladeToolButton")) { fail("blade"); return; }
    QTest::mouseClick(w,Qt::LeftButton,Qt::NoModifier,rect(first).center().toPoint());
    if (!settled() || getClip(first)["length"].toDouble()!=8. || !click("moveToolButton") || !undo()) {
        fail("click blade"); return;
    }
    if (!dispatch("select",first)) { fail("select for editor cut"); return; }
    auto* editorWave = item("audioWaveform");
    if (!editorWave) { fail("visible waveform for quick split"); return; }
    before = rev();
    QTest::mouseClick(w, Qt::LeftButton, Qt::NoModifier, editorWave->mapToScene(editorWave->boundingRect().center()).toPoint());
    if (!settled() || rev()!=before) { fail("waveform seek must not edit"); return; }
    QTest::keyClick(w, Qt::Key_S);
    if (!settled() || rev()!=before+1 || clipCount()!=3 || getClip(first)["length"].toDouble()!=8. || !undo()) {
        fail("waveform click then S splits at cursor in one transaction"); return;
    }
    qInfo() << "EDITOR_SPLIT_PASS";
    if (!dispatch("select",first) || !dispatch("transport.seek",{},8.)) {
        fail("setup musical range"); return;
    }
    before = rev();
    auto rangeIs = [&](double start, double end) {
        auto* editor = item("audioClipEditor");
        return editor && editor->property("selectionStart").toDouble()==start
            && editor->property("selectionEnd").toDouble()==end && editor->property("zoom").toDouble()>1.;
    };
    if (!click("audioRangeMenu") || !item("audioSelectBars4") || item("audioSelectBars4")->isEnabled()
        || !click("audioSelectBars1") || !rangeIs(8.,12.) || !click("audioRangeMenu")
        || !click("audioRangeNext") || !rangeIs(12.,16.) || !click("audioRangeMenu")
        || !item("audioRangeNext") || item("audioRangeNext")->isEnabled()
        || !click("audioRangePrevious") || !rangeIs(8.,12.) || before!=rev()
        || s->property("position").toDouble()!=8. || !click("audioFitClip")) {
        fail("musical range, bounds, cursor and revision"); return;
    }
    editorWave->forceActiveFocus();
    QTest::keyClick(w, Qt::Key_Escape);
    qInfo() << "MUSICAL_RANGE_PASS";
    for (QString action : {"audioKeepRange","audioRemoveRange","audioSplitRange"}) {
        auto* wave = item("audioWaveform");
        auto* editor = item("audioClipEditor");
        if (!wave || !editor || !dispatch("select",first)) { fail("audio editor"); return; }
        before = rev();
        auto at = [&](double x){return wave->mapToScene(QPointF(wave->width()*x,wave->height()*.5)).toPoint();};
        if (!drag(at(.25),at(.625)) || rev()!=before || !editor->property("canEditRange").toBool() ||
            editor->property("selectionStart").toDouble()!=4. || editor->property("selectionEnd").toDouble()!=10.) {
            fail("waveform drag bounds"); return;
        }
        if (!click(action) || rev()!=before+1 || clipCount()!=(action=="audioKeepRange" ? 2 : action=="audioSplitRange" ? 4 : 3)
            || !undo()) { fail("one range transaction"); return; }
    }
    if (!dispatch("select",first) || !click("audioStretchMode")
        || !setField("audioPitch","-2,5") || !settled() || !click("audioPitchApply")
        || getClip(first)["pitchCents"].toInt()!=-250 || getClip(first)["length"].toDouble()!=16.
        || !undo() || !dispatch("select",first) || !setField("audioStretchDuration","18")
        || !settled() || !click("audioStretchApply") || getClip(first)["stretchPpm"].toInt()!=1125000
        || !undo() || !dispatch("select",first) || !click("audioStretchMode")
        || !click("audioLaterMs") || std::abs(getClip(first)["start"].toDouble()-.002)>.000001 || !undo()) {
        fail("independent pitch duration and millisecond alignment"); return;
    }
    if (!dispatch("select",first) || !click("audioNormalize") || getClip(first)["gain"].toDouble()<2.
        || getClip(first)["gain"].toDouble()>3. || !undo()) { fail("non-destructive peak gain"); return; }
    qInfo() << "PITCH_STRETCH_NORMALIZE_PASS";
    auto checkSamples = [&] {
        auto* editor = item("audioClipEditor");
        if (!editor || !click("audioSampleDetail")) return false;
        QElapsedTimer timer;
        timer.start();
        while (!editor->property("rawSamples").toBool() && timer.elapsed()<5000) QTest::qWait(20);
        const auto preview = QJsonDocument::fromJson(s->property("wave_preview").toString().toUtf8()).object();
        const int n = int(preview["points"].toArray().size());
        return editor->property("rawSamples").toBool() && n>=127 && n<=130
            && preview["key"].toString()==editor->property("previewKey").toString();
    };
    if (!dispatch("select",first) || !dispatch("clip.properties",first,1.,1.)
        || !item("syncButton") || item("syncButton")->isEnabled() || !checkSamples()) {
        fail("sample view on a reversed source"); return;
    }
    before = rev();
    auto* sampleWave = item("audioWaveform");
    auto samplePoint = [&](double x){return sampleWave->mapToScene(QPointF(sampleWave->width()*x,sampleWave->height()*.6)).toPoint();};
    if (!sampleWave || !drag(samplePoint(.25),samplePoint(.75),Qt::ShiftModifier) || rev()!=before
        || !w->grabWindow().save(shot+".sample.png") || !click("audioSplitRange") || clipCount()!=4
        || rev()!=before+1 || !getClip(first)["reverse"].toBool() || !dispatch("edit.undo") || !undo()
        || !dispatch("select",first) || !click("audioFitClip")) {
        fail("cut reversed excerpt in sample view and undo"); return;
    }
    qInfo() << "SAMPLE_VIEW_PASS reversed excerpt cut";
    auto channel = [&]() { return project()["tracks"].toArray().first().toObject(); };
    auto inserts = [&]() { return channel()["effects"].toArray(); };
    auto firstFx = [&]() { return inserts().at(0).toObject(); };
    const auto fxButton = "arrangementFx_" + channel()["id"].toString();
    if (!dispatch("select",first) || !click(fxButton) || !click("quickFxAdd")
        || !click("quickFxAdd_ParametricEq") || firstFx()["program"].toObject()["kind"]!="ParametricEq"
        || !click("quickFxBypass_0") || !firstFx()["bypassed"].toBool()
        || !click("quickFxBypassAll") || firstFx()["bypassed"].toBool()
        || !w->grabWindow().save(shot+".quickfx.png")
        || !click("quickFxName_0") || !click("eqQ")) {
        fail("quick insert, bypass, restore and F5 editor"); return;
    }
    const auto beforeExact = rev();
    QTest::keyClick(w,Qt::Key_A,Qt::ControlModifier);
    for (const char digit : QByteArray("0,737")) QTest::keyClick(w,digit);
    QTest::keyClick(w,Qt::Key_Return);
    if (!settled() || rev()!=beforeExact+1
        || std::abs(firstFx()["program"].toObject()["q"].toDouble()-.737)>1.e-6
        || !click("fxClose") || !dispatch("edit.undo")
        || std::abs(firstFx()["program"].toObject()["q"].toDouble()-.707)>1.e-6
        || !dispatch("edit.undo") || !dispatch("edit.undo") || !undo()) {
        fail("exact decimal Q and single-step undo"); return;
    }
    qInfo() << "QUICK_FX_PASS";
    if (!dispatch("select",first) || !click("consoleButton") || !click("mixerAddEffect")
        || !click("mixerBypass") || !firstFx()["bypassed"].toBool()
        || !click("mixerBypass") || firstFx()["bypassed"].toBool()) {
        fail("console insert and bypass"); return;
    }
    auto adjust = [&](const QString& name, bool vertical, bool cancel) {
        auto* slider = item(name);
        if (!slider || !slider->isEnabled()) return false;
        const auto start = slider->mapToScene(slider->boundingRect().center()).toPoint();
        const auto offset = vertical ? QPoint(0, qRound(slider->height()*.25)) : QPoint(qRound(slider->width()*.16), 0);
        const auto revision = rev();
        return drag(start, start+offset, Qt::NoModifier, cancel) && rev() == revision + (cancel ? 0 : 1);
    };
    const auto strip = channel()["id"].toString();
    auto* masterMeter = item("masterMeter");
    auto* trackMeter = item("mixerMeter_"+strip);
    if (!masterMeter || !trackMeter || masterMeter->property("available").toBool()) {
        fail("meter availability without audio"); return;
    }
    auto meterFrame = [&](int serial, double left) {
        const QJsonObject data{{"scope","test"},{"serial",QString::number(serial)},
            {"master",QJsonArray{left,.5}},{"tracks",QJsonObject{{strip,QJsonArray{.5,left}}}}};
        s->setProperty("meter_projection", QString::fromUtf8(QJsonDocument(data).toJson()));
    };
    meterFrame(1,1.25);
    meterFrame(2,0.);
    if (!masterMeter->property("overloaded").toBool() || !trackMeter->property("overloaded").toBool()
        || std::abs(trackMeter->property("leftDb").toDouble()+6.0206)>.01 ||
        !QMetaObject::invokeMethod(trackMeter,"resetPeaks") || trackMeter->property("overloaded").toBool()) {
        fail("stereo peak hold and independent reset"); return;
    }
    s->setProperty("meter_projection",QString("null"));
    qInfo()<<"STEREO_METERS_PASS";
    const auto dry = channel();
    if (!adjust("mixerGain_"+strip, true, true) || channel()!=dry ||
        !adjust("mixerGain_"+strip, true, false) || channel()["gain"].toDouble()>=1. ||
        !dispatch("edit.undo") || channel()!=dry ||
        !adjust("mixerPan_"+strip, false, false) || channel()["pan"].toDouble()<=0. ||
        !dispatch("edit.undo") || channel()!=dry) { fail("console fader, pan, Escape and undo"); return; }
    if (!adjust("mixerParam_time_ms", false, false) || firstFx()["program"].toObject()["time_ms"].toDouble()<=250.) {
        fail("one gesture for the delay parameter"); return;
    }
    const auto wet = channel();
    auto* feedbackField = item("mixerValue_feedback");
    if (!feedbackField || !feedbackField->isEnabled()) { fail("numeric FX control"); return; }
    feedbackField->forceActiveFocus();
    QTest::keyClick(w, Qt::Key_A, Qt::ControlModifier);
    QTest::keyClick(w, Qt::Key_2);
    QTest::keyClick(w, Qt::Key_5);
    QTest::keyClick(w, Qt::Key_Comma);
    QTest::keyClick(w, Qt::Key_5);
    before = rev();
    QTest::keyClick(w, Qt::Key_Return);
    if (!settled() || rev()!=before+1 || std::abs(firstFx()["program"].toObject()["feedback"].toDouble()-.255)>.00001
        || !dispatch("edit.undo") || channel()!=wet) { fail("numeric FX percent, decimal comma and undo"); return; }
    qInfo() << "MIXER_VALUE_PASS";
    const auto fxId = firstFx()["id"].toString();
    if (!click("mixerAddEffect") || inserts().size()!=2 || !click("mixerEarlier") ||
        inserts().at(1).toObject()["id"]!=fxId || !click("mixerRemove") || channel()!=wet ||
        !w->grabWindow().save(shot+".console.png") || !click("mixerClose")) {
        fail("console insert identity, reorder and removal"); return;
    }
    const auto mixerAnchor = "mixerFx_" + strip;
    if (!key(Qt::Key_F3) || !click(mixerAnchor) || !click("quickFxAdd") || !click("quickFxAdd_Chorus")
        || inserts().size()!=2 || !click("quickFxMenu_1") || !click("quickFxEarlier")
        || inserts().at(1).toObject()["id"]!=fxId || !key(Qt::Key_F5) || !item("fxKnob_mix_entry")
        || !key(Qt::Key_Escape) || !item(mixerAnchor) || !item(mixerAnchor)->hasActiveFocus()
        || !click(mixerAnchor) || !click("quickFxMenu_0") || !click("quickFxRemove")
        || channel()!=wet || !key(Qt::Key_Escape) || item("quickFxName_0") || !key(Qt::Key_F3)) {
        fail("F3 quick move, F5, keyboard focus and removal"); return;
    }
    qInfo() << "QUICK_FX_FOCUS_PASS";
    auto* wave = item("audioWaveform");
    if (!wave) { fail("back to waveform"); return; }
    auto at = [&](double x){return wave->mapToScene(QPointF(wave->width()*x,wave->height()*.5)).toPoint();};
    if (!drag(at(.25),at(.625)) || !click("audioSplitRange") || !dispatch("project.save")) { fail("edit and save"); return; }
    const auto saved = project();
    if (!dispatch("project.open", saved["dir"].toString()) || project()["tracks"] != saved["tracks"] ||
        !dispatch("project.export",shot+".mix.wav") || QFile(shot+".mix.wav").size() < 100000 ||
        !dispatch("select",second) || !click("fitArrangementButton") || !w->grabWindow().save(shot)) {
        fail("reopen and export edited mix"); return;
    }
    // The dry fixtures stop after 8 s. The only possible signal afterwards
    // is the saved and reloaded insert on the edited track (48 kHz stereo).
    QFile mix(shot + ".mix.wav");
    if (!mix.open(QIODevice::ReadOnly) || mix.read(4)!="RIFF" || !mix.seek(44+8*48000*4)) {
        fail("WAV header or duration"); return;
    }
    const auto tail = mix.read(48000);
    if (tail.size()!=48000 || tail.count(char(0))==tail.size()) { fail("silent or missing delay tail"); return; }
    w->resize(1920,1080);
    if (!settled() || !click("fitArrangementButton") || !w->grabWindow().save(shot+".wide.png")) {
        fail("large viewport"); return;
    }
    w->resize(1280,720);
    QTest::keyClick(w, Qt::Key_N, Qt::ControlModifier);
    QTest::qWait(150);
    auto* name = item("newProjectName");
    auto* parent = item("newProjectParent");
    const QString title = "Montage long";
    if (!name || !parent || !name->setProperty("text", title) || !parent->setProperty("text", originals.path())
        || !click("newProjectCreate") || project()["name"] != title || rev() || clipCount()
        || !QFileInfo::exists(originals.filePath(title + "/project.json")) || s->property("dirty").toBool()) {
        fail("Ctrl+N and durable project creation"); return;
    }
    for (const auto* control : {"arrangementPreviousView", "arrangementNextView"}) {
        auto* button = item(control);
        if (!button || button->isEnabled()) {
            fail("old view history retained in new project"); return;
        }
    }
    // Use a private project to exercise all three decisions on a dirty document.
    const auto oldDir = project()["dir"].toString();
    auto readOld = [&](const QString& filename) {
        QFile file(oldDir + "/" + filename);
        return file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
    };
    auto openNew = [&](const QString& next) {
        arr->forceActiveFocus();
        QTest::keyClick(w, Qt::Key_N, Qt::ControlModifier);
        QTest::qWait(140);
        auto* field = item("newProjectName");
        auto* dir = item("newProjectParent");
        return field && dir && field->setProperty("text", next)
            && dir->setProperty("text", originals.path()) && settled();
    };
    if (!importPair(a,b) || !s->property("dirty").toBool()) { fail("prepare unsaved project"); return; }
    const auto oldTracks = project()["tracks"].toArray();
    const auto manifest = readOld("project.json");
    const auto journal = readOld("journal.bin");
    if (manifest.isEmpty() || journal.isEmpty() || !openNew("Mix annule") || !click("newProjectCancel")
        || project()["tracks"].toArray() != oldTracks || !s->property("dirty").toBool()
        || QFileInfo::exists(originals.filePath("Mix annule"))) { fail("cancel keeps dirty project"); return; }
    if (!openNew("Autre mix") || !w->grabWindow().save(shot + ".new-project.png")
        || !click("newProjectSkipSave") || project()["name"] != "Autre mix" || rev() || clipCount()
        || s->property("dirty").toBool() || readOld("project.json") != manifest || readOld("journal.bin") != journal
        || !dispatch("project.open", oldDir) || project()["tracks"].toArray() != oldTracks || !s->property("dirty").toBool()) {
        fail("create without saving, preserve manifest and recover journal"); return;
    }
    if (!openNew("Rendu long") || !click("newProjectCreate") || !settled()
        || project()["name"] != "Rendu long" || rev() || clipCount() || s->property("dirty").toBool()
        || readOld("project.json") == manifest) { fail("save and create waits for durable receipt"); return; }
    qInfo() << "NEW_PROJECT_CHOICES_PASS";
    const auto c = originals.filePath("Long A.wav");
    const auto d = originals.filePath("Long B.wav");
    const bool fullRate = qEnvironmentVariableIsSet("STUDIO_TEST_LONG_RENDER");
    if (!fixture(c,37,180,fullRate ? 44100 : 8000,fullRate ? 2 : 1)
        || !fixture(d,61,210,fullRate ? 48000 : 8000,2)
        || !importPair(c,d) || clipCount() != 2 || !settled()) {
        fail("import three-minute sources"); return;
    }
    const auto longClips = project()["clipList"].toArray();
    const auto zoom = arr->property("pixelsPerBeat").toDouble();
    for (const auto& clip : longClips) {
        const auto id = clip.toObject()["id"].toString();
        const auto beats = getClip(id)["length"].toDouble();
        if (zoom >= 8. || beats < 360. || rect(id).width() < 200. || std::abs(rect(id).width()-beats*zoom) > 1.) {
            fail("both complete sources in view at import"); return;
        }
    }
    const auto last = longClips.last().toObject()["id"].toString();
    const auto other = longClips.first().toObject()["id"].toString();
    if (!dispatch("select", last) || !QTest::qWaitFor([&] { return points(last)>128; }, 5000)
        || getClip(last)["waveChannels"].toInt()!=2 || !display("waveCombined") || !settled()) {
        fail("load stereo window"); return;
    }
    const auto combined = signalImage(last);
    if (!display("waveSplit") || !settled() || combined==signalImage(last)
        || !w->grabWindow().save(shot+".stereo.png") || !display("waveReset") || rev()!=1) {
        fail("distinct stereo channels without editing"); return;
    }
    qInfo() << "WAVE_STEREO_PASS";
    if (!click("audioZoomIn") || !click("audioZoomIn")) {
        fail("manual time scale"); return;
    }
    auto* detail = item("audioClipEditor");
    const auto secondsPerPixel = detail ? detail->property("requestedSecondsPerPixel").toDouble() : 0.;
    const auto span = detail ? detail->property("visibleLength").toDouble() : 0.;
    if (secondsPerPixel<=0 || std::abs(span-420./1.5625)>.001 || !dispatch("select",other)
        || std::abs(detail->property("visibleLength").toDouble()-span)>.001
        || detail->property("requestedSecondsPerPixel").toDouble()!=secondsPerPixel
        || !dispatch("select",last) || std::abs(detail->property("visibleLength").toDouble()-span)>.001) {
        fail("manual time scale across 210 and 180 seconds"); return;
    }
    qInfo() << "WAVE_ZOOM_PASS" << secondsPerPixel;
    if (!dispatch("select",last) || !checkSamples() || rev()!=1 || !click("audioFitClip")
        || !click("bladeToolButton")) { fail("210 second sample detail and blade"); return; }
    QTest::mouseClick(w,Qt::LeftButton,Qt::NoModifier,rect(last).center().toPoint());
    if (!settled() || rev()!=2 || clipCount()!=3 || std::abs(getClip(last)["length"].toDouble()-210.) > 1.) {
        fail("cut in the middle of a long clip"); return;
    }
    if (fullRate) {
        const auto output = originals.filePath("long.wav");
        if (!dispatch("project.save") || !dispatch("project.export",output)
            || QFileInfo(output).size()!=44+210*48000*4) {
            fail("full-rate stereo export after cut"); return;
        }
        qInfo() << "LONG_RENDER_PASS 44.1/48 kHz stereo, 10080000 frames";
    }
    // Split the left part in descending order so its ID keeps addressing the original start.
    for (int i=23; i>0; --i) {
        if (!dispatch("clip.split",last,i*8.)) { fail("dense edit"); return; }
    }
    if (clipCount()!=26 || !click("fitArrangementButton")
        || !QTest::qWaitFor([&] {
            for (const auto& clip : project()["clipList"].toArray())
                if (points(clip.toObject()["id"].toString())<=0) return false;
            return true;
        }, 5000) || !settled() || !w->grabWindow().save(shot+".cuts.png")) {
        fail("waveform after 24 cuts"); return;
    }
    if (!dispatch("select",other) || !click("audioZoomIn") || !click("audioZoomIn")) {
        fail("setup short clip focus"); return;
    }
    const auto shortScale = detail->property("requestedSecondsPerPixel").toDouble();
    if (!dispatch("select",last) || detail->property("zoom").toDouble()!=1.
        || !dispatch("select",other) || detail->property("requestedSecondsPerPixel").toDouble()!=shortScale
        || std::abs(detail->property("zoom").toDouble()-1.5625)>.001 || !click("audioFitClip")
        || detail->property("requestedSecondsPerPixel").toDouble()!=0.) {
        fail("short clip fit must retain manual zoom"); return;
    }
    qInfo() << "WAVE_CUTS_PASS 26 waveform windows";
    qInfo() << "ARRANGEMENT_PASS two WAVs, cancellation, transfer, copy, grid, blade, ruler, resize, fade, crossfade, selection, console, save, reopen, WAV export, Ctrl+N, fit and cut 180/210 s";
    QCoreApplication::exit(0);
}
