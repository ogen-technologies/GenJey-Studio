// Native GUI regression scenario; project edits and DSP remain in Rust.
#define QT_GUI_LIB
#include "clip_editing_smoke.h"
#include <QQuickWindow>
#include <QQuickItem>
#include <QCoreApplication>
#include <QTest>
#include <QElapsedTimer>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QFile>
#include <QCryptographicHash>
#include <QDebug>
#include <cmath>
#include <functional>
namespace {
bool until(const std::function<bool()>& p,int ms=15000){QElapsedTimer t;t.start();while(t.elapsed()<ms){if(p())return true;QTest::qWait(10);}return p();}
QQuickItem* item(QQuickItem* p,const QString& n){if(p->objectName()==n&&p->isVisible())return p;for(auto*c:p->childItems())if(auto*r=item(c,n))return r;return nullptr;}
QByteArray bytes(const QString& p){QFile f(p);if(!f.open(QIODevice::ReadOnly))return {};return f.readAll();}
QString hash(const QByteArray& b){return QString::fromLatin1(QCryptographicHash::hash(b,QCryptographicHash::Sha256).toHex());}
}
void runStudioClipEditingSmoke(QQuickWindow* w,QObject* s,const QString& shot){
 auto fail=[&](const char*r){qCritical()<<"CLIP_EDITING_SMOKE_FAIL"<<r<<s->property("status");w->grabWindow().save(shot+".failure.png");QCoreApplication::exit(13);};
 auto project=[&]{return QJsonDocument::fromJson(s->property("projection").toString().toUtf8()).object();};
 auto settled=[&]{return until([&]{return !s->property("busy").toBool();});};
 auto command=[&](const QString&id,const QString&target=QString(),double value=0.){bool ok=false;return QMetaObject::invokeMethod(s,"dispatch_checked",Qt::DirectConnection,Q_RETURN_ARG(bool,ok),Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,value),Q_ARG(double,0.))&&ok;};
 auto clip=[&](const QString&id){for(const auto&v:project()["clipList"].toArray())if(v.toObject()["id"].toString()==id)return v.toObject();return QJsonObject();};
 auto scope=[&](const QString&id){return QJsonObject{{"session",project()["session"]},{"revision",project()["revision"]},{"clip",id}};};
 auto scoped=[&](const QString&id,QJsonObject p){p["session"]=project()["session"];return command(id,QString::fromUtf8(QJsonDocument(p).toJson(QJsonDocument::Compact)));};
 auto click=[&](const QString&n){auto*p=item(w->contentItem(),n);if(!p||!p->isVisible()||!p->isEnabled()||!p->window()||p->width()<1||p->height()<1)return false;qInfo()<<"CLIP_NATIVE_CLICK"<<n<<p->window()<<p->mapToScene(QPointF(p->width()/2,p->height()/2))<<p->size();QTest::mouseClick(p->window(),Qt::LeftButton,Qt::NoModifier,p->mapToScene(QPointF(p->width()/2,p->height()/2)).toPoint());QCoreApplication::processEvents();return true;};
 auto invokeAction=[&](const QString&id,const QJsonObject&p){return QMetaObject::invokeMethod(w,"handleClipAction",Q_ARG(QVariant,QVariant(id)),Q_ARG(QVariant,QJsonDocument(p).toVariant()));};
 auto render=[&](const QString&p){return command("project.export",p)&&until([&]{return !s->property("export_active").toBool()&&!s->property("busy").toBool()&&bytes(p).size()>44;});};
 const auto source=qEnvironmentVariable("STUDIO_IMPORT_FIXTURE")+"/synthetic-stereo-48000.mp3";const auto original=bytes(source);
 if(!settled()||!project()["clipList"].toArray().isEmpty()||original.isEmpty()||!command("project.import",source)||!settled()){fail("MP3 import");return;}
 const auto first=project()["clipList"].toArray().first().toObject()["id"].toString();const auto track=clip(first)["trackId"].toString();
 if(clip(first)["displayName"].toString()!="synthetic-stereo-48000"||!command("clip.duplicate",first,2.)||!settled()){fail("source filename and duplicate");return;}
 const auto copy=s->property("selected").toString();
 if(!scoped("effect.add",{{"track",track},{"program",QJsonObject{{"kind","Delay"},{"time_ms",250.},{"feedback",.4},{"mix",.5}}}})||!settled()||!scoped("effect.add",{{"track",track},{"program",QJsonObject{{"kind","Reverb"},{"room_size",.6},{"damping",.35},{"mix",.45}}}})||!settled()||!render(shot+".before.wav")){fail("shared Delay Reverb baseline");return;}
 // The same native project feeds both panels. All previews and unit switches
 // must leave it untouched. Later WAV comparisons also cover these undos.
 auto guiSettled = [&] {
     // Click handlers schedule publication back to the Qt event loop.
     // An immediate busy read can still belong to the previous revision.
     QTest::qWait(50);
     return settled();
 };
 if (!command("select", copy) || !guiSettled()) { fail("select copy for clip controls"); return; }
 QTest::qWait(80);
 auto control = [&](const char* name) { return item(w->contentItem(), name); };
 auto revision = [&] { return project()["revision"].toString().toULongLong(); };
 auto* editor = control("audioClipEditor");
 auto* wave = control("audioWaveform");
 // The browser's clipList intentionally omits processing parameters.
 auto copyDetails = [&] {
     for (const auto& channel : project()["tracks"].toArray())
         for (const auto& candidate : channel.toObject()["clips"].toArray())
             if (candidate.toObject()["id"] == copy) return candidate.toObject();
     return QJsonObject();
 };
 const auto originalClip = copyDetails();
 if (!originalClip["fadeIn"].isDouble() || !originalClip["fadeOut"].isDouble() || !originalClip["gain"].isDouble()) {
     fail("canonical copy processing data"); return;
 }
 auto pristine = [&] {
     const auto current = copyDetails();
     return current["gain"] == originalClip["gain"] && current["fadeIn"] == originalClip["fadeIn"]
         && current["fadeOut"] == originalClip["fadeOut"] && current["reverse"] == originalClip["reverse"];
 };
 auto restore = [&] {
     const bool restored = command("edit.undo") && guiSettled() && pristine();
     if (!restored) qWarning() << "CLIP_UNDO_FAILED" << revision() << s->property("status");
     return restored;
 };
 auto before = revision();
 if (!editor || !wave || !click("audioZoomIn")) { fail("visible audio editor"); return; }
 const auto zoom = editor->property("zoom").toDouble();
 const auto start = editor->property("viewStart").toDouble();
 if (zoom <= 1. || !click("audioSampleDetail") || editor->property("zoom").toDouble() <= zoom
     || !click("audioSampleDetail") || editor->property("zoom").toDouble() != zoom
     || editor->property("viewStart").toDouble() != start || !click("audioFitClip") || revision() != before) {
     fail("sample detail restores the previous view"); return;
 }
 auto slideFade = [&](const char* name, int direction, bool cancel) {
     QTest::qWait(35);
     auto* handle = control(name);
     if (!handle || !handle->isEnabled()) return false;
     const auto from = handle->mapToScene(handle->boundingRect().center()).toPoint();
     const auto to = from + QPoint(direction * qRound(wave->width() * .25), 0);
     const auto initial = revision();
     QTest::mousePress(w, Qt::LeftButton, Qt::ShiftModifier, from);
     QTest::mouseMove(w, to, 25);
     QTest::qWait(30);
     const bool preview = editor->property("rangeGesture").toBool() && revision() == initial && pristine();
     if (cancel) QTest::keyClick(w, Qt::Key_Escape);
     QTest::mouseRelease(w, Qt::LeftButton, Qt::ShiftModifier, to);
     const bool published = guiSettled();
     qInfo() << "CLIP_FADE_DRAG" << name << "preview" << preview << "settled" << published
             << "revision" << initial << revision() << "fade" << copyDetails()["fadeIn"] << copyDetails()["fadeOut"];
     return preview && published && !editor->property("rangeGesture").toBool() && revision() == initial + !cancel;
 };
 if (!slideFade("audioFadeInHandle", 1, true) || !pristine()
     || !slideFade("audioFadeOutHandle", -1, false)
     || std::abs(copyDetails()["fadeOut"].toDouble() / originalClip["length"].toDouble() - .25) > .005
     || copyDetails()["fadeIn"] != originalClip["fadeIn"] || !restore()) {
     fail("fade handle cancel or single undoable release"); return;
 }
 before = revision();
 auto* input = control("fadeIn");
 auto* output = control("fadeOut");
 auto* apply = control("applyClipFades");
 if (!input || !output || !apply || !click("audioFadeUnits")
     || !input->setProperty("text", QString("200")) || !output->setProperty("text", QString("200"))
     || apply->isEnabled() || !input->setProperty("text", QString("5,5"))
     || !output->setProperty("text", QString("25")) || !click("audioFadeUnits") || !click("audioFadeUnits")
     || input->property("text").toDouble() != 5.5 || revision() != before
     || !click("applyClipFades") || !guiSettled() || revision() != before + 1
     || std::abs(copyDetails()["fadeIn"].toDouble() - .011) > .000001
     || std::abs(copyDetails()["fadeOut"].toDouble() - .05) > .000001
     || !restore() || !click("audioFadeUnits")) {
     fail("local fade input, joint validation and ms round trip"); return;
 }
 before = revision();
 auto* gain = control("inspectorClipGain");
 if (!gain || !click("inspectorGainUnits") || !gain->setProperty("text", QString("-6,0"))
     || revision() != before || !click("inspectorClipGainApply") || !guiSettled()
     || revision() != before + 1 || std::abs(copyDetails()["gain"].toDouble() - std::pow(10., -.3)) > .000001
     || !restore() || !click("inspectorGainUnits")) {
     fail("enter clip gain in decibels and undo"); return;
 }
 before = revision();
 auto* scroll = control("inspectorScroll");
 auto* pane = scroll ? scroll->property("contentItem").value<QQuickItem*>() : nullptr;
 if (pane) pane->setProperty("contentY", qMax(0., pane->property("contentHeight").toDouble() - pane->height()));
 QTest::qWait(40);
 if (!click("inspectorFadePreset5") || !guiSettled() || revision() != before + 1
     || copyDetails()["fadeIn"].toDouble() != .01 || copyDetails()["fadeOut"].toDouble() != .01
     || !click("inspectorFadeUnits") || !control("inspectorFadeOut")
     || control("inspectorFadeOut")->property("text").toDouble() != 5.
     || !restore() || !click("inspectorFadeUnits")) {
     fail("symmetric fade preset, inspector units and undo"); return;
 }
 if (pane) pane->setProperty("contentY", 0.);
 qInfo() << "CLIP_DETAIL_PASS reversible zoom, fade gesture, validation, units, presets and dB";
 // Computing availability is pure: no menu/palette binding may trigger an edit.
 const auto availableRevision=project()["revision"].toString();
 for(int n=0;n<10;++n) for(const auto&id:{QString("clip.rename"),QString("clip.remove")}) {
     QVariant available;const bool invoked=QMetaObject::invokeMethod(w,"available",Q_RETURN_ARG(QVariant,available),Q_ARG(QVariant,QVariant(id)));if(!invoked||!available.toBool()||project()["revision"].toString()!=availableRevision||project()["clipList"].toArray().size()!=2){qInfo()<<"CLIP_AVAILABILITY"<<id<<invoked<<available<<availableRevision<<project()["revision"]<<s->property("selected");fail("availability must not mutate");return;}
 }
 auto*arr=item(w->contentItem(),"arrangementView");if(!arr){fail("arrangement surface");return;}
 // Right click the exact copy in the real timeline, then click its shared menu action.
 const auto x=arr->property("headerWidth").toDouble()+2.1*arr->property("pixelsPerBeat").toDouble();const auto y=arr->property("rulerHeight").toDouble()+.5*arr->property("rowHeight").toDouble();
 QTest::mouseClick(w,Qt::RightButton,Qt::NoModifier,arr->mapToScene(QPointF(x,y)).toPoint());QTest::qWait(100);
 w->grabWindow().save(shot+".menu.png");
 if(!click("clipContextRename")){fail("right-click shared rename menu");return;}
 auto*dialog=w->findChild<QObject*>("clipRenameDialog");auto*field=item(w->contentItem(),"clipRenameField");
 if(!dialog||!until([&]{return dialog->property("opened").toBool();})||!field){fail("rename dialog focus");return;}
 const auto initialRevision=project()["revision"].toString();
 field->setProperty("text","Copy named");field->forceActiveFocus();field->setProperty("cursorPosition",0);QTest::keyClick(w,Qt::Key_Delete);
 if(project()["revision"].toString()!=initialRevision||project()["clipList"].toArray().size()!=2||field->property("text").toString()!="opy named"){fail("Delete belongs to text field");return;}
 field->setProperty("text",QString::fromUtf8("Écho <&>"));
 if(!click("clipRenameApply")||!settled()||clip(copy)["displayName"].toString()!=QString::fromUtf8("Écho <&>")||clip(first)["displayName"].toString()!="synthetic-stereo-48000"){fail("local rename copy independence");return;}
 // Dialog captures identity and revision, even if another command is admitted meanwhile.
 if(!invokeAction("clip.rename",scope(copy))||!until([&]{return dialog->property("opened").toBool();})){fail("reopen rename");return;}
 const auto stale=scope(copy);if(!command("clip.move",first,1.)||!settled()){fail("concurrent edit");return;}
 field->setProperty("text","STALE MUST NOT APPLY");if(!click("clipRenameApply")||!dialog->property("opened").toBool()||clip(copy)["displayName"].toString()!=QString::fromUtf8("Écho <&>")||command("clip.remove",QString::fromUtf8(QJsonDocument(stale).toJson(QJsonDocument::Compact)))){fail("stale scope rejection");return;}
 QTest::keyClick(w,Qt::Key_Escape);if(!command("edit.undo")||!settled()){fail("restore move");return;}
 if(!render(shot+".renamed.wav")||bytes(shot+".before.wav")!=bytes(shot+".renamed.wav")){fail("rename leaves audio bit-identical");return;}
 // The visible filtered row and selection intentionally differ. Delete must target that row.
 auto*search=item(w->contentItem(),"browserSearch");auto*list=item(w->contentItem(),"clipList");
 if(!search||!list){fail("browser list and search");return;}
 search->setProperty("text",QString::fromUtf8("Écho"));
 if(!until([&]{return list->property("count").toInt()==1;})){fail("filtered clip list");return;}
 command("select",first);list->forceActiveFocus();QTest::qWait(50);
 const auto keyboardRevision=project()["revision"].toString();QTest::keyClick(w,Qt::Key_F2);
 if(!until([&]{return dialog->property("opened").toBool();})||field->property("text").toString()!=clip(copy)["displayName"].toString()){fail("F2 targets visible focused row");return;}
 QTest::keyClick(w,Qt::Key_Escape);if(!until([&]{return !dialog->property("visible").toBool();})||project()["revision"].toString()!=keyboardRevision){fail("Escape cancels rename without edit");return;}
 list->forceActiveFocus();QTest::keyClick(w,Qt::Key_Delete);
 if(!until([&]{return !s->property("busy").toBool()&&project()["clipList"].toArray().size()==1;})||!clip(copy).isEmpty()||clip(first).isEmpty()||s->property("selected").toString()!=first){fail("filtered focused clip differs from selection");return;}
 if(!command("edit.undo")||!settled()){fail("filtered remove undo");return;}
 search->setProperty("text",QString());QTest::qWait(100);
 // Numeric command and native keyboard deletion use the same controller; undo restores identity.
 command("select",copy);arr->forceActiveFocus();QTest::keyClick(w,Qt::Key_Delete);
 if(!until([&]{return !s->property("busy").toBool()&&project()["clipList"].toArray().size()==1;})||!clip(copy).isEmpty()||!s->property("selected").toString().isEmpty()||s->property("selected_track").toString()!=track){fail("scoped keyboard remove preserves track, clears selection");return;}
 if(!command("edit.undo")||!settled()||clip(copy)["displayName"].toString()!=QString::fromUtf8("Écho <&>")){fail("remove undo exact identity and name");return;}
 if(!command("project.save")||!settled()||s->property("dirty").toBool()){fail("durable save");return;}
 const auto directory=project()["dir"].toString();const auto saved=project()["tracks"].toArray();
 if(!command("project.open",directory)||!settled()||project()["tracks"].toArray()!=saved||!render(shot+".reopened.wav")||bytes(shot+".before.wav")!=bytes(shot+".reopened.wav")||bytes(source)!=original){fail("save reopen export with source preserved");return;}
 const auto manifest=QJsonDocument::fromJson(bytes(directory+"/project.json")).object();if(manifest["document"].toObject()["version"].toInt()!=12){fail("schema12 manifest");return;}
 command("select",copy);QTest::qWait(100);if(!w->grabWindow().save(shot)){fail("screenshot");return;}
 QJsonObject report{{"source_sha256",hash(original)},{"export_sha256",hash(bytes(shot+".reopened.wav"))},{"renamed_clip",copy},{"name",clip(copy)["displayName"]},{"schema",12},{"audio_identical",true},{"original_preserved",true}};
 QFile f(shot+".clips.json");if(!f.open(QIODevice::WriteOnly)||f.write(QJsonDocument(report).toJson())<=0){fail("evidence");return;}
 qInfo()<<"CLIP_EDITING_SMOKE_PASS: real right-click menu, local name, text Delete protection, stale dialog/refused delete, keyboard removal, undo identity, schema12 durable reopen, identical Delay Reverb exports and unchanged MP3";QCoreApplication::exit(0);
}
