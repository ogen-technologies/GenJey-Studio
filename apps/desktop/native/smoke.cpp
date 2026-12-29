#include "launcher_smoke.h"
#include "reference_smoke.h"
#include "navigation_smoke.h"
#include "scenes_smoke.h"
#define QT_GUI_LIB
#include "smoke.h"
#include "groups_smoke.h"
#include "midi_recording_smoke.h"
#include "ui_corpus_smoke.h"
#include "track_fx_smoke.h"
#include "sample_fx_smoke.h"
#include "audio_import_smoke.h"
#include "clip_editing_smoke.h"
#include "arrangement_smoke.h"
#include "production_smoke.h"
#include "mastering_smoke.h"
#include "note_links_smoke.h"
#include "routing_smoke.h"
#include "mix_fx_smoke.h"
#include "capture_smoke.h"
#include "loop_capture_smoke.h"
#include "takes_smoke.h"
#include <QCoreApplication>
#include <QGuiApplication>
#include <QQuickWindow>
#include <QQuickItem>
#include <QTimer>
#include <QTest>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QAccessible>
#include <QImage>
#include <QFileInfo>
#include <QFile>
#include <QDebug>
#include <QElapsedTimer>
#include <functional>
#include <cstdlib>
// GUI integration test only. No project or DSP implementation lives in C++.
[[noreturn]] static void smokeDeadlineExceeded() {
  qCritical()<<"UI_SMOKE_FAIL: timeout";
  // exit() only requests a Qt loop exit: a nested qWait can let a later success
  // overwrite that code before the outer callback returns. Fail this owned
  // test process immediately; the parent still enforces/reaps its deadline.
  std::_Exit(4);
}
static QQuickItem* findVisual(QQuickItem* parent,const QString& name) {
  if(parent->objectName()==name)return parent;
  for(auto* child:parent->childItems())if(auto* result=findVisual(child,name))return result;
  return nullptr;
}
static bool awaitGui(const std::function<bool()>& predicate, int timeout=5000) {
  QElapsedTimer timer;timer.start();
  while(timer.elapsed()<timeout) {
    if(predicate())return true;
    QTest::qWait(10); // Dispatch the real Qt loop while the Rust worker runs.
  }
  return predicate();
}
void startStudioSmoke(QQmlApplicationEngine& engine, const QString& screenshot) {
  QAccessible::setActive(true);
  if(qEnvironmentVariableIsSet("STUDIO_WATCHDOG_SELFTEST")) {
    QTimer::singleShot(0,&engine,[&engine](){
      QTimer::singleShot(10,&engine,smokeDeadlineExceeded);
      QTest::qWait(100); // Reproduce the nested callback which masked timeout.
      qCritical()<<"WATCHDOG_SELFTEST_FAIL: timeout was overwritten";
      QCoreApplication::exit(0);
    });
    return;
  }
  QTimer::singleShot(300, &engine, [&engine, screenshot]() {
    auto fail=[](const char* message){qCritical()<<"UI_SMOKE_FAIL:"<<message;QCoreApplication::exit(3);};
    const auto platform=QGuiApplication::platformName();
    qInfo()<<"UI_SMOKE_PLATFORM:"<<platform;
    if(qEnvironmentVariableIsSet("STUDIO_REQUIRE_NATIVE_DISPLAY") &&
       platform!="xcb" && !platform.startsWith("wayland")) {
      fail("native desktop profile requires actual Wayland or X11 platform");return;
    }
    if(engine.rootObjects().isEmpty()){fail("no root window");return;}
    auto* window=qobject_cast<QQuickWindow*>(engine.rootObjects().first());
    if(!window){fail("root is not QQuickWindow");return;}
    auto* session=window->findChild<QObject*>("studioSession");
    auto project=[session](){return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object();};
    if(!session) { fail("Rust session missing");return; }
    if(qEnvironmentVariableIsSet("STUDIO_ARRANGEMENT_UI")) {
      if(!awaitGui([&]{return project().contains("revision")&&!session->property("busy").toBool();})){fail("arrangement session not ready");return;}
      runStudioArrangementSmoke(window,session,screenshot);return;
    }
    if(qEnvironmentVariableIsSet("STUDIO_MASTERING_UI")) {
      if(!awaitGui([&]{return project().contains("revision")&&!session->property("busy").toBool();})){fail("mastering session not ready");return;}
      runStudioMasteringSmoke(window,session,screenshot);return;
    }
    if(qEnvironmentVariableIsSet("STUDIO_PRODUCTION_UI")) {
      if(!awaitGui([&]{return project().contains("revision")&&!session->property("busy").toBool();})){fail("production project not ready");return;}
      runStudioProductionSmoke(window,session,screenshot);return;
    }
    if(qEnvironmentVariableIsSet("STUDIO_CLIP_EDITING_UI")) {
      if(!awaitGui([&]{return project().contains("revision")&&!session->property("busy").toBool();})){fail("empty clip editing project not ready");return;}
      runStudioClipEditingSmoke(window,session,screenshot);return;
    }
    if(qEnvironmentVariableIsSet("STUDIO_AUDIO_IMPORT_UI")) {
      if(!awaitGui([&]{return project().contains("revision")&&!session->property("busy").toBool();})){fail("empty import project not ready");return;}
      runStudioAudioImportSmoke(window,session,screenshot);return;
    }
    if(qEnvironmentVariableIsSet("STUDIO_SAMPLE_FX_UI")) {
      if(!awaitGui([&](){return project().contains("revision") && !session->property("busy").toBool();})) {
        fail("initial empty project was not ready");return;
      }
      runStudioSampleFxSmoke(window,session,screenshot);return;
    }
    if(!awaitGui([&](){return !project()["tracks"].toArray().isEmpty();})) {
      fail("asynchronous project load did not produce canonical tracks");return;
    }
    if(qEnvironmentVariableIsSet("STUDIO_NOTE_LINKS_UI")) {runStudioNoteLinksSmoke(window,session,screenshot);return;}
    if(qEnvironmentVariableIsSet("STUDIO_NAVIGATION_UI")) {runStudioNavigationSmoke(window,session,screenshot);return;}
    if(qEnvironmentVariableIsSet("STUDIO_REFERENCE_UI")) {runStudioReferenceSmoke(window,session,screenshot);return;}
    if(qEnvironmentVariableIsSet("STUDIO_LAUNCHER_UI")) { runStudioLauncherSmoke(window,session,screenshot);return; }
    if(qEnvironmentVariableIsSet("STUDIO_SCENES_UI")) { runStudioScenesSmoke(window,session,screenshot);return; }
    if(qEnvironmentVariableIsSet("STUDIO_GROUPS_UI")) { runStudioGroupsSmoke(window,session,screenshot);return; }
    if(qEnvironmentVariableIsSet("STUDIO_MIDI_RECORDING_UI")) { runStudioMidiRecordingSmoke(window,session,screenshot);return; }
    if(qEnvironmentVariableIsSet("STUDIO_ROUTING_UI")) { runStudioRoutingSmoke(window,session,screenshot);return; }
    if(qEnvironmentVariableIsSet("STUDIO_TAKES_UI")) { runStudioTakesSmoke(window,session,screenshot);return; }
    if(qEnvironmentVariableIsSet("STUDIO_LOOP_CAPTURE_UI")) { runStudioLoopCaptureSmoke(window,session,screenshot);return; }
    if(qEnvironmentVariableIsSet("STUDIO_CAPTURE_UI")) { runStudioCaptureSmoke(window,session,screenshot);return; }
    if(qEnvironmentVariableIsSet("STUDIO_MIX_FX_UI")) { runStudioMixFxSmoke(window,session,screenshot);return; }
    if(qEnvironmentVariableIsSet("STUDIO_TRACK_FX_UI")) { runStudioTrackFxSmoke(window,session,screenshot);return; }
    if(qEnvironmentVariableIsSet("STUDIO_DENSE_UI")) {
      runStudioCorpusSmoke(window, session, screenshot);return;
    }
    auto* arrangement=findVisual(window->contentItem(),"arrangementView");
    if(!arrangement){fail("real arrangement viewport missing");return;}
    QString firstAudio;
    for(const auto& track:project()["tracks"].toArray()) {
      for(const auto& c:track.toObject()["clips"].toArray()) {
        if(c.toObject()["kind"].toString()=="Audio") { firstAudio=c.toObject()["id"].toString();break; }
      }
      if(!firstAudio.isEmpty())break;
    }
    auto clipRect=[arrangement](const QString& id){
      QVariant value;
      if(!QMetaObject::invokeMethod(arrangement,"clipViewportRect",Q_RETURN_ARG(QVariant,value),Q_ARG(QVariant,QVariant(id))))return QRectF();
      return value.toRectF();
    };
    if(firstAudio.isEmpty() || !awaitGui([&](){return !clipRect(firstAudio).isEmpty();})) {
      fail("first canonical audio clip has no visible intersection");return;
    }
    auto clipPoint=[&](){const auto rect=clipRect(firstAudio);return arrangement->mapToScene(QPointF(rect.left()+qMin(30.0,rect.width()/2),rect.center().y())).toPoint();};
    if(qEnvironmentVariableIsSet("STUDIO_EXPECT_BLOCKED_AUDIO")) {
      if(!awaitGui([session](){return session->property("engine_status").toString().contains("toujours en cours");},6500)) {
        fail("blocked native audio did not expose its pending deadline");return;
      }
      qInfo()<<"UI_SMOKE_BLOCKED_NATIVE: pending FFI deadline visible; executing native GUI gestures while owner stays blocked";
    }
    auto* save=findVisual(window->contentItem(),"saveButton");
    auto* zoom=findVisual(window->contentItem(),"zoomInButton");
    qInfo()<<"UI smoke items"<<session<<arrangement<<save<<zoom;
    if(!session||!arrangement||!save||!zoom){fail("required real items missing");return;}
    auto revision=[session](){return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object()["revision"].toString().toULongLong();};
    const auto base=revision();
    auto p=clipPoint();
    QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,p);
    QTest::mouseMove(window,p+QPoint(40,0),30);
    QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,p+QPoint(40,0),30);
    QCoreApplication::processEvents();
    if(revision()!=base+1){fail("drag must commit exactly one revision");return;}
    if(!awaitGui([&](){return !clipRect(firstAudio).isEmpty();})){fail("clip intersection disappeared after move");return;}
    p=clipPoint();
    QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,p);
    QTest::mouseMove(window,p+QPoint(40,0),30);
    QTest::keyClick(window,Qt::Key_Escape);
    QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,p+QPoint(40,0),30);
    QCoreApplication::processEvents();
    if(revision()!=base+1){fail("Escape must cancel drag without revision");return;}
    auto click=[window](QQuickItem* item){QTest::mouseClick(window,Qt::LeftButton,Qt::NoModifier,item->mapToScene(QPointF(item->width()/2,item->height()/2)).toPoint());};
    auto* liveButton=findVisual(window->contentItem(),"liveMidiButton");
    if(!liveButton){fail("live MIDI command missing");return;}
    const auto midiRuntimeBase=revision();
    click(liveButton);
    if(!awaitGui([&](){return findVisual(window->contentItem(),"liveMidiDiscover")!=nullptr;})) {
      fail("live MIDI native controls missing");return;
    }
    auto* liveActivate=findVisual(window->contentItem(),"liveMidiActivate");
    auto* livePanic=findVisual(window->contentItem(),"liveMidiPanic");
    auto* liveDiscover=findVisual(window->contentItem(),"liveMidiDiscover");
    auto liveState=[session](){return QJsonDocument::fromJson(session->property("live_midi_projection").toString().toUtf8()).object();};
    if(!liveActivate||!livePanic||!liveDiscover||liveActivate->isEnabled()) {
      fail("live MIDI must require explicit source and target before activation");return;
    }
    click(liveDiscover);
    if(!awaitGui([&](){const auto state=liveState();return state["discoveryComplete"].toBool() && !state["nativeCallPending"].toBool() && state["phase"].toString()!="Discovering" && !state["detail"].toString().isEmpty();})) {
      fail("MIDI discovery did not publish a diagnosis");return;
    }
    if(liveState()["phase"].toString()=="Active" || revision()!=midiRuntimeBase || liveActivate->isEnabled()) {
      fail("MIDI discovery implicitly activated input or edited project");return;
    }
    auto* midiDetails=findVisual(window->contentItem(),"liveMidiDetails");
    auto* midiDescription=findVisual(window->contentItem(),"liveMidiMonitoringDescription");
    if(!midiDetails||!midiDescription || midiDescription->width()>midiDetails->width()+1.0) {
      fail("MIDI monitoring explanation overflows the dialog");return;
    }
    qInfo()<<"UI_SMOKE_MIDI_DISCOVERY_COMPLETED:"<<liveState()["detail"].toString();
    if(!window->grabWindow().save(screenshot+".midi-discovery.png")) {fail("MIDI discovery capture missing");return;}
    click(livePanic);
    if(revision()!=midiRuntimeBase){fail("live panic edited the project");return;}
    window->grabWindow().save(screenshot+".midi.png");
    QTest::keyClick(window,Qt::Key_Escape);QTest::qWait(30);
    qInfo()<<"UI_SMOKE_MIDI_LIVE: explicit source/target, async discovery diagnosis, no implicit subscription and panic without document revision";
    auto* moveField=findVisual(window->contentItem(),"moveAt");
    auto* moveButton=findVisual(window->contentItem(),"moveButton");
    auto* trimButton=findVisual(window->contentItem(),"trimButton");
    if(!moveField||!moveButton||!trimButton){fail("clip numeric controls missing");return;}
    moveField->setProperty("text","invalide");
    click(moveButton);
    if(revision()!=base+1){fail("invalid numeric input must not change the clip");return;}
    click(trimButton);
    if(revision()!=base+2){fail("numeric trim must commit exactly one revision");return;}
    if(clipRect(firstAudio).isEmpty()){fail("trimmed clip missing from viewport");return;}
    arrangement->forceActiveFocus();
    // The registry shortcut exercises the same command as the duplicate button.
    QTest::keyClick(window,Qt::Key_D,Qt::ControlModifier);
    if(revision()!=base+3){fail("keyboard duplicate must commit exactly one revision");return;}
    QTest::keyClick(window,Qt::Key_Z,Qt::ControlModifier);
    if(revision()!=base+4){fail("keyboard undo of duplicate missing");return;}
    auto* ai=QAccessible::queryAccessibleInterface(save);
    if(!ai||ai->text(QAccessible::Name).isEmpty()){fail("save has no semantic accessible name");return;}
    const auto scale=window->property("pixelsPerBeat").toDouble();
    QTest::mouseClick(window,Qt::LeftButton,Qt::NoModifier,zoom->mapToScene(QPointF(zoom->width()/2,zoom->height()/2)).toPoint());
    if(window->property("pixelsPerBeat").toDouble()<=scale){fail("zoom command did not change view");return;}
    // Musical edit is connected to the same project, not a parallel QML MIDI model.
    if(!awaitGui([session](){return !session->property("busy").toBool();})) {fail("clip jobs did not drain");return;}
    auto* addSynth=findVisual(window->contentItem(),"addSynthButton");
    if(!addSynth){fail("instrument command missing");return;}
    const auto musicalBase=revision();click(addSynth);
    if(revision()!=musicalBase+1){fail("instrument creation missing");return;}
    auto notes=[session](){
      return QJsonDocument::fromJson(session->property("selected_clip_projection").toString().toUtf8()).object()["notes"].toArray();
    };
    auto* noteStart=findVisual(window->contentItem(),"noteStart");
    auto* noteLength=findVisual(window->contentItem(),"noteLength");
    auto* addNote=findVisual(window->contentItem(),"addNoteButton");
    auto* piano=findVisual(window->contentItem(),"pianoCanvas");
    auto* mode=findVisual(window->contentItem(),"noteViewMode");
    auto* resolution=findVisual(window->contentItem(),"noteResolution");
    if(!noteStart||!noteLength||!addNote||!piano||!mode||!resolution){fail("canonical note controls missing");return;}
    noteStart->setProperty("text","0.125");noteLength->setProperty("text","0.375");click(addNote);
    if(revision()!=musicalBase+2 || notes().size()!=1 || notes().first().toObject()["start"].toDouble()!=0.125){fail("off-grid numeric creation failed");return;}
    const auto originalNotes=notes();
    click(findVisual(window->contentItem(),"stepsTab"));
    if(mode->property("currentIndex").toInt()!=1) {fail("steps tab not reached by mouse");return;}
    resolution->setProperty("currentIndex",1);
    click(findVisual(window->contentItem(),"listTab"));
    QCoreApplication::processEvents();
    if(mode->property("currentIndex").toInt()!=2) {fail("list tab not reached by mouse");return;}
    if(!awaitGui([window](){return findVisual(window->contentItem(),"firstNoteRow")!=nullptr;})){fail("canonical note list did not instantiate its visible row");return;}
    auto* row=findVisual(window->contentItem(),"firstNoteRow");
    auto* noteAccessible=row ? QAccessible::queryAccessibleInterface(row) : nullptr;
    if(notes()!=originalNotes || revision()!=musicalBase+2 || !noteAccessible || noteAccessible->text(QAccessible::Name).isEmpty()) {fail("views changed music or lack semantic note list");return;}
    click(findVisual(window->contentItem(),"pianoTab"));QCoreApplication::processEvents();
    if(mode->property("currentIndex").toInt()!=0) {fail("piano tab not reached by mouse");return;}
    auto* pianoEditor=findVisual(window->contentItem(),"pianoEditor");
    const auto originalNote=originalNotes.first().toObject();
    const auto noteTime=originalNote["start"].toDouble()+originalNote["length"].toDouble()/2.;
    const auto localNote=QPointF(50+(noteTime-pianoEditor->property("viewStart").toDouble())/pianoEditor->property("viewLength").toDouble()*(piano->width()-50),piano->height()*(pianoEditor->property("firstKey").toInt()+12-originalNote["key"].toInt()+.5)/13.);
    if(!piano->boundingRect().contains(localNote)){fail("fixture note must be visible in the actual piano viewport");return;}
    const auto notePoint=piano->mapToScene(localNote).toPoint();
    QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,notePoint);
    QTest::mouseMove(window,notePoint+QPoint(40,0),30);
    QTest::keyClick(window,Qt::Key_Escape);
    QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,notePoint+QPoint(40,0),30);
    if(notes()!=originalNotes || revision()!=musicalBase+2){fail("piano Escape mutated a note");return;}
    QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,notePoint);
    QTest::mouseMove(window,notePoint+QPoint(40,0),30);
    QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,notePoint+QPoint(40,0),30);
    if(revision()!=musicalBase+3 || notes()==originalNotes || notes().size()!=1){fail("piano drag must commit one transaction");return;}
    if(!awaitGui([session](){return !session->property("busy").toBool();})) {fail("note jobs did not drain");return;}
    const auto beforeQuantize=notes();
    click(findVisual(window->contentItem(),"quantizeNotesButton"));
    if(revision()!=musicalBase+4 || notes()==beforeQuantize){fail("quantification not connected");return;}
    piano->forceActiveFocus();QTest::keyClick(window,Qt::Key_Z,Qt::ControlModifier);
    if(revision()!=musicalBase+5 || notes()!=beforeQuantize){fail("note undo did not restore exact content");return;}
    auto* key=findVisual(window->contentItem(),"noteKey");key->setProperty("text","60.5");click(addNote);
    if(revision()!=musicalBase+5 || notes()!=beforeQuantize){fail("fractional MIDI input altered project");return;}
    key->setProperty("text","60");
    if(!awaitGui([session](){return !session->property("busy").toBool();})) {fail("music edits did not drain");return;}
    auto musicalClip=[session](){return QJsonDocument::fromJson(session->property("selected_clip_projection").toString().toUtf8()).object();};
    auto palette=[&](const QString& search,const QString& rowName){
      piano->forceActiveFocus();QTest::keyClick(window,Qt::Key_P,Qt::ControlModifier);
      auto* field=findVisual(window->contentItem(),"commandSearch");
      if(!field)return false;
      field->setProperty("text",search);QTest::qWait(60);
      auto* row=findVisual(window->contentItem(),rowName);
      if(!row || !row->isVisible())return false;
      click(row);QTest::qWait(60);return true;
    };
    auto* musicGain=findVisual(window->contentItem(),"musicalClipGain");
    auto* applyGain=findVisual(window->contentItem(),"applyMusicalGainButton");
    if(!musicGain||!applyGain){fail("musical clip gain controls missing");return;}
    musicGain->setProperty("text","0.375");click(applyGain);
    if(musicalClip()["gain"].toDouble()!=0.375){fail("precise local gain lost");return;}
    musicGain->setProperty("text","0.625");
    if(!palette("Gain et sens", "clipPropertiesCommand") || musicalClip()["gain"].toDouble()!=0.625){fail("palette ignored visible musical gain");return;}
    auto* musicStart=findVisual(window->contentItem(),"musicalClipStart");
    musicStart->setProperty("text","2.125");
    if(!palette("Déplacer", "clipMoveCommand") || musicalClip()["start"].toDouble()!=2.125){fail("palette ignored visible musical position");return;}
    const auto beforeRemove=notes();const auto removeRevision=revision();
    noteLength->setProperty("text",QString());click(findVisual(window->contentItem(),"removeNoteButton"));
    if(revision()!=removeRevision+1 || !notes().isEmpty()){fail("invalid form must not block selected note deletion");return;}
    piano->forceActiveFocus();QTest::keyClick(window,Qt::Key_Z,Qt::ControlModifier);
    if(notes()!=beforeRemove){fail("undo deletion failed");return;}

    if(!awaitGui([session](){return !session->property("busy").toBool();})) {fail("music jobs did not drain before program edit");return;}
    const auto beforeProgram=musicalClip()["synth"].toObject();
    const auto programNotes=notes();const auto programRevision=revision();
    auto* synthTab=findVisual(window->contentItem(),"synthTab");
    if(!synthTab){fail("synth tab missing");return;}
    click(synthTab);
    auto* cutoff=findVisual(window->contentItem(),"synthCutoff");
    auto* applySynth=findVisual(window->contentItem(),"applySynthButton");
    if(!cutoff || !applySynth || !cutoff->isVisible() || !applySynth->isVisible()){fail("program controls missing or hidden");return;}
    auto* synthAccessible=QAccessible::queryAccessibleInterface(applySynth);
    if(!synthAccessible || synthAccessible->text(QAccessible::Name).isEmpty()){fail("program command has no semantic name");return;}
    cutoff->setProperty("text","1200,25");click(applySynth);
    if(revision()!=programRevision+1 || musicalClip()["synth"].toObject()["cutoff_hz"].toDouble()!=1200.25 || notes()!=programNotes){fail("program did not commit one exact transaction");return;}
    if(!window->grabWindow().save(screenshot+".synth.png")){fail("synth view capture failed");return;}
    cutoff->setProperty("text","-1");click(applySynth);
    if(revision()!=programRevision+1 || notes()!=programNotes){fail("invalid program changed the project");return;}
    cutoff->setProperty("text","NaN");click(applySynth);
    if(revision()!=programRevision+1){fail("nonfinite program changed the project");return;}
    synthTab->forceActiveFocus();QTest::keyClick(window,Qt::Key_Z,Qt::ControlModifier);
    if(revision()!=programRevision+2 || musicalClip()["synth"].toObject()!=beforeProgram || notes()!=programNotes){fail("program undo did not restore exact device and notes");return;}
    click(findVisual(window->contentItem(),"pianoTab"));

    if(!awaitGui([session](){return !session->property("busy").toBool();})) {fail("program jobs did not drain");return;}
    const auto projectDir=QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object()["dir"].toString();
    auto importSamples=[&](bool rack,const QJsonArray& paths){
      const auto payload=QString::fromUtf8(QJsonDocument(paths).toJson(QJsonDocument::Compact));
      return QMetaObject::invokeMethod(session,"import_samples",Qt::DirectConnection,Q_ARG(bool,rack),Q_ARG(QString,payload)) &&
        awaitGui([session](){return !session->property("busy").toBool();});
    };
    const auto samplerBase=revision();
    auto* velocity=findVisual(window->contentItem(),"noteVelocity");
    if(!velocity){fail("velocity form missing for samples");return;}
    if(!importSamples(false,QJsonArray{projectDir+"/sources/0.wav"}) || revision()!=samplerBase+1 || musicalClip()["deviceKind"].toString()!="Sampler"){fail("sampler import did not create one canonical instrument");return;}
    key->setProperty("text","60");velocity->setProperty("text","100");noteStart->setProperty("text","0");noteLength->setProperty("text","0.5");click(addNote);
    click(findVisual(window->contentItem(),"synthTab"));
    auto* sampleGain=findVisual(window->contentItem(),"sampleGain");auto* applySample=findVisual(window->contentItem(),"applySampleButton");
    if(!sampleGain || !applySample || !sampleGain->isVisible() || !applySample->isVisible()){fail("sampler controls missing");return;}
    const auto samplerNotes=notes();const auto samplerProgram=musicalClip()["sample"].toObject();const auto samplerRevision=revision();
    sampleGain->setProperty("text","0.375");click(applySample);
    if(revision()!=samplerRevision+1 || musicalClip()["sample"].toObject()["params"].toObject()["gain"].toDouble()!=0.375 || notes()!=samplerNotes){fail("sampler parameter scope or transaction failed");return;}
    if(!window->grabWindow().save(screenshot+".sampler.png")){fail("sampler capture failed");return;}
    sampleGain->setProperty("text","NaN");click(applySample);
    if(revision()!=samplerRevision+1){fail("invalid sample form mutated project");return;}
    applySample->forceActiveFocus();QTest::keyClick(window,Qt::Key_Z,Qt::ControlModifier);
    if(musicalClip()["sample"].toObject()!=samplerProgram || notes()!=samplerNotes){fail("sampler undo not exact");return;}
    if(!awaitGui([session](){return !session->property("busy").toBool();})) {fail("sample edit jobs did not drain");return;}
    const auto rackBase=revision();
    if(!importSamples(true,QJsonArray{projectDir+"/sources/0.wav",projectDir+"/sources/1.wav",projectDir+"/sources/2.wav"}) || revision()!=rackBase+1 || musicalClip()["deviceKind"].toString()!="DrumRack" || musicalClip()["pads"].toArray().size()!=3){fail("rack batch did not create three pads in one transaction");return;}
    click(findVisual(window->contentItem(),"pianoTab"));
    key->setProperty("text","37");velocity->setProperty("text","100");noteStart->setProperty("text","0.125");noteLength->setProperty("text","0.5");click(addNote);
    click(findVisual(window->contentItem(),"synthTab"));
    auto* padSelector=findVisual(window->contentItem(),"drumPadSelector");
    if(!padSelector || !padSelector->isVisible()){fail("rack pad selector missing");return;}
    padSelector->forceActiveFocus();QTest::keyClick(window,Qt::Key_Down);QTest::qWait(20);
    const auto rackPads=musicalClip()["pads"].toArray();const auto rackNotes=notes();const auto rackRevision=revision();
    sampleGain->setProperty("text","0.5");click(applySample);
    const auto changedPads=musicalClip()["pads"].toArray();
    if(revision()!=rackRevision+1 || changedPads[1].toObject()["sample"].toObject()["params"].toObject()["gain"].toDouble()!=0.5 || changedPads[0]!=rackPads[0] || notes()!=rackNotes){fail("rack edit did not target the chosen PadId");return;}
    if(!window->grabWindow().save(screenshot+".rack.png")){fail("rack capture failed");return;}
    applySample->forceActiveFocus();QTest::keyClick(window,Qt::Key_Z,Qt::ControlModifier);
    if(musicalClip()["pads"].toArray()!=rackPads || notes()!=rackNotes){fail("rack undo not exact");return;}
    click(findVisual(window->contentItem(),"pianoTab"));

    // SMF is real disk I/O through the bridge; musical state remains canonical.
    if(!QMetaObject::invokeMethod(window,"trigger",Q_ARG(QVariant,QVariant("project.importMidi")))){fail("MIDI registry trigger missing");return;}
    auto* midiOptions=window->findChild<QObject*>("midiImportOptions");
    auto* notesOnly=findVisual(window->contentItem(),"midiNotesOnly");
    auto* chooseInput=findVisual(window->contentItem(),"chooseMidiInput");
    if(!midiOptions||!notesOnly||!chooseInput||notesOnly->property("checked").toBool()){fail("explicit strict MIDI import options missing");return;}
    auto* midiAi=QAccessible::queryAccessibleInterface(chooseInput);
    if(!midiAi||midiAi->text(QAccessible::Name).isEmpty()){fail("MIDI choice has no accessible name");return;}
    QMetaObject::invokeMethod(midiOptions,"close");
    const auto midiPath=screenshot+".source.mid";
    const auto midiBytes=QByteArray::fromHex("4d546864000000060000000101e04d54726b0000001100e0407f00903c648360803c0000ff2f00");
    QFile midiSource(midiPath);if(!midiSource.open(QIODevice::WriteOnly|QIODevice::NewOnly)||midiSource.write(midiBytes)!=midiBytes.size()){fail("MIDI fixture write failed");return;}midiSource.close();
    const auto midiBase=revision();
    auto midiImport=[&](double policy){return QMetaObject::invokeMethod(session,"dispatch",Qt::DirectConnection,Q_ARG(QString,QString("project.importMidi")),Q_ARG(QString,midiPath),Q_ARG(double,0.0),Q_ARG(double,policy))&&awaitGui([session](){return !session->property("busy").toBool();});};
    if(!midiImport(0)||revision()!=midiBase){fail("strict MIDI must reject pitch bend loss atomically");return;}
    if(!QMetaObject::invokeMethod(window,"trigger",Q_ARG(QVariant,QVariant("clip.exportMidi")))){fail("MIDI export options unavailable before pending import");return;}
    auto* staleOptions=window->findChild<QObject*>("midiExportOptions");
    if(!staleOptions){fail("MIDI export options missing during import");return;}
    const auto capturedClip=staleOptions->property("capturedClip").toString();
    const auto capturedGeneration=staleOptions->property("capturedGeneration").toString();
    if(!midiImport(1)||revision()!=midiBase+1||notes().size()!=1||!session->property("midi_report").toString().contains("1 événements écartés")){fail("notes-only MIDI batch/report missing");return;}
    const auto staleOutput=screenshot+".wrong-scope.mid";
    if(!QMetaObject::invokeMethod(session,"export_midi_scoped",Qt::DirectConnection,Q_ARG(QString,staleOutput),Q_ARG(QString,capturedClip),Q_ARG(QString,capturedGeneration),Q_ARG(bool,false),Q_ARG(qint32,1))||session->property("busy").toBool()||QFileInfo::exists(staleOutput)||!session->property("midi_report").toString().contains("changé")){fail("pending import changed export scope silently");return;}
    QMetaObject::invokeMethod(staleOptions,"close");
    QFile preserved(midiPath);if(!preserved.open(QIODevice::ReadOnly)||preserved.readAll()!=midiBytes){fail("original MIDI changed");return;}preserved.close();
    const auto midiNotes=notes();const auto midiSelection=session->property("selected").toString();
    if(!QMetaObject::invokeMethod(window,"trigger",Q_ARG(QVariant,QVariant("clip.exportMidi")))){fail("MIDI export registry trigger missing");return;}
    auto* midiExportOptions=window->findChild<QObject*>("midiExportOptions");
    auto* roundMidi=findVisual(window->contentItem(),"midiRound");
    if(!midiExportOptions||!roundMidi||roundMidi->property("checked").toBool()){fail("exact MIDI export options missing");return;}
    QMetaObject::invokeMethod(midiExportOptions,"close");
    const auto midiOutput=screenshot+".export.mid";
    if(!QMetaObject::invokeMethod(session,"export_midi_scoped",Qt::DirectConnection,Q_ARG(QString,midiOutput),Q_ARG(QString,midiExportOptions->property("capturedClip").toString()),Q_ARG(QString,midiExportOptions->property("capturedGeneration").toString()),Q_ARG(bool,false),Q_ARG(qint32,16))||!awaitGui([session](){return !session->property("busy").toBool();})||QFileInfo(midiOutput).size()<30||notes()!=midiNotes||revision()!=midiBase+1){fail("frozen MIDI output changed notes or failed");return;}
    auto* midiReport=findVisual(window->contentItem(),"midiReportButton");if(!midiReport){fail("persistent MIDI report missing");return;}click(midiReport);
    auto* reportDialog=window->findChild<QObject*>("midiReportDialog");if(!reportDialog||!reportDialog->property("visible").toBool()){fail("full MIDI report unavailable");return;}QMetaObject::invokeMethod(reportDialog,"close");
    piano=findVisual(window->contentItem(),"pianoCanvas");piano->forceActiveFocus();QTest::keyClick(window,Qt::Key_Z,Qt::ControlModifier);
    if(revision()!=midiBase+2){fail("MIDI batch undo missing");return;}
    QTest::keyClick(window,Qt::Key_Z,Qt::ControlModifier|Qt::ShiftModifier);
    if(revision()!=midiBase+3){fail("MIDI batch redo revision is not monotone");return;}
    // Undo removed this object and cleared selection. Re-select its restored,
    // stable identity through the ordinary selection command after redo.
    if(!QMetaObject::invokeMethod(session,"dispatch",Qt::DirectConnection,Q_ARG(QString,QString("select")),Q_ARG(QString,midiSelection),Q_ARG(double,0.0),Q_ARG(double,0.0))||revision()!=midiBase+3||notes()!=midiNotes){fail("restored MIDI identity/content is not exact");return;}
    if(!awaitGui([session](){return !session->property("busy").toBool();})){fail("MIDI journal did not drain");return;}
    qInfo()<<"UI_SMOKE_MIDI_PASS: strict rejection, explicit notes-only, immutable source, one batch/undo/redo, frozen exact SMF export and persistent full report";

    // The pointer owns its layout until release/cancel. Switching the selected
    // source Audio<->Notes must not resize away an ongoing drag.
    auto revealPlacement=[arrangement](const QString& id){return QMetaObject::invokeMethod(arrangement,"revealClip",Q_ARG(QVariant,QVariant(id)));};
    const auto transitionBase=revision();
    revealPlacement(firstAudio);QTest::qWait(100);
    if(clipRect(firstAudio).isEmpty()){window->grabWindow().save(screenshot+".transition-failure.png");fail("explicit audio reveal was superseded by old deferred selection");return;}
    p=arrangement->mapToScene(clipRect(firstAudio).center()).toPoint();
    QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,p);QTest::qWait(100);
    QTest::mouseMove(window,p+QPoint(25,0),20);QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,p+QPoint(25,0),20);
    if(revision()!=transitionBase+1){fail("Notes-to-Audio layout transition cancelled committed drag");return;}
    if(!awaitGui([session](){return !session->property("busy").toBool();})){fail("transition edit did not drain");return;}
    arrangement->forceActiveFocus();QTest::keyClick(window,Qt::Key_Z,Qt::ControlModifier);
    if(revision()!=transitionBase+2){fail("transition drag undo missing");return;}
    revealPlacement(midiSelection);QTest::qWait(100);
    p=arrangement->mapToScene(clipRect(midiSelection).center()).toPoint();
    QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,p);QTest::qWait(100);
    QTest::mouseMove(window,p+QPoint(25,0),20);QTest::keyClick(window,Qt::Key_Escape);
    QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,p+QPoint(25,0),20);
    if(revision()!=transitionBase+2 || notes()!=midiNotes){fail("Audio-to-Notes Escape changed source/transaction");return;}
    if(!awaitGui([session](){return !session->property("busy").toBool();})){fail("transition undo did not drain");return;}

    // Save uses the same controller as shortcuts/menus; its receipt clears dirty.
    QTest::mouseClick(window,Qt::LeftButton,Qt::NoModifier,save->mapToScene(QPointF(save->width()/2,save->height()/2)).toPoint());
    if(!awaitGui([session](){return !session->property("dirty").toBool();})) {
      fail("asynchronous save failed or did not acknowledge durability");return;
    }
    QTest::qWait(120);
    if(clipRect(session->property("selected").toString()).isEmpty()) {
      window->grabWindow().save(screenshot+".failure.png");
      fail("selected track disappeared outside arrangement viewport");return;
    }
    const auto image=window->grabWindow();
    if(image.isNull()||!image.save(screenshot)){fail("window capture failed");return;}
    const auto exportPath=screenshot+".music.wav";
    if(!QMetaObject::invokeMethod(session,"dispatch",Qt::DirectConnection,
      Q_ARG(QString,QString("project.export")),Q_ARG(QString,exportPath),Q_ARG(double,0.0),Q_ARG(double,0.0)) ||
       !awaitGui([session](){return !session->property("busy").toBool();}) || QFileInfo(exportPath).size()<=44) {
      fail("edited music did not export through actual worker/engine");return;
    }
    const auto invoked=QMetaObject::invokeMethod(session,"dispatch",Qt::DirectConnection,
      Q_ARG(QString,QString("project.export")),Q_ARG(QString,screenshot+".close.wav"),Q_ARG(double,0.0),Q_ARG(double,0.0));
    if(!invoked||!session->property("busy").toBool()){fail("export not admitted before close");return;}
    window->close();
    auto* closeButton=findVisual(window->contentItem(),"finishCloseButton");
    if(!closeButton){fail("pending export close did not offer asynchronous close");return;}
    click(closeButton);
    if(!awaitGui([session,window](){return !session->property("busy").toBool() && !window->isVisible();})) {
      fail("asynchronous close did not finish admitted jobs");return;
    }
    qInfo()<<"UI_SMOKE_PASS: async open/save/close, drag/Escape, invalid number, trim, keyboard duplicate/undo, zoom, semantic name, synth/numeric notes, shared piano/steps/list, note gesture/quantize/undo, synth/sampler/pad program editing/rejection/undo, atomic rack import, selected track visibility and real WAV export; capture"<<image.size()<<screenshot;
    QCoreApplication::exit(0);
  });
  // Match the existing 90s parent budget of the complete dense functional
  // scenario; this is separate from hardware/UI performance qualification.
  QTimer::singleShot(qEnvironmentVariableIsSet("STUDIO_DENSE_UI") ? 90000 : 30000,&engine,smokeDeadlineExceeded);
}
