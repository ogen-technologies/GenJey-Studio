#include "smoke_windows.h"
#define QT_GUI_LIB
#include "mix_fx_smoke.h"
#include <QQuickItem>
#include <QTest>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QElapsedTimer>
#include <QCoreApplication>
#include <QImage>
#include <QFileInfo>
#include <QAccessible>
#include <QDebug>
#include <functional>
#include <cmath>
static QQuickItem* item(QQuickItem* p,const QString& n){if(p->objectName()==n)return p;for(auto* c:p->childItems())if(auto* r=item(c,n))return r;return nullptr;}
static bool waitFor(const std::function<bool()>& f){QElapsedTimer t;t.start();while(t.elapsed()<6000){if(f())return true;QTest::qWait(10);}return f();}
void runStudioMixFxSmoke(QQuickWindow* w,QObject* s,const QString& shot){
    const SmokeWindows views(w);
 auto fail=[&](const char* m){qCritical()<<"MIX_FX_SMOKE_FAIL:"<<m;views.current()->grabWindow().save(shot+".failure.png");QCoreApplication::exit(3);};
 auto project=[&](){return QJsonDocument::fromJson(s->property("projection").toString().toUtf8()).object();};
 auto settled=[&](){return waitFor([&](){return !s->property("busy").toBool();});};
 auto dispatch=[&](const QString& id,const QString& target=QString()){return QMetaObject::invokeMethod(s,"dispatch",Qt::DirectConnection,Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,0.0),Q_ARG(double,0.0));};
 auto click=[&](const QString& name){QTest::qWait(30);auto* surface=views.current();auto* b=item(surface->contentItem(),name);if(!b||!b->isVisible()||!b->isEnabled())return false;auto rect=b->mapRectToScene(QRectF(0,0,b->width(),b->height()));if(!QRectF(0,0,surface->width(),surface->height()).contains(rect))return false;for(auto* parent=b->parentItem();parent;parent=parent->parentItem()){if(parent->clip()&&!parent->mapRectToScene(QRectF(0,0,parent->width(),parent->height())).contains(rect)){qCritical()<<"MIX_FX_CONTROL_CLIPPED"<<name<<rect<<parent->objectName();return false;}}QTest::mouseClick(surface,Qt::LeftButton,Qt::NoModifier,rect.center().toPoint());return true;};
 auto track=[&](){for(const auto& v:project()["tracks"].toArray())if(v.toObject()["id"].toString()==s->property("selected_track").toString())return v.toObject();return QJsonObject();};
 auto set=[&](const QString& n,const QVariant& v){auto* p=item(views.current()->contentItem(),n);return p&&p->setProperty("text",v);};
 auto first=project()["tracks"].toArray().first().toObject();
 if(!dispatch("select",first["clips"].toArray().first().toObject()["id"].toString())||!click("trackManagerButton")){fail("select/open native manager");return;}
 auto* kind=item(views.current()->contentItem(),"newEffectKind");if(!kind){fail("effect kinds missing");return;}
 kind->setProperty("currentIndex",3);if(!click("addTrackEffect")||!settled()){fail("add EQ");return;}
 auto enterEq=[&](const QString& name, const QByteArray& text) {
     if (!click(name)) return false;
     auto* surface=views.current();
     QTest::keyClick(surface,Qt::Key_A,Qt::ControlModifier);
     for (char c : text) QTest::keyClick(surface,c);
     QTest::keyClick(surface,Qt::Key_Return);
     return settled();
 };
 auto eq=[&]{return track()["effects"].toArray().at(0).toObject()["program"].toObject();};
 if (!enterEq("eqFrequency","120") || !enterEq("eqQ","1,2") || !enterEq("eqGain","-6")
     || eq()["frequency_hz"].toDouble()!=120 || std::abs(eq()["q"].toDouble()-1.2)>1e-5
     || eq()["gain_db"].toDouble()!=-6) {fail("EQ numeric parameters");return;}
 if (!click("eqAdd") || !settled() || !enterEq("eqGain","3")
     || eq()["bands"].toArray().at(1).toObject()["gain_db"].toDouble()!=3
     || eq()["bands"].toArray().at(0).toObject()["gain_db"].toDouble()!=-6
     || !views.current()->grabWindow().save(shot+".equalizer.png")) {
     fail("EQ persistent selection and multiband editing");return;
 }
 const bool live=qEnvironmentVariableIsSet("STUDIO_TEST_GRAPH_AUDIO");
 auto gesture=[&]{return QJsonDocument::fromJson(s->property("gesture_projection").toString().toUtf8()).object();};
 auto fullGraph=[&](auto&& self,QQuickItem* parent,const QString& name)->QQuickItem* {
     if (!parent->isVisible()) return nullptr;
     if (parent->objectName()==name && !parent->property("compact").toBool()) return parent;
     for (auto* child : parent->childItems()) if(auto* hit=self(self,child,name)) return hit;
     return nullptr;
 };
 auto playback=[&](bool start) {
     if (start && !waitFor([&]{return gesture()["ready"].toBool();})) return false;
     return dispatch("transport.space") && waitFor([&]{
         return s->property("playing").toBool()==start && (!start || gesture()["previewReady"].toBool());
     });
 };
 if (live) {
     auto* surface=views.current();
     const auto old=project()["revision"].toString();
     if (!playback(true) || !waitFor([&]{
         auto* layer=item(surface->contentItem(),"eqSpectrum");
         return layer && layer->isVisible();
     }) || !click("editEffect_0")) {
         qCritical()<<s->property("status")<<gesture();fail("live mixer spectrum");return;
     }
     QTest::qWait(120);
     auto* graph=fullGraph(fullGraph,surface->contentItem(),"eqGraph");
     if (!graph || !waitFor([&]{auto* layer=item(graph,"eqSpectrum");return layer && layer->isVisible();})
         || !surface->grabWindow().save(shot+".spectrum.png")) {
         fail("spectrum in the full editor");return;
     }
     auto* monitor=w->findChild<QQuickWindow*>("masterMonitor");
     if (!monitor) {fail("master window missing");return;}
     QTest::keyClick(surface,Qt::Key_F9);
     auto control=[&](const QString& name){return item(monitor->contentItem(),name);};
     auto press=[&](const QString& name){
         auto* b=control(name);
         if (!b || !b->isVisible() || !b->isEnabled()) return false;
         QTest::mouseClick(monitor,Qt::LeftButton,Qt::NoModifier,
             b->mapToScene({b->width()/2,b->height()/2}).toPoint());
         return true;
     };
     if (!waitFor([&]{return monitor->isVisible() && monitor->property("hasMomentary").toBool();})
         || !press("monitorHold") || !monitor->property("frozen").toBool()
         || !press("monitorMono") || !monitor->property("mono").toBool()) {
         fail("master loudness, freeze and mono");return;
     }
     QTest::mouseMove(monitor,QPoint(monitor->width()/2,20));
     QTest::qWait(160);
     if (!monitor->grabWindow().save(shot+".monitor.png") || !press("monitorReset")
         || monitor->property("frozen").toBool() || !press("monitorClose")
         || monitor->isVisible() || monitor->property("mono").toBool()
         || project()["revision"].toString()!=old || !s->property("playing").toBool()) {
         fail("master reset, close and unchanged transport");return;
     }
     qInfo()<<"MASTER_MONITOR_PASS F9, stereo analysis, hold, mono audition, reset and close";
     surface->requestActivate();
     QTest::qWait(60);
     auto* plot=item(graph,"eqPlot");
     if (!plot) {fail("EQ hit surface");return;}
     auto pt=plot->mapToScene(QPointF(.38*plot->width(),.36*plot->height())).toPoint();
     QTest::mousePress(surface,Qt::LeftButton,Qt::NoModifier,pt);
     QTest::mouseMove(surface,pt+QPoint(28,0),30);
     if (!waitFor([&]{return !gesture()["previewToken"].toString().isEmpty();})
         || project()["revision"].toString()!=old) {
         qCritical()<<s->property("status")<<gesture();fail("live new EQ point");return;
     }
     QTest::keyClick(surface,Qt::Key_Escape);
     QTest::mouseRelease(surface,Qt::LeftButton,Qt::NoModifier,pt+QPoint(28,0));
     if (!waitFor([&]{return gesture()["previewToken"].toString().isEmpty();})
         || project()["revision"].toString()!=old || !playback(false) || !click("fxClose")) {
         fail("cancel live EQ drag");return;
     }
     qInfo()<<"EQ_SPECTRUM_PREVIEW_PASS";
 }
 kind->setProperty("currentIndex",4);if(!click("addTrackEffect")||!settled()){fail("add compressor");return;}
 if(!set("effectLookahead_1","5")||!set("effectAttack_1","0.5")||!set("effectRelease_1","90")||!set("effectFirst_1","-36")||!click("applyEffect_1")||!settled()){fail("compressor numeric controls inside window");return;}
 auto* detector=item(views.current()->contentItem(),"effectDetector_1");auto* tap=item(views.current()->contentItem(),"effectDetectorTap_1");if(!detector||!tap){fail("detector/tap controls missing");return;}
 detector->setProperty("currentIndex",1);tap->setProperty("currentIndex",0);
 if(!set("effectDetectorGain_1","0.8")||!click("applySidechain_1")||!settled()){fail("detector connection");return;}
 auto effects=track()["effects"].toArray();auto comp=effects[1].toObject();
 if(comp["sidechain"].toObject()["source"].toString().isEmpty()||comp["program"].toObject()["lookahead_ms"].toDouble()!=5||comp["sidechain"].toObject()["tap"].toString()!="PreFader"){
  const auto* currentDetector=item(views.current()->contentItem(),"effectDetector_1");
  const auto* currentTap=item(views.current()->contentItem(),"effectDetectorTap_1");
  qCritical()<<"MIX_FX_CANONICAL_DIAGNOSTIC"<<comp<<"detector index"<<(currentDetector ? currentDetector->property("currentIndex") : QVariant())<<"tap index"<<(currentTap ? currentTap->property("currentIndex") : QVariant())<<"status"<<s->property("status");
  fail("canonical detector/lookahead");return;
 }
 auto* accessible=QAccessible::queryAccessibleInterface(item(views.current()->contentItem(),"applySidechain_1"));if(!accessible||accessible->text(QAccessible::Name).isEmpty()){fail("detector accessible name");return;}
 if(!click("managerUndo")||!settled()||!track()["effects"].toArray()[1].toObject()["sidechain"].toObject()["source"].toString().isEmpty()){fail("undo detector exact");return;}
 if(!click("managerRedo")||!settled()||track()["effects"].toArray()[1].toObject()!=comp){fail("redo detector exact");return;}
 if(!click("bypassEffect_1")||!settled()||!track()["effects"].toArray()[1].toObject()["bypassed"].toBool()||!click("managerUndo")||!settled()){fail("bypass/undo compressor");return;}
 if(!views.current()->grabWindow().save(shot)){fail("real capture");return;}
 if (live) {
     if (!click("editEffect_1") || !playback(true)) {fail("play compressor");return;}
     auto* surface=views.current();
     QTest::mouseMove(surface, QPoint(19,19));
     auto* graph=fullGraph(fullGraph,surface->contentItem(),"compressorGraph");
     if (!graph || !waitFor([&]{
         return graph->property("metered").toBool() && graph->property("detectorDb").toDouble()>-36
                && graph->property("reductionDb").toDouble()>0.2;
     }) || !surface->grabWindow().save(shot+".reduction.png") || !playback(false)
         || graph->property("metered").toBool() || graph->property("detecting").toBool()
         || !click("fxRelease_4") || !settled()
         || track()["effects"].toArray().at(1).toObject()["program"].toObject()["release_ms"].toDouble()<=90
         || !dispatch("edit.undo") || !settled() || track()["effects"].toArray().at(1).toObject()!=comp
         || !click("fxClose")) {
         qCritical()<<s->property("status")<<gesture();fail("live compressor, sidechain and release preset");return;
     }
     qInfo()<<"COMPRESSOR_METER_PASS";
 }
 kind->setProperty("currentIndex",5);if(!click("addTrackEffect")||!settled()||track()["effects"].toArray()[2].toObject()["program"].toObject()["kind"].toString()!="Reverb2"){fail("add real reverb");return;}
 auto saved=project()["tracks"].toArray();
 if(!dispatch("project.save")||!settled()||s->property("dirty").toBool()){fail("durable save");return;}
 auto dir=project()["dir"].toString();if(!dispatch("project.open",dir)||!settled()||project()["tracks"].toArray()!=saved){fail("reopen exact effects and detector");return;}
 auto out=shot+".mix.wav";if(!dispatch("project.export",out)||!waitFor([&](){return !s->property("export_active").toBool()&&!s->property("busy").toBool();})||QFileInfo(out).size()<44){fail("real WAV export");return;}
 qInfo()<<"MIX_FX_SMOKE_PASS: actual Qt EQ numeric, compressor attack/release/lookahead, separate detector/tap/gain, accessible name, one-step undo/redo, bypass, reverb, durable save/reopen, same-engine WAV export; screenshot"<<shot;
 QCoreApplication::exit(0);
}
