#define QT_GUI_LIB
#include "capture_smoke.h"
#include <QQuickItem>
#include <QTest>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QElapsedTimer>
#include <QCoreApplication>
#include <QAccessible>
#include <QFileInfo>
#include <QDebug>
#include <functional>
static QQuickItem* item(QQuickItem*p,const QString&name){if(p->objectName()==name)return p;for(auto*c:p->childItems())if(auto*r=item(c,name))return r;return nullptr;}
static bool until(const std::function<bool()>&f){QElapsedTimer t;t.start();while(t.elapsed()<8000){if(f())return true;QTest::qWait(10);}return f();}
void runStudioCaptureSmoke(QQuickWindow*w,QObject*s,const QString&shot){
 auto fail=[s](const char*m){qCritical()<<"CAPTURE_UI_FAIL:"<<m<<s->property("status")<<s->property("capture_projection");QCoreApplication::exit(3);};
 auto state=[&](){return QJsonDocument::fromJson(s->property("capture_projection").toString().toUtf8()).object();};
 auto project=[&](){return QJsonDocument::fromJson(s->property("projection").toString().toUtf8()).object();};
 auto dispatch=[&](QString id,QString target=QString()){return QMetaObject::invokeMethod(s,"dispatch",Qt::DirectConnection,Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,0.),Q_ARG(double,0.));};
 auto click=[&](QString name){QTest::qWait(30);auto*b=item(w->contentItem(),name);if(!b||!b->isVisible()||!b->isEnabled())return false;auto r=b->mapRectToScene(QRectF(0,0,b->width(),b->height()));if(!QRectF(0,0,w->width(),w->height()).contains(r))return false;QTest::mouseClick(w,Qt::LeftButton,Qt::NoModifier,r.center().toPoint());return true;};
 if (!qEnvironmentVariableIsSet("STUDIO_PREPARED_UI")) {
  w->requestActivate();
  auto playing = [&] { return s->property("playing").toBool(); };
  auto beat = [&] { return s->property("position").toDouble(); };
  auto space = [&] { QTest::keyClick(w, Qt::Key_Space); };
  if (!until([&] { return w->isActive() && state()["audioReady"].toBool(); })) { fail("audio before Space"); return; }
  const auto base = project().value("revision");
  auto* ruler = item(w->contentItem(), "arrangementRulerSeek");
  auto* arr = item(w->contentItem(), "arrangementView");
  if (!ruler || !arr) { fail("ruler for transport"); return; }
  const auto setCursor = [&](int n) {
    auto point = ruler->mapToScene(QPointF(n * arr->property("pixelsPerBeat").toDouble(), 12));
    QTest::mouseClick(w, Qt::LeftButton, Qt::NoModifier, point.toPoint());
  };
  setCursor(2);
  space(); // Deliberately do not poll between the seek and the shortcut.
  if (!until([&] {return playing() && beat() > 2.;}) || beat() > 3.) { fail("Space immediately after ruler seek"); return; }
  const bool browser = w->property("browserVisible").toBool();
  if (!click("toggleBrowser") || w->property("browserVisible").toBool() == browser) { fail("mouse focus must release Space"); return; }
  QTest::keyPress(w, Qt::Key_Space);
  if (!until([&] {return !playing();}) || w->property("browserVisible").toBool() == browser) { fail("Space repeated last click instead of pausing"); return; }
  QTest::qWait(150);
  const double paused = beat();
  QKeyEvent repeated(QEvent::KeyPress, Qt::Key_Space, Qt::NoModifier, " ", true);
  QCoreApplication::sendEvent(w, &repeated);
  QTest::keyRelease(w, Qt::Key_Space);
  QTest::qWait(120);
  if (w->property("browserVisible").toBool() == browser) { fail("held Space reactivated toolbar button"); return; }
  if (playing() || paused != 2. || paused != beat()) { fail("stop must restore launch point"); return; }
  auto* toggle = item(w->contentItem(), "toggleBrowser");
  toggle->forceActiveFocus(Qt::TabFocusReason);
  space();
  if (w->property("browserVisible").toBool() == browser || !until([&] {return playing() && beat() > paused;}) || beat() > paused + .5) { fail("restart at original cursor with Tab focus"); return; }
  setCursor(3);
  if (!until([&] {return playing() && beat() >= 3.;})) { fail("scrub during play"); return; }
  space();
  if (!until([&] {return !playing() && beat() == 2.;}) || !click("toggleBrowser")) { fail("return to launch after scrub"); return; }
  if (!until([&]{return w->property("browserVisible").toBool() == browser;})) { fail("restore browser visibility"); return; }
  auto* text = item(w->contentItem(), "browserSearch");
  if (!text || !click("browserSearch")) { fail("search field focus"); return; }
  QTest::keyClick(w, Qt::Key_A);
  space();
  QTest::qWait(125);
  if (text->property("text").toString() != "a " || playing()) { fail("Space in search must type"); return; }
  QTest::mouseClick(w, Qt::RightButton, Qt::NoModifier, text->mapToScene(text->boundingRect().center()).toPoint());
  if (!click("fieldSelectAll") || text->property("selectedText").toString() != "a ") {
    fail("text command menu target"); return;
  }
  text->setProperty("text", "");
  setCursor(1);
  if (!until([&]{return !playing() && beat() == 1.;})) { fail("seek while paused"); return; }
  space();
  if (!until([&]{return playing() && beat() > 1.;}) || beat() >= 2.) { fail("resume from new cursor"); return; }
  const auto firstTrack = project()["tracks"].toArray().first().toObject()["id"].toString();
  // A focused arrangement control must never consume the transport key.
  auto* selectedHeader = item(w->contentItem(), "arrangementTrack_" + firstTrack);
  if (!selectedHeader) { fail("arrangement track"); return; }
  selectedHeader->forceActiveFocus(Qt::TabFocusReason);
  space();
  if (!until([&] { return !playing() && beat() == 1.; })) { fail("Space with focused lane"); return; }
  auto* numeric = item(w->contentItem(), "arrangementGain_" + firstTrack);
  if (!numeric) { fail("gain editor"); return; }
  numeric->forceActiveFocus(Qt::TabFocusReason);
  const auto savedGain = numeric->property("text");
  space();
  if (!until([&] { return playing() && beat() > 1.; }) || numeric->property("text") != savedGain) { fail("Space must not edit a number"); return; }
  // Exercise an actual play/preview/ack/cancel round trip on the duplex ABI.
  auto gesture = [&] {
    return QJsonDocument::fromJson(s->property("gesture_projection").toString().toUtf8()).object();
  };
  if (!click("arrangementTrack_" + firstTrack) || !click("consoleButton")
      || !until([&] { return gesture()["previewReady"].toBool(); })) {
    fail("live fader availability"); return;
  }
  QQuickItem* gain = nullptr;
  if (!until([&] {
    gain = item(w->contentItem(), "mixerGain_" + firstTrack);
    return gain && gain->isVisible() && gain->isEnabled() && gain->height() > 0;
  })) { fail("live fader"); return; }
  const auto point = gain->mapToScene(gain->boundingRect().center()).toPoint();
  const auto moved = point - QPoint(0, qRound(gain->height() * .22));
  QTest::mousePress(w, Qt::LeftButton, Qt::NoModifier, point);
  QTest::mouseMove(w, moved, 25);
  if (!until([&] {
    return !gain->property("token").toString().isEmpty()
        && gesture()["previewToken"].toString() == gain->property("token").toString()
        && gain->property("listening").toString() == QStringLiteral("Écoute en direct");
  }) || project()["revision"] != base) {
    qCritical() << gesture() << gain->property("listening");
    fail("live fader engine receipt"); return;
  }
  QTest::keyClick(w, Qt::Key_Escape);
  QTest::mouseRelease(w, Qt::LeftButton, Qt::NoModifier, moved);
  if (!until([&] { return gesture()["previewToken"].toString().isEmpty(); })
      || !click("mixerClose") || !playing() || project()["revision"] != base) {
    fail("Escape releases live fader without an edit"); return;
  }
  qInfo() << "MIX_GESTURE_ACK_PASS";
  if (!click("arrangementTrack_" + firstTrack) || !click("automationEditorButton")) {
    fail("select track and open non-modal automation"); return;
  }
  auto* automation = w->findChild<QObject*>("automationDialog");
  if (!automation || !until([&] { return automation->property("opened").toBool(); })) { fail("automation visible"); return; }
  space();
  if (!until([&]{return !playing();}) || beat() != 1.) {
    qCritical() << w->activeFocusItem() << w->property("handlesTransportSpace");
    fail("Space in automation editor must return"); return;
  }
  QTest::keyClick(w, Qt::Key_Escape);
  if (!until([&] {return !automation->property("visible").toBool();})) { fail("dismiss automation"); return; }
  if (!dispatch("transport.stop") || !until([&]{return !playing() && beat() == 0.;})
      || project()["revision"] != base) { fail("Stop alone returns to origin without edits"); return; }
  qInfo() << "SPACE_TRANSPORT_PASS" << "return, restart, ruler, pointer & tab focus, text, automation, stop";
 }
 if(qEnvironmentVariableIsSet("STUDIO_PREPARED_UI")) {
  if(!until([&](){return state()["audioReady"].toBool();})||!click("clockButton")){fail("prepare short musical clock");return;}
  auto*n=item(w->contentItem(),"clockNumerator");auto*d=item(w->contentItem(),"clockDenominator");
  if(!n||!d){fail("meter controls");return;}n->setProperty("value",1);d->setProperty("currentIndex",5);
  if(!click("clockApplyMeter")||!until([&](){return state()["audioReady"].toBool()&&!s->property("busy").toBool()&&project()["signature"].toString()=="1/32";})){fail("actual short meter adoption");return;}
  auto*c=w->findChild<QObject*>("clockDialog");if(!c||!QMetaObject::invokeMethod(c,"close")||!until([&](){return !c->property("visible").toBool();})){fail("clock popup closure before capture");return;}
 }
 if(!until([&](){return state()["audioReady"].toBool();})||!click("captureButton")||!click("captureDiscover")||!until([&](){return state()["ports"].toArray().size()==2;})){fail("ready/discover/open actual Qt capture panel");return;}
 auto*capturePanel=w->findChild<QObject*>("captureDialog");
 auto*dialog=item(w->contentItem(),"captureChannels");if(!capturePanel||!dialog){fail("channel selector/presentation panel");return;}dialog->setProperty("currentIndex",2);
 auto duration=[&](double frames,double rate){
   QVariant result;
   if(!QMetaObject::invokeMethod(capturePanel,"formatDuration",Q_RETURN_ARG(QVariant,result),Q_ARG(QVariant,QVariant(frames)),Q_ARG(QVariant,QVariant(rate))))return QString();
   return result.toString();
 };
 auto presentation=[&](const char*method,const QJsonObject&capture){
   QVariant result;
   if(!QMetaObject::invokeMethod(capturePanel,method,Q_RETURN_ARG(QVariant,result),Q_ARG(QVariant,QJsonDocument(capture).toVariant())))return QString();
   return result.toString();
 };
 if(duration(44100,44100)!="00:01.000"||duration(48000,48000)!="00:01.000"||duration(96000,96000)!="00:01.000"||duration(6615,44100)!="00:00.150"||duration(175752000,48000)!="01:01:01.500"||duration(1,48000)!="00:00.000"||duration(0,0)!=QString::fromUtf8("—")||duration(-1,48000)!=QString::fromUtf8("—")){
   fail("capture duration must use supplied fixed rate and sample-derived milliseconds");return;
 }
 const QJsonObject publishing{{"active",false},{"ending",false},{"publishing",true}};
 const QJsonObject ending{{"active",true},{"ending",true}};
 if(presentation("statusForCapture",publishing)!=QString::fromUtf8("Publication de la prise…")||presentation("statusForCapture",ending)!=QString::fromUtf8("Finalisation de la prise…")||presentation("statusForCapture",{{"active",true},{"recordingPhase","Counting"}})!=QString::fromUtf8("Décompte…")||presentation("statusForCapture",{{"active",true},{"recordingPhase","Waiting"}})!=QString::fromUtf8("Pré-roll / attente…")||presentation("destinationForCapture",{{"targetTrack",QJsonObject{{"id","42"},{"name","<Guitare & voix>"}}}})!="Piste : <Guitare & voix>"){
   fail("pure capture presentation finalization/publication/count-in/waiting/destination");return;
 }
 auto capturePresentationMatches=[&](){
   const auto capture=state();
   auto text=[&](const char*name){auto*label=item(w->contentItem(),QString::fromUtf8(name));return label?label->property("text").toString():QString();};
   auto semantic=[&](const char*name){auto*label=item(w->contentItem(),QString::fromUtf8(name));auto*a=label?QAccessible::queryAccessibleInterface(label):nullptr;return a&&!a->text(QAccessible::Name).isEmpty();};
   const auto expectedDuration=duration(capture["captured"].toDouble(),capture["sampleRate"].toDouble());
   const auto expectedDestination=presentation("destinationForCapture",capture);
   const auto expectedStatus=presentation("statusForCapture",capture);
   auto*stop=item(w->contentItem(),"captureStop");auto*transportStop=item(w->contentItem(),"captureTransportStop");
   auto*transport=item(w->contentItem(),"captureTransportStatus");auto*sync=item(w->contentItem(),"captureTransportSynchronization");
   const bool capturing=capture["active"].toBool()||capture["publishing"].toBool();
   const bool pending=capture["pendingDurableFrames"].toDouble()>0;
   const auto synchronization=QString::fromUtf8("À écrire : %1 frames · À synchroniser : %2 frames · Lots confirmés : %3").arg(capture["queuedFrames"].toVariant().toULongLong()).arg(capture["pendingDurableFrames"].toVariant().toULongLong()).arg(capture["committedBatches"].toVariant().toULongLong());
   return text("captureDuration")==expectedDuration&&text("captureStatus")==expectedStatus&&text("captureDestination")==expectedDestination
       &&text("captureCapturedFrames")==QString("Capturées : %1").arg(capture["captured"].toVariant().toULongLong())
       &&text("captureWrittenFrames")==QString::fromUtf8("Écrites : %1").arg(capture["written"].toVariant().toULongLong())
       &&text("captureDurableFrames")==QString("Durables : %1").arg(capture["durable"].toVariant().toULongLong())
       &&text("captureSynchronization")==synchronization&&text("captureSampleRate").contains(QString("%1 Hz").arg(capture["sampleRate"].toInt()))
       &&semantic("captureDuration")&&semantic("captureDestination")&&semantic("captureStatus")&&semantic("captureCapturedFrames")&&semantic("captureWrittenFrames")&&semantic("captureDurableFrames")&&semantic("captureSynchronization")
       &&stop&&stop->isEnabled()==(capture["active"].toBool()&&!capture["ending"].toBool())
       &&transportStop&&transportStop->isEnabled()==!capture["ending"].toBool()
       &&transport&&transport->isVisible()==capturing&&(!capturing||(text("captureTransportStatus")==expectedStatus+QString::fromUtf8(" · ")+expectedDuration&&text("captureTransportDestination")==expectedDestination&&semantic("captureTransportStatus")&&semantic("captureTransportDestination")))
       &&sync&&sync->isVisible()==(capturing&&pending);
 };
 for(const auto&v:QJsonArray{QString("captureLeft"),QString("captureRight"),QString("captureTarget")}){
   auto*n=item(w->contentItem(),v.toString());if(!n){fail("source/target selector");return;}
   n->setProperty("currentIndex",v.toString()=="captureRight"?1:0);
   QMetaObject::invokeMethod(n,"activated",Qt::DirectConnection,Q_ARG(int,n->property("currentIndex").toInt()));
 }
 if(qEnvironmentVariableIsSet("STUDIO_PREPARED_UI")) {
  auto activate=[&](QString name){auto*b=item(w->contentItem(),name);if(!b||!b->isVisible()||!b->isEnabled())return false;b->forceActiveFocus(Qt::TabFocusReason);QTest::keyClick(w,Qt::Key_Return);QTest::qWait(30);return true;};
  auto*prepared=item(w->contentItem(),"capturePrepared");
  auto*lead=item(w->contentItem(),"captureLead");auto*entry=item(w->contentItem(),"captureRecordBeat");auto*end=item(w->contentItem(),"captureEndBeat");
  if(!prepared||!lead||!entry||!end||!activate("capturePrepared")){fail("prepared capture controls reachable by keyboard");return;}
  lead->setProperty("currentIndex",1);entry->setProperty("text","0");end->setProperty("text","0,01");
  if(!activate("capturePunch")){fail("punch control");return;}
  auto*start=item(w->contentItem(),"captureStart");auto*a=QAccessible::queryAccessibleInterface(start);
  if(!a||a->text(QAccessible::Name).isEmpty()){fail("prepared arm accessible name");return;}
  const auto revision=project()["revision"].toString().toULongLong();
  end->setProperty("text",",");QTest::qWait(30);
  if(start->isEnabled()||state()["active"].toBool()){fail("incomplete punch end must never become unlimited capture");return;}
  end->setProperty("text","0,01");entry->setProperty("text","");QTest::qWait(30);
  if(start->isEnabled()||state()["active"].toBool()){fail("empty entry must never become zero silently");return;}
  entry->setProperty("text","0");
  const auto startRect=start->mapRectToScene(QRectF(0,0,start->width(),start->height()));
  if(start->width()<=0||start->height()<=0||!QRectF(0,0,w->width(),w->height()).contains(startRect)){fail("fixed recording footer must remain within window during expanded preparation");return;}
  if(!activate("captureStart")||!until([&](){return state()["recordingPhase"].toString()=="Counting";})){fail("actual native arm ACK and observed counting");return;}
  if(state()["captured"].toInt()!=0||project()["revision"].toString().toULongLong()!=revision){fail("count-in cannot create early raw frames or project commands");return;}
  if(!until(capturePresentationMatches)||state()["sampleRate"].toInt()!=48000||state()["targetTrack"].toObject()["id"].toString().isEmpty()){fail("actual count-in duration/rate/frozen destination/accessible state");return;}
  if(!w->grabWindow().save(shot)||!until([&](){return !state()["active"].toBool()&&!s->property("busy").toBool();})){fail("automatic punch-out durable import");return;}
  auto terminal=state()["lastTerminal"].toObject();
  if(terminal["reason"].toString()!="PunchOut"||terminal["capturedFrames"].toInt()!=240||terminal["durableFrames"].toInt()!=240||project()["revision"].toString().toULongLong()!=revision+1){fail("sample-exact 240frames punch and one import transaction");return;}
  if(!until(capturePresentationMatches)||capturePanel->property("capturedDuration").toString()!="00:00.005"||!state()["targetTrack"].isNull()||state()["publishing"].toBool()||state()["committedBatches"].toInt()<1){fail("finished prepared duration and synchronized receipt presentation");return;}
  if(project()["tracks"].toArray().first().toObject()["clips"].toArray().size()!=2){fail("prepared capture placement");return;}
  auto dir=project()["dir"].toString();
  auto*close=w->findChild<QObject*>("captureDialog");if(!close||!QMetaObject::invokeMethod(close,"close")||!until([&](){return !close->property("visible").toBool();})){fail("capture popup closure before undo/save");return;}
  if(!dispatch("edit.undo")||!until([&](){return !s->property("busy").toBool();})||project()["tracks"].toArray().first().toObject()["clips"].toArray().size()!=1||!dispatch("edit.redo")||!until([&](){return !s->property("busy").toBool();})||!dispatch("project.save")||!until([&](){return !s->property("busy").toBool()&&!s->property("dirty").toBool();})||!dispatch("project.open",dir)||!until([&](){return !s->property("busy").toBool();})||!dispatch("project.export",shot+".wav")||!until([&](){return !s->property("busy").toBool()&&!s->property("export_active").toBool();})||QFileInfo(shot+".wav").size()<44){fail("prepared capture undo save reopen common export");return;}
  qInfo()<<"PREPARED_CAPTURE_UI_PASS: native ABI arm/count-in/exact punch240, fixed-rate duration/status/counters/destination semantics, French decimal numeric entry, keyboard, durable import/undo/save/reopen/export; no hardware qualification";
  QCoreApplication::exit(0);return;
 }
 if(!click("captureMonitor")||!until([&](){return state()["monitor"].isObject();})||!click("capturePlay")||!until([&](){return state()["canRecord"].toBool();})||!click("captureStart")||!until([&](){return state()["captured"].toInt()>=4096;})){fail("publish monitor/play/actual frames");return;}
 auto*button=item(w->contentItem(),"captureStop");auto*a=QAccessible::queryAccessibleInterface(button);if(!a||a->text(QAccessible::Name).isEmpty()){fail("accessible stop capture");return;}
 if(!until(capturePresentationMatches)||state()["sampleRate"].toInt()!=48000){fail("actual capture duration/fixed rate/counters/accessible transport");return;}
 const auto activeDestination=state()["targetTrack"].toObject();
 if(activeDestination["id"].toString().isEmpty()||activeDestination["name"].toString().isEmpty()){fail("active destination identity/name");return;}
 QString otherTrack;
 for(const auto&v:project()["tracks"].toArray()){const auto track=v.toObject();if(track["id"].toString()!=activeDestination["id"].toString()){otherTrack=track["id"].toString();break;}}
 if(otherTrack.isEmpty()){fail("fixture must have another track for selection independence");return;}
 const QJsonObject selection{{"session",project()["session"].toString()},{"track",otherTrack}};
 if(!dispatch("track.select",QString::fromUtf8(QJsonDocument(selection).toJson(QJsonDocument::Compact)))||!until([&](){return s->property("selected_track").toString()==otherTrack&&capturePresentationMatches();})||state()["targetTrack"].toObject()!=activeDestination){fail("selecting another track cannot redirect active capture or its destination label");return;}
 if(!click("captureClose")||!until([&](){auto*status=item(w->contentItem(),"captureTransportStatus");return !capturePanel->property("visible").toBool()&&status&&status->isVisible()&&state()["active"].toBool();})||!w->grabWindow().save(shot+".transport.png")){fail("closing capture panel preserves recording and reveals transport status");return;}
 if(!click("captureButton")||!until([&](){return capturePanel->property("visible").toBool();})||!click("captureDisable")||!until([&](){return state()["monitor"].isNull();})||!state()["active"].toBool()){fail("reopen capture panel and cut monitor while raw recording continues");return;}
 if(!w->grabWindow().save(shot)||!click("captureStop")||!until([&](){return !s->property("busy").toBool()&&!state()["active"].toBool();})){fail("stop/sync/immutable media/clip");return;}
 auto terminal=state()["lastTerminal"].toObject();if(terminal["reason"].toString()!="UserStop"||terminal["durableFrames"].toInt()<4096||terminal["lostFrames"].isDouble()){fail("durable terminal retained");return;}
 if(!until(capturePresentationMatches)||!state()["targetTrack"].isNull()||state()["publishing"].toBool()||state()["committedBatches"].toInt()<1||state()["pendingDurableFrames"].toInt()!=0||state()["queuedFrames"].toInt()!=0){fail("finished capture synchronized counters/destination clearance");return;}
 auto tracks=project()["tracks"].toArray();if(tracks.first().toObject()["clips"].toArray().size()!=2){fail("capture placed on chosen original track");return;}
 auto dir=project()["dir"].toString();
 if(!dispatch("edit.undo")||!until([&](){return !s->property("busy").toBool();})||project()["tracks"].toArray().first().toObject()["clips"].toArray().size()!=1||!dispatch("edit.redo")||!until([&](){return !s->property("busy").toBool();})){fail("one-step undo/redo capture");return;}
 auto*close=w->findChild<QObject*>("captureDialog");if(!close||!QMetaObject::invokeMethod(close,"close")||!until([&](){return !close->property("visible").toBool();})){fail("capture popup closure before undo/save");return;}
 if(QFileInfo::exists(shot+".wav")){fail("test export path must be new");return;}
 if(!dispatch("project.save")||!until([&](){return !s->property("busy").toBool()&&!s->property("dirty").toBool();})||!dispatch("project.open",dir)||!until([&](){return !s->property("busy").toBool();})||!dispatch("project.export",shot+".wav")||!until([&](){return !s->property("busy").toBool()&&!s->property("export_active").toBool();})||QFileInfo(shot+".wav").size()<44){fail("save/reopen/same engine export");return;}
 qInfo()<<"CAPTURE_UI_PASS: real Qt ports/channels/target/monitor/play, fixed-rate duration/status/sync counters/transport semantics, destination independent of selection, raw duplex ABI fixture, independent monitorOff during capture, durable terminal, undo/redo/save/reopen/export; no hardware qualification";
 QCoreApplication::exit(0);
}
