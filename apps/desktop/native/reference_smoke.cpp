#include "smoke_windows.h"
#define QT_GUI_LIB
#include "reference_smoke.h"
#include "compressor_graph_smoke.h"
#include <QAccessible>
#include <QGuiApplication>
#include <QIcon>
#include <QElapsedTimer>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QQuickWindow>
#include <QQuickItem>
#include <QTest>
#include <functional>
#include <cmath>
namespace {
QQuickItem* item(QQuickItem* root,const QString& name){if(root->objectName()==name)return root;for(auto* child:root->childItems())if(auto* found=item(child,name))return found;return nullptr;}
bool until(const std::function<bool()>& f){QElapsedTimer t;t.start();while(t.elapsed()<10000){if(f())return true;QTest::qWait(10);}return f();}
bool inside(QQuickItem* c,QQuickWindow* window){if(!c||!c->isVisible())return false;auto rect=c->mapRectToScene(QRectF(0,0,c->width(),c->height()));if(!QRectF(0,0,window->width(),window->height()).contains(rect))return false;for(auto* p=c->parentItem();p;p=p->parentItem())if(p->clip()&&!p->mapRectToScene(QRectF(0,0,p->width(),p->height())).contains(rect))return false;return true;}
}
void runStudioReferenceSmoke(QQuickWindow* window,QObject* session,const QString& shot){
    const SmokeWindows views(window);
 auto fail=[&](const char* message){qCritical()<<"UI_REFERENCE_FAIL:"<<message<<session->property("status");window->grabWindow().save(shot+".failure.png");QCoreApplication::exit(7);};
 auto project=[&](){return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object();};
 auto revision=[&](){return project()["revision"].toString().toULongLong();};
 auto dispatch=[&](const QString& id,const QString& target=QString(),double value=0.0){return QMetaObject::invokeMethod(session,"dispatch",Qt::DirectConnection,Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,value),Q_ARG(double,0.));};
 auto settled=[&](){return until([&](){return !session->property("busy").toBool();});};
 auto click=[&](QQuickItem* c){if(!c||!inside(c,c->window())||!c->isEnabled())return false;QTest::mouseClick(c->window(),Qt::LeftButton,Qt::NoModifier,c->mapToScene(QPointF(c->width()/2,c->height()/2)).toPoint());return settled();};
 window->requestActivate();QTest::qWait(30);
 const auto data=project();if(data["tracks"].toArray().size()!=5||data["clipList"].toArray().size()!=5){fail("five canonical tracks/clips required");return;}
 const auto first=data["clipList"].toArray().first().toObject()["id"].toString();
 const auto track=data["tracks"].toArray().first().toObject()["id"].toString();
 if(!dispatch("select",first)||!settled()){fail("select real first audio clip");return;}
 const auto detail=QJsonDocument::fromJson(session->property("selected_clip_projection").toString().toUtf8()).object();
 if(detail["sourceMetadata"].toObject()["sampleRate"].toInt()!=44100||detail["waveform"].toArray().isEmpty()||detail["displayName"]!="Drums"){fail("source metadata and waveform must be canonical");return;}
 const auto base=revision();
 auto* about = window->findChild<QObject*>("aboutDialog");
 auto* button = item(window->contentItem(), "aboutButton");
 auto* logo = item(window->contentItem(), "windowLogo");
 if (QCoreApplication::applicationName() != "GenJey Studio" || QGuiApplication::desktopFileName() != "io.github.ogensec.genjeystudio"
     || window->title().isEmpty() || window->title() != window->property("projectCaption").toString()
     || !about || !button || !logo
     || !logo->property("ready").toBool() || !QAccessible::queryAccessibleInterface(button)
     || !QAccessible::queryAccessibleInterface(button)->text(QAccessible::Name).contains("GenJey Studio")) {
     fail("application identity, accessible logo or embedded SVG"); return;
 }
 for (int pixels : {16, 32, 64, 256}) {
     if (window->icon().pixmap(QSize(pixels, pixels), 1.0).size() != QSize(pixels, pixels)) {
         fail("native icon must scale"); return;
     }
 }
 window->resize(1280,720);
 QTest::qWait(100);
 if (!window->flags().testFlag(Qt::FramelessWindowHint)) {
     fail("custom window chrome must replace the native title bar"); return;
 }
 for (const auto* name : {"minimizeWindowButton", "maximizeWindowButton", "closeWindowButton", "windowMoveArea",
                          "windowResize_0", "windowResize_7", "exportMenuButton", "toggleInspectorButton"}) {
     if (!inside(item(window->contentItem(), name), window)) { qCritical() << name; fail("custom frame geometry"); return; }
 }
 auto* moveArea = item(window->contentItem(), "windowMoveArea");
 const auto titlePoint = moveArea->mapToScene(moveArea->boundingRect().center()).toPoint();
 QTest::mouseDClick(window, Qt::LeftButton, Qt::NoModifier, titlePoint);
 if (!until([&] { return window->visibility() == QWindow::Maximized; })) {
     fail("double-click title"); return;
 }
 QTest::qWait(60);
 if (item(window->contentItem(), "windowResize_0")->isVisible()
     || !click(item(window->contentItem(), "maximizeWindowButton"))
     || !until([&] { return window->visibility() == QWindow::Windowed; })) {
     fail("double-click title and restore through frame control"); return;
 }
 window->resize(1280,720);
 QTest::qWait(70);
 if (!click(button) || !until([&] { return about->property("opened").toBool(); })) {
     fail("click logo to open About"); return;
 }
 auto* large = item(window->contentItem(), "aboutLogo");
 auto* version = item(window->contentItem(), "aboutVersion");
 if (!inside(large, window) || !large->property("ready").toBool() || !inside(version,window)
     || QCoreApplication::applicationVersion().isEmpty()
     || !version->property("text").toString().contains(QCoreApplication::applicationVersion())
     || !window->grabWindow().save(shot+".about.png")) {
     fail("large logo or version in About"); return;
 }
 auto* license = window->findChild<QObject*>("licenseDialog");
 auto* legal = item(window->contentItem(), "licenseButton");
 if (!license || !inside(legal, window) || !click(legal) ||
     !until([&] {return license->property("opened").toBool();})) {
     fail("license access from About"); return;
 }
 auto* body = item(window->contentItem(), "licenseBody");
 const auto terms = body ? body->property("text").toString() : QString();
 if (!terms.contains("GNU GENERAL PUBLIC LICENSE") || !terms.contains("END OF TERMS AND CONDITIONS")
     || !terms.contains("why-not-lgpl.html") || !body->property("readOnly").toBool()) {
     fail("offline GPL text"); return;
 }
 QTest::keyClick(window, Qt::Key_Escape);
 if (!until([&] {return !license->property("visible").toBool();}) || !about->property("visible").toBool()) {
     fail("return to About from license"); return;
 }
 qInfo() << "GPL_TEXT_PASS";
 QTest::keyClick(window, Qt::Key_Escape);
 if (!until([&] {return !about->property("visible").toBool();}) || base != revision()) {
     fail("About must dismiss without edits"); return;
 }
 qInfo() << "GENJEY_BRAND_PASS" << QCoreApplication::applicationVersion();
 QTest::keyClick(window, Qt::Key_P, Qt::ControlModifier);
 auto* query = item(window->contentItem(), "commandSearch");
 auto* exportDialog = window->findChild<QObject*>("productionDialog");
 if (!query || !exportDialog || !until([&] { return query->hasActiveFocus(); })) {
     fail("palette keyboard focus"); return;
 }
 query->setProperty("text", "Ctrl+E");
 QTest::qWait(50);
 QTest::keyClick(window, Qt::Key_Return);
 if (!until([&] { return exportDialog->property("opened").toBool(); }) || revision()!=base) {
     fail("search by shortcut, then Enter for WAV settings"); return;
 }
 QTest::keyClick(window, Qt::Key_Escape);
 if (!until([&] { return !exportDialog->property("visible").toBool(); })) { fail("exit WAV settings"); return; }
 qInfo() << "COMMAND_PALETTE_PASS";
 auto* search=item(window->contentItem(),"browserSearch");auto* clips=item(window->contentItem(),"clipList");
 if(!search||!clips){fail("real project search and accessible clip list");return;}
 QTest::keyClick(window, Qt::Key_F, Qt::ControlModifier);
 if (!until([&] { return search->hasActiveFocus(); })) { fail("Ctrl+F focuses the browser"); return; }
 search->setProperty("text","Bass");QTest::qWait(40);
 if(clips->property("count").toInt()!=1||revision()!=base||session->property("selected").toString()!=first){fail("project search must filter without editing or selecting");return;}
 search->setProperty("text","");QTest::qWait(40);
 if(clips->property("count").toInt()!=5){fail("clear search must restore full canonical clip list");return;}
 for (const auto& words : {"synthetique texture", "reverberation drums"}) {
     search->setProperty("text", words);
     QTest::qWait(35);
     if (clips->property("count").toInt()!=1) { qCritical()<<words;fail("accent and insert search");return; }
 }
 search->setProperty("text", "");
 auto* filter=item(window->contentItem(),"browserFilter");
 auto* sort=item(window->contentItem(),"browserSort");
 if (!inside(filter,window)||!inside(sort,window)) { fail("browser filters unavailable");return; }
 filter->forceActiveFocus();
 QTest::keyClick(window, Qt::Key_Down);
 QTest::keyClick(window, Qt::Key_Down);
 QTest::qWait(60);
 if (clips->property("count").toInt()!=2 || !click(item(window->contentItem(),"browserClearSearch"))
     || clips->property("count").toInt()!=5 || revision()!=base || session->property("selected").toString()!=first) {
     fail("filter notes and reset without changing selection");return;
 }
 qInfo()<<"LIBRARY_FILTER_PASS";
 for(const auto size:{QSize(1280,720),QSize(1755,900),QSize(1920,1080)}){
  window->resize(size);QTest::qWait(200);
  if(!click(item(window->contentItem(),"fitArrangementButton"))){fail("fit visible content");return;}
  for(const auto* name:{"aboutButton","windowLogo","windowTitleBar","projectBrowser","clipInspector","arrangementView","audioClipEditor","sampleEffectsButton","duplicateButton","isolateSampleWithFx","moveAt","trimLeft","trimRight","clipGain","saveButton","playButton","exportButton","inspectorClipGain","inspectorClipGainApply"}){
   auto* c=item(window->contentItem(),name);if(!inside(c,window)){qCritical()<<"UI_REFERENCE_CLIPPED:"<<name;fail("real reference control or panel outside its viewport");return;}
  }
  if(revision()!=base){fail("resizing edited the project");return;}
  QTest::mouseMove(window, QPoint(window->width()/2, 17));
  QTest::qWait(50);
  const auto output=shot+"."+QString::number(size.width())+"x"+QString::number(size.height())+".png";
  if(!window->grabWindow().save(output)){fail("real reference screenshot");return;}
 }
 window->resize(1100,700); QTest::qWait(100);
 for (const auto* name : {"masteringButton", "exportButton", "exportMenuButton", "playButton", "saveButton", "windowTitleBar",
                          "fitArrangementButton", "arrangementView", "toggleInspectorButton", "closeWindowButton"}) {
     if (!inside(item(window->contentItem(), name), window)) { qCritical() << name; fail("compact workspace"); return; }
 }
 if (!window->grabWindow().save(shot+".1100x700.png")) { fail("compact workspace screenshot"); return; }
 window->resize(1755,900);QTest::qWait(100);
 auto* listen=window->findChild<QQuickWindow*>("masterMonitor");
 if (!listen || !click(item(window->contentItem(),"monitorButton")) ||
     !until([&]{return listen->isVisible();})) {
     fail("open master monitor without a device"); return;
 }
 listen->resize(612,434);
 QTest::qWait(100);
 for (const auto* name : {"monitorHold","monitorMono","monitorReset","monitorClose"}) {
     auto* button=item(listen->contentItem(),name);
     if (!button || !button->isVisible()
         || !QRectF(0,0,listen->width(),listen->height()).contains(button->mapRectToScene(button->boundingRect()))
         || (button->objectName()!="monitorClose" && button->isEnabled())) {
         fail("compact, inactive master monitor"); return;
     }
 }
 if (!listen->grabWindow().save(shot+".monitor-idle.png")) {fail("master panel capture");return;}
 QTest::keyClick(listen,Qt::Key_Escape);
 if (!until([&]{return !listen->isVisible();}) || revision()!=base) {
     fail("Escape closes monitor without editing");return;
 }
 window->requestActivate();
 QTest::qWait(80);
 auto* browser = item(window->contentItem(), "projectBrowser");
 auto* splitter = item(window->contentItem(), "browserHandle");
 auto* inspector = item(window->contentItem(), "clipInspector");
 auto* toggle = item(window->contentItem(), "toggleInspectorButton");
 if (!inside(browser, window) || !inside(splitter, window) || !inside(inspector, window) || !click(toggle)
     || !until([&] {return !inspector->isVisible();}) || !click(toggle) || !until([&] {return inside(inspector, window);})) {
     fail("toggle inspector and restore"); return;
 }
 const auto oldWidth = browser->width();
 splitter->forceActiveFocus();
 QTest::keyClick(window, Qt::Key_Right);
 if (!until([&] { return browser->width() > oldWidth; })) { fail("keyboard splits"); return; }
 QTest::keyClick(window, Qt::Key_Home);
 if (!until([&] { return browser->width() == oldWidth; }) || revision() != base) {
     fail("restore panel width without edits"); return;
 }
 const auto pointOnSplitter = splitter->mapToScene(splitter->boundingRect().center()).toPoint();
 QTest::mousePress(window, Qt::LeftButton, Qt::NoModifier, pointOnSplitter);
 QTest::mouseMove(window, pointOnSplitter + QPoint(40, 0), 30);
 QTest::mouseRelease(window, Qt::LeftButton, Qt::NoModifier, pointOnSplitter + QPoint(40, 0));
 if (!until([&] {return browser->width() == oldWidth + 40;})) { fail("drag browser splitter"); return; }
 splitter->forceActiveFocus();
 QTest::keyClick(window, Qt::Key_Home);
 if (!until([&] {return browser->width() == oldWidth;}) || revision()!=base) { fail("splitter reset"); return; }
 qInfo() << "CUSTOM_FRAME_PASS maximize and restore, layout, search, inspector, pointer and keyboard splitters";
 auto* mixer=item(window->contentItem(),"mixerButton");auto* manager=window->findChild<QObject*>("trackManager");
 if(!manager||!click(mixer)||!until([&](){return manager->property("visible").toBool()&&mixer->property("highlighted").toBool();})){fail("mixer control must reflect actual dialog state");return;}
 QMetaObject::invokeMethod(manager,"close");if(!until([&](){return !manager->property("visible").toBool()&&!mixer->property("highlighted").toBool();})||revision()!=base){fail("closing mixer must reset its visible state without edits");return;}
 if(!click(item(window->contentItem(),"arrangementMute_"+track))||revision()!=base+1||!project()["tracks"].toArray().first().toObject()["muted"].toBool()){fail("real header mute and one command");return;}
 dispatch("edit.undo");if(!settled()||project()["tracks"].toArray()!=data["tracks"].toArray()){fail("header undo restores exact tracks");return;}
 if(!click(item(window->contentItem(),"inspectorBypassEffect_0"))||!project()["tracks"].toArray().first().toObject()["effects"].toArray().first().toObject()["bypassed"].toBool()){fail("inspector controls actual track insert");return;}
 dispatch("edit.undo");if(!settled()||project()["tracks"].toArray()!=data["tracks"].toArray()){fail("insert bypass undo");return;}
 if(!dispatch("track.gain",track,3.25)||!settled()){fail("gain3.25 admission");return;}
 auto* slider=item(window->contentItem(),"trackLevel");
 if(!slider||std::abs(slider->property("value").toDouble()-3.25)>0.00001||slider->property("to").toDouble()!=4.0){fail("fader must represent full canonical0..4 range");return;}
 auto* handle=qobject_cast<QQuickItem*>(slider->property("handle").value<QObject*>());
 if(!handle||!inside(slider,window)){fail("actual slider handle");return;}
 auto point=handle->mapToScene(QPointF(handle->width()/2,handle->height()/2)).toPoint();
 auto before=revision();slider->forceActiveFocus();QTest::keyClick(window,Qt::Key_Tab);QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,point);QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,point);QTest::qWait(50);
 if(revision()!=before){fail("no movement on gain>2 edited mix");return;}
 slider->forceActiveFocus();QTest::keyClick(window,Qt::Key_Left);
 if(!settled()||revision()!=before+1||project()["tracks"].toArray().first().toObject()["gain"].toDouble()>=3.25){qCritical()<<"FADER_KEYBOARD:"<<before<<revision()<<slider->property("value")<<project()["tracks"].toArray().first().toObject()["gain"]<<window->activeFocusItem();fail("keyboard fader did not produce one actual command");return;}
 dispatch("edit.undo");if(!settled()){fail("keyboard fader undo");return;}
 before=revision();point=handle->mapToScene(QPointF(handle->width()/2,handle->height()/2)).toPoint();
 QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,point);QTest::mouseMove(window,point-QPoint(18,0),25);QTest::keyClick(window,Qt::Key_Escape);QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,point-QPoint(18,0));QTest::qWait(50);
 if(revision()!=before||std::abs(project()["tracks"].toArray().first().toObject()["gain"].toDouble()-3.25)>0.00001
    || std::abs(slider->property("value").toDouble()-3.25)>0.00001){fail("Escape committed fader preview");return;}
 const auto second=data["clipList"].toArray().at(1).toObject()["id"].toString();
 dispatch("select",second);if(!settled()||std::abs(slider->property("value").toDouble()-data["tracks"].toArray().at(1).toObject()["gain"].toDouble())>0.00001){fail("Escape destroyed canonical fader binding on another track");return;}
 dispatch("select",first);if(!settled()||std::abs(slider->property("value").toDouble()-3.25)>0.00001){fail("fader selection restoration");return;}
 dispatch("edit.undo");if(!settled()||project()["tracks"].toArray()!=data["tracks"].toArray()){fail("setup gain undo must restore source tracks");return;}
 auto* dial=item(window->contentItem(),"inspectorClipGainDial");if(!dial||!inside(dial,window)){fail("clip gain dial outside viewport");return;}
 before=revision();point=dial->mapToScene(QPointF(dial->width()/2,4)).toPoint();dial->forceActiveFocus();
 QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,point);QTest::mouseMove(window,point+QPoint(16,15),25);QTest::keyClick(window,Qt::Key_Escape);QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,point+QPoint(16,15));QTest::qWait(50);
 if(revision()!=before||QJsonDocument::fromJson(session->property("selected_clip_projection").toString().toUtf8()).object()["gain"]!=detail["gain"]){fail("Escape committed clip gain preview");return;}
 if(!dispatch("project.save")||!until([&](){return !session->property("dirty").toBool()&&!session->property("busy").toBool();})){fail("final durable save");return;}
 // Exercise persistent UI data through the isolated in-memory settings backend.
 auto* shelf=window->findChild<QObject*>("projectShelf");
 auto* library=window->findChild<QObject*>("effectLibrary");
 auto openPopup=[&](QObject* dialog, Qt::Key key, Qt::KeyboardModifiers mods=Qt::NoModifier) {
     window->contentItem()->forceActiveFocus();
     QTest::keyClick(window,key,mods);
     QTest::qWait(80);
     return dialog && dialog->property("opened").toBool();
 };
 auto dismiss=[&](QObject* dialog) {
     QTest::keyClick(window,Qt::Key_Escape);
     return until([&]{return !dialog->property("visible").toBool();});
 };
 auto tap=[&](const QString& name) {
     QTest::qWait(40);
     if (!click(item(views.current()->contentItem(),name))) {
         qCritical()<<"unavailable"<<name;return false;
     }
     QTest::qWait(40);
     return true;
 };
 const auto initial=revision();
 if (!openPopup(shelf,Qt::Key_O,Qt::ControlModifier | Qt::ShiftModifier) || !tap("pinProject")
     || !shelf->property("pinned").toBool() || !dismiss(shelf)
     || !openPopup(shelf,Qt::Key_O,Qt::ControlModifier | Qt::ShiftModifier)
     || !shelf->property("pinned").toBool() || !tap("pinProject") || shelf->property("pinned").toBool()
     || !dismiss(shelf) || revision()!=initial) { fail("bookmark roundtrip");return; }
 if (!openPopup(library,Qt::Key_F6) || !inside(item(window->contentItem(),"applyFxChain"),window)
     || !window->grabWindow().save(shot+".chains.png")) {fail("F6 opens chain editor");return;}
 auto* name=item(window->contentItem(),"chainNameInput");
 if (!name || !name->setProperty("text","Extrait test") || !tap("saveFxChain")
     || !library->property("personal").toBool() || !dismiss(library) || revision()!=initial) {
     fail("save an insert chain locally without changing project"); return;
 }
 if (!tap("inspectorEffectLibrary") || !tap("personalFxTab") || !tap("applyFxChain")
     || revision()!=initial+1) {fail("recall an independent insert chain");return;}
 const auto effects=project()["tracks"].toArray().first().toObject()["effects"].toArray();
 if (effects.size()!=4 || effects[0].toObject()["id"]==effects[2].toObject()["id"]
     || effects[0].toObject()["program"]!=effects[2].toObject()["program"]
     || effects[1].toObject()["program"]!=effects[3].toObject()["program"]) {
     fail("independent effects and exact program order");return;
 }
 if (!tap("inspectorBypassAll") || revision()!=initial+2) {fail("one bypass transaction");return;}
 for (auto fx:project()["tracks"].toArray().first().toObject()["effects"].toArray()) {
     if (!fx.toObject()["bypassed"].toBool()) {fail("rack bypass");return;}
 }
 for(int i=0;i<2;++i) {
     if (!dispatch("edit.undo") || !settled()) {fail("chain undo admission");return;}
 }
 if (project()["tracks"].toArray()!=data["tracks"].toArray()) {fail("exact undo of rack edits");return;}
 if (!openPopup(library,Qt::Key_F6) || !tap("applyFxChain") || revision()!=initial+5 ||
     project()["tracks"].toArray().first().toObject()["effects"].toArray().size()!=4 ||
     !dispatch("edit.undo") || !settled()) {fail("factory delay and reverb undo");return;}
 qInfo()<<"CHAIN_PRESET_PASS";
 if (!tap("sampleEffectsButton") || !tap("selectEffect_1") || !tap("reverbLong_1")) {fail("long reverb preset");return;}
 auto* room=item(views.current()->contentItem(), "effectFirst_1");
 auto* send=item(views.current()->contentItem(), "reverbReturn_1");
 if (!room || !send || !room->setProperty("text", "0,7") || send->isEnabled()
     || !room->setProperty("text", "0.85") || !send->isEnabled()) {fail("unapplied reverb settings guard");return;}
 QTest::mouseMove(views.current(),QPoint(16, 105));
 QTest::qWait(70);
 const auto hall = project()["tracks"].toArray().first().toObject()["effects"].toArray().last().toObject()["program"].toObject();
 if (std::abs(hall["mix"].toDouble()-.45)>.00001 || std::abs(hall["damping"].toDouble()-.25)>.00001
     || std::abs(hall["room_size"].toDouble()-.85)>.00001 || !views.current()->grabWindow().save(shot+".reverb.png")
     || !tap("reverbReturn_1") || !tap("confirmReverbReturn")) {fail("reverb preset and send controls");return;}
 const auto routed=project()["tracks"].toArray();
 if (routed.size()!=6 || routed.first().toObject()["effects"].toArray().size()!=1
     || routed[1].toObject()["kind"]!="Bus" || routed[1].toObject()["effects"].toArray().size()!=1
     || routed[1].toObject()["effects"].toArray().at(0).toObject()["program"].toObject()["mix"].toDouble()!=1.
     || !tap("managerOrganizationTab") || !tap("managerTrack_"+routed[1].toObject()["id"].toString()) || !tap("reverbShort_0")) {
     fail("dedicated return selection and room preset");return;
 }
 const auto roomBus=project()["tracks"].toArray()[1].toObject()["effects"].toArray().first().toObject()["program"].toObject();
 if (roomBus["mix"].toDouble()!=1. || std::abs(roomBus["room_size"].toDouble()-.38)>.00001
     || !dispatch("edit.undo") || !settled() || project()["tracks"].toArray()!=routed
     || !tap("managerTrack_"+track) || !dispatch("edit.undo") || !settled() || !dispatch("edit.undo") || !settled()
     || project()["tracks"].toArray()!=data["tracks"].toArray()) {fail("one undo per reverb operation");return;}
 QMetaObject::invokeMethod(manager,"close");
 qInfo()<<"REVERB_RETURN_PASS";
 // Selecting the new bus cleared the clip. Explicitly select it before
 // changing projects so the test cannot pass with an empty selection.
 if (!dispatch("select",first) || !settled() || session->property("selected").toString()!=first) {
     fail("clip selection before project switch");return;
 }
 const auto beforeSwitch=project();
 // A failed switch must preserve the dirty project, selection and history.
 if (!session->property("dirty").toBool() ||
     !QMetaObject::invokeMethod(shelf, "request", Q_ARG(QVariant,QVariant(shot+".missing-project"))) ||
     !tap("openWithoutSave") || !session->property("dirty").toBool()
     || project()["tracks"].toArray()!=data["tracks"].toArray()
     || session->property("selected").toString()!=first || project()["revision"]!=beforeSwitch["revision"]
     || project()["canUndo"]!=beforeSwitch["canUndo"] || project()["canRedo"]!=beforeSwitch["canRedo"]
     || !dispatch("project.save") || !settled() || session->property("dirty").toBool()) {
     fail("failed switch retains the active project"); return;
 }
 qInfo()<<"PROJECT_SHELF_PASS";
 // Exercise the non-modal editor through real controls and the canonical projection.
 auto* editor=window->findChild<QObject*>("effectEditor");
 auto fxAt=[&](int i) {
     return project()["tracks"].toArray().first().toObject()["effects"].toArray().at(i).toObject();
 };
 auto programAt=[&](int i) {return fxAt(i)["program"].toObject();};
 const auto originalFx=programAt(1);
 const auto classicId=fxAt(1)["id"].toString();
 if (!editor || !tap("inspectorEditEffect_1") || !editor->property("opened").toBool()
     || editor->property("kind").toString()!="Reverb" || !tap("fxUpgradeRoom")
     || classicId.isEmpty() || fxAt(1)["id"].toString()!=classicId || programAt(1)["kind"]!="Reverb2" || programAt(1)["decay_s"].toDouble()!=12
     || programAt(1)["mix"]!=originalFx["mix"] || programAt(1)["room_size"]!=originalFx["room_size"]
     || !tap("fxDecay_20") || programAt(1)["decay_s"].toDouble()!=20
     || !tap("fxPredivision_32") || programAt(1)["predelay_ms"].toInt()!=qRound(7500./project()["tempo"].toDouble())
     || !tap("fxKnob_decay_s_entry")) {fail("upgrade in place, 20 s and tempo predelay");return;}
 QTest::keyClick(window,Qt::Key_A,Qt::ControlModifier);
 for (const char digit : QByteArray("15,25")) QTest::keyClick(window,digit);
 QTest::keyClick(window,Qt::Key_Return);
 if (!settled() || programAt(1)["decay_s"].toDouble()!=15.25 || !tap("fxPreset_3")
     || programAt(1)["decay_s"].toDouble()!=20 || !inside(item(window->contentItem(),"fxKnob_mix_entry"),window)
     || !window->grabWindow().save(shot+".reverb2.png") || !tap("fxRoomPage_1")
     || !inside(item(window->contentItem(),"fxKnob_mod_rate_hz_entry"),window)
     || !tap("fxKnob_bass_ratio_entry")) {fail("exact decay, full room and tone panels");return;}
 QTest::keyClick(window,Qt::Key_A,Qt::ControlModifier);
 QTest::keyClick(window,Qt::Key_2);
 QTest::keyClick(window,Qt::Key_Return);
 if (!settled() || programAt(1)["bass_ratio"].toDouble()!=2 || !window->grabWindow().save(shot+".reverb2-tone.png")
     || !tap("fxRoomPage_0") || !tap("fxCompare_A") || programAt(1)!=originalFx || !tap("fxCompare_B")
     || programAt(1)["decay_s"].toDouble()!=20 || programAt(1)["bass_ratio"].toDouble()!=2) {
     fail("bass multiplier, exact A/B restore across versions");return;
 }
 for(int i=0;i<8;++i) {
     if (!dispatch("edit.undo") || !settled()) {fail("undo each reverb 2 operation");return;}
 }
 if (programAt(1)!=originalFx || fxAt(1)["id"].toString()!=classicId) {fail("undo restores the original room");return;}
 // End the A/B comparison session before exercising the separate Space workflow.
 if (!tap("fxClose") || !tap("inspectorEditEffect_1") || editor->property("side").toString()!="A") {
     fail("reopen classic room with a fresh A/B comparison");return;
 }
 qInfo()<<"REVERB_2_PASS";
 const auto fxStart=revision();
 if (!tap("fxPreset_2")
     || revision()!=fxStart+1 || std::abs(programAt(1)["room_size"].toDouble()-.94)>1e-5) {
     fail("reverb editor directly from clip inspector");return;
 }
 const auto changedFx=programAt(1);
 if (!tap("fxCompare_A") || programAt(1)!=originalFx || !dispatch("edit.undo") || !settled()
     || programAt(1)!=changedFx || editor->property("side").toString()!="B"
     || !tap("fxCompare_A") || programAt(1)!=originalFx || !tap("fxCompare_B") || programAt(1)!=changedFx
     || !tap("fxConvert") || programAt(1)["kind"]!="Space"
     || programAt(1)["room_size"]!=changedFx["room_size"] || !tap("fxPreset_2")
     || !tap("fxKnob_predelay_ms_entry")) {fail("A/B, undo, convert and select exact input");return;}
 QTest::keyClick(window,Qt::Key_A,Qt::ControlModifier);
 QTest::keyClick(window,Qt::Key_4);
 QTest::keyClick(window,Qt::Key_7);
 QTest::keyClick(window,Qt::Key_Return);
 if (!settled() || programAt(1)["predelay_ms"].toInt()!=47) {fail("type exact predelay");return;}
 auto* mixDial=item(window->contentItem(),"fxKnob_mix_dial");
 if (!inside(mixDial,window)) {fail("mix dial geometry");return;}
 const auto startPoint=mixDial->mapToScene(mixDial->boundingRect().center()).toPoint();
 const auto endPoint=startPoint+QPoint(0,-29);
 const auto beforeGesture=revision();
 for (const auto cancelKey : {Qt::Key_Escape,Qt::Key_Z,Qt::Key_unknown}) {
     QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,startPoint);
     QTest::mouseMove(window,endPoint,25);
     if (revision()!=beforeGesture) {fail("editing a dial must not commit intermediate settings");return;}
     if (cancelKey!=Qt::Key_unknown)
         QTest::keyClick(window,cancelKey,cancelKey==Qt::Key_Z?Qt::ControlModifier:Qt::NoModifier);
     QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,endPoint);
     QTest::qWait(50);
     if (!settled() || !editor->property("visible").toBool()
         || revision()!=beforeGesture+(cancelKey==Qt::Key_unknown?1:0)) {
         fail("Escape/Undo discard draft, release commits exactly one change");return;
     }
 }
 QTest::mouseMove(window,QPoint(18,18));
 QTest::qWait(70);
 if (programAt(1)["mix"].toDouble()<=.6 || !dispatch("edit.undo") || !settled()
     || std::abs(programAt(1)["mix"].toDouble()-.56)>1e-5
     || !window->grabWindow().save(shot+".fx-reverb.png") || !tap("fxBypass") || !fxAt(1)["bypassed"].toBool()
     || !tap("fxBypass") || fxAt(1)["bypassed"].toBool() || !tap("fxSlot_0") || !tap("fxConvert")
     || programAt(0)["kind"]!="PingPong" || !tap("fxPreset_1") || !tap("fxDivision_3")) {
     fail("mix, bypass, slot switch and alternating echoes");return;
 }
 const auto expectedDelay=std::round(45000./project()["tempo"].toDouble());
 if (programAt(0)["time_ms"].toDouble()!=expectedDelay || !window->grabWindow().save(shot+".fx-delay.png")
     || !tap("fxClose") || !openPopup(editor,Qt::Key_F5)) {fail("dotted eighth and F5");return;}
 auto* header=item(window->contentItem(),"fxHeader");
 if (!inside(header,window)) {fail("FX window title bar");return;}
 const auto headerPoint=header->mapToScene(header->boundingRect().center()).toPoint();
 const auto oldX=editor->property("x").toInt();
 QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,headerPoint);
 QTest::mouseMove(window,headerPoint+QPoint(55,0),35);
 QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,headerPoint+QPoint(55,0));
 if (editor->property("x").toInt()<=oldX) {fail("floating FX editor must move");return;}
 QTest::mouseDClick(window,Qt::LeftButton,Qt::NoModifier,headerPoint+QPoint(55,0));
 if (!until([&] {return editor->property("x").toInt()==oldX;})) {fail("recenter editor");return;}
 window->resize(1100,700);
 QTest::qWait(80);
 for (const auto& kind : {QStringLiteral("Chorus"),QStringLiteral("Phaser")}) {
     if (!tap("fxAdd") || !tap("fxAdd_"+kind) || editor->property("kind").toString()!=kind
         || !tap("fxPreset_2") || !inside(item(window->contentItem(),"fxKnob_rate_hz_entry"),window)) {
         fail("add modulation in compact workspace");return;
     }
 }
 auto* rateDial=item(window->contentItem(),"fxKnob_rate_hz_dial");
 if (!rateDial) {fail("rate control missing");return;}
 rateDial->forceActiveFocus();
 QTest::keyClick(window,Qt::Key_Up);
 if (!settled() || std::abs(programAt(3)["rate_hz"].toDouble()-.65)>1e-5
     || !inside(item(window->contentItem(),"fxClose"),window) || !window->grabWindow().save(shot+".fx-compact.png")
     || !dismiss(editor)) {fail("keyboard rate and Escape in compact workspace");return;}
 // Start from an empty channel, then exercise the remaining program families.
 window->resize(1280,720);
 const auto bass=data["clipList"].toArray().at(1).toObject()["id"].toString();
 if (!dispatch("select",bass) || !settled() || !tap("inspectorEffectEditor")
     || !tap("fxFirst_ParametricEq") || !tap("fxPreset_0")) {
     fail("empty insert chooser and first program");return;
 }
 auto* quality=item(window->contentItem(),"eqQ");
 if (!inside(quality,window)) {fail("EQ control missing");return;}
 quality->forceActiveFocus();
 QTest::keyClick(window,Qt::Key_Home);
 auto bassFx=[&](int i) {
     return project()["tracks"].toArray().at(1).toObject()["effects"].toArray().at(i).toObject()["program"].toObject();
 };
 if (!settled() || std::abs(bassFx(0)["q"].toDouble()-.707)>1e-6) {
     fail("EQ home restores the exact factory Q");return;
 }
 auto plotPoint=[&](double x,double y) {
     auto* plot=item(window->contentItem(),"eqPlot");
     return plot?plot->mapToScene(QPointF(x*plot->width(),y*plot->height())).toPoint():QPoint();
 };
 auto bands=[&] {return bassFx(0)["bands"].toArray();};
 const auto beforeEq=revision();
 if (!inside(item(window->contentItem(),"eqPlot"),window)) {fail("EQ plot missing");return;}
 QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,plotPoint(.17,.61));
 QTest::mouseMove(window,plotPoint(.38,.34),25);
 if (revision()!=beforeEq) {fail("EQ draft must not be persisted");return;}
 QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,plotPoint(.38,.34));
 if (!settled() || revision()!=beforeEq+1 || bassFx(0)["kind"]!="MultiEq" || bands().size()!=7
     || bands().at(1).toObject()["gain_db"].toDouble()<6 || bands().at(1).toObject()["frequency_hz"].toDouble()<240) {
     fail("EQ drag and single commit on release");return;
 }
 QTest::mouseClick(window,Qt::LeftButton,Qt::NoModifier,plotPoint(.88,.64));
 if (!settled() || !bands().at(2).isObject() || !window->grabWindow().save(shot+".eq.png")
     || !tap("eqActive") || !settled() || bands().at(2).toObject()["enabled"].toBool(true)
     || !tap("eqRemove") || !settled() || !bands().at(2).isNull()
     || !dispatch("edit.undo") || !settled() || !bands().at(2).isObject()) {
     fail("EQ add, bypass, remove and undo");return;
 }
 const auto beforeCancel=revision();
 QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,plotPoint(.52,.74));
 QTest::keyClick(window,Qt::Key_Escape);
 QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,plotPoint(.52,.74));
 if (!settled() || revision()!=beforeCancel || !editor->property("visible").toBool()) {
     fail("EQ cancel point without closing");return;
 }
 qInfo()<<"EQ_GRAPH_PASS";
 int slot=1;
 for (const auto& kind : {QStringLiteral("Drive"),QStringLiteral("LowPass"),QStringLiteral("Compressor")}) {
     if (!tap("fxAdd") || !tap("fxAdd_"+kind) || !tap("fxPreset_2")
         || bassFx(slot++)["kind"].toString()!=kind) {fail("classic presets");return;}
 }
 if (!inside(item(window->contentItem(),"fxKnob_lookahead_ms_entry"),window)
     || !inside(item(window->contentItem(),"fxKnob_mix_entry"),window)
     || !window->grabWindow().save(shot+".fx-compressor.png")
     || !verifyCompressorGraph(window,session,shot) || !dispatch("select",first)
     || !settled() || editor->property("visible").toBool()) {
     fail("all seven compressor parameters and close editor when focus changes tracks");return;
 }
 qInfo()<<"FX_EDITOR_PASS";
 qInfo()<<"UI_REFERENCE_PASS: canonical5tracks/5clips, viewport1280/1755/1920, real source metadata/waveform, header mute/undo, insert bypass/undo, full fader range/no-op/keyboard/undo/Escape, clip gain Escape, durable save. Offscreen excludes native hardware/display/Orca.";
 QCoreApplication::exit(0);
}
