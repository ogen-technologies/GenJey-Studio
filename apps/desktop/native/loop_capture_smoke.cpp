#define QT_GUI_LIB
#include "loop_capture_smoke.h"
#include <QQuickItem>
#include <QTest>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QElapsedTimer>
#include <QCoreApplication>
#include <QAccessible>
#include <QFileInfo>
#include <QFile>
#include <QDebug>
#include <functional>
// Real Qt interactions and controller projections; no project/DSP logic here.
static QQuickItem* item(QQuickItem* p,const QString& name) {
 if(p->objectName()==name)return p;
 for(auto* c:p->childItems())if(auto* r=item(c,name))return r;
 return nullptr;
}
static bool until(const std::function<bool()>& f) {
 QElapsedTimer t;t.start();
 while(t.elapsed()<8000){if(f())return true;QTest::qWait(10);}
 return f();
}
void runStudioLoopCaptureSmoke(QQuickWindow* w,QObject* s,const QString& shot) {
 auto state=[&](){return QJsonDocument::fromJson(s->property("capture_projection").toString().toUtf8()).object();};
 auto project=[&](){return QJsonDocument::fromJson(s->property("projection").toString().toUtf8()).object();};
 auto detail=[&](){return QJsonDocument::fromJson(s->property("selected_clip_projection").toString().toUtf8()).object();};
 auto fail=[&](const char* m){qCritical()<<"LOOP_CAPTURE_UI_FAIL:"<<m<<s->property("status")<<state()<<detail();QCoreApplication::exit(3);};
 auto dispatch=[&](QString id,QString target=QString()){return QMetaObject::invokeMethod(s,"dispatch",Qt::DirectConnection,Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,0.),Q_ARG(double,0.));};
 auto click=[&](QString name){QTest::qWait(30);auto* b=item(w->contentItem(),name);if(!b||!b->isVisible()||!b->isEnabled())return false;auto r=b->mapRectToScene(QRectF(0,0,b->width(),b->height()));if(!QRectF(0,0,w->width(),w->height()).contains(r))return false;QTest::mouseClick(w,Qt::LeftButton,Qt::NoModifier,r.center().toPoint());return true;};
 if(!until([&](){return state()["audioReady"].toBool();})||project()["tracks"].toArray().size()!=1||project()["clipList"].toArray().size()!=1){fail("short canonical project and actual audio owner ready");return;}
 if(qEnvironmentVariableIsSet("STUDIO_METRONOME_UI")) {
  const auto revision=project()["revision"].toString().toULongLong();
  const auto clips=project()["clipList"].toArray();
  if(!click("clockButton")){fail("clock panel reachable at tested DPI");return;}
  auto* n=item(w->contentItem(),"clockNumerator");auto* d=item(w->contentItem(),"clockDenominator");
  if(!n||!d){fail("native numeric meter controls");return;}
  n->setProperty("value",7);d->setProperty("currentIndex",3);
  if(!click("clockApplyMeter")||!until([&](){return !s->property("busy").toBool()&&state()["audioReady"].toBool()&&project()["signature"].toString()=="7/8";})){fail("7/8 command and actual plan adoption");return;}
  if(project()["revision"].toString().toULongLong()!=revision+1||project()["clipList"].toArray()!=clips){fail("one meter transaction preserves clip content");return;}
  auto* meterButton=item(w->contentItem(),"clockApplyMeter");meterButton->forceActiveFocus(Qt::TabFocusReason);
  QTest::keyClick(w,Qt::Key_Z,Qt::ControlModifier);QTest::keyClick(w,Qt::Key_P,Qt::ControlModifier);QTest::qWait(80);
  auto* search=item(w->contentItem(),"commandSearch");
  if(project()["revision"].toString().toULongLong()!=revision+1||(search&&search->isVisible())){fail("modal focus blocks project undo and palette shortcuts");return;}
  if(!click("clockToggle")||!until([&](){return state()["clock"].toObject()["enabled"].toBool();})){fail("clock enable only after native ACK");return;}
  auto* level=item(w->contentItem(),"clockLevel");if(!level){fail("numeric click level");return;}level->setProperty("text","35");
  if(!click("clockApplyLevel")||!until([&](){return state()["clock"].toObject()["levelMilli"].toInt()==350;})){fail("level applied by callback");return;}
  auto* toggle=item(w->contentItem(),"clockToggle");auto* semantic=QAccessible::queryAccessibleInterface(toggle);
  if(!semantic||semantic->text(QAccessible::Name).isEmpty()||project()["revision"].toString().toULongLong()!=revision+1||!w->grabWindow().save(shot+".clock.png")){fail("semantic listen controls without project edit");return;}
  auto* panel=w->findChild<QObject*>("clockDialog");
  if(!panel||!QMetaObject::invokeMethod(panel,"close")||!until([&](){return !panel->property("visible").toBool();})){fail("close clock modal before capture");return;}
 }
 if(!click("captureButton")||!click("captureDiscover")||!until([&](){return state()["ports"].toArray().size()==2;})){fail("open and discover real panel");return;}
 auto* channel=item(w->contentItem(),"captureChannels");if(!channel){fail("channel selector");return;}channel->setProperty("currentIndex",2);
 for(const auto& name:{QString("captureLeft"),QString("captureRight"),QString("captureTarget")}){
  auto* n=item(w->contentItem(),name);
  if(!n||!until([&](){return n->property("count").toInt()>0;})){fail("selectors ready");return;}
  const int chosen=name=="captureRight"?1:0;
  n->setProperty("currentIndex",chosen);QMetaObject::invokeMethod(n,"activated",Qt::DirectConnection,Q_ARG(int,chosen));
 }
 if(!click("captureLoop")||!until([&](){return state()["looping"].toBool();})||state()["loopRange"].toObject()["start"].toString()!="0"||state()["loopRange"].toObject()["end"].toString()!="960"){fail("loop bounds acknowledged by actual engine");return;}
 auto* loopButton=item(w->contentItem(),"captureLoop");auto* semantic=QAccessible::queryAccessibleInterface(loopButton);
 if(!semantic||semantic->text(QAccessible::Name).isEmpty()){fail("semantic loop command");return;}
 if(!click("captureMonitor")||!until([&](){return state()["monitor"].isObject();})||!click("capturePlay")||!until([&](){return state()["canRecord"].toBool();})){fail("monitor and play before loop capture");return;}
 const auto before=project()["revision"].toString().toULongLong();
 if(!click("captureStart")||!until([&](){return state()["captured"].toInt()>=4096;})){fail("raw multi-pass capture");return;}
 if(!state()["active"].toBool()||!w->grabWindow().save(shot)||!click("captureStop")||!until([&](){return !s->property("busy").toBool()&&!state()["active"].toBool();})){fail("drain durable loops and publish media");return;}
 auto terminal=state()["lastTerminal"].toObject();
 if(terminal["reason"].toString()!="UserStop"||terminal["durableFrames"].toInt()<4096||terminal["lostFrames"].isDouble()||project()["revision"].toString().toULongLong()!=before+1||project()["clipList"].toArray().size()!=2){fail("terminal and one atomic capture transaction");return;}
 const auto comp=detail()["comp"].toObject();const auto lanes=comp["lanes"].toArray();const auto regions=comp["regions"].toArray();
 if(lanes.isEmpty()){fail("recorded comp lanes missing");return;}
 QString selected;qulonglong sourceEnd=0;const QJsonValue rawAsset=lanes.first().toObject().value("asset");
 for(const auto& v:lanes){const auto lane=v.toObject();const auto len=lane["sourceLength"].toString().toULongLong();if(lane["sourceOffset"].toString().toULongLong()!=sourceEnd||lane["asset"]!=rawAsset){fail("continuous immutable raw source offsets");return;}sourceEnd+=len;if(lane["destinationStart"].toString()=="0"&&len==960)selected=lane["id"].toString();}
 if(lanes.size()<4||comp["length"].toString()!="960"||selected.isEmpty()||regions.size()!=1||regions.first().toObject()["lane"].toString()!=selected||sourceEnd!=qulonglong(terminal["durableFrames"].toInt())){fail("latest complete take chosen without losing partial passes");return;}
 auto* dialog=w->findChild<QObject*>("captureDialog");
 if(!dialog||!QMetaObject::invokeMethod(dialog,"close")||!until([&](){return !dialog->property("visible").toBool();})){fail("capture modal fully closed before comp editor");return;}
 if(!click("takeEditorButton")||!until([&](){return item(w->contentItem(),"compLane_0")!=nullptr;})){fail("recorded takes immediately editable in real comp panel");return;}
 if(!w->grabWindow().save(shot+".takes.png")){fail("take editor evidence");return;}
 auto* takesDialog=w->findChild<QObject*>("takeEditor");
 if(!takesDialog||!QMetaObject::invokeMethod(takesDialog,"close")||!until([&](){return !takesDialog->property("visible").toBool();})){fail("take modal closed before undo");return;}
 if(!dispatch("edit.undo")||!until([&](){return !s->property("busy").toBool();})||project()["clipList"].toArray().size()!=1||!dispatch("edit.redo")||!until([&](){return !s->property("busy").toBool();})||project()["clipList"].toArray().size()!=2){fail("one-step undo and redo all passes");return;}
 const auto tracks=project()["tracks"].toArray();const auto dir=project()["dir"].toString();const auto out=shot+".loop.wav";
 QByteArray listeningExport;
 if(qEnvironmentVariableIsSet("STUDIO_METRONOME_UI")) {
  const auto path=shot+".clock.wav";
  if(!state()["clock"].toObject()["enabled"].toBool()||QFileInfo::exists(path)||!dispatch("project.export",path)||!until([&](){return !s->property("busy").toBool()&&!s->property("export_active").toBool();})||s->property("export_progress").toDouble()!=1.0){fail("offline export while live click enabled");return;}
  QFile file(path);if(!file.open(QIODevice::ReadOnly)){fail("listen-on export readable");return;}listeningExport=file.readAll();
 }
 if(QFileInfo::exists(out)||!dispatch("project.save")||!until([&](){return !s->property("busy").toBool()&&!s->property("dirty").toBool();})||!dispatch("project.open",dir)||!until([&](){return !s->property("busy").toBool();})||project()["tracks"].toArray()!=tracks||!dispatch("project.export",out)||!until([&](){return !s->property("busy").toBool()&&!s->property("export_active").toBool();})||QFileInfo(out).size()<44||s->property("export_progress").toDouble()!=1.0){fail("durable reopen and common engine export");return;}
 if(!listeningExport.isEmpty()) { QFile file(out);if(!file.open(QIODevice::ReadOnly)||file.readAll()!=listeningExport||state()["clock"].toObject()["enabled"].toBool()||project()["signature"].toString()!="7/8"){fail("reopen retains meter, resets listening and export is bit exact");return;}
  qInfo()<<"METRONOME_UI_PASS: actual Qt 7/8, numeric level, semantic controls and modal shortcuts, native clock ACK during loop capture, live-enabled offline export bit exact to reopened listening-off export; no hardware qualification";
 }
 qInfo()<<"LOOP_CAPTURE_UI_PASS: real Qt loop/ports/monitor/play/record, bounded duplex ABI fixture, continuous raw media and partial takes, latest complete comp, accessible controls, one undo/redo, save/reopen/export; no hardware qualification";
 QCoreApplication::exit(0);
}
