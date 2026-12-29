#define QT_GUI_LIB
#include "scenes_smoke.h"
#include <QAccessible>
#include <QCoreApplication>
#include <QDebug>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QDir>
#include <QCryptographicHash>
#include <QVector>
#include <QQuickItem>
#include <QQuickWindow>
#include <QImage>
#include <QSignalSpy>
#include <QGuiApplication>
#include <QTest>
#include <QUrl>
#include <functional>
#include <cmath>
#include <algorithm>

namespace {
QQuickItem* item(QQuickItem* parent, const QString& name) {
    if (parent->objectName()==name) return parent;
    for (auto* child:parent->childItems()) if (auto* found=item(child,name)) return found;
    return nullptr;
}
bool until(const std::function<bool()>& condition) {
    QElapsedTimer timer; timer.start();
    while(timer.elapsed()<10000) { if(condition()) return true; QTest::qWait(10); }
    return condition();
}
QByteArray bytes(const QString& path) { QFile file(path); if(!file.open(QIODevice::ReadOnly)) return {}; return file.readAll(); }
quint16 read16(const QByteArray& data, qsizetype at) { return quint8(data[at]) | (quint16(quint8(data[at+1]))<<8); }
quint32 read32(const QByteArray& data, qsizetype at) { return read16(data,at)|(quint32(read16(data,at+2))<<16); }
struct Wave {
    quint32 rate=0;
    quint16 channels=0;
    QVector<float> samples;
    quint64 frames() const {return channels ? quint64(samples.size())/channels : 0;}
    double peak(quint64 firstFrame=0) const {
        double value=0.;
        for(qsizetype index=qsizetype(firstFrame*channels);index<samples.size();++index) value=std::max(value,std::abs(double(samples[index])));
        return value;
    }
};
bool decodePcm16(const QByteArray& data, Wave& wave) {
    if(data.size()<44||data.left(4)!="RIFF"||data.mid(8,4)!="WAVE")return false;
    qsizetype audio=-1;quint32 audioBytes=0;bool format=false;
    for(qsizetype at=12;at+8<=data.size();) {
        const quint32 size=read32(data,at+4);const qsizetype begin=at+8;
        if(quint64(begin)+size>quint64(data.size()))return false;
        if(data.mid(at,4)=="fmt ") {
            if(size<16||read16(data,begin)!=1||read16(data,begin+14)!=16)return false;
            wave.channels=read16(data,begin+2);wave.rate=read32(data,begin+4);
            if(wave.channels!=2||wave.rate!=48000||read16(data,begin+12)!=4)return false;
            format=true;
        } else if(data.mid(at,4)=="data") {audio=begin;audioBytes=size;}
        at=begin+qsizetype(size)+(size&1);
    }
    if(!format||audio<0||audioBytes==0||audioBytes%4)return false;
    wave.samples.reserve(audioBytes/2);
    for(quint32 offset=0;offset<audioBytes;offset+=2) wave.samples.append(qint16(read16(data,audio+offset))/32768.f);
    return true;
}
QString hash(const QByteArray& data) {return QString::fromLatin1(QCryptographicHash::hash(data,QCryptographicHash::Sha256).toHex());}
bool withinViewport(QQuickItem* control, QQuickWindow* window) {
    if(!control||!control->isVisible()||!control->isEnabled())return false;
    const auto rect=control->mapRectToScene(QRectF(0,0,control->width(),control->height()));
    if(!QRectF(0,0,window->width(),window->height()).contains(rect))return false;
    for(auto* parent=control->parentItem();parent;parent=parent->parentItem()) {
        if(parent->clip()&&!parent->mapRectToScene(QRectF(0,0,parent->width(),parent->height())).contains(rect))return false;
    }
    return true;
}
bool literalLeaf(QQuickItem* parent,const QString& text,bool& found) {
    const auto format=parent->property("textFormat");
    if(format.isValid()&&parent->property("text").toString()==text) {
        found=true;bool numeric=false;const auto value=format.toInt(&numeric);
        if(!numeric||value!=Qt::PlainText)return false;
    }
    for(auto* child:parent->childItems())if(!literalLeaf(child,text,found))return false;
    return true;
}
}
// Runtime gestures traverse native Qt -> Session -> real controlled JACK ABI.
// Canonical setup and file IO use command API; no playback ACK is synthesized.
void runStudioScenesSmoke(QQuickWindow* window,QObject* session,const QString& shot) {
    auto project=[&] {return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object();};
    auto state=[&] {return QJsonDocument::fromJson(session->property("launcher_projection").toString().toUtf8()).object();};
    auto revision=[&] {return project()["revision"].toString().toULongLong();};
    auto fail=[&](const char* reason) {qCritical()<<"SCENES_UI_FAIL"<<reason<<session->property("status")<<state();window->grabWindow().save(shot+".failure.png");QFile f(shot+".failure.json");if(f.open(QIODevice::WriteOnly))f.write(QJsonDocument(QJsonObject{{"project",project()},{"audio",state()}}).toJson());QCoreApplication::exit(11);};
    auto dispatch=[&](const QString& id,const QString& target=QString()) {return QMetaObject::invokeMethod(session,"dispatch",Qt::DirectConnection,Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,0.),Q_ARG(double,0.));};
    auto edit=[&](const QString& id,QJsonObject fields) {fields["session"]=project()["session"];fields["revision"]=project()["revision"];const auto before=revision();return dispatch(id,QString::fromUtf8(QJsonDocument(fields).toJson(QJsonDocument::Compact)))&&until([&] {return revision()==before+1&&!session->property("busy").toBool();});};
    auto key=[&](const QString& name) {
        QQuickItem* c=nullptr;
        if(!until([&] {c=item(window->contentItem(),name);return c&&withinViewport(c,window);})) {qCritical()<<"SCENES_CONTROL_NOT_READY"<<name;return false;}
        auto* semantic=QAccessible::queryAccessibleInterface(c);if(!semantic||semantic->text(QAccessible::Name).isEmpty())return false;
        window->requestActivate();c->forceActiveFocus(Qt::TabFocusReason);
        if(!until([&] {return window->isActive()&&c->hasActiveFocus();}))return false;
        QSignalSpy clicked(c,SIGNAL(clicked()));QTest::keyClick(window,Qt::Key_Return);
        return clicked.isValid()&&until([&] {return clicked.size()==1;});
    };
    auto globalKey=[&](const QString& name) {return key("scenesGlobalMenu")&&key(name);};
    auto modes=[&] {QJsonArray result;for(const auto& v:state()["tracks"].toArray()) {const auto t=v.toObject();result.append(QJsonObject{{"track",t["track"]},{"authority",t["authority"]},{"slot",t["slot"]},{"clip",t["clip"]}});}return result;};
    auto mode=[&](const QString& id) {for(const auto& v:state()["tracks"].toArray())if(v.toObject()["track"].toString()==id)return v.toObject();return QJsonObject();};
    auto receipt=[&] {return state()["lastBatchReceipt"].toObject();};
    auto pending=[&] {return state()["batchPending"].toArray();};
    auto exportWave=[&](const QString& path,Wave& wave) {return dispatch("project.export",path)&&until([&] {return !session->property("export_active").toBool()&&!session->property("busy").toBool()&&QFileInfo(path).size()>44;})&&decodePcm16(bytes(path),wave);};
    if(!until([&] {return !session->property("busy").toBool()&&project()["tracks"].toArray().size()==4&&project()["scenes"].toArray().size()>=3;})) {fail("requires existing launcher-demo fixture");return;}
    const auto tracks=project()["tracks"].toArray();const auto scene=project()["scenes"].toArray().first().toObject()["id"].toString();
    const auto audioTrack=tracks[0].toObject()["id"].toString(),emptyTrack=tracks[1].toObject()["id"].toString(),stopTrack=tracks[2].toObject()["id"].toString(),noteTrack=tracks[3].toObject()["id"].toString();
    if(!edit("scene.identity",{{"scene",scene},{"name","<b>Scene</b>"},{"quantization","Quarter"}})||!edit("launcher.stopSlot",{{"track",stopTrack},{"scene",scene}})||!key("launcherTab")) {fail("canonical mixed Audio Notes Stop empty scene setup");return;}
    auto* scope=item(window->contentItem(),"scenesScope");
    if(!until([&] {return scope&&scope->property("text").toString().contains("2 clips")&&scope->property("text").toString().contains("1 Stop")&&scope->property("text").toString().contains("1 vides");})) {fail("exact scene edit scope");return;}
    auto* semantic=QAccessible::queryAccessibleInterface(scope);
    bool literal=false;
    if(!semantic||!semantic->text(QAccessible::Name).contains("<b>Scene</b>")||!literalLeaf(scope,scope->property("text").toString(),literal)||!literal) {fail("literal accessible scene scope");return;}
    if(qEnvironmentVariableIsSet("STUDIO_NO_AUDIO")) {
        auto* launch=item(window->contentItem(),"scenesLaunch");
        if(!launch||launch->isEnabled()||!key("scenesGlobalMenu")) {fail("explicitly unavailable atomic actions");return;}
        for(const auto& name:{"scenesResumeAll","scenesStopAll"}) {auto* c=item(window->contentItem(),name);auto* a=c?QAccessible::queryAccessibleInterface(c):nullptr;if(!c||!c->isVisible()||c->isEnabled()||!a||a->text(QAccessible::Name).isEmpty()||a->text(QAccessible::Description).isEmpty()) {fail("visible semantic global actions explicitly disabled without audio");return;}}
        const auto commands=project()["commands"].toArray();
        if(std::any_of(commands.begin(),commands.end(),[](const QJsonValue& c) {return c.toObject()["id"].toString()=="launcher.cancelPending";})) {auto* c=item(window->contentItem(),"scenesCancelPending");if(!c||!c->isVisible()||c->isEnabled()) {fail("registered Cancel must be visible and disabled without pending/backend");return;}}
        QTest::keyClick(window,Qt::Key_Escape);
        if(!key("saveButton")||!until([&] {return !session->property("busy").toBool()&&!session->property("dirty").toBool();})) {fail("durable save before closing the edited no-audio fixture");return;}
        if(!window->grabWindow().save(shot)) {fail("no-audio scope screenshot");return;}
        qInfo()<<"SCENES_UI_NO_AUDIO_PASS: canonical scene editing and native disabled atomic actions; playback NOT_RUN_ENVIRONMENT";QCoreApplication::quit();return;
    }
    if(qEnvironmentVariable("STUDIO_JACK_LIBRARY").isEmpty()||!until([&] {return state()["available"].toBool()&&!session->property("playing").toBool();})) {fail("requires declared actual controlled JACK ABI callback and paused engine");return;}
    const auto beforeModes=modes();const auto base=project();const auto baseRevision=revision();const auto basePosition=session->property("position");
    const auto captureBefore=QJsonDocument::fromJson(session->property("capture_projection").toString().toUtf8()).object();
    const auto midiBefore=QJsonDocument::fromJson(session->property("live_midi_projection").toString().toUtf8()).object();
    Wave baseline;if(!exportWave(shot+".before.wav",baseline)||baseline.peak()<=.01||!key("scenesLaunch")||!until([&] {return pending().size()==1;})) {fail("real scene batch admitted while transport paused");return;}
    const auto request=pending().first().toObject();const auto serial=request["serial"].toString();
    const QJsonArray sceneTargets{audioTrack,stopTrack,noteTrack};
    if(request["kind"].toString()!="Scene"||request["scene"].toString()!=scene||request["tracks"].toArray()!=sceneTargets||!state()["canCancelPending"].toBool()||modes()!=beforeModes||revision()!=baseRevision||receipt()["serial"].toString()==serial) {fail("pending is cancellable, not applied and empty cell omitted in canonical track order");return;}
    if(!globalKey("scenesCancelPending")||!until([&] {return pending().isEmpty()&&receipt()["serial"].toString()==serial;})) {fail("native CancelPending and real cancellation receipt");return;}
    if(receipt()["applied"].toBool()||receipt()["reason"].toString()!="Cancelled"||!receipt()["transitions"].toArray().isEmpty()||state()["canCancelPending"].toBool()||modes()!=beforeModes||session->property("position")!=basePosition||revision()!=baseRevision) {fail("cancel preserves current sources transport document and gives rejected batch receipt");return;}
    const auto cancelled=receipt();
    if(!key("scenesLaunch")||!until([&] {return pending().size()==1;})||!key("playButton")||!until([&] {return receipt()["kind"].toString()=="Scene"&&receipt()["applied"].toBool()&&pending().isEmpty()&&mode(audioTrack)["authority"].toString()=="Launcher"&&mode(noteTrack)["authority"].toString()=="Launcher"&&mode(stopTrack)["authority"].toString()=="LauncherSilent";})) {fail("real JACK scene commit and actual authority snapshots");return;}
    const auto applied=receipt();const auto transitions=applied["transitions"].toArray();
    if(transitions.size()!=3||applied["engineFrame"].toString().isEmpty()||applied["transportFrame"].toString().isEmpty()||applied["offset"].toInt(-1)<0||applied["offset"].toInt()>=64||mode(emptyTrack)["authority"].toString()!="Arrangement"||revision()!=baseRevision) {fail("unique common sample receipt, three transitions, empty source unchanged");return;}
    for(int n=0;n<transitions.size();++n)if(transitions[n].toObject()["track"]!=sceneTargets[n]) {fail("canonical transition order without partial or extra target");return;}
    if(!until([&] {return session->property("peak").toDouble()>.001;})||!window->grabWindow().save(shot+".playing.png")) {fail("real callback signal and current/ historical state capture");return;}
    const auto playing=session->property("playing");
    if(!globalKey("scenesStopAll")||!until([&] {if(receipt()["kind"].toString()!="StopAll"||!receipt()["applied"].toBool()||receipt()["transitions"].toArray().size()!=4)return false;for(const auto& t:tracks)if(mode(t.toObject()["id"].toString())["authority"].toString()!="LauncherSilent")return false;return true;})) {fail("real atomic StopAll and four actual sources silent");return;}
    const auto stopped=receipt();
    if(session->property("playing")!=playing||!globalKey("scenesResumeAll")||!until([&] {if(receipt()["kind"].toString()!="ResumeAll"||!receipt()["applied"].toBool()||receipt()["transitions"].toArray().size()!=4)return false;for(const auto& t:tracks)if(mode(t.toObject()["id"].toString())["authority"].toString()!="Arrangement")return false;return true;})) {fail("real atomic ResumeAll without transport interruption");return;}
    const auto resumed=receipt();
    const auto captureAfter=QJsonDocument::fromJson(session->property("capture_projection").toString().toUtf8()).object();const auto midiAfter=QJsonDocument::fromJson(session->property("live_midi_projection").toString().toUtf8()).object();
    if(project()["tracks"]!=base["tracks"]||project()["scenes"]!=base["scenes"]||revision()!=baseRevision||captureAfter["active"]!=captureBefore["active"]||captureAfter["monitor"]!=captureBefore["monitor"]||midiAfter["source"]!=midiBefore["source"]||midiAfter["target"]!=midiBefore["target"]) {fail("runtime actions do not edit arm subscribe or replace DSP and musical project");return;}
    if(!key("playButton")||!until([&] {return !session->property("playing").toBool();})||!key("saveButton")||!until([&] {return !session->property("busy").toBool()&&!session->property("dirty").toBool();})) {fail("native pause and durable save");return;}
    const auto dir=project()["dir"].toString(),oldSession=project()["session"].toString();const auto manifest=bytes(dir+"/project.json");
    Wave after;if(!exportWave(shot+".after.wav",after)||bytes(shot+".before.wav")!=bytes(shot+".after.wav")||!dispatch("project.open",dir)||!until([&] {return project()["session"].toString()!=oldSession&&!session->property("busy").toBool();})||project()["tracks"]!=base["tracks"]||project()["scenes"]!=base["scenes"]||bytes(dir+"/project.json")!=manifest) {fail("runtime-only gestures preserve durable document and Arrangement export");return;}
    Wave reopened;if(!exportWave(shot+".reopened.wav",reopened)||bytes(shot+".after.wav")!=bytes(shot+".reopened.wav")||!window->grabWindow().save(shot)) {fail("common-engine reopened Arrangement PCM identity and screenshot");return;}
    QFile evidence(shot+".json");const QJsonObject proof{{"source","controlled JACK ABI callback, no hardware"},{"cancelled",cancelled},{"scene",applied},{"stopAll",stopped},{"resumeAll",resumed},{"arrangementSha256",hash(bytes(shot+".reopened.wav"))},{"frames",QString::number(reopened.frames())},{"peak",reopened.peak()},{"excluded",QJsonArray{"native Wayland/X11","hardware/listening","Orca","performance capture M4-B2","file pickers for reopen/export"}}};
    if(!evidence.open(QIODevice::WriteOnly)||evidence.write(QJsonDocument(proof).toJson())<0) {fail("native atomic scene evidence JSON");return;}
    qInfo()<<"SCENES_UI_ABI_PASS: native keyboard/scope/paused pending/Cancel/scene Applied/StopAll/ResumeAll, actual controlled JACK ABI receipts and snapshots, project and monitoring preserved, durable reopen and Arrangement PCM identity; no hardware qualification";QCoreApplication::quit();
}
