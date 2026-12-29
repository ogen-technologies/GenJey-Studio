#include "smoke_windows.h"
#define QT_GUI_LIB
#include "routing_smoke.h"
#include <QQuickItem>
#include <QTest>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QElapsedTimer>
#include <QCoreApplication>
#include <QFileInfo>
#include <QDebug>
#include <QAccessible>
#include <QSignalSpy>
#include <functional>
static QQuickItem* item(QQuickItem* p,const QString& n){if(p->objectName()==n)return p;for(auto* c:p->childItems())if(auto* r=item(c,n))return r;return nullptr;}
static bool await(const std::function<bool()>& f){QElapsedTimer t;t.start();while(t.elapsed()<6000){if(f())return true;QTest::qWait(10);}return f();}
void runStudioRoutingSmoke(QQuickWindow* w,QObject* s,const QString& shot){
    const SmokeWindows views(w);
 auto fail=[](const char* msg){qCritical()<<"ROUTING_SMOKE_FAIL:"<<msg;QCoreApplication::exit(3);};
 auto project=[&](){return QJsonDocument::fromJson(s->property("projection").toString().toUtf8()).object();};
 auto revision=[&](){return project()["revision"].toString().toULongLong();};
 auto settled=[&](){return await([&](){return !s->property("busy").toBool();});};
 auto dispatch=[&](const QString& id,const QString& target=QString()){return QMetaObject::invokeMethod(s,"dispatch",Qt::DirectConnection,Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,0.),Q_ARG(double,0.));};
 auto track=[&](const QString& id){for(const auto& v:project()["tracks"].toArray())if(v.toObject()["id"].toString()==id)return v.toObject();return QJsonObject();};
 auto select=[&](const QString& id){QJsonObject p{{"session",project()["session"]},{"track",id}};if(!dispatch("track.select",QString::fromUtf8(QJsonDocument(p).toJson(QJsonDocument::Compact))))return false;return await([&](){if(s->property("selected_track").toString()!=id)return false;auto* output=item(views.current()->contentItem(),"routingOutput");if(!output||!output->isVisible())return true;int expected=1;for(const auto& v:project()["tracks"].toArray()){const auto t=v.toObject();if(t["kind"].toString()=="Bus"&&t["id"].toString()!=id)++expected;}return output->property("count").toInt()==expected;});};
 auto click=[&](const QString& n){QTest::qWait(30);auto* surface=views.current();auto* b=item(surface->contentItem(),n);if(!b||!b->isVisible()||!b->isEnabled()){qCritical()<<"ROUTING_CONTROL_UNAVAILABLE"<<n;return false;}auto rect=b->mapRectToScene(QRectF(0,0,b->width(),b->height()));if(!QRectF(0,0,surface->width(),surface->height()).contains(rect)){qCritical()<<"ROUTING_CONTROL_OUTSIDE"<<n<<rect;return false;}QSignalSpy pressed(b,SIGNAL(pressed()));QSignalSpy released(b,SIGNAL(released()));QSignalSpy clicked(b,SIGNAL(clicked()));QTest::mouseClick(surface,Qt::LeftButton,Qt::NoModifier,rect.center().toPoint());if(clicked.isEmpty()){qCritical()<<"ROUTING_CLICK_NOT_RECEIVED"<<n<<rect<<"pressed"<<pressed.size()<<"released"<<released.size()<<"activeFocus"<<b->hasActiveFocus()<<"windowActive"<<surface->isActive();surface->grabWindow().save(shot+".failure.png");return false;}return true;};
 auto choose=[&](const QString& n,int index){if(!await([&](){auto* b=item(views.current()->contentItem(),n);return b&&b->property("count").toInt()>index;}))return false;auto* b=item(views.current()->contentItem(),n);if(!b||!b->setProperty("currentIndex",index))return false;QTest::qWait(30);b=item(views.current()->contentItem(),n);if(!b||b->property("currentIndex").toInt()!=index){qCritical()<<"ROUTING_SELECTION_NOT_READY"<<n<<index<<s->property("selected_track");return false;}return true;};
 auto chooseOutput=[&](const QString& destination){int index=-1;if(!await([&](){auto* b=item(views.current()->contentItem(),"routingOutput");if(!b)return false;const auto model=b->property("model").toList();if(model.size()!=b->property("count").toInt())return false;for(int n=0;n<model.size();++n)if(model[n].toMap().value("id").toString()==destination){index=n;return true;}return false;}))return false;if(!choose("routingOutput",index))return false;auto* b=item(views.current()->contentItem(),"routingOutput");if(!b)return false;const auto model=b->property("model").toList();const int selected=b->property("currentIndex").toInt();return selected>=0&&selected<model.size()&&model[selected].toMap().value("id").toString()==destination;};
 const auto first=project()["tracks"].toArray().first().toObject();const auto source=first["id"].toString();
 if(!dispatch("select",first["clips"].toArray().first().toObject()["id"].toString())||!click("trackManagerButton")||!click("createBusTrack")||!settled()){fail("create bus through native button");return;}
 const auto bus=s->property("selected_track").toString();if(track(bus)["kind"].toString()!="Bus"){fail("bus model identity");return;}
 if(!click("routingManagerButton")||!await([&]{
    auto* dialog=w->findChild<QObject*>("routingManager");
    auto* b=item(views.current()->contentItem(),"routingApplyOutput");
    return dialog&&dialog->property("opened").toBool()&&views.mixer&&views.mixer->isVisible()
        &&b&&b->isVisible()&&b->window()==views.mixer;
 })){fail("routing stays on the mixer screen");return;}
 const auto originalSize=views.mixer->size();
 views.mixer->resize(views.mixer->minimumSize());
 QTest::qWait(70);
 const bool selectedSource=select(source);const bool selectedDestination=selectedSource&&chooseOutput(bus);const bool clickedOutput=selectedDestination&&click("routingApplyOutput");if(!selectedSource||!selectedDestination||!clickedOutput||!settled()||track(source)["output"].toString()!=bus){auto* routing=w->findChild<QObject*>("routingManager");auto* output=item(views.current()->contentItem(),"routingOutput");qCritical()<<"ROUTING_STAGE"<<selectedSource<<selectedDestination<<clickedOutput<<routing->property("selectedTrack")<<output->property("count")<<output->property("currentIndex");qCritical()<<"ROUTING_DESTINATION_DEBUG"<<source<<bus<<track(source)["output"]<<s->property("selected_track")<<s->property("status");fail("connect source main to bus");return;}
 if(!click("routingAddSend")||!settled()||track(source)["sends"].toArray().size()!=1){fail("real send creation");return;}
 auto* gain=item(views.current()->contentItem(),"sendGain_0");if(!gain){fail("send numerical editor");return;}gain->setProperty("text","0,5");
 if(!choose("sendTap_0",1)||!click("routingApplySend_0")||!settled()||track(source)["sends"].toArray().first().toObject()["gain"].toDouble()!=0.5||track(source)["sends"].toArray().first().toObject()["tap"].toString()!="PreFader"){fail("pre fader send numeric apply");return;}
 if(!views.mixer->grabWindow().save(shot+".minimum.png")){fail("compact routing");return;}
 views.mixer->resize(originalSize);
 QTest::qWait(70);
 const auto edited=track(source)["sends"].toArray();
 if(!click("routingRemoveSend_0")||!settled()||!track(source)["sends"].toArray().isEmpty()||!click("routingUndo")||!settled()||track(source)["sends"].toArray()!=edited){fail("send removal exact undo");return;}
 if(!select(bus)||!click("routingSolo")||!settled()||!track(bus)["solo"].toBool()||track(source)["effectiveMute"].toBool()||!project()["tracks"].toArray().at(1).toObject()["effectiveMute"].toBool()){fail("bus solo graph audibility");return;}
 if(!click("routingUndo")||!settled()){fail("undo solo");return;}
 if(!click("routingCreateBus")||!settled()){fail("second bus creation");return;}const auto other=s->property("selected_track").toString();
 if(!select(bus)||!chooseOutput(other)||!click("routingApplyOutput")||!settled()||track(bus)["output"].toString()!=other){fail("bus to bus route");return;}
 if(!select(other)||!chooseOutput(bus)){fail("cycle destination");return;}const auto before=revision();
 if(!click("routingApplyOutput")||revision()!=before||!track(other)["output"].toString().isEmpty()){fail("cycle refusal changed project");return;}
 if(!click("routingUndo")||!settled()||!track(bus)["output"].toString().isEmpty()){fail("route undo");return;}
 if(!select(source)||!chooseOutput(bus)){fail("restore source routing");return;}
 // Admitted projects can contain many sends and long names. Keep diagnosis
 // bounded and scroll to a real last-row control inside the viewport.
 const int extra=qEnvironmentVariableIsSet("STUDIO_ROUTING_DENSE") ? 63 : 0;
 for(int n=0;n<extra;n++){
   QJsonObject p{{"session",project()["session"]},{"track",source},{"destination",bus},{"gain",0.0},{"tap","PostFader"}};
   if(!dispatch("routing.add_send",QString::fromUtf8(QJsonDocument(p).toJson(QJsonDocument::Compact)))||!settled()){fail("dense sends admission");return;}
 }
 if(extra){
   QJsonObject p{{"session",project()["session"]},{"track",bus},{"name",QString(512,'B')},{"color","#aabbcc"}};
   if(!dispatch("track.rename",QString::fromUtf8(QJsonDocument(p).toJson(QJsonDocument::Compact)))||!settled()){fail("long bus name");return;}
   QTest::qWait(40);auto* path=item(views.current()->contentItem(),"routingPathScroll");auto* scroll=item(views.current()->contentItem(),"routingSendScroll");
   if(!path||path->height()>110||!scroll){fail("bounded diagnosis");return;}
   auto* flick=qvariant_cast<QObject*>(scroll->property("contentItem"));
   if(!flick||!flick->setProperty("contentY",flick->property("contentHeight").toDouble()-flick->property("height").toDouble())){fail("native send scroll");return;}
   const auto rev=revision();
   if(!click("routingApplySend_63")||!settled()||revision()!=rev+1){qCritical()<<"ROUTING_DENSE_DEBUG"<<rev<<revision()<<s->property("status")<<scroll->mapRectToScene(QRectF(0,0,scroll->width(),scroll->height()))<<flick->property("contentY");views.current()->grabWindow().save(shot+".failure.png");fail("last of64send controls inside window");return;}
   auto* semantic=QAccessible::queryAccessibleInterface(item(views.current()->contentItem(),"routingApplySend_63"));
   if(!semantic||!semantic->text(QAccessible::Name).contains("send")){fail("send has no context-specific accessible name");return;}
 }
 if(!views.current()->grabWindow().save(shot)){fail("capture");return;}const auto saved=project()["tracks"].toArray();const auto dir=project()["dir"].toString();
 if(!dispatch("project.save")||!settled()||s->property("dirty").toBool()||!dispatch("project.open",dir)||!settled()||project()["tracks"].toArray()!=saved){fail("durable graph save/reopen");return;}
 const auto out=shot+".routing.wav";
 if(!dispatch("project.export",out)||!await([&](){return !s->property("export_active").toBool()&&!s->property("busy").toBool();})||QFileInfo(out).size()<=44){fail("actual routed WAV export");return;}
 qInfo()<<"ROUTING_SMOKE_PASS: bus native creation, main routing, send create/numeric pre fader/remove/undo, bus solo graph gates, bus convergence and cycle rejection, route undo, durable save/reopen, real WAV export; capture"<<shot;
 QCoreApplication::exit(0);
}
