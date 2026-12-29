#include "smoke_windows.h"
#define QT_GUI_LIB
#include "navigation_smoke.h"
#include <QQuickItem>
#include <QTest>
#include <QJsonDocument>
#include <QJsonArray>
#include <QJsonObject>
#include <QWheelEvent>
#include <QFile>
#include <QAccessible>
#include <QElapsedTimer>
#include <functional>
#include <cmath>

static QQuickItem* find(QQuickItem* p,const QString& name) {
 if(p->objectName()==name)return p;
 for(auto* child:p->childItems())if(auto* found=find(child,name))return found;
 return nullptr;
}
static bool until(const std::function<bool()>& test) {
 QElapsedTimer clock;clock.start();while(clock.elapsed()<8000){if(test())return true;QTest::qWait(10);}return test();
}
void runStudioNavigationSmoke(QQuickWindow* w,QObject* s,const QString& shot) {
    const SmokeWindows views(w);
 auto fail=[&](const char* why){qCritical()<<"NAVIGATION_UI_FAIL:"<<why<<s->property("status");w->grabWindow().save(shot+".failed.png");QCoreApplication::exit(3);};
 auto data=[&](){return QJsonDocument::fromJson(s->property("projection").toString().toUtf8()).object();};
 auto revision=[&](){return data()["revision"].toString();};
 auto dispatch=[&](QString id,QString target=QString()){return QMetaObject::invokeMethod(s,"dispatch",Qt::DirectConnection,Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,0.),Q_ARG(double,0.));};
 auto settled=[&](){return until([&](){return !s->property("busy").toBool();});};
 auto click=[&](const char* name){auto* p=find(views.current()->contentItem(),name);if(!p||!p->isVisible()||!p->isEnabled()||p->width()<1||p->height()<1)return false;auto* win=p->window();QTest::mouseClick(win,Qt::LeftButton,Qt::NoModifier,p->mapToScene(QPointF(p->width()/2,p->height()/2)).toPoint());QTest::qWait(35);return true;};
 auto wheel=[&](QQuickItem* p,Qt::KeyboardModifiers mods,QPoint angle,QPoint pixel=QPoint(),QPointF local=QPointF(-1,-1)){
  if(local.x()<0)local=QPointF(p->width()*.65,p->height()*.6);
  auto pos=p->mapToScene(local);QTest::mouseMove(p->window(),pos.toPoint());QTest::qWait(40);
  QWheelEvent event(pos,p->window()->mapToGlobal(pos.toPoint()),pixel,angle,Qt::NoButton,mods,Qt::NoScrollPhase,false);
  QCoreApplication::sendEvent(p->window(),&event);QTest::qWait(100);
 };
 if(!settled()){fail("initial load");return;}
 if(qEnvironmentVariableIsSet("STUDIO_NO_AUDIO")){
  auto* audioState=find(w->contentItem(),"engineStatusButton");
  if(!audioState||audioState->property("text").toString()!=QStringLiteral("Sans sortie audio")){fail("explicit offline output state");return;}
 }
 const auto initial=data();const auto initialRevision=revision();
 auto* arrangement=find(w->contentItem(),"arrangementView");auto* timeline=find(w->contentItem(),"timeline");
 auto* nav=find(w->contentItem(),"arrangementNavigation");
 if(!arrangement||!timeline||!nav){fail("navigation surfaces");return;}
 const auto firstClip=initial["clipList"].toArray().first().toObject()["id"].toString();
 if(!dispatch("select",firstClip)||!settled()){fail("select exact clip");return;}
 // A scoped view edit must preserve the beat under the pointer.
 w->setProperty("pixelsPerBeat",180.);QTest::qWait(120);
 auto* overview=find(w->contentItem(),"arrangementOverview");
 auto* strip=find(w->contentItem(),"arrangementHorizontalScroll");
 if(!overview || !strip || !overview->isVisible() || overview->height()<16 || !QAccessible::queryAccessibleInterface(strip)){
  fail("arrangement overview missing");return;
 }
 const auto cursor=s->property("position");
 auto mapPoint=[&](double ratio){return overview->mapToScene({ratio*overview->width(),overview->height()/2}).toPoint();};
 const auto expected=.75*strip->property("extent").toDouble()-overview->width()/2;
 QTest::mouseClick(w,Qt::LeftButton,Qt::NoModifier,mapPoint(.75));
 QTest::qWait(50);
 const double jump=timeline->property("contentX").toDouble();
 if(std::abs(jump-expected)>strip->property("extent").toDouble()/overview->width()+1){
  qCritical()<<jump<<expected;fail("overview click centering");return;
 }
 QTest::mousePress(w,Qt::LeftButton,Qt::NoModifier,mapPoint(.75));
 QTest::mouseMove(w,mapPoint(.44),35);
 if(timeline->property("contentX").toDouble()>=jump-1){fail("overview drag");return;}
 QTest::keyClick(w,Qt::Key_Escape);
 QTest::mouseRelease(w,Qt::LeftButton,Qt::NoModifier,mapPoint(.44));
 QTest::qWait(45);
 if(std::abs(timeline->property("contentX").toDouble()-jump)>1){fail("overview cancelled drag");return;}
 wheel(overview,Qt::ControlModifier,QPoint(0,120));
 if(w->property("pixelsPerBeat").toDouble()<=180 || revision()!=initialRevision ||
    s->property("position")!=cursor || s->property("selected").toString()!=firstClip){
  fail("overview zoom or change of transport and selection");return;
 }
 qInfo()<<"OVERVIEW_PASS";
 w->setProperty("pixelsPerBeat",180.);QTest::qWait(70);
 timeline->setProperty("contentX",400.);QTest::qWait(50);
 const auto header=arrangement->property("headerWidth").toDouble();
 const auto localX=header+arrangement->property("musicWidth").toDouble()*.45;
 const auto p=arrangement->mapToScene(QPointF(localX,arrangement->property("rulerHeight").toDouble()+70));
 const auto navLocal=nav->mapFromScene(p);
 const auto beforeScale=w->property("pixelsPerBeat").toDouble();
 const auto beforeBeat=(timeline->property("contentX").toDouble()+localX-header)/beforeScale;
 wheel(nav,Qt::ControlModifier,QPoint(0,120),QPoint(),navLocal);
 const auto afterScale=w->property("pixelsPerBeat").toDouble();
 const auto afterBeat=(timeline->property("contentX").toDouble()+localX-header)/afterScale;
 if(afterScale<=beforeScale||std::abs(beforeBeat-afterBeat)>.025||revision()!=initialRevision){qCritical()<<beforeScale<<afterScale<<beforeBeat<<afterBeat;fail("Ctrl wheel anchor or musical mutation");return;}
 const auto diagonalScale=w->property("pixelsPerBeat").toDouble();
 wheel(nav,Qt::ControlModifier,QPoint(120,120));
 if(std::abs(w->property("pixelsPerBeat").toDouble()-diagonalScale*1.25)>.01||revision()!=initialRevision){fail("diagonal wheel must zoom exactly once");return;}
 const auto x=timeline->property("contentX").toDouble();wheel(nav,Qt::ShiftModifier,QPoint(0,-240));
 if(timeline->property("contentX").toDouble()<=x||revision()!=initialRevision){fail("Shift wheel horizontal pan");return;}
 const auto x2=timeline->property("contentX").toDouble();wheel(nav,Qt::NoModifier,QPoint(-120,0));
 if(timeline->property("contentX").toDouble()<=x2){fail("horizontal wheel axis");return;}
 const auto x3=timeline->property("contentX").toDouble();wheel(nav,Qt::NoModifier,QPoint(),QPoint(-37,0));
 if(std::abs(timeline->property("contentX").toDouble()-x3-37.)>2){fail("touchpad pixel pan must use distance and direction");return;}
 const auto h=arrangement->property("rowHeight").toDouble();wheel(nav,Qt::AltModifier,QPoint(0,120));
 if(arrangement->property("rowHeight").toDouble()<=h||revision()!=initialRevision){fail("Alt wheel lane height is view-only");return;}
 auto begin=nav->mapToScene(QPointF(nav->width()*.7,nav->height()*.7)).toPoint();
 const auto panBefore=timeline->property("contentX").toDouble();
 QTest::mousePress(w,Qt::MiddleButton,Qt::NoModifier,begin);QTest::mouseMove(w,begin-QPoint(75,15),40);QTest::mouseRelease(w,Qt::MiddleButton,Qt::NoModifier,begin-QPoint(75,15));QTest::qWait(100);
 if(timeline->property("contentX").toDouble()<panBefore+60||revision()!=initialRevision){fail("middle pan must not move clip");return;}
 arrangement->forceActiveFocus();const auto keyScale=w->property("pixelsPerBeat").toDouble();QTest::keyClick(w,Qt::Key_PageDown);QTest::qWait(80);
 if(w->property("pixelsPerBeat").toDouble()>=keyScale||revision()!=initialRevision){fail("contextual keyboard zoom");return;}
 auto* tempo=find(w->contentItem(),"tempoField");tempo->forceActiveFocus();const auto protect=w->property("pixelsPerBeat").toDouble();QTest::keyClick(w,Qt::Key_PageUp);QTest::qWait(60);
 if(w->property("pixelsPerBeat").toDouble()!=protect||revision()!=initialRevision){fail("text editor must own its keys");return;}
 arrangement->forceActiveFocus();QTest::keyClick(w,Qt::Key_F1);QTest::qWait(80);
 auto* help=w->findChild<QObject*>("navigationHelp");if(!help||!help->property("visible").toBool()){fail("navigation help");return;}QMetaObject::invokeMethod(help,"close");QTest::qWait(80);
 // Audio waveform: the same wheel gestures act only on its own viewport.
 auto* audio=find(w->contentItem(),"audioClipEditor");auto* audioNav=find(w->contentItem(),"audioViewportNavigation");
 if(!audio||!audioNav){fail("audio viewport");return;}
 const auto audioZoom=audio->property("zoom").toDouble();
 wheel(audioNav,Qt::ControlModifier,QPoint(0,240));
 if(audio->property("zoom").toDouble()<=audioZoom||revision()!=initialRevision){qCritical()<<"AUDIO_NAV"<<audioZoom<<audio->property("zoom")<<initialRevision<<revision();fail("audio Ctrl wheel zoom");return;}
 const auto audioStart=audio->property("viewStart").toDouble();wheel(audioNav,Qt::ShiftModifier,QPoint(0,-240));
 if(audio->property("viewStart").toDouble()<=audioStart||revision()!=initialRevision){fail("audio horizontal pan");return;}
 const auto audioPixels=audio->property("zoom").toDouble();auto* audioCanvas=find(w->contentItem(),"audioWaveform");audioCanvas->forceActiveFocus();QTest::keyClick(w,Qt::Key_PageDown);QTest::qWait(60);
 if(audio->property("zoom").toDouble()>=audioPixels){fail("audio keyboard zoom target");return;}
 QString noteClip;
 for(const auto& v:initial["clipList"].toArray()){const auto c=v.toObject();if(c["kind"].toString()=="Notes"){noteClip=c["id"].toString();break;}}
 if(noteClip.isEmpty()||!dispatch("select",noteClip)||!settled()){fail("canonical notes for piano");return;}
 auto* piano=find(w->contentItem(),"pianoEditor");auto* pianoNav=find(w->contentItem(),"pianoViewportNavigation");
 if(!piano||!pianoNav||!until([&](){return piano->isVisible()&&pianoNav->width()>100&&pianoNav->height()>30&&QJsonDocument::fromJson(s->property("selected_clip_projection").toString().toUtf8()).object()["id"].toString()==noteClip;})){fail("piano navigation surfaces");return;}
 QTest::qWait(100); // settle the editor layout before computing actual pointer coordinates
 auto* pianoCanvas=find(w->contentItem(),"pianoCanvas");
 for(const auto* barName:{"pianoTimelineScrollBar","pianoPitchScrollBar"}){
  auto* bar=find(w->contentItem(),barName);
  if(!pianoCanvas||!bar||pianoCanvas->mapRectToScene(pianoCanvas->boundingRect()).intersects(bar->mapRectToScene(bar->boundingRect()))){fail("piano scrollbars must not cover editable notes");return;}
 }
 const auto notesBefore=QJsonDocument::fromJson(s->property("selected_clip_projection").toString().toUtf8()).object()["notes"].toArray();
 const auto length=piano->property("viewLength").toDouble();wheel(pianoNav,Qt::ControlModifier,QPoint(0,240));
 if(piano->property("viewLength").toDouble()>=length){qCritical()<<"PIANO_NAV"<<length<<piano->property("viewLength")<<pianoNav->size()<<pianoNav->isVisible();fail("piano Ctrl zoom");return;}
 const auto pitch=piano->property("firstKey").toInt();wheel(pianoNav,Qt::NoModifier,QPoint(0,120));
 if(piano->property("firstKey").toInt()==pitch||revision()!=initialRevision||QJsonDocument::fromJson(s->property("selected_clip_projection").toString().toUtf8()).object()["notes"].toArray()!=notesBefore){fail("piano navigation must preserve notes");return;}
 if(!w->grabWindow().save(shot+".piano.png")){fail("piano navigation screenshot");return;}
 if(!dispatch("select",firstClip)||!settled()){fail("restore audio selection");return;}
 // Use another audio track without inserts: actual quick effects and one undo each.
 QJsonObject sample;
 for(const auto& v:initial["tracks"].toArray()){const auto t=v.toObject();if(t["kind"].toString()=="Audio"&&t["effects"].toArray().isEmpty()&&!t["clips"].toArray().isEmpty()){sample=t;break;}}
 if(sample.isEmpty()){fail("reference sample fixture");return;}
 const auto sampleClip=sample["clips"].toArray().first().toObject()["id"].toString();
 if(!dispatch("select",sampleClip)||!settled()||!click("inspectorAddDelay")||!settled()||!click("inspectorAddReverb")||!settled()){fail("direct delay and reverb additions");return;}
 auto track=[&](){for(const auto& v:data()["tracks"].toArray()){const auto t=v.toObject();if(t["id"]==sample["id"])return t;}return QJsonObject();};
 auto effects=track()["effects"].toArray();
 if(effects.size()!=2||effects[0].toObject()["program"].toObject()["kind"]!="Delay"||effects[1].toObject()["program"].toObject()["kind"]!="Reverb2"){fail("canonical effect order");return;}
 if(!dispatch("edit.undo")||!settled()||track()["effects"].toArray().size()!=1||!dispatch("edit.redo")||!settled()||track()["effects"].toArray().size()!=2){fail("direct effects undo redo");return;}
 if(!click("sampleEffectsButton")){fail("open FX controls");return;}
 auto* manager=views.mixer;if(!manager||!manager->isVisible()||manager->modality()!=Qt::NonModal){fail("FX editor must allow returning to arrangement");return;}
 manager->resize(manager->width(), manager->minimumHeight());QTest::qWait(100);
 auto* scroll=find(manager->contentItem(),"trackEffectScroll");if(!scroll){fail("FX scroll");return;}
 if(!click("addTrackEffect")||!settled()||!click("addTrackEffect")||!settled()){fail("four inserts");return;}
 for(int index=0;index<4;++index) {
   auto* cell=find(manager->contentItem(),"selectEffect_"+QString::number(index));
   if(!cell||!cell->isVisible()||!cell->isEnabled()
      ||!QRectF(0,0,manager->width(),manager->height()).contains(cell->mapRectToScene(cell->boundingRect()))) {
     fail("four insert buttons must fit together");return;
   }
 }
 const auto scrollRevision=revision();
 if(!click("selectEffect_0")||!find(manager->contentItem(),"effectFirst_0")){fail("first insert");return;}
 wheel(scroll,Qt::NoModifier,QPoint(0,-480));
 if(!click("selectEffect_3")||!find(manager->contentItem(),"effectFirst_3")||revision()!=scrollRevision){
   fail("insert navigation must not edit any processor");return;
 }
 w->requestActivate();QTest::qWait(50);arrangement->forceActiveFocus();const auto nonmodalZoom=w->property("pixelsPerBeat").toDouble();
 QTest::keyClick(w,Qt::Key_PageDown);QTest::qWait(100);
 if(w->property("pixelsPerBeat").toDouble()>=nonmodalZoom||revision()!=scrollRevision){fail("nonmodal FX manager must not disable focused arrangement shortcuts");return;}
 auto* effectChoice=find(manager->contentItem(),"newEffectKind");manager->requestActivate();QTest::qWait(50);effectChoice->forceActiveFocus();
 QTest::keyClick(manager,Qt::Key_Escape);
 if(!until([&](){return !manager->property("visible").toBool();})){fail("Escape closes only the focused FX editor");return;}
 // Save/reopen and common-engine export, with actual processors from UI.
 const auto dir=data()["dir"].toString();if(!dispatch("project.save")||!settled()||!dispatch("project.open",dir)||!settled()||!dispatch("project.export",shot+".wav")||!until([&](){return !s->property("busy").toBool()&&!s->property("export_active").toBool();})){fail("durable reopen common export");return;}
 QFile rendered(shot+".wav");
 if(!rendered.open(QIODevice::ReadOnly)||rendered.size()<=44||rendered.read(4)!="RIFF"||!rendered.seek(8)||rendered.read(4)!="WAVE"||data()["dir"].toString()!=dir||track()["effects"].toArray().size()!=4||s->property("dirty").toBool()){fail("actual saved/reopened project and newly rendered WAV required");return;}
 if(!dispatch("select",sampleClip)||!settled()){fail("restore sample selection after reopen");return;}
 for(const auto size:{QSize(1280,720),QSize(1920,1080)}){
  w->resize(size);QTest::qWait(100);
  for(const auto* name:{"windowTitleBar","minimizeWindowButton","maximizeWindowButton","closeWindowButton","importMenuButton","playButton","inspectorAddDelay","inspectorAddReverb"}){
   auto* c=find(w->contentItem(),name);if(!c||!c->isVisible()||c->width()<25||c->height()<24||!QRectF(0,0,w->width(),w->height()).contains(c->mapRectToScene(c->boundingRect()))){qCritical()<<name;fail("window controls sizing");return;}
  }
  if(!w->grabWindow().save(shot+"."+QString::number(size.width())+".png")){fail("navigation screenshot");return;}
 }
 const auto windowRevision=revision();
 if(!click("maximizeWindowButton")||!until([&](){return w->visibility()==QWindow::Maximized;})){fail("maximize window command");return;}
 // Visibility changes before Qt has laid out the title at the new screen size.
 QTest::qWait(100);
 if(!click("maximizeWindowButton")||!until([&](){return w->visibility()==QWindow::Windowed;})){fail("restore window command");return;}
 // Offscreen's maximize uses its synthetic 800px screen. Restore the test
 // viewport before pointer geometry; no compositor positioning is claimed.
 w->resize(QSize(1920,1080));QTest::qWait(100);
 auto* move=find(w->contentItem(),"windowMoveArea");
 if(!move){fail("system move title hit target");return;}
 QTest::mousePress(w,Qt::LeftButton,Qt::NoModifier,move->mapToScene(QPointF(move->width()/2,move->height()/2)).toPoint());
 QTest::mouseRelease(w,Qt::LeftButton,Qt::NoModifier,move->mapToScene(QPointF(move->width()/2,move->height()/2)).toPoint());
 if(revision()!=windowRevision){fail("window commands must preserve document");return;}
 if(!w->grabWindow().save(shot)){fail("screenshot");return;}
 QFile proof(shot+".json");if(!proof.open(QIODevice::WriteOnly|QIODevice::NewOnly)){fail("proof destination");return;}
 proof.write(QJsonDocument(QJsonObject{{"status","PASS"},{"navigation_revision_unchanged",true},{"zoom_anchor_error_beats",std::abs(beforeBeat-afterBeat)},{"canonical_effects",track()["effects"]},{"mode","offscreen excludes compositor movement and hardware"}}).toJson());
 qInfo()<<"NAVIGATION_UI_PASS: Ctrl/Shift/Alt/pixel/horizontal wheels, anchored zoom, middle pan, contextual keys/text guard, help, direct Delay/Reverb undo, four-slot FX navigation, save/reopen/common export, 1280/1920 controls; compositor move not qualified";
 QCoreApplication::exit(0);
}
