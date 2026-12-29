// End-to-end Qt controls; commands, persistence and DSP use the real Rust ports.
#ifndef QT_GUI_LIB
#define QT_GUI_LIB
#endif
#include "production_smoke.h"
#include <QAccessible>
#include <QCoreApplication>
#include <QCryptographicHash>
#include <QDebug>
#include <QElapsedTimer>
#include <QFile>
#include <QDir>
#include <QFileInfo>
#include <QGuiApplication>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QQuickItem>
#include <QQuickWindow>
#include <QTest>
#include <QWheelEvent>
#include <algorithm>
#include <cmath>
#include <cstring>
#include <functional>

namespace {
bool until(const std::function<bool()>& predicate, int timeout = 15000) {
    QElapsedTimer timer;
    timer.start();
    while (timer.elapsed() < timeout) {
        if (predicate()) return true;
        QTest::qWait(10);
    }
    return predicate();
}
QQuickItem* item(QQuickItem* parent, const QString& name) {
    if (parent->objectName() == name && parent->isVisible()) return parent;
    for (auto* child : parent->childItems())
        if (auto* found = item(child, name)) return found;
    return nullptr;
}
int pointDelegates(QQuickItem* parent) {
    int count = parent->objectName().startsWith("automationPointPosition_") ? 1 : 0;
    for (auto* child : parent->childItems()) count += pointDelegates(child);
    return count;
}
QByteArray bytes(const QString& path) {
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly) || file.size() > 64 * 1024 * 1024) return {};
    return file.readAll();
}
QString hash(const QByteArray& value) {
    return QString::fromLatin1(QCryptographicHash::hash(value, QCryptographicHash::Sha256).toHex());
}
bool typeAscii(QQuickWindow* window, const QString& text) {
    for (const auto character : text) {
        if (character.unicode() > 127) return false;
        QTest::keyClick(window, character.toLatin1());
    }
    return true;
}
quint16 read16(const QByteArray& data, qsizetype at) {
    return quint8(data[at]) | (quint16(quint8(data[at + 1])) << 8);
}
quint32 read32(const QByteArray& data, qsizetype at) {
    return read16(data, at) | (quint32(read16(data, at + 2)) << 16);
}
struct Wave {
    quint32 rate = 0;
    quint16 bits = 0;
    quint16 format = 0;
    QVector<float> samples;
    quint64 frames() const { return quint64(samples.size()) / 2; }
    double peak() const {
        double result = 0;
        for (float value : samples) result = std::max(result, std::abs(double(value)));
        return result;
    }
};
// Container inspection only, never an alternative renderer or DSP oracle.
bool readWave(const QString& path, Wave& wave) {
    const auto data = bytes(path);
    if (data.size() < 44 || data.left(4) != "RIFF" || data.mid(8, 4) != "WAVE"
        || quint64(read32(data, 4)) + 8 != quint64(data.size())) return false;
    qsizetype audio = -1;
    quint32 audioBytes = 0;
    quint16 align = 0;
    bool formatFound = false;
    for (qsizetype at = 12; at + 8 <= data.size();) {
        const quint32 size = read32(data, at + 4);
        const auto begin = at + 8;
        if (quint64(begin) + size > quint64(data.size())) return false;
        if (data.mid(at, 4) == "fmt ") {
            if (size < 16 || read16(data, begin + 2) != 2) return false;
            wave.format = read16(data, begin);
            wave.rate = read32(data, begin + 4);
            wave.bits = read16(data, begin + 14);
            align = read16(data, begin + 12);
            if (wave.format == 0xfffe) {
                if (size < 40 || read16(data, begin + 16) < 22) return false;
                wave.format = read16(data, begin + 24);
            }
            if (!((wave.format == 1 && (wave.bits == 16 || wave.bits == 24))
                || (wave.format == 3 && wave.bits == 32)) || align != 2 * wave.bits / 8
                || wave.rate < 8000 || wave.rate > 192000) return false;
            formatFound = true;
        } else if (data.mid(at, 4) == "data") {
            audio = begin;
            audioBytes = size;
        }
        at = begin + qsizetype(size) + (size & 1);
    }
    if (!formatFound || audio < 0 || !audioBytes || audioBytes % align) return false;
    wave.samples.clear();
    const int stride = wave.bits / 8;
    wave.samples.reserve(audioBytes / stride);
    for (quint32 offset = 0; offset < audioBytes; offset += stride) {
        const auto at = audio + offset;
        float value = 0;
        if (wave.format == 3) {
            const auto bits = read32(data, at);
            std::memcpy(&value, &bits, sizeof(value));
        } else if (wave.bits == 24) {
            const quint32 raw = read16(data, at) | (quint32(quint8(data[at + 2])) << 16);
            const qint32 signedValue = qint32(raw) - ((raw & 0x800000) ? 16777216 : 0);
            value = float(signedValue) / 8388608.f;
        } else {
            const auto raw = read16(data, at);
            value = float(qint32(raw) - ((raw & 0x8000) ? 65536 : 0)) / 32768.f;
        }
        if (!std::isfinite(value)) return false;
        wave.samples.append(value);
    }
    return true;
}
bool visibleControl(QQuickItem* control) {
    if (!control || !control->isVisible() || !control->isEnabled() || !control->window()
        || control->width() <= 0 || control->height() <= 0) return false;
    const auto rect = control->mapRectToScene(control->boundingRect());
    if (!QRectF(0, 0, control->window()->width(), control->window()->height()).contains(rect)) return false;
    for (auto* parent = control->parentItem(); parent; parent = parent->parentItem())
        if (parent->clip() && !parent->mapRectToScene(parent->boundingRect()).contains(rect)) return false;
    return true;
}
void wheel(QQuickItem* surface, int pixels) {
    const auto position = surface->mapToScene(QPointF(surface->width() * .55, surface->height() * .5));
    auto* window = surface->window();
    QWheelEvent event(position, window->mapToGlobal(position.toPoint()), QPoint(0, pixels),
        QPoint(), Qt::NoButton, Qt::NoModifier, Qt::NoScrollPhase, false);
    QCoreApplication::sendEvent(window, &event);
    QTest::qWait(25);
}
bool reveal(QQuickItem* control) {
    for (int attempt = 0; attempt < 18 && control && !visibleControl(control); ++attempt) {
        QQuickItem* flick = nullptr;
        for (auto* parent = control->parentItem(); parent; parent = parent->parentItem())
            if (parent->property("contentY").isValid() && parent->property("contentHeight").toDouble() > parent->height()) {
                flick = parent;
                break;
            }
        if (!flick) return false;
        const auto center = control->mapToItem(flick, QPointF(control->width() / 2, control->height() / 2));
        wheel(flick, center.y() < flick->height() / 2 ? 100 : -100);
    }
    return visibleControl(control);
}
}

void runStudioProductionSmoke(QQuickWindow* window, QObject* session, const QString& shot) {
    window->resize(1280, 720);
    QTest::qWait(50);
    auto fail = [&](const char* reason) {
        qCritical() << "PRODUCTION_SMOKE_FAIL" << reason << session->property("status");
        window->grabWindow().save(shot + ".failure.png");
        QCoreApplication::exit(14);
    };
    auto project = [&] { return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object(); };
    auto revision = [&] { return project()["revision"].toString().toULongLong(); };
    auto settled = [&] { return until([&] { return !session->property("busy").toBool(); }); };
    auto command = [&](const QString& id, const QString& target = QString(), double value = 0.) {
        bool accepted = false;
        return QMetaObject::invokeMethod(session, "dispatch_checked", Qt::DirectConnection,
            Q_RETURN_ARG(bool, accepted), Q_ARG(QString, id), Q_ARG(QString, target), Q_ARG(double, value), Q_ARG(double, 0.)) && accepted;
    };
    auto clip = [&](const QString& id) {
        // clipList is the intentionally small semantic index. Audio metadata
        // and prepared waveform previews belong to the canonical track rows.
        for (const auto& value : project()["tracks"].toArray()) {
            const auto row=value.toObject();
            for (const auto& candidate : row["clips"].toArray())
                if (candidate.toObject()["id"].toString()==id) return candidate.toObject();
            for (const auto& slot : row["launcherSlots"].toArray()) {
                const auto candidate=slot.toObject()["clip"].toObject();
                if (candidate["id"].toString()==id) return candidate;
            }
        }
        return QJsonObject();
    };
    auto track = [&](const QString& id) {
        for (const auto& value : project()["tracks"].toArray())
            if (value.toObject()["id"].toString() == id) return value.toObject();
        return QJsonObject();
    };
    auto click = [&](const QString& name) {
        QQuickItem* control = nullptr;
        if (!until([&] {
            control = item(window->contentItem(), name);
            return control && control->isEnabled() && control->width() > 0 && control->height() > 0;
        }, 3000)) return false;
        if (!reveal(control)) { qCritical() << "PRODUCTION_CONTROL_UNREACHABLE" << name; return false; }
        QTest::mouseClick(control->window(), Qt::LeftButton, Qt::NoModifier,
            control->mapToScene(QPointF(control->width() / 2, control->height() / 2)).toPoint());
        QCoreApplication::processEvents();
        QTest::qWait(10);
        return true;
    };
    auto text = [&](const QString& name, const QString& value) {
        QQuickItem* field = nullptr;
        if (!until([&] { field = item(window->contentItem(), name); return field && field->isEnabled() && field->width() > 0 && field->height() > 0 && reveal(field); }, 3000)) {
            qCritical() << "PRODUCTION_TEXT_UNREACHABLE" << name;
            return false;
        }
        auto* accessible = QAccessible::queryAccessibleInterface(field);
        if (!accessible || accessible->text(QAccessible::Name).isEmpty()) return false;
        field->window()->requestActivate();
        field->forceActiveFocus();
        QTest::keyClick(field->window(), Qt::Key_A, Qt::ControlModifier);
        if (!typeAscii(field->window(), value)) return false;
        const bool ok = field->property("text").toString() == value && field->hasActiveFocus();
        if (!ok) qCritical() << "PRODUCTION_TEXT_FOCUS" << name << field->property("text") << "expected" << value << "active" << (window->activeFocusItem() ? window->activeFocusItem()->objectName() : "none");
        return ok;
    };
    auto choose = [&](const QString& name, int index) {
        QQuickItem* control = nullptr;
        if (!until([&] { control = item(window->contentItem(), name); return control && control->isEnabled() && control->width() > 0; }, 3000)) return false;
        if (!reveal(control)) return false;
        if (name == "automationOwner") {
            if (!click(name) || !click("automationOwnerOption_" + QString::number(index))) return false;
        } else {
            control->forceActiveFocus();
            QTest::keyClick(control->window(), Qt::Key_Home);
            for (int i = 0; i < index; ++i) QTest::keyClick(control->window(), Qt::Key_Down);
        }
        QTest::qWait(10); // Let the newly selected virtualized model polish.
        if (control->property("currentIndex").toInt() != index) return false;
        if (name == "automationParameter") {
            return until([&] {
                auto* value = item(window->contentItem(), "automationPointValue_0");
                auto* position = item(window->contentItem(), "automationPointPosition_0");
                auto* row = value ? value->parentItem() : nullptr;
                auto* list = item(window->contentItem(), "automationPointList");
                return value && position && row && list && row->property("index").toInt() == 0
                    && list->property("count").toInt() == (index == 0 ? 96 : 2)
                    && row->property("positionInput").toString() == "0"
                    && value->property("text") == row->property("valueInput")
                    && position->property("text") == row->property("positionInput");
            }, 1000);
        }
        return true;
    };
    auto edited = [&](const QString& name) {
        const auto before = revision();
        return click(name) && until([&] { return revision() == before + 1 && !session->property("busy").toBool(); });
    };
    auto closeDialog = [&](QObject* dialog) {
        if (!QMetaObject::invokeMethod(dialog, "close")) return false;
        return until([&] { return !dialog->property("visible").toBool(); });
    };
    if (!settled() || !project()["clipList"].toArray().isEmpty()) { fail("new empty project required"); return; }
    QTest::qWait(60);
    const auto emptyWorkspace = window->grabWindow();
    if (!item(window->contentItem(), "emptyImportButton") || emptyWorkspace.isNull()) {
        fail("actionable empty arrangement"); return;
    }
    const auto source = qEnvironmentVariable("STUDIO_IMPORT_FIXTURE") + "/synthetic-stereo-48000.mp3";
    const auto original = bytes(source);
    if (original.isEmpty() || !click("importMenuButton") || !click("importWavCommand")) { fail("MP3 import menu"); return; }
    auto* importDialog = window->findChild<QObject*>("sampleImportDialog");
    if (!importDialog || !until([&] { return importDialog->property("visible").toBool(); })) { fail("MP3 picker open"); return; }
    QQuickWindow* picker = nullptr;
    if (!until([&] {
        picker = qobject_cast<QQuickWindow*>(QGuiApplication::focusWindow());
        return picker && picker != window && picker->isVisible() && picker->activeFocusItem();
    })) { fail("Qt file picker focus window"); return; }
    QTest::keyClick(picker, Qt::Key_L, Qt::ControlModifier);
    QTest::qWait(40);
    auto* pathField = picker->activeFocusItem();
    if (!pathField || !pathField->property("cursorPosition").isValid()) { fail("MP3 picker path field"); return; }
    QTest::keyClick(picker, Qt::Key_A, Qt::ControlModifier);
    if (!typeAscii(picker, source)) { fail("ASCII fixture path required by synthetic keyboard scenario"); return; }
    QTest::keyClick(picker, Qt::Key_Return);
    if (!until([&] { return !importDialog->property("visible").toBool() && !session->property("busy").toBool() && project()["clipList"].toArray().size() == 1; })) { fail("real MP3 import"); return; }
    const auto first = project()["clipList"].toArray().first().toObject()["id"].toString();
    const auto target = clip(first)["trackId"].toString();
    const auto directory = project()["dir"].toString();
    const auto mediaPath = directory + "/" + clip(first)["asset"].toString();
    const auto mediaBefore = bytes(mediaPath);
    Wave imported;
    if (first.isEmpty() || target.isEmpty() || clip(first)["waveform"].toArray().isEmpty()
        || !readWave(mediaPath, imported) || imported.rate != 48000 || imported.peak() <= .01
        || !edited("inspectorAddDelay") || !edited("inspectorAddReverb")) { fail("waveform and real Delay/Reverb buttons"); return; }
    const auto effects = track(target)["effects"].toArray();
    if (effects.size() != 2 || effects[0].toObject()["program"].toObject()["kind"].toString() != "Delay"
        || effects[1].toObject()["program"].toObject()["kind"].toString() != "Reverb2"
        || !edited("duplicateButton")) { fail("ordered effects and real duplicate button"); return; }
    const auto copy = session->property("selected").toString();
    if (copy == first || clip(copy)["asset"] != clip(first)["asset"] || !command("clip.move", copy, 4.) || !settled()
        || clip(copy)["start"].toDouble() != 4.) { fail("independent clip moved to beat four"); return; }

    if (!click("automationEditorButton")) { fail("automation editor button"); return; }
    auto* automation = window->findChild<QObject*>("automationDialog");
    if (!automation || !until([&] { return automation->property("opened").toBool(); })) { fail("actual automation dialog"); return; }
    // Address a clip, then an insert on the same track. Read back the
    // canonical lanes and exercise the real asynchronous freeze buttons.
    QTest::qWait(50);
    if (!choose("automationOwner", 1) || !automation->property("local").toBool()) {
        fail("select clip owner"); return;
    }
    if (!text("automationPointValue_0","0,35") || !edited("automationApply")
        || track(target)["localAutomation"].toArray().size()!=1
        || !choose("automationOwner",2) || !automation->property("insert").toBool()
        || !text("automationPointValue_0","0,65") || !edited("automationApply")
        || track(target)["localAutomation"].toArray().size()!=2
        || !click("automationClose")) { fail("clip and insert curve scope"); return; }
    window->resize(1760,1080);
    QTest::qWait(60);
    if (!edited("freezeTrackButton") || !track(target)["frozen"].toBool()
        || track(target)["effects"].toArray().size() != 2) { fail("freeze active"); return; }
    window->resize(1280, 720);
    QTest::qWait(60);
    auto* frozenGain = item(window->contentItem(), "inspectorClipGainDial");
    auto* frozenEffect = item(window->contentItem(), "inspectorAddReverb");
    if (!frozenGain || frozenGain->isEnabled() || !frozenEffect || frozenEffect->isEnabled()
        || !window->grabWindow().save(shot + ".freeze.png")
        || !edited("inspectorReactivate") || track(target)["frozen"].toBool()
        || !command("edit.undo") || !settled() || !track(target)["frozen"].toBool()
        || !command("edit.undo") || !settled() || track(target)["frozen"].toBool()
        || !command("edit.undo") || !settled() || !command("edit.undo") || !settled()
        || !track(target)["localAutomation"].toArray().isEmpty()
        || bytes(mediaPath)!=mediaBefore) { fail("freeze, reactivate and undo both gestures"); return; }
    if (!click("automationEditorButton") || !until([&] { return automation->property("opened").toBool(); })) {
        fail("reopen after freeze"); return;
    }
    qInfo()<<"FREEZE_LOCAL_CONTROLS_PASS";
    const auto draftRevision = revision();
    if (!text("automationPointValue_0", "10")) { fail("numeric automation focus"); return; }
    auto* numeric = item(window->contentItem(), "automationPointValue_0");
    QTest::keyClick(window, Qt::Key_Home);
    QTest::keyClick(window, Qt::Key_Delete);
    if (numeric->property("text").toString() != "0" || revision() != draftRevision || project()["clipList"].toArray().size() != 2
        || !text("automationPointValue_0", "0,25") || !text("automationPointPosition_1", "2")) { fail("numeric Delete protection and comma decimal"); return; }
    // Use the same public addPoint handler as +Point, with real ListModel drafts.
    // No project/command/model injection: only Apply may create durable points.
    if (!click("automationAddPoint")) { fail("native add-point control"); return; }
    for (int i = 3; i < 96; ++i) {
        if (!QMetaObject::invokeMethod(automation, "addPoint")) { fail("bounded add-point UI handler"); return; }
        QCoreApplication::processEvents();
    }
    auto* list = item(window->contentItem(), "automationPointList");
    if (!list || list->property("count").toInt() != 96 || !list->property("reuseItems").toBool()
        || pointDelegates(window->contentItem()) >= 48 || revision() != draftRevision) { fail("virtualized drafts must not mutate canonical project"); return; }
    if (!click("automationNavigate")) { fail("explicit list keyboard navigation control"); return; }
    QTest::keyClick(window, Qt::Key_Home);
    if (!until([&] { return list->property("contentY").toDouble() < 1; })) { fail("list keyboard Home"); return; }
    wheel(list, -80);
    if (list->property("contentY").toDouble() <= 1 || revision() != draftRevision) { fail("real wheel scroll in automation list"); return; }
    if (!click("automationNavigate")) { fail("return to list navigation"); return; }
    QTest::keyClick(window, Qt::Key_End);
    QTest::keyClick(window, Qt::Key_Return);
    if (!until([&] { return window->activeFocusItem() && window->activeFocusItem()->objectName() == "automationPointPosition_95"; })) { fail("End Enter reaches virtualized last point"); return; }
    QTest::keyClick(window, Qt::Key_Up, Qt::ControlModifier);
    if (!until([&] { return window->activeFocusItem() && window->activeFocusItem()->objectName() == "automationPointPosition_94"; })) { fail("Ctrl Up navigates while editing"); return; }
    if (!window->grabWindow().save(shot + ".automation.png")
        || !choose("automationParameter", 1) || !text("automationPointValue_0", "-0,2")
        || !choose("automationParameter", 0) || !edited("automationApply")
        || automation->property("stale").toBool() || !automation->property("dirty").toBool()
        || !choose("automationParameter", 1)) { fail("Apply acknowledges only the current curve and preserves the other draft"); return; }
    if (!until([&] {
            auto* retainedPan = item(window->contentItem(), "automationPointValue_0");
            return retainedPan && retainedPan->property("text").toString() == "-0,2";
        }, 1000)
        || !choose("automationParameter", 0)) { fail("unapplied Pan draft survives Gain acknowledgement"); return; }
    const auto curves = track(target)["automation"].toArray();
    if (curves.size() != 1 || curves.first().toObject()["points"].toArray().size() != 96
        || curves.first().toObject()["points"].toArray().first().toObject()["value"].toDouble() != .25
        || !click("automationClose")) { fail("canonical curve and close"); return; }
    auto* arrangement = item(window->contentItem(), "arrangementView");
    if (!arrangement) { fail("arrangement focus"); return; }
    arrangement->forceActiveFocus();
    const auto beforeUndo = revision();
    QTest::keyClick(window, Qt::Key_Z, Qt::ControlModifier);
    if (!until([&] { return revision() == beforeUndo + 1 && !session->property("busy").toBool(); })
        || !track(target)["automation"].toArray().isEmpty()) { fail("one keyboard undo removes whole curve"); return; }
    QTest::keyClick(window, Qt::Key_Z, Qt::ControlModifier | Qt::ShiftModifier);
    if (!until([&] { return revision() == beforeUndo + 2 && !session->property("busy").toBool(); })
        || track(target)["automation"].toArray() != curves || !click("automationEditorButton")) { fail("redo preserves lane and point identities"); return; }
    if (!until([&] { return automation->property("opened").toBool(); }) || !text("automationPointValue_0", "0,35")
        || !command("clip.move", copy, 4.5) || !settled()) { fail("concurrent edit during automation draft"); return; }
    const auto staleRevision = revision();
    auto* apply = item(window->contentItem(), "automationApply");
    auto* remove = item(window->contentItem(), "automationRemoveCurve");
    if (!automation->property("stale").toBool() || !apply || apply->isEnabled() || !remove || remove->isEnabled()
        || !QMetaObject::invokeMethod(automation, "applyDraft") || revision() != staleRevision
        || track(target)["automation"].toArray() != curves || !window->grabWindow().save(shot + ".stale.png")) { fail("stale draft cannot apply or remove"); return; }
    QTest::keyClick(window, Qt::Key_Return, Qt::ControlModifier);
    if (revision() != staleRevision || !click("automationReload") || automation->property("stale").toBool()
        || !closeDialog(automation) || !command("edit.undo") || !settled() || clip(copy)["start"].toDouble() != 4.
        || track(target)["automation"].toArray() != curves) { fail("reload stale draft and undo concurrent move"); return; }
    // Inject only transport observations in this no-device scenario. The
    // slider, draft, Apply, controller, audio job and Undo are production paths.
    for (int mode : {1, 2, 3}) {
        const auto initial = revision();
        if (!click("automationEditorButton") || !until([&] { return automation->property("opened").toBool(); })
            || !automation->setProperty("playhead", .25) || !choose("automationMode", mode)
            || !automation->property("armed").toBool() || !automation->setProperty("playing", true)) {
            fail("arm automation writing pass"); return;
        }
        auto* writer = item(window->contentItem(), "automationWriter");
        if (!writer || !writer->isEnabled() || !reveal(writer)) { fail("automation slider"); return; }
        const auto gesture = writer->mapToScene(QPointF(writer->width() * .42, writer->height() * .5)).toPoint();
        QTest::mousePress(window, Qt::LeftButton, Qt::NoModifier, gesture);
        automation->setProperty("playhead", .5);
        QTest::mouseRelease(window, Qt::LeftButton, Qt::NoModifier, gesture);
        automation->setProperty("playhead", .75);
        automation->setProperty("playing", false);
        if (automation->property("armed").toBool() || !automation->property("dirty").toBool()
            || revision()!=initial || !edited("automationApply") || track(target)["automation"].toArray()==curves) {
            fail("one automation pass commits once on Apply"); return;
        }
        const auto points=track(target)["automation"].toArray().first().toObject()["points"].toArray();
        bool reachedEnd=false;
        for (const auto& point: points)
            if (point.toObject()["position"].toDouble()==.75) reachedEnd=true;
        if (reachedEnd!=(mode!=1) || !click("automationClose") || !command("edit.undo") || !settled()
            || track(target)["automation"].toArray()!=curves) {
            fail("Touch releases, Latch and Write hold until stop, undo restores curve"); return;
        }
    }
    qInfo() << "AUTOMATION_PASSES_PASS simulated transport";
    if (!click("saveButton") || !until([&] { return !session->property("busy").toBool() && !session->property("dirty").toBool(); })) { fail("durable save receipt"); return; }
    const auto savedTracks = project()["tracks"].toArray();
    auto manifestBytes = bytes(directory + "/project.json");
    const auto document = QJsonDocument::fromJson(manifestBytes).object()["document"].toObject();
    if (document["version"].toInt() != 14 || document["automation"].toArray().size() != 1
        || document["automation"].toArray().first().toObject()["points"].toArray().size() != 96
        || !command("project.open", directory) || !settled() || project()["tracks"].toArray() != savedTracks
        || bytes(directory + "/project.json") != manifestBytes) { fail("schema14 save/reopen retains exact project and automation"); return; }

    QObject* production = window->findChild<QObject*>("productionDialog");
    auto openOutput = [&](bool portable) {
        return (portable ? click("exportMenuButton") && click("portableCopyCommand") : click("exportButton"))
            && production && until([&] { return production->property("opened").toBool(); })
            && production->property("portable").toBool() == portable;
    };
    auto exportReady = [&](const QString& path) {
        return click("productionApply") && until([&] {
            return !session->property("busy").toBool() && !session->property("export_active").toBool() && QFileInfo(path).size() > 44;
        }) && closeDialog(production);
    };
    QTest::keyClick(window, Qt::Key_E, Qt::ControlModifier);
    if (!production || !until([&] { return production->property("opened").toBool(); })
        || production->property("portable").toBool() || !item(window->contentItem(), "productionRate")
        || !item(window->contentItem(), "productionEncoding") || !item(window->contentItem(), "productionDither")) {
        fail("Ctrl+E must expose real WAV quality controls"); return;
    }
    const auto cdPath = shot + ".cd.wav";
    const auto hdPath = shot + ".hd.wav";
    Wave cd, hd;
    if (!text("productionPath", "Mon mix.mp3") || production->property("valid").toBool()
        || !click("productionPeakCeiling") || !click("wavPresetFloat")
        || production->property("peakCeiling").toBool()
        || production->property("mixRate") != production->property("outputRate")
        || !choose("productionRate", 5) || !click("productionWindow")
        || !text("productionEnd", "7000") || !text("productionPath", "Mon mix")
        || !production->property("appendSuffix").toBool() || production->property("valid").toBool()
        || !production->property("validationMessage").toString().contains("RIFF")
        || !click("productionWindow") || !production->property("valid").toBool()) {
        fail("WAV suffix handling and RIFF overflow before rendering"); return;
    }
    auto* mixClock = item(window->contentItem(), "productionMixClock");
    auto* previewMix = item(window->contentItem(), "productionPreview");
    if (!mixClock || !previewMix || !previewMix->isEnabled()
        || !click("wavPresetCD") || !production->property("outputDither").toBool()
        || production->property("mixRate").toInt() != 48000
        || !mixClock->property("text").toString().contains("44,1 kHz")
        || !emptyWorkspace.save(shot + ".empty.png") || !window->grabWindow().save(shot + ".wav-options.png") || !text("productionPath", cdPath)
        || !exportReady(cdPath) || !readWave(cdPath, cd)
        || cd.format != 1 || cd.bits != 16 || cd.rate != 44100 || cd.peak() <= .01) {
        fail("CD preset WAV 44.1 kHz PCM16 TPDF"); return;
    }
    if (!openOutput(false)) { fail("reopen output for preview"); return; }
    if (qEnvironmentVariableIsSet("STUDIO_NO_AUDIO")) {
        previewMix->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(window, Qt::Key_Space);
    }
    if (qEnvironmentVariableIsSet("STUDIO_NO_AUDIO")
        && (!until([&] {
            return session->property("status").toString().contains("mode sans audio");
        }) || session->property("export_active").toBool())) {
        fail("silent mode must not open preview audio or require an output path"); return;
    }
    if (!click("wavPresetHD") || production->property("outputDither").toBool()
        || !text("productionPath", hdPath) || !exportReady(hdPath) || !readWave(hdPath, hd)
        || hd.format != 1 || hd.bits != 24 || hd.rate != 96000 || hd.peak() <= .01) {
        fail("high definition preset WAV 96 kHz PCM24"); return;
    }
    if (!openOutput(false) || !click("wavPresetStudio") || !click("productionStems")
        || !production->property("stems").toBool() || !click("productionStems")
        || production->property("outputBits").toInt() != 24 || !closeDialog(production)) {
        fail("stems must not overwrite the mix format"); return;
    }
    qInfo() << "WAV_QUALITY_PASS Ctrl+E CD PCM16 44100 TPDF, HD PCM24 96000, stems isolation";
    const auto staleOutput = shot + ".stale-must-not-exist.wav";
    if (!openOutput(false) || !text("productionPath", staleOutput) || !command("clip.move", copy, 4.5) || !settled()) { fail("concurrent edit during output options"); return; }
    auto* outputApply = item(window->contentItem(), "productionApply");
    const auto outputStaleRevision = revision();
    if (!production->property("stale").toBool() || !outputApply || outputApply->isEnabled()
        || !QMetaObject::invokeMethod(production, "submit") || session->property("export_active").toBool()
        || revision() != outputStaleRevision || QFileInfo::exists(staleOutput)
        || !click("productionReload") || production->property("stale").toBool() || !closeDialog(production)
        || !command("edit.undo") || !settled() || clip(copy)["start"].toDouble() != 4.
        || !click("saveButton") || !until([&] { return !session->property("busy").toBool() && !session->property("dirty").toBool(); })) { fail("stale output cannot run; reload and undo preserve source"); return; }
    manifestBytes = bytes(directory + "/project.json");
    const double framesPerBeat = 48000. * 60. / project()["tempo"].toDouble();
    const auto musicalEnd = std::max<quint64>(quint64(std::llround(project()["end"].toDouble() * framesPerBeat)),
        quint64(std::llround(4. * framesPerBeat)) + imported.frames());
    const auto expectedFrames = musicalEnd + 6000; // Explicit125ms release at48kHz.
    Wave mix24;
    const auto mix24Path = shot + ".mix24.wav";
    if (!openOutput(false) || !text("productionPath", mix24Path) || !choose("productionRate", 1)
        || !choose("productionEncoding", 1) || !click("productionDither") || !choose("productionTailMode", 1)
        || !item(window->contentItem(), "productionDither") || !item(window->contentItem(), "productionDither")->property("checked").toBool()
        || !text("productionTail", "0.125") || !exportReady(mix24Path) || !readWave(mix24Path, mix24)
        || mix24.format != 1 || mix24.bits != 24 || mix24.rate != 48000 || mix24.frames() != expectedFrames
        || mix24.peak() <= .01 || mix24.peak() >= 1.) { fail("dialog PCM24 TPDF export: format duration finite audible signal"); return; }
    Wave full;
    const auto fullPath = shot + ".mix-float.wav";
    if (!openOutput(false) || !text("productionPath", fullPath) || !choose("productionEncoding", 2)) { fail("float32 export controls"); return; }
    auto* dither = item(window->contentItem(), "productionDither");
    if (!dither || dither->isEnabled() || dither->property("checked").toBool() || !exportReady(fullPath)
        || !readWave(fullPath, full) || full.format != 3 || full.bits != 32 || full.rate != 48000
        || full.frames() != expectedFrames || full.peak() <= .01) { fail("float32 preserves finite audible output and refuses implicit dither"); return; }
    const auto ceilingPath = shot + ".ceiling.wav";
    Wave protectedMix;
    if (!openOutput(false) || production->property("peakCeiling").toBool()
        || !click("productionPeakCeiling") || !production->property("peakCeiling").toBool()
        || !text("productionPath", ceilingPath) || !exportReady(ceilingPath)
        || !readWave(ceilingPath, protectedMix) || protectedMix.peak() > .891251
        || protectedMix.frames() != full.frames()
        || (full.peak() <= .8912509 && bytes(ceilingPath) != bytes(fullPath))) {
        fail("optional two-pass mix protects peaks without boosting quiet audio"); return;
    }
    qInfo()<<"PEAK_CEILING_PASS";
    bool processed = false;
    for (qsizetype i = 0; i < std::min(imported.samples.size(), full.samples.size()); ++i)
        if (std::abs(imported.samples[i] - full.samples[i]) > 4. / 32768.) { processed = true; break; }
    if (!processed) { fail("Delay Reverb and curve must change real imported audio"); return; }
    Wave selected;
    const auto windowPath = shot + ".window-float.wav";
    double estimatedBytes = 0.;
    if (!openOutput(false) || !text("productionPath", windowPath) || !click("productionWindow")
        || !text("productionStart", "0.25") || !text("productionEnd", "1.25")
        || (estimatedBytes = production->property("estimatedBytes").toDouble()) <= 0.
        || !exportReady(windowPath) || estimatedBytes != double(QFileInfo(windowPath).size())
        || !readWave(windowPath, selected)) { fail("window export through real dialog"); return; }
    const auto firstFrame = quint64(std::llround(.25 * framesPerBeat));
    const auto endFrame = quint64(std::llround(1.25 * framesPerBeat));
    if (selected.bits != 32 || selected.format != 3 || selected.frames() != endFrame - firstFrame
        || selected.samples != full.samples.mid(qsizetype(firstFrame * 2), qsizetype((endFrame - firstFrame) * 2))) { fail("window equals exact complete-mix sample slice"); return; }

    const auto stemPath = shot + ".stems";
    if (!openOutput(false) || !click("productionStems") || !production->property("stems").toBool()
        || !text("productionPath", stemPath) || !text("productionStart", "0.25")
        || !text("productionEnd", "1.25") || !exportReady(stemPath + "/stems.json")) {
        fail("export separate outputs into a new directory"); return;
    }
    const QDir stems(stemPath);
    const auto stemFiles = stems.entryList({"*.wav"}, QDir::Files);
    if (stemFiles.isEmpty() || stemFiles.size() != production->property("stemCount").toInt()) {
        fail("stem count matches mixer gates"); return;
    }
    QVector<float> sum(selected.samples.size(), 0.f);
    for (const auto& name : stemFiles) {
        Wave stem;
        if (!readWave(stems.filePath(name), stem) || stem.format != 3 || stem.bits != 32
            || stem.samples.size() != sum.size()) { fail("missing or malformed stem"); return; }
        for (qsizetype i = 0; i < sum.size(); ++i) sum[i] += stem.samples[i];
    }
    for (qsizetype i = 0; i < sum.size(); ++i) {
        if (std::abs(sum[i] - selected.samples[i]) > 1e-5f) { fail("sum of stems differs from mix"); return; }
    }
    qInfo() << "STEMS_PASS" << stemFiles.size() << "outputs match the mixed window";

    const auto portablePath = directory + "-portable26";
    // QJsonObject::operator[] on this temporary returns a borrowed ValueRef.
    // Copy the value before its owning object expires.
    const QJsonValue originalRevision = project()["revision"];
    if (QFileInfo::exists(portablePath) || !openOutput(true) || !text("productionPath", portablePath)
        || !click("productionApply") || !until([&] {
            return !session->property("export_active").toBool() && !session->property("busy").toBool() && QFileInfo::exists(portablePath + "/project.json");
        }) || project()["dir"].toString() != directory || project()["revision"] != originalRevision
        || !closeDialog(production)) { fail("portable copy dialog creates new destination without switching current project"); return; }
    const auto portableDocument = QJsonDocument::fromJson(bytes(portablePath + "/project.json")).object()["document"].toObject();
    if (portableDocument != document || QFileInfo::exists(portablePath + "/journal.bin")) { fail("portable manifest retains canonical data without historical journal"); return; }
    for (const auto& value : document["assets"].toArray()) {
        const auto asset = value.toObject();
        if (hash(bytes(portablePath + "/" + asset["relative_path"].toString())) != asset["hash"].toString()) { fail("every portable asset verified against canonical hash"); return; }
    }
    if (!command("project.open", portablePath) || !settled() || project()["tracks"].toArray() != savedTracks
        || !openOutput(false) || production->property("explicitRange").toBool() || !text("productionPath", shot + ".portable.wav")
        || !exportReady(shot + ".portable.wav") || bytes(shot + ".portable.wav") != bytes(fullPath)
        || !command("project.open", directory) || !settled() || project()["tracks"].toArray() != savedTracks
        || bytes(source) != original || bytes(mediaPath) != mediaBefore || bytes(directory + "/project.json") != manifestBytes
        || !window->grabWindow().save(shot)) { fail("portable reopen same-engine audio equality and all original bytes preserved"); return; }
    const QJsonObject report{
        {"schema", 14}, {"source_sha256", hash(original)}, {"media_sha256", hash(mediaBefore)},
        {"mix24_sha256", hash(bytes(mix24Path))}, {"float32_sha256", hash(bytes(fullPath))},
        {"frames", QString::number(expectedFrames)}, {"sample_rate", 48000}, {"peak", full.peak()},
        {"automation_points", 96}, {"automation_track", target}, {"original_clip", first}, {"copy_clip", copy},
        {"window_start_frame", QString::number(firstFrame)}, {"window_end_frame", QString::number(endFrame)},
        {"portable_destination", portablePath}, {"portable_audio_identical", true}, {"originals_preserved", true},
        {"automation_and_output_scope_protection", true}, {"clip_fx_freeze_and_undo", true},
        {"excluded", "Wayland/X11 system integration, physical listening/latency, Orca and hardware performance"}
    };
    QFile evidence(shot + ".production.json");
    if (!evidence.open(QIODevice::WriteOnly | QIODevice::NewOnly) || evidence.write(QJsonDocument(report).toJson()) <= 0 || !evidence.flush()) { fail("production evidence receipt"); return; }
    qInfo() << "PRODUCTION_SMOKE_PASS: native MP3 picker, Delay/Reverb, duplicate/move, numeric focus, virtualized96-point curve, scoped Apply/undo/redo, stale protection, schema14 durable reopen, PCM24/TPDF and float32 exports, exact mix window, portable copy/reopen and identical audio; sources unchanged" << report;
    QCoreApplication::exit(0);
}
