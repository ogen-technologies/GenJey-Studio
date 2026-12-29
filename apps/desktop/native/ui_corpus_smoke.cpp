#define QT_GUI_LIB
#include "ui_corpus_smoke.h"
#include <QAccessible>
#include <QCoreApplication>
#include <QColor>
#include <QElapsedTimer>
#include <QFileInfo>
#include <QGuiApplication>
#include <QImage>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJSValue>
#include <QQmlEngine>
#include <QQmlError>
#include <QQuickItem>
#include <QQuickWindow>
#include <QScopeGuard>
#include <QTest>
#include <QWheelEvent>
#include <QtMath>
#include <functional>
// Actual Qt GUI assertions only; canonical corpus and all edits remain Rust.
static QQuickItem* visual(QQuickItem* item, const QString& name, int row = -1) {
  if(item->objectName()==name && (row<0 || item->property("index").toInt()==row)) return item;
  for(auto* child:item->childItems()) if(auto* found=visual(child,name,row)) return found;
  return nullptr;
}
static QList<QQuickItem*> surfaces(QQuickItem* item) {
  QList<QQuickItem*> result;
  if(item->objectName()=="lanePreview")result.append(item);
  for(auto* child:item->childItems())result.append(surfaces(child));
  return result;
}
static bool settle(const std::function<bool()>& condition, int timeout=10000) {
  QElapsedTimer clock;clock.start();
  while(clock.elapsed()<timeout) { if(condition())return true;QTest::qWait(10); }
  return condition();
}
void runStudioCorpusSmoke(QQuickWindow* window, QObject* session, const QString& screenshot) {
  auto fail=[window,screenshot](const char* message){
    window->grabWindow().save(screenshot+".failure.png");
    qCritical()<<"UI_CORPUS_FAIL:"<<message;QCoreApplication::exit(3);
  };
  QElapsedTimer total;total.start();
  auto* engine=qmlEngine(window);
  if(!engine){fail("canonical window has no QML engine");return;}
  QStringList typeErrors;
  const auto warnings=QObject::connect(engine,&QQmlEngine::warnings,window,[&](const QList<QQmlError>& errors){
    for(const auto& error:errors) if(error.description().contains("TypeError")) typeErrors.append(error.toString());
  });
  const auto disconnectWarnings=qScopeGuard([&](){QObject::disconnect(warnings);});
  auto project=[session](){return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object();};
  auto revision=[&](){return project()["revision"].toString().toULongLong();};
  auto dispatch=[session](const QString& command,const QString& target=QString(),double first=0.0,double second=0.0){
    return QMetaObject::invokeMethod(session,"dispatch",Qt::DirectConnection,Q_ARG(QString,command),Q_ARG(QString,target),Q_ARG(double,first),Q_ARG(double,second));
  };
  const auto data=project();const auto list=data["clipList"].toArray();
  if(data["tracks"].toArray().size()!=64 || list.size()!=2000) {fail("corpus identities/counts missing");return;}
  int notes=0;
  for(const auto& track:data["tracks"].toArray()) for(const auto& c:track.toObject()["clips"].toArray()) {
    const auto clip=c.toObject();notes+=clip["noteCount"].toInt();
    if(clip.contains("notes") || clip.contains("synth") || clip.contains("pads") || clip["notePreview"].toArray().size()>64) {
      fail("general projection repeats editable notes/programs or unbounded preview");return;
    }
  }
  if(notes!=100000){fail("canonical corpus lost notes");return;}
  const auto first=list.first().toObject()["id"].toString();const auto last=list.last().toObject()["id"].toString();
  auto* arrangement=visual(window->contentItem(),"arrangementView");
  auto* clips=visual(window->contentItem(),"clipList");
  if(!arrangement || !clips || clips->property("count").toInt()!=2000){fail("real arrangement/list missing");return;}
  auto rect=[arrangement](const QString& id){
    QVariant value;
    if(!QMetaObject::invokeMethod(arrangement,"clipViewportRect",Q_RETURN_ARG(QVariant,value),Q_ARG(QVariant,QVariant(id))))return QRectF();
    return value.toRectF();
  };
  auto reveal=[arrangement](const QString& id){return QMetaObject::invokeMethod(arrangement,"revealClip",Q_ARG(QVariant,QVariant(id)));};
  auto point=[&](const QString& id){return arrangement->mapToScene(rect(id).center()).toPoint();};
  auto bounded=[&](){
    const double laneHeight=arrangement->property("rowHeight").toDouble();
    const auto lanes=arrangement->property("visibleLaneCount").toInt();
    const auto actual=surfaces(arrangement);
    if(actual.size()!=arrangement->property("previewSurfaceCount").toInt())return false;
    for(auto* canvas:actual) if(canvas->width()>arrangement->width()+2 || canvas->height()>qMin(laneHeight,arrangement->height())+2)return false;
    return lanes>0 && lanes<=qCeil(arrangement->height()/laneHeight)+5 &&
      arrangement->property("previewSurfaceCount").toInt()<=lanes &&
      arrangement->property("graduationCount").toInt()<=qCeil(arrangement->width()/window->property("pixelsPerBeat").toDouble())+5 &&
      arrangement->property("maxPreviewWidth").toDouble()<=arrangement->width()+2 &&
      arrangement->property("maxPreviewHeight").toDouble()<=laneHeight+2;
  };
  const auto base=revision();
  if(!rect(last).isEmpty()){fail("offscreen last track returned a visible rectangle");return;}
  clips->forceActiveFocus();QTest::keyClick(window,Qt::Key_End);
  if(clips->property("currentIndex").toInt()!=1999 || !session->property("selected").toString().isEmpty()) {fail("End must change logical focus only");return;}
  QTest::keyClick(window,Qt::Key_Return);
  if(!settle([&](){return session->property("selected").toString()==last && !rect(last).isEmpty();}) || revision()!=base) {fail("keyboard activation did not reveal last exact identity");return;}
  const auto detail=QJsonDocument::fromJson(session->property("selected_clip_projection").toString().toUtf8()).object();
  if(detail["id"].toString()!=last || detail["notes"].toArray().size()!=50 || detail["revision"]!=data["revision"]){fail("selected canonical detail missing/stale");return;}
  // Fault only the GUI publication boundary, retaining the exact Rust project
  // and detail. No musical stand-in or editable second model is introduced.
  // These are the absent/stale publications encountered during load/reopen.
  {
    const auto originalPresentation=window->property("presentation");
    const auto restorePresentation=qScopeGuard([&](){window->setProperty("presentation",originalPresentation);});
    auto* mode=visual(window->contentItem(),"noteViewMode");
    if(!mode || detail["deviceKind"].toString()!="SubtractiveSynth" || detail["synth"].isNull()){fail("canonical synth detail required for availability assertions");return;}
    const auto originalMode=mode->property("currentIndex");
    const auto restoreMode=qScopeGuard([&](){mode->setProperty("currentIndex",originalMode);});
    auto available=[&](const QString& command){
      QVariant value;
      return QMetaObject::invokeMethod(window,"available",Q_RETURN_ARG(QVariant,value),Q_ARG(QVariant,QVariant(command))) && value.toBool();
    };
    // This fault injection changes selected detail only. Keep the real project
    // object, as the production publication does for an unchanged revision.
    // Re-converting its 100k previews on each case needlessly rebuilt all views
    // and measured the test's serialization instead of the guarded command.
    const auto stableProject=originalPresentation.value<QJSValue>().property("project");
    if(!stableProject.isObject()||stableProject.property("revision").toString()!=data["revision"].toString()||stableProject.property("tracks").property("length").toInt()!=64||stableProject.property("clipList").property("length").toInt()!=2000){fail("fault injection requires the exact canonical project object");return;}
    auto publish=[&](const QJsonValue& nextDetail,const QString& selected){
      auto next=engine->newObject();
      next.setProperty("project",stableProject);
      next.setProperty("selectedDetail",engine->toScriptValue(nextDetail.toVariant()));
      next.setProperty("selectedClip",selected);
      return window->setProperty("presentation",QVariant::fromValue(next));
    };
    arrangement->forceActiveFocus();QTest::keyClick(window,Qt::Key_P,Qt::ControlModifier);
    auto* search=visual(window->contentItem(),"commandSearch");
    if(!search || !search->isVisible()){fail("real command palette did not open for availability assertions");return;}
    const QList<QPair<QString,QString>> devices{{"device.synth",QString::fromUtf8("Modifier le synthétiseur")},{"device.sampler","Modifier le sampler"},{"device.drumpad","Modifier un pad"}};
    auto checkDevices=[&](bool synthExpected){
      for(const auto& device:devices){
        search->setProperty("text",device.second);
        QQuickItem* commandRow=nullptr;
        if(!settle([&](){commandRow=visual(window->contentItem(),"command_"+device.first);return commandRow && commandRow->isVisible();}))return false;
        const bool expected=synthExpected && device.first=="device.synth";
        if(available(device.first)!=expected || commandRow->isEnabled()!=expected)return false;
      }
      return true;
    };
    if(!checkDevices(true)){fail("valid canonical synth did not enable its palette command exclusively");return;}
    QList<QPair<QJsonValue,QString>> invalid{{QJsonValue(QJsonValue::Null),last},{detail,QString()}};
    for(const auto& field:{QString("id"),QString("session"),QString("revision")}){
      auto stale=detail;stale[field]=QString::number(detail[field].toString().toULongLong()+1);
      invalid.append({stale,last});
    }
    auto incomplete=detail;incomplete.remove("synth");invalid.append({incomplete,last});
    for(const auto& state:invalid){
      if(!publish(state.first,state.second) || !checkDevices(false)){fail("absent/stale canonical detail enabled a device or palette command");return;}
      const auto modeBefore=mode->property("currentIndex");
      for(const auto& device:devices) if(!QMetaObject::invokeMethod(window,"trigger",Q_ARG(QVariant,QVariant(device.first)))){fail("ordinary registry trigger missing");return;}
      if(mode->property("currentIndex")!=modeBefore || revision()!=base || session->property("selected").toString()!=last){fail("unavailable device command opened an editor or changed the canonical project/selection");return;}
      window->setProperty("presentation",originalPresentation);
      if(!checkDevices(true)){fail("return of exact canonical detail did not reactivate device command");return;}
    }
    // Activate the restored command through its real palette delegate.
    search->setProperty("text",devices.first().second);QTest::qWait(30);
    auto* commandRow=visual(window->contentItem(),"command_device.synth");
    if(!commandRow || !commandRow->isEnabled()){fail("restored synth palette delegate missing");return;}
    QTest::mouseClick(window,Qt::LeftButton,Qt::NoModifier,commandRow->mapToScene(QPointF(commandRow->width()/2,commandRow->height()/2)).toPoint());
    if(!settle([&](){return mode->property("currentIndex").toInt()==3;}) || revision()!=base || project()!=data ||
       QJsonDocument::fromJson(session->property("selected_clip_projection").toString().toUtf8()).object()!=detail){fail("restored palette command did not open actual synth editor without editing notes/project");return;}
    if(!typeErrors.isEmpty()){qCritical()<<typeErrors;fail("QML TypeError during absent/stale detail publication");return;}
    qInfo()<<"UI_CORPUS_DEVICE_SCOPE_PASS: real palette and registry reject absent/id/session/revision/incomplete detail, restore exact synth and open actual editor without project mutation";
  }
  auto* row=visual(window->contentItem(),"clipListRow",1999);
  auto* semantic=row?QAccessible::queryAccessibleInterface(row):nullptr;
  if(!semantic || semantic->text(QAccessible::Name).isEmpty() || !semantic->text(QAccessible::Name).contains(last) || !semantic->actionInterface()) {fail("last virtual row has no semantic identity/action");return;}
  // Prove the native semantic action invokes ordinary selection, independently
  // of keyboard focus/current index. No invisible stand-in delegates are used.
  dispatch("select",first);
  row=visual(window->contentItem(),"clipListRow",1999);
  semantic=row?QAccessible::queryAccessibleInterface(row):nullptr;
  if(!semantic || !semantic->actionInterface()){fail("selection destroyed independent focused list row");return;}
  semantic->actionInterface()->doAction(QAccessibleActionInterface::pressAction());
  if(!settle([&](){return session->property("selected").toString()==last && !rect(last).isEmpty();}) || revision()!=base){fail("accessible row action did not select canonical identity");return;}
  clips->forceActiveFocus();QTest::keyClick(window,Qt::Key_PageUp);
  if(clips->property("currentIndex").toInt()>=1999){fail("PageUp did not navigate complete clip list");return;}
  QTest::keyClick(window,Qt::Key_Home);QTest::qWait(50);QTest::keyClick(window,Qt::Key_Return);
  if(!settle([&](){return session->property("selected").toString()==first && !rect(first).isEmpty();}) || revision()!=base){fail("Home activation did not reveal first identity");return;}
  auto* timeline=visual(window->contentItem(),"timeline");
  if(!timeline){fail("scroll viewport missing");return;}
  // Home/activation can reflow the context editor on the next Qt layout pass.
  // Enter the actual viewport after that pass, as a physical pointer does.
  QTest::qWait(100);
  const auto wheelPoint=arrangement->mapToScene(QPointF(arrangement->width()/2,arrangement->height()/2));
  QTest::mouseMove(window,wheelPoint.toPoint(),10);
  // A queued selection reveal must never undo a subsequent user scroll.
  if(!QMetaObject::invokeMethod(arrangement,"revealSelectionLater")){fail("deferred reveal entry missing");return;}
  const auto revealBefore=arrangement->property("revealSerial").toInt();
  qInfo()<<"UI_CORPUS_WHEEL_BEFORE"<<timeline->property("contentY")<<timeline->property("interactive")<<arrangement->property("gestureActive")<<arrangement->property("revealSerial");
  QWheelEvent wheel(wheelPoint,window->mapToGlobal(wheelPoint.toPoint()),QPoint(),QPoint(0,-480),Qt::NoButton,Qt::NoModifier,Qt::NoScrollPhase,false);
  QCoreApplication::sendEvent(window,&wheel);
  qInfo()<<"UI_CORPUS_WHEEL_DELIVERED"<<wheel.isAccepted()<<timeline->property("contentY")<<arrangement->property("revealSerial");
  QTest::qWait(100);
  qInfo()<<"UI_CORPUS_WHEEL_SETTLED"<<timeline->property("contentY")<<arrangement->property("revealSerial");
  if(arrangement->property("revealSerial").toInt()<=revealBefore){fail("native scroll did not invalidate queued selection reveal");return;}
  if(timeline->property("contentY").toDouble()<=0 || revision()!=base){fail("native wheel did not scroll real arrangement");return;}
  reveal(first);QTest::qWait(100);
  // Software-sized view checks are structural assertions, never GPU/H0 timings.
  for(const auto size:{QSize(1280,720),QSize(1920,1080)}) {
    window->resize(size);window->setProperty("compact",false);window->setProperty("pixelsPerBeat",225.0);
    QTest::qWait(200);
    if(!bounded() || rect(first).isEmpty() || revision()!=base){fail("comfortable viewport/zoom bounds or selection invalid");return;}
    window->setProperty("compact",true);QTest::qWait(200);
    if(!bounded() || rect(first).isEmpty() || revision()!=base){fail("compact viewport bounds or selection invalid");return;}
    window->grabWindow().save(screenshot+QString(".%1x%2.png").arg(size.width()).arg(size.height()));
  }
  window->resize(1280,720);window->setProperty("compact",false);window->setProperty("pixelsPerBeat",92.0);QTest::qWait(200);
  const auto paints=arrangement->property("previewPaints").toULongLong();
  const auto maps=arrangement->property("overviewPaints").toULongLong();
  for(int i=0;i<20;++i) {session->setProperty("position",0.125+i*0.25);QTest::qWait(20);}
  if(!maps || arrangement->property("overviewPaints").toULongLong()!=maps){fail("cursor-only update repainted the arrangement overview");return;}
  if(arrangement->property("previewPaints").toULongLong()!=paints || revision()!=base){fail("cursor-only update repainted clip previews/edited document");return;}
  dispatch("select",QString());QTest::qWait(100);
  auto start=point(first);
  QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,start);QTest::qWait(100);
  for(int i=1;i<=20;++i)QTest::mouseMove(window,start+QPoint(i*2,0),2);
  QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,start+QPoint(40,0),20);
  if(revision()!=base+1){fail("dense drag must commit one transaction");return;}
  if(!settle([session](){return !session->property("busy").toBool();})){fail("dense edit journal did not drain");return;}
  dispatch("edit.undo");
  if(revision()!=base+2 || project()["tracks"].toArray()!=data["tracks"].toArray()){fail("dense drag undo did not restore exact summaries/IDs");return;}
  if(!settle([session](){return !session->property("busy").toBool();})){fail("drag undo did not drain");return;}
  dispatch("select",last);QTest::qWait(100);reveal(first);QTest::qWait(100);
  timeline->setProperty("contentX",80.0);QTest::qWait(100);
  if(rect(first).isEmpty() || session->property("selected").toString()!=last){fail("partial unselected clip setup failed");return;}
  start=point(first);QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,start);QTest::qWait(100);
  QTest::mouseMove(window,start+QPoint(25,0),20);QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,start+QPoint(25,0),20);
  if(revision()!=base+3){fail("first selection of partially visible clip cancelled its own drag");return;}
  if(!settle([session](){return !session->property("busy").toBool();})){fail("partial drag did not drain");return;}
  dispatch("edit.undo");
  if(revision()!=base+4 || project()["tracks"].toArray()!=data["tracks"].toArray()){fail("partial drag undo was not exact");return;}
  const auto stable=base+4;
  QTest::qWait(100);start=point(first);
  QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,start);QTest::mouseMove(window,start+QPoint(40,0),20);
  QTest::keyClick(window,Qt::Key_Escape);QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,start+QPoint(40,0),20);
  if(revision()!=stable){fail("dense Escape committed gesture");return;}
  // Scroll/recycling must revoke the gesture, even if the release lands in a
  // different recycled lane at the same screen coordinate.
  start=point(first);QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,start);QTest::mouseMove(window,start+QPoint(30,0),20);
  reveal(last);QTest::qWait(100);QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,start+QPoint(30,0),20);
  if(revision()!=stable){fail("recycled lane committed stale gesture");return;}
  dispatch("select",last);QTest::qWait(100);start=point(last);
  QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,start);QTest::mouseMove(window,start+QPoint(-30,0),20);
  dispatch("select",first);QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,start+QPoint(-30,0),20);
  if(revision()!=stable){fail("selection change committed stale gesture");return;}
  if(!settle([session](){return !session->property("busy").toBool();})){fail("undo journal did not drain");return;}
  // A real concurrent command advances revision, cancelling the old gesture;
  // undo restores its content while keeping the revision monotone.
  QTest::qWait(100);start=point(first);
  QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,start);QTest::mouseMove(window,start+QPoint(30,0),20);
  dispatch("transport.tempo",QString(),121.0);QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,start+QPoint(30,0),20);
  if(revision()!=stable+1 || project()["tracks"].toArray()!=data["tracks"].toArray()){fail("revision change let stale gesture mutate placement");return;}
  if(!settle([session](){return !session->property("busy").toBool();})){fail("tempo journal did not drain");return;}
  dispatch("edit.undo");
  if(revision()!=stable+2 || project()["tempo"]!=data["tempo"]){fail("concurrent command undo failed");return;}
  if(!settle([session](){return !session->property("busy").toBool();})){fail("last dense journal did not drain");return;}
  qInfo()<<"UI_CORPUS_SAVE_START:"<<total.elapsed()<<session->property("status")<<session->property("dirty");
  dispatch("project.save");
  if(!settle([session](){return !session->property("dirty").toBool();},15000)){qInfo()<<"save diagnostics"<<total.elapsed()<<session->property("status")<<session->property("busy")<<session->property("durability_status");fail("dense save has no durable receipt");return;}
  const auto previousGeneration=project()["session"].toString();
  start=point(first);QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,start);QTest::mouseMove(window,start+QPoint(30,0),20);
  dispatch("project.open",project()["dir"].toString());
  if(!settle([&](){return !session->property("busy").toBool() && project()["session"].toString()!=previousGeneration;})){fail("dense reopen did not advance session generation");return;}
  QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,start+QPoint(30,0),20);
  if(revision()!=stable+2 || project()["tracks"].toArray()!=data["tracks"].toArray()){fail("old-generation gesture edited reopened project");return;}
  // Project bindings can settle before an asynchronously queued Canvas paint.
  // A nonempty geometric rectangle does not prove that the reopened clip was
  // actually drawn. Await its fill in the real frame without changing selection
  // or forcing another projection/paint that could conceal an invalidation bug.
  QImage captured;
  // The unselected body is Qt.darker(trackColor, 4.3) in the studio palette.
  const QColor expected=QColor(data["tracks"].toArray().first().toObject()["color"].toString()).darker(430);
  if(!expected.isValid() || !settle([&](){
    const auto r=rect(first);
    if(r.isEmpty())return false;
    captured=window->grabWindow();
    const auto p=arrangement->mapToScene(QPointF(r.center().x(),r.bottom()-2));
    const auto scale=captured.devicePixelRatio();
    const QPoint pixel(qRound(p.x()*scale),qRound(p.y()*scale));
    if(!captured.rect().contains(pixel))return false;
    const auto actual=captured.pixelColor(pixel);
    // A nonselected clip uses the product's dark track fill; sample its
    // interior gutter below the note preview, away from text and border.
    return qAbs(actual.red()-expected.red())<=5 && qAbs(actual.green()-expected.green())<=5 && qAbs(actual.blue()-expected.blue())<=5;
  })) {fail("reopened viewport never painted the first canonical clip");return;}
  if(!captured.save(screenshot)){fail("dense capture failed");return;}
  if(!typeErrors.isEmpty()){qCritical()<<typeErrors;fail("QML TypeError during actual dense selection/undo/reopen");return;}
  qInfo()<<"UI_CORPUS_PASS: actual64tracks/2000clips/100000notes; complete keyboard and semantic selection; viewport bounds1280/1920 and compact; cursor-only paints stable; drag1undo/Escape0/recycling/selection/revision/generation cancellation; durable save/reopen and actual clip pixels after asynchronous Canvas paint. NOT_RUN_ENVIRONMENT GPU/H0/Orca/native display/audio.";
  QCoreApplication::exit(0);
}
