#include "smoke_windows.h"
#include <QAccessible>
#define QT_GUI_LIB
#include "track_fx_smoke.h"
#include <QQuickItem>
#include <QTest>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QElapsedTimer>
#include <QCoreApplication>
#include <QImage>
#include <QFileInfo>
#include <QDebug>
#include <cmath>
#include <functional>
static QQuickItem* item(QQuickItem* p,const QString& name){if(p->objectName()==name)return p;for(auto* c:p->childItems())if(auto* r=item(c,name))return r;return nullptr;}
static bool waitFor(const std::function<bool()>& f){QElapsedTimer t;t.start();while(t.elapsed()<6000){if(f())return true;QTest::qWait(10);}return f();}
void runStudioTrackFxSmoke(QQuickWindow* projectWindow,QObject* s,const QString& screenshot){
 const SmokeWindows views(projectWindow);
 auto* w=views.mixer;
 auto fail=[&](const char* msg){views.current()->grabWindow().save(screenshot+".fail.png");qCritical()<<"TRACK_FX_SMOKE_FAIL:"<<msg<<s->property("status");QCoreApplication::exit(3);};
 auto project=[&](){return QJsonDocument::fromJson(s->property("projection").toString().toUtf8()).object();};
 auto revision=[&](){return project()["revision"].toString().toULongLong();};
 auto settled=[&](){return waitFor([&](){return !s->property("busy").toBool();});};
 auto dispatch=[&](const QString& id,const QString& target=QString()){
   return QMetaObject::invokeMethod(s,"dispatch",Qt::DirectConnection,Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,0.0),Q_ARG(double,0.0));
 };
 auto click=[&](const QString& name){
   // Let Qt polish the real layout after canonical-model replacement. Sending
   // synthetic clicks outside the window would hide inaccessible controls.
   QTest::qWait(30);
   auto* b=item(w->contentItem(),name);
   if(!b||!b->isVisible()||!b->isEnabled()){qCritical()<<"UNAVAILABLE"<<name;return false;}
   const auto rect=b->mapRectToScene(QRectF(0,0,b->width(),b->height()));
   if(!QRectF(0,0,w->width(),w->height()).contains(rect))return false;
   QTest::mouseClick(w,Qt::LeftButton,Qt::NoModifier,rect.center().toPoint());return true;
 };
 auto first=project()["tracks"].toArray().first().toObject();
 if(!dispatch("select",first["clips"].toArray().first().toObject()["id"].toString())){fail("select sample");return;}
 projectWindow->requestActivate();
 if(!waitFor([&]{return projectWindow->isActive();})){fail("window focus");return;}
 const auto projectSize=projectWindow->size();
 QTest::keyClick(projectWindow,Qt::Key_F8);
 if(!w||w==projectWindow||w->transientParent()||w->modality()!=Qt::NonModal
    ||!waitFor([&]{return w->isVisible()&&w->isActive()&&projectWindow->isVisible();})){
    fail("independent non-modal console");return;
 }
 if(!waitFor([&]{auto* console=item(w->contentItem(),"trackMixConsole");return console && console->isVisible();})){fail("F8 console");return;}
 if(!waitFor([&](){return item(w->contentItem(),"addTrackEffect")!=nullptr;})){fail("real effect controls missing");return;}
 auto track=[&](){for(const auto& v:project()["tracks"].toArray())if(v.toObject()["id"].toString()==s->property("selected_track").toString())return v.toObject();return QJsonObject();};
 auto base=revision();
 if(!click("addTrackEffect")||revision()!=base+1||!settled()||track()["effects"].toArray().size()!=1){fail("add filter one command");return;}
 auto* field=item(w->contentItem(),"effectFirst_0");
 if(!field){fail("filter numeric editor");return;}
 field->setProperty("text","NaN");
 if(!click("applyEffect_0")||revision()!=base+1){fail("invalid effect modified document");return;}
 field->setProperty("text","600");
 if(!click("applyEffect_0")||revision()!=base+2||!settled()||track()["effects"].toArray().first().toObject()["program"].toObject()["cutoff_hz"].toDouble()!=600){fail("numeric effect commit");return;}
 if(!click("bypassEffect_0")||!settled()||!track()["effects"].toArray().first().toObject()["bypassed"].toBool()){fail("effect bypass");return;}
 if(!click("managerUndo")||!settled()||track()["effects"].toArray().first().toObject()["bypassed"].toBool()){fail("exact undo bypass");return;}
 auto* kind=item(w->contentItem(),"newEffectKind");if(!kind){fail("effect selector");return;}kind->setProperty("currentIndex",2);
 if(!click("addTrackEffect")||!settled()||track()["effects"].toArray().size()!=2){fail("delay add");return;}
 auto fx=track()["effects"].toArray();
 auto* feedback=item(w->contentItem(),"effectFirst_1");auto* delayMix=item(w->contentItem(),"effectFirst_0");
 if(!feedback||delayMix||feedback->property("text").toString()!="250"){fail("readable numeric values");return;}
 if(!w->grabWindow().save(screenshot+".rack.png")){fail("capture rack");return;}
 const auto size = w->size();
 const auto fxRevision=revision();
 auto visibleControl=[&](const QString& name){
   auto* b=item(w->contentItem(),name);
   if(!b||b->window()!=w||!b->isVisible()||!b->isEnabled())return false;
   const auto rect=b->mapRectToScene(b->boundingRect());
   for(auto* p=b->parentItem();p;p=p->parentItem())
     if(p->clip()&&!p->mapRectToScene(p->boundingRect()).contains(rect))return false;
   return QRectF(0,0,w->width(),w->height()).contains(rect);
 };
 QTest::keyClick(w,Qt::Key_F1);
 if(!waitFor([&]{return visibleControl("helpSearch")&&item(w->contentItem(),"helpSearch")->hasActiveFocus();})){
    fail("F1 search in mixer");return;
 }
 for(char letter:QByteArray("retirer"))QTest::keyClick(w,letter);
 auto* results=item(w->contentItem(),"helpResults");
 if(!results||results->property("count").toInt()!=1){fail("find insert removal in mixer help");return;}
 QTest::keyClick(w,Qt::Key_Escape);
 if(!waitFor([&]{return !w->property("externalDialogOpen").toBool();})||!w->isVisible()){fail("only help closes");return;}
 QTest::keyClick(w,Qt::Key_F5);
 if(!waitFor([&]{return visibleControl("fxClose");})||!click("fxClose")){fail("F5 editor on mixer");return;}
 QTest::keyClick(w,Qt::Key_F6);
 if(!waitFor([&]{return visibleControl("applyFxChain");})){fail("F6 on mixer");return;}
 QTest::keyClick(w,Qt::Key_Escape);
 if(!waitFor([&]{return !w->property("externalDialogOpen").toBool();})||!w->isVisible()){fail("only library closes");return;}
 w->resize(w->minimumSize());
 QTest::qWait(100);
 if(!w->property("insertsShown").toBool()&&!click("managerToggleRight")){fail("narrow rack tab");return;}
 QTest::qWait(100);
 auto* remove=item(w->contentItem(),"removeEffect_1");
 auto* accessible=remove?QAccessible::queryAccessibleInterface(remove):nullptr;
 if(!visibleControl("removeEffect_1")||remove->width()<84||remove->height()<32
    ||remove->property("glyph").toString()!="trash"||remove->property("quiet").toBool()
    ||!accessible||!accessible->text(QAccessible::Name).contains("Delay")
    ||!w->grabWindow().save(screenshot+".minimum.png")){fail("insert removal must remain visible and named on small screens");return;}
 remove->forceActiveFocus(Qt::TabFocusReason);
 QTest::keyClick(w,Qt::Key_Space);
 if(!settled()||track()["effects"].toArray()!=fx||revision()!=fxRevision){fail("space must never remove inserts");return;}
 if(s->property("playing").toBool())QTest::keyClick(w,Qt::Key_Space);
 if(!click("managerNextTrack")||!settled()||!click("managerPreviousTrack")||!settled()
    ||track()["effects"].toArray()!=fx){fail("next and previous strip preserve inserts");return;}
 QTest::keyClick(w,Qt::Key_F,Qt::ControlModifier);
 auto* search=item(w->contentItem(),"managerTrackSearch");
 if(!search||!waitFor([&]{return search->hasActiveFocus();})){fail("Ctrl+F in mixer");return;}
 QTest::keyClick(w,Qt::Key_D);
 QTest::keyClick(w,Qt::Key_Space);
 if(search->property("text").toString()!="d "){fail("space in a search field");return;}
 QTest::keyClick(w,Qt::Key_Escape);
 if(!w->isVisible()||!search->property("text").toString().isEmpty()){fail("Escape clears the mixer filter first");return;}
 if(!click("managerConsoleTab")||!waitFor([&]{return visibleControl("mixShowAll");})||projectWindow->size()!=projectSize
    ||!w->grabWindow().save(screenshot+".strips.png")||revision()!=fxRevision){fail("independent window sizing");return;}
 const auto channelId=track()["id"].toString();
 const auto delayId=fx.last().toObject()["id"].toString();
 const auto delayKey=channelId+"_"+delayId;
 if(!visibleControl("consoleMonitor")||!click("mixDensity")
    ||!waitFor([&]{return visibleControl("consoleStrip_"+channelId)
        &&visibleControl("consoleInsert_"+delayKey)&&visibleControl("consoleCenter_"+channelId)
        &&item(w->contentItem(),"consoleStrip_"+channelId)->width()<94;})){
    fail("minimum mixer size must keep inserts and pan reachable");return;
 }
 // Polling an unplugged device publishes null. Exercise both held frames
 // synchronously before the next audio poll can replace the test readings.
 const auto loud=project()["tracks"].toArray().last().toObject()["id"].toString();
 const auto oldMeters=s->property("meter_projection");
 auto frame=[&](int serial,double peak){
    const QJsonObject data{{"scope","console"},{"serial",QString::number(serial)},{"master",QJsonArray{peak,.2}},
        {"tracks",QJsonObject{{channelId,QJsonArray{.1,.2}},{loud,QJsonArray{.3,peak}}}}};
    s->setProperty("meter_projection",QString::fromUtf8(QJsonDocument(data).toJson()));
 };
 frame(1,1.3);
 frame(2,.5);
 auto* console=item(w->contentItem(),"trackMixConsole");
 auto* masterMeter=item(w->contentItem(),"consoleMaster");
 auto* loudMeter=item(w->contentItem(),"consoleMeter_"+loud);
 auto activate=[&](const QString& name){
    return visibleControl(name)&&QMetaObject::invokeMethod(item(w->contentItem(),name),"click",Qt::DirectConnection);
 };
 if(!console||!masterMeter||!loudMeter||!QMetaObject::invokeMethod(console,"scanPeaks",Qt::DirectConnection)
    ||console->property("peakId").toString()!=loud||console->property("overCount").toInt()!=1
    ||!masterMeter->property("overloaded").toBool()||!loudMeter->property("overloaded").toBool()){
    fail("held peak on final channel and master");return;
 }
 if(!activate("mixPeakTrack")||track()["id"].toString()!=loud){
    fail("jump to highest channel peak");return;
 }
 if(!activate("mixResetPeaks")||!console->property("peakId").toString().isEmpty()
    ||masterMeter->property("overloaded").toBool()||loudMeter->property("overloaded").toBool()){
    fail("global reset of channel and master peaks");return;
 }
 s->setProperty("meter_projection",oldMeters);
 if(!waitFor([&]{return visibleControl("consoleTrack_"+loud);})){fail("reveal highest channel");return;}
 item(w->contentItem(),"consoleTrack_"+loud)->forceActiveFocus(Qt::TabFocusReason);
 QTest::keyClick(w,Qt::Key_Home);
 if(!waitFor([&]{return track()["id"].toString()==channelId&&visibleControl("consoleInsert_"+delayKey);})
    ||!click("mixDensity")||revision()!=fxRevision){fail("keyboard recap does not edit the project");return;}
 QTest::keyClick(w,Qt::Key_F8);
 if(!waitFor([&]{return !w->isVisible()&&projectWindow->isActive();})){fail("F8 closes only the mixer");return;}
 QTest::keyClick(projectWindow,Qt::Key_F8);
 if(!waitFor([&]{return w->isActive()&&w->size()==w->minimumSize();})||revision()!=fxRevision){fail("restore mixer size");return;}
 qInfo()<<"MIX_WINDOW_PASS independent resize, F5/F6, F8, accessible remove, reopen without edit";
 w->resize(1100,700);
 QTest::qWait(100);
 if(!w->grabWindow().save(screenshot+".compact.png")||!click("selectEffect_0")||!click("selectEffect_1")){fail("compact rack");return;}
 w->resize(size);
 QTest::qWait(100);
 // Open the first effect on a different channel directly from its strip.
 const auto filterKey=channelId+"_"+fx.first().toObject()["id"].toString();
 if(!click("managerNextTrack")||!settled()||track()["id"].toString()==channelId
    ||!visibleControl("consoleInsert_"+filterKey)||!click("consoleInsert_"+filterKey)
    ||!waitFor([&]{return visibleControl("fxClose")&&visibleControl("fxSlot_0");})
    ||!item(w->contentItem(),"fxSlot_0")->property("highlighted").toBool()
    ||track()["id"].toString()!=channelId||!click("fxClose")||revision()!=fxRevision){
    fail("open the requested insert by id from an unselected strip");return;
 }
 if(!click("consoleBypass_"+delayKey)||!settled()||revision()!=fxRevision+1
    ||!track()["effects"].toArray().last().toObject()["bypassed"].toBool()
    ||!click("managerUndo")||!settled()||track()["effects"].toArray()!=fx){
    fail("bypass and undo from a strip");return;
 }
 const auto beforeLevels=track();
 const auto beforeDb=revision();
 auto* gain=item(w->contentItem(),"managerGainField");
 if(!gain||!click("managerGainUnit")){fail("gain unit switch");return;}
 gain->setProperty("text","15");
 if(visibleControl("managerApplyGain")||revision()!=beforeDb){fail("gain above +12.04 dB");return;}
 gain->setProperty("text","-6,0 dB");
 if(!click("managerApplyGain")||!settled()||revision()!=beforeDb+1
    ||std::abs(track()["gain"].toDouble()-std::pow(10.,-6./20.))>1.e-6
    ||!click("managerUndo")||!settled()||track()!=beforeLevels||!click("managerGainUnit")){
    fail("dB entry must preserve the linear gain on undo");return;
 }
 auto* pan=item(w->contentItem(),"managerPanField");
 if(!pan){fail("pan entry");return;}
 pan->setProperty("text","-0,75");
 if(!click("managerApplyPan")||!settled()||track()["pan"].toDouble()!=-.75
    ||!click("consoleCenter_"+channelId)||!settled()||track()["pan"].toDouble()!=0
    ||!click("managerUndo")||!settled()||track()["pan"].toDouble()!=-.75
    ||!click("managerUndo")||!settled()||track()!=beforeLevels){
    fail("pan centering and undo");return;
 }
 qInfo()<<"MIX_STRIPS_PASS direct editor, bypass, compact mode, peak hold/reset, keyboard, dB entry and center pan";
 if(!click("effectUp_1")||!settled()||track()["effects"].toArray().first().toObject()["id"]!=fx.last().toObject()["id"]){fail("ordered effect move");return;}
 if(!click("managerUndo")||!settled()||track()["effects"].toArray()!=fx){fail("undo effect order exact");return;}
 if(!click("removeEffect_1")||!settled()||track()["effects"].toArray().size()!=1){fail("remove delay");return;}
 if(!w->property("removedInsert").toString().contains("Delay")||!w->grabWindow().save(screenshot+".removed.png")){fail("removal feedback");return;}
 QTest::keyClick(w,Qt::Key_Z,Qt::ControlModifier);
 if(!settled()||track()["effects"].toArray()!=fx||!w->property("removedInsert").toString().isEmpty()){fail("undo effect removal exact");return;}
 if(!click("managerSolo")||!settled()||!track()["solo"].toBool()){fail("solo commit");return;}
 if(!dispatch("edit.undo")||!settled()||track()["solo"].toBool()){fail("undo solo");return;}
 if(!click("editTrackIdentity")){fail("edit identity");return;}
 auto* name=item(w->contentItem(),"trackNameField");auto* color=item(w->contentItem(),"trackColorField");
 if(!name||!color){fail("identity controls");return;}name->setProperty("text","Sample traité");color->setProperty("text","#aabbcc");
 if(!click("applyTrackIdentity")||!settled()||track()["name"].toString()!="Sample traité"){fail("rename/color");return;}
 const auto originalCount=project()["tracks"].toArray().size();const auto originalTrack=track();
 if(!click("duplicateTrack")||!settled()||project()["tracks"].toArray().size()!=originalCount+1||track()["id"]==originalTrack["id"]||track()["effects"].toArray().first().toObject()["id"]==originalTrack["effects"].toArray().first().toObject()["id"]){fail("independent track duplicate");return;}
 if(!click("removeTrack")||!settled()||project()["tracks"].toArray().size()!=originalCount){fail("remove independent duplicate");return;}
 const auto count=project()["tracks"].toArray().size();
 auto* create=item(w->contentItem(),"createAudioTrack");if(!create){fail("audio creation button");return;}
 const auto playing=s->property("playing");create->forceActiveFocus(Qt::TabFocusReason);QTest::keyClick(w,Qt::Key_Return);
 if(s->property("playing")!=playing||!settled()||project()["tracks"].toArray().size()!=count+1||!track()["clips"].toArray().isEmpty()){fail("empty audio track creation/selection");return;}
 const auto chosen=s->property("selected_track").toString();
 QJsonObject importTarget{{"session",project()["session"]},{"track",chosen},{"source",project()["dir"].toString()+"/"+first["clips"].toArray().first().toObject()["asset"].toString()},{"start",8.0}};
 auto request=QString::fromUtf8(QJsonDocument(importTarget).toJson(QJsonDocument::Compact));
 if(!dispatch("track.importAudio",request)||!dispatch("select",first["clips"].toArray().first().toObject()["id"].toString())||!settled()||s->property("selected_track").toString()!=chosen||track()["clips"].toArray().size()!=1||track()["clips"].toArray().first().toObject()["start"].toDouble()!=8.0){fail("WAV import target moved with selection");return;}
 if(!click("removeTrack")||!settled()||project()["tracks"].toArray().size()!=count){fail("imported track removal");return;}
 if(!dispatch("edit.undo")||!settled()||project()["tracks"].toArray().size()!=count+1){fail("undo removal");return;}
 if(!dispatch("edit.redo")||!settled()){fail("redo removal");return;}
 if(!dispatch("select",first["clips"].toArray().first().toObject()["id"].toString())){fail("restore sample selection");return;}
 if(!click("isolateSample")||!settled()||project()["tracks"].toArray().size()!=count+1){fail("isolate sample");return;}
 if(track()["effects"].toArray().size()!=2){fail("isolation lost effects");return;}
 if(!w->grabWindow().save(screenshot)){fail("capture");return;}
 // A bus is one edit, even for multiple inputs. It has its own inserts.
 const auto sources=project()["tracks"].toArray();
 const auto beforeBatch=revision();
 if(!click("sharedChannelButton")||!click("sharedSelectSources")
    ||!w->grabWindow().save(screenshot+".route.png")||!click("sharedApply")||!settled()
    ||track()["kind"]!="Bus"||revision()!=beforeBatch+1){fail("shared mixer strip");return;}
 const auto busId=track()["id"].toString();
 auto connected=[&](){
   int n=0;
   for(const auto& v:project()["tracks"].toArray())if(v.toObject()["output"].toString()==busId)++n;
   return n;
 };
 const int batchCount=connected();
 if(batchCount<2||!click("managerUndo")||!settled()||project()["tracks"].toArray()!=sources
    ||!dispatch("edit.redo")||!settled()||connected()!=batchCount){fail("atomic multi-input undo redo");return;}
 if(!click("mixShowBuses") || !click("consoleFx_"+busId) || !click("addTrackEffect")||!settled()
    ||track()["effects"].toArray().size()!=1||!click("mixInputs")
    ||!click("sharedInput_"+first["id"].toString())||!click("sharedApply")||!settled()
    ||connected()!=batchCount-1||!click("managerUndo")||!settled()||connected()!=batchCount){
    fail("bus effects and input disconnect");return;
 }
 if(!click("mixShowAll")||!click("managerToggleRight")){fail("expand console");return;}
 QTest::qWait(100);
 if(!w->grabWindow().save(screenshot+".console.png")){fail("console capture");return;}
 const auto saved=project()["tracks"].toArray();
 if(!dispatch("project.save")||!settled()||s->property("dirty").toBool()){fail("durable save");return;}
 const auto directory=project()["dir"].toString();
 if(!dispatch("project.open",directory)||!settled()||project()["tracks"].toArray()!=saved){fail("reopen canonical track+effects");return;}
 const auto output=screenshot+".effects.wav";
 if(!dispatch("project.export",output)||!waitFor([&](){return !s->property("export_active").toBool()&&!s->property("busy").toBool();})||QFileInfo(output).size()<44){fail("real WAV export");return;}
 qInfo()<<"SHARED_MIXER_PASS: F8, summing bus, multi-source main routing, shared insert, single-step disconnect/undo, save, reopen, WAV export";
 qInfo()<<"TRACK_FX_SMOKE_PASS: sample select, manager native controls, filter numeric/rejection/bypass/undo, delay/order/removal/undo, solo, identity, independent duplicate, keyboard empty audio track/import captured target/delete/undo/redo, isolate with independent inserts, durable save/reopen, real engine WAV; capture"<<screenshot;
 QCoreApplication::exit(0);
}
