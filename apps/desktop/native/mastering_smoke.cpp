#define QT_GUI_LIB
#include "mastering_smoke.h"
#include <QAccessible>
#include <QCoreApplication>
#include <QElapsedTimer>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QQuickItem>
#include <QQuickWindow>
#include <QTest>
#include <algorithm>
#include <cmath>
#include <functional>

static QQuickItem* control(QQuickItem* root, const QString& name) {
    if(root->objectName()==name)return root;
    for(auto* child:root->childItems())if(auto* match=control(child,name))return match;
    return nullptr;
}

namespace {
// Exercise real pointer and keyboard events. All frame values are in the WAV
// clock, independent of the arrangement position (beats) and device clock.
struct Timeline {
    QQuickWindow* window;
    QObject* dialog;
    QQuickItem* view;
    double frames, rate;

    double frame(const char* key) const { return dialog->property(key).toDouble(); }
    bool looping() const { return dialog->property("looping").toBool(); }
    bool available() const {
        if (!dialog || !view || !view->isVisible() || !view->isEnabled()
            || view->width() < 200 || view->height() < 40) return false;
        const auto bounds = view->mapRectToScene(view->boundingRect());
        const auto* accessible = QAccessible::queryAccessibleInterface(view);
        return QRectF(0, 0, window->width(), window->height()).contains(bounds)
            && accessible && !accessible->text(QAccessible::Name).isEmpty();
    }
    QPoint point(double fraction) const {
        return view->mapToScene({view->width() * fraction, view->height() * .6}).toPoint();
    }
    bool at(const char* key, double fraction) const {
        // Allow two device-independent pixels for event coordinate rounding.
        return std::abs(frame(key) - frames * fraction) <= 2 * frames / view->width() + 1;
    }
    bool seek(double fraction) const {
        QTest::mouseClick(window, Qt::LeftButton, Qt::NoModifier, point(fraction));
        return at("anchor", fraction) && !looping();
    }
    bool select(double first, double end) const {
        QTest::mousePress(window, Qt::LeftButton, Qt::NoModifier, point(first));
        QTest::mouseMove(window, point((first + end) / 2), 25);
        QTest::mouseMove(window, point(end), 25);
        QTest::mouseRelease(window, Qt::LeftButton, Qt::NoModifier, point(end), 20);
        return looping() && at("loopStart", first) && at("loopEnd", end)
            && frame("anchor") == frame("loopStart");
    }
    bool navigate() const {
        if (!seek(.82) || frame("position") != frame("anchor")) return false;
        auto keyAt = [&](Qt::Key key, double expected, Qt::KeyboardModifiers mods = Qt::NoModifier) {
            QTest::keyClick(window, key, mods);
            if (frame("anchor") == expected && frame("position") == expected) return true;
            qCritical() << "Seek key" << key << mods << "expected" << expected
                        << "anchor" << frame("anchor") << "position" << frame("position");
            return false;
        };
        return keyAt(Qt::Key_End, std::max(0., frames - rate))
            && keyAt(Qt::Key_Home, 0.)
            && keyAt(Qt::Key_Right, frames <= rate ? 0. : rate, Qt::ShiftModifier)
            && keyAt(Qt::Key_Left, 0., Qt::ShiftModifier)
            && keyAt(Qt::Key_Right, frames <= 5 * rate ? std::max(0., frames - rate) : 5 * rate)
            && keyAt(Qt::Key_Left, 0.);
    }
};
}

void runStudioMasteringSmoke(QQuickWindow* w,QObject* session,const QString& path) {
    auto wait=[](const std::function<bool()>& condition) {
        QElapsedTimer clock;
        clock.start();
        while(clock.elapsed()<35000) {
            if(condition())return true;
            QTest::qWait(15);
        }
        return condition();
    };
    auto fail=[&](const char* reason) {
        w->grabWindow().save(path+".failure.png");
        qCritical()<<"MASTERING_FAIL"<<reason<<session->property("status");
        QCoreApplication::exit(3);
    };
    auto get=[&](const QString& name){return control(w->contentItem(),name);};
    auto click=[&](const QString& name) {
        QTest::qWait(60);
        auto* button=get(name);
        if(!button||!button->isVisible()||!button->isEnabled()){
            qCritical()<<"UNAVAILABLE"<<name;return false;
        }
        const auto bounds=button->mapRectToScene(button->boundingRect());
        const auto accessible=QAccessible::queryAccessibleInterface(button);
        if(!QRectF(0,0,w->width(),w->height()).contains(bounds)
           ||!accessible||accessible->text(QAccessible::Name).isEmpty())return false;
        QTest::mouseClick(w,Qt::LeftButton,Qt::NoModifier,bounds.center().toPoint());
        return true;
    };
    auto read=[&](const char* property){return QJsonDocument::fromJson(session->property(property).toString().toUtf8()).object();};
    auto idle=[&]{return !session->property("export_active").toBool();};
    const auto project=read("projection");
    const auto transport=session->property("position");
    w->requestActivate();
    w->resize(1440,900);
    if(!click("masteringButton")||!wait([&]{return !idle();})){fail("launch analysis");return;}
    QTest::qWait(90);
    w->grabWindow().save(path+".progress.png");
    if(!wait(idle)){fail("analysis timeout");return;}
    const auto report=read("master_state");
    if(report["tracks"].toArray().size()!=project["tracks"].toArray().size()
       ||report["sources"].toArray().isEmpty()||!report["after"].toObject()["lufs"].isDouble()
       ||report["after"].toObject()["tp"].toDouble()>-1.0||read("projection")!=project){
        fail("measurements or edit");return;
    }
    QTest::qWait(120);
    auto* dialog = w->findChild<QObject*>("masteringDialog");
    const auto frames = report["frames"].toDouble();
    const auto rate = report["rate"].toDouble();
    const Timeline timeline{w, dialog, get("masterTimeline"), frames, rate};
    if (rate <= 0 || frames <= 0 || report["previewFrames"].toDouble() != frames
        || report["waveform"].toArray().size() != 2048 || !timeline.available()
        || timeline.frame("anchor") != report["start"].toDouble()) {
        fail("full-length accessible waveform"); return;
    }
    auto original = [&] { return dialog->property("original").toBool(); };
    if (!w->grabWindow().save(path) || !click("masterOriginal") || !original()
        || !click("masterProcessed") || original()) { fail("A/B"); return; }
    if (!timeline.navigate()) { fail("waveform seek, Home/End, arrows and Shift"); return; }
    QTest::keyClick(w, Qt::Key_A);
    if (!original()) { fail("A shortcut"); return; }
    QTest::keyClick(w, Qt::Key_B);
    if (original() || !click("masterTime")) { fail("B shortcut or editable time"); return; }
    auto* entry = get("masterTime");
    const auto typed = frames > 9.25 * rate ? 9.25 : .25;
    entry->setProperty("text", typed > 1 ? "0:09,250" : "0,25");
    QTest::keyClick(w, Qt::Key_Return);
    if (timeline.frame("anchor") != std::round(typed * rate)) {
        fail("seek to exact entered time"); return;
    }
    QTest::keyClick(w, Qt::Key_L);
    if (!timeline.looping()) { fail("L shortcut starts loop"); return; }
    QTest::keyClick(w, Qt::Key_L);
    if (timeline.looping()) { fail("L shortcut releases loop"); return; }
    if (!timeline.select(.18, .68)) { fail("waveform drag selection"); return; }
    QTest::qWait(70);
    if (!w->grabWindow().save(path + ".loop.png") || !click("masterLoop") || timeline.looping()) {
        fail("loop capture or disable loop"); return;
    }
    if (qEnvironmentVariableIsSet("STUDIO_MASTERING_END")
        && qEnvironmentVariableIsSet("STUDIO_TEST_PRIVATE_PREVIEW")) {
        if (!timeline.seek(.70)) { fail("place end-of-playback cue"); return; }
        const auto cue = timeline.frame("anchor");
        QTest::keyClick(w, Qt::Key_Space);
        if (!QTest::qWaitFor([&] { return timeline.frame("position") >= frames - rate / 4
                && dialog->property("previewing").toBool(); }, 15000)
            || !QTest::qWaitFor([&] { return read("transition_state").isEmpty()
                && timeline.frame("position") == cue; }, 2500)) {
            fail("drain through the natural tail and return to the cue"); return;
        }
        qInfo() << "MASTER_END_PASS natural EOF and return to cue";
    } else if (qEnvironmentVariableIsSet("STUDIO_TEST_PRIVATE_PREVIEW")) {
        // One PipeWire connection. Observe an actual wrap before leaving the
        // loop with a live seek well beyond the old eight-second preview.
        const auto span = std::clamp(.65 * rate / frames, .012, .4);
        if (!timeline.select(.08, .08 + span)) { fail("private loop selection"); return; }
        auto cursor = [&] {
            const auto state = read("transition_state");
            if (state["stage"] != "masterPreview" || !dialog->property("previewing").toBool())
                return -1.;
            return state["frame"].toDouble(-1.);
        };
        QTest::keyClick(w, Qt::Key_Space);
        const auto first = timeline.frame("loopStart");
        const auto end = timeline.frame("loopEnd");
        double previous = first;
        if (!QTest::qWaitFor([&] {
            const double now = cursor();
            if (now < first || now >= end) return false;
            const bool wrapped = now < previous && timeline.frame("position") >= first
                && timeline.frame("position") < end;
            previous = now;
            return wrapped;
        }, 5000)) {
            qCritical() << "Expected loop" << first << end << read("transition_state");
            fail("Space play and loop wrap"); return;
        }
        QTest::qWait(1700);
        if (!timeline.seek(.55)) { fail("seek outside the active loop"); return; }
        const auto anchor = timeline.frame("anchor");
        if (!QTest::qWaitFor([&] {
            return cursor() > anchor + rate / 10 && timeline.frame("position") > anchor;
        }, 2500)) {
            qCritical() << "Expected live seek" << anchor << read("transition_state");
            fail("live waveform seek"); return;
        }
        const auto beforeSwitch = cursor();
        if (!click("masterOriginal") || !original() || cursor() < beforeSwitch) {
            fail("live A/B interrupted the stream"); return;
        }
        if (frames - anchor > rate * 9) {
            if (!QTest::qWaitFor([&] { return cursor() >= anchor + 8.25 * rate; }, 11000)) {
                fail("uninterrupted playback beyond eight seconds"); return;
            }
        } else {
            QTest::qWait(1000);
        }
        if (cursor() <= beforeSwitch || timeline.frame("position") <= beforeSwitch
            || timeline.frame("anchor") != anchor || session->property("playing").toBool()) {
            fail("A/B position continuity"); return;
        }
        QTest::keyClick(w, Qt::Key_Space);
        if (!QTest::qWaitFor([&] {
            return read("transition_state").isEmpty() && timeline.frame("position") == anchor;
        }, 3000)) { fail("Space stop and return to seek point"); return; }
        qInfo() << "MASTER_PLAYBACK_PASS loop wrap, live seek, A/B progress, Space return";
    }
    w->resize(1100,700);
    QTest::qWait(130);
    if (!timeline.available() || !timeline.seek(.64) || timeline.frame("position") != timeline.frame("anchor")
        || !idle() || read("master_state") != report || read("projection") != project
        || session->property("position") != transport || session->property("playing").toBool()) {
        fail("compact seek changed the analysis, transport or project"); return;
    }
    qInfo() << "MASTER_TIMELINE_PASS" << frames << "frames, keyboard, loop, compact seek";
    if(!w->grabWindow().save(path+".small.png")||!click("masterTracks")){fail("tracks tab");return;}
    QTest::qWait(90);
    if (!click("masterSearch")) { fail("track search"); return; }
    const auto wasOriginal = original();
    QTest::keyClick(w, wasOriginal ? Qt::Key_B : Qt::Key_A);
    QTest::keyClick(w, Qt::Key_L);
    if (original() != wasOriginal || timeline.looping() || get("masterSearch")->property("text").toString().size() != 2) {
        fail("typing in search must not switch A/B or loop"); return;
    }
    get("masterSearch")->setProperty("text", "");
    if(!w->grabWindow().save(path+".tracks.png")||!click("masterSources")){fail("source tab");return;}
    QTest::qWait(90);
    if(!w->grabWindow().save(path+".sources.png")||!click("masterSummary")){fail("summary tab");return;}
    auto* output=get("masterPath");
    const auto wav=path+".master.wav";
    if(!output||!output->setProperty("text",wav)||!click("masterExport")||idle()||!wait(idle)
        ||QFileInfo(wav).size()<=44||read("projection")!=project){fail("WAV publication");return;}
    QTest::qWait(100);
    if(!w->grabWindow().save(path+".output.png")||!click("masterClose")){fail("close");return;}
    QTest::qWait(100);
    QTest::keyClick(w,Qt::Key_F7);
    if(!wait([&]{return get("masterProfile")&&get("masterProfile")->isVisible();})){
        fail("F7 reopens the existing analysis");return;
    }
    // A frequency change invalidates the plan but keeps the selected time.
    if (frames < 30 * rate) {
        if (!timeline.select(.22, .71)) { fail("select before reanalysis"); return; }
        const auto first = timeline.frame("loopStart"), end = timeline.frame("loopEnd");
        auto* rateBox = get("masterRate");
        if (!rateBox || !rateBox->setProperty("currentIndex", 0) || !click("masterAnalyze")
            || idle() || !wait(idle) || read("master_state")["rate"].toInt() != 44100
            || !timeline.looping() || timeline.frame("anchor") != std::round(first * 44100 / rate)
            || timeline.frame("loopEnd") != std::round(end * 44100 / rate)) {
            fail("retain selected range in seconds after rate change"); return;
        }
        qInfo() << "MASTER_RATE_PASS preserves loop and cue at 44100 Hz";
    }
    get("masterProfile")->setProperty("currentIndex",0);
    QTest::qWait(50);
    if(get("masterExport")->isEnabled()||get("masterPlay")->isEnabled()){fail("stale settings");return;}
    if(!click("masterAnalyze")||idle()||!click("masterAnalyze")||!wait(idle)){fail("analysis cancellation");return;}
    if(read("master_state").contains("id")||read("projection")!=project){fail("cancelled result");return;}
    qInfo()<<"MASTERING_PASS analysis, tracks, media, A/B, compact, WAV; project unchanged";
    QCoreApplication::exit(0);
}
