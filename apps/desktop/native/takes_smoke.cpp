#define QT_GUI_LIB
#include "takes_smoke.h"
#include <QCoreApplication>
#include <QQuickItem>
#include <QTest>
#include <QJsonDocument>
#include <QJsonArray>
#include <QJsonObject>
#include <QFileInfo>
#include <QAccessible>
void runStudioTakesSmoke(QQuickWindow* w,QObject* s,const QString& screenshot) {
 const auto fail=[&](const char* m){qCritical()<<"TAKES_SMOKE_FAIL:"<<m<<s->property("status")<<s->property("selected_clip_projection");w->grabWindow().save(screenshot+".fail.png");QCoreApplication::exit(2);};
 auto find=[](auto&& self,QQuickItem* root,const QString& name)->QQuickItem*{if(!root)return nullptr;if(root->objectName()==name)return root;for(auto* c:root->childItems())if(auto* v=self(self,c,name))return v;return nullptr;};
 auto item=[&](const QString& name){return find(find,w->contentItem(),name);};
 auto wait=[&](auto predicate){for(int i=0;i<1000;++i){if(predicate())return true;QTest::qWait(10);}return false;};
 auto settled=[&](){return wait([&](){return !s->property("busy").toBool();});};
 auto project=[&](){return QJsonDocument::fromJson(s->property("projection").toString().toUtf8()).object();};
 auto detail=[&](){return QJsonDocument::fromJson(s->property("selected_clip_projection").toString().toUtf8()).object();};
 auto revision=[&](){return project()["revision"].toString().toULongLong();};
 auto dispatch=[&](const QString& id,const QString& target=QString()){return QMetaObject::invokeMethod(s,"dispatch",Qt::DirectConnection,Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,0.0),Q_ARG(double,0.0));};
 auto click=[&](const QString& name){QTest::qWait(30);auto* b=item(name);if(!b||!b->isVisible()||!b->isEnabled())return false;auto r=b->mapRectToScene(QRectF(0,0,b->width(),b->height()));if(!QRectF(0,0,w->width(),w->height()).contains(r))return false;QTest::mouseClick(w,Qt::LeftButton,Qt::NoModifier,r.center().toPoint());return true;};
 if(!settled()){fail("initial worker");return;}
 auto tracks=project()["tracks"].toArray();if(tracks.size()<2){fail("demo requires two original sources");return;}
 const auto first=tracks.first().toObject()["clips"].toArray().first().toObject();
 const auto second=tracks.last().toObject()["clips"].toArray().first().toObject();
 if(!dispatch("select",first["id"].toString())||!click("takeEditorButton")||!wait([&](){return item("createTakeSet")!=nullptr;})){fail("select/open actual comp controls");return;}
 auto before=revision();
 if(!click("createTakeSet")||!settled()||revision()!=before+1||detail()["comp"].toObject()["lanes"].toArray().size()!=1){fail("transparent conversion command");return;}
 auto* tabs=item("takeEditorTabs");if(!tabs){fail("native takes tabs");return;}tabs->setProperty("currentIndex",1);QTest::qWait(30);
 auto* path=item("takeSourcePath");auto* name=item("takeName");if(!path||!name){fail("import form");return;}
 path->setProperty("text",project()["dir"].toString()+"/"+second["asset"].toString());name->setProperty("text","Variation locale");
 const auto playing=s->property("playing");name->forceActiveFocus(Qt::TabFocusReason);QTest::keyClick(w,Qt::Key_Space);
 if(s->property("playing")!=playing){fail("text focus started transport");return;}
 name->setProperty("text","Variation locale");
 if(!click("importTakeWav")||!settled()||detail()["comp"].toObject()["lanes"].toArray().size()!=2){fail("immutable import lane");return;}
 tabs=item("takeEditorTabs");if(!tabs){fail("tabs after import");return;}tabs->setProperty("currentIndex",0);QTest::qWait(30);
 if(!click("selectCompRegion_0")){fail("region selection alternative");return;}
 auto* split=item("compSplitFrame");if(!split){fail("numeric boundary");return;}
 split->setProperty("text","96000");
 auto current=revision();
 if(!click("splitCompRegion")){fail("split control visible, enabled and hit inside window");return;}
 if(!settled()||revision()!=current+1||detail()["comp"].toObject()["regions"].toArray().size()!=2){fail("one undo boundary command");return;}
 if(!wait([&](){return item("compLane_1")!=nullptr;})){fail("new region native controls");return;}
 auto* lane=item("compLane_1");lane->setProperty("currentIndex",2);
 if(!click("applyCompLane_1")||!settled()){fail("choose second take");return;}
 auto comp=detail()["comp"].toObject();if(comp["regions"].toArray().last().toObject()["lane"]!=comp["lanes"].toArray().last().toObject()["id"]){fail("canonical selected take");return;}
 auto* fade=item("compCrossfade_1");if(!fade){fail("crossfade form");return;}
 fade->setProperty("text","240");current=revision();
 if(!click("applyCompFade_1")||!settled()||revision()!=current+1||detail()["comp"].toObject()["regions"].toArray().last().toObject()["crossfade"].toString()!="240"){fail("local fade");return;}
 auto savedComp=detail()["comp"].toObject();
 fade=item("compCrossfade_1");if(!fade){fail("refreshed fade delegate");return;}fade->setProperty("text","NaN");current=revision();if(!click("applyCompFade_1")||revision()!=current||detail()["comp"].toObject()!=savedComp){fail("invalid numeric edits document");return;}
 if(!click("takesUndo")||!settled()||detail()["comp"].toObject()["regions"].toArray().last().toObject()["crossfade"].toString()!="0"){fail("undo fade");return;}
 if(!click("takesRedo")||!settled()||detail()["comp"].toObject()!=savedComp){fail("redo fade exact");return;}
 const auto a=QAccessible::queryAccessibleInterface(item("applyCompLane_1"));if(!a||a->text(QAccessible::Name).isEmpty()){fail("semantic comp action");return;}
 const auto count=project()["clipList"].toArray().size();
 if(!click("duplicateLinkedTake")||!settled()||project()["clipList"].toArray().size()!=count+1||detail()["comp"].toObject()["linkedClips"].toArray().size()!=2){fail("explicit linked copy scope");return;}
 if(!click("independentTake")||!settled()||detail()["comp"].toObject()["linkedClips"].toArray().size()!=1||detail()["comp"].toObject()["id"]==savedComp["id"]){fail("independent comp content");return;}
 if(!w->grabWindow().save(screenshot)){fail("screenshot");return;}
 // Preserve complete canonical data and require a new export destination.
 auto savedTracks=project()["tracks"].toArray();const auto directory=project()["dir"].toString();
 if(!dispatch("project.save")||!settled()||s->property("dirty").toBool()){fail("durable save");return;}
 if(!dispatch("project.open",directory)||!settled()||project()["tracks"].toArray()!=savedTracks){fail("reopen comp exact");return;}
 const auto output=screenshot+".comp.wav";if(QFileInfo::exists(output)){fail("preexisting export");return;}
 if(!dispatch("project.export",output)||!wait([&](){return !s->property("export_active").toBool()&&!s->property("busy").toBool();})||!s->property("status").toString().startsWith("Export figé révision")||QFileInfo(output).size()<44){fail("common engine WAV export");return;}
 qInfo()<<"TAKES_SMOKE_PASS: actual Qt conversion/import/region selection/numeric split/fade/rejection/undo/redo, text focus, semantics, linked scope and detach, durable reopen, new engine WAV; capture"<<screenshot;
 QCoreApplication::exit(0);
}
