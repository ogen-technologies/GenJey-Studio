#include "smoke_windows.h"
#define QT_GUI_LIB
#include "sample_fx_smoke.h"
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
#include <QTemporaryDir>
#include <QCryptographicHash>
#include <QVector>
#include <QQuickItem>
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
void append16(QByteArray& data, quint16 value) { data.append(char(value)); data.append(char(value>>8)); }
void append32(QByteArray& data, quint32 value) { for(int shift=0;shift<32;shift+=8) data.append(char(value>>shift)); }
bool sourceWav(const QString& path) {
    QByteArray data; data.append("RIFF"); append32(data,36+24000*4); data.append("WAVEfmt ");
    append32(data,16); append16(data,1); append16(data,2); append32(data,48000); append32(data,192000);
    append16(data,4); append16(data,16); data.append("data"); append32(data,24000*4);
    for(int frame=0;frame<24000;++frame) {
        const double sample=frame<2400 ? .2*std::sin(frame*2.*3.141592653589793*440./48000.)*std::exp(-frame/600.) : 0.;
        const auto pcm=qint16(std::lround((frame==0 ? .25:sample)*32767.));
        append16(data,quint16(pcm)); append16(data,quint16(pcm));
    }
    QFile file(path);return file.open(QIODevice::WriteOnly|QIODevice::NewOnly)&&file.write(data)==data.size()&&file.flush();
}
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
}
void runStudioSampleFxSmoke(QQuickWindow* window, QObject* session, const QString& shot) {
    const SmokeWindows views(window);
    auto fail=[&](const char* reason) { qCritical()<<"SAMPLE_FX_SMOKE_FAIL:"<<reason<<session->property("status");window->grabWindow().save(shot+".failure.png");QCoreApplication::exit(9); };
    auto project=[&] { return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object(); };
    auto settled=[&] { return until([&] { return !session->property("busy").toBool(); }); };
    auto revision=[&] {return project()["revision"].toString().toULongLong();};
    auto dispatch=[&](const QString& command,const QString& target=QString()) {return QMetaObject::invokeMethod(session,"dispatch",Qt::DirectConnection,Q_ARG(QString,command),Q_ARG(QString,target),Q_ARG(double,0.),Q_ARG(double,0.));};
    auto clip=[&](const QString& id) {for(const auto& track:project()["tracks"].toArray())for(const auto& value:track.toObject()["clips"].toArray())if(value.toObject()["id"].toString()==id)return value.toObject();return QJsonObject();};
    auto track=[&](const QString& id) {for(const auto& value:project()["tracks"].toArray())if(value.toObject()["id"].toString()==id)return value.toObject();return QJsonObject();};
    auto key=[&](const QString& name) {
        auto* surface=views.current();
        if(!until([&] {auto* control=item(surface->contentItem(),name);return control&&control->isVisible()&&control->isEnabled();}))return false;
        QTest::qWait(40);auto* control=item(surface->contentItem(),name);
        if(!withinViewport(control,surface)) {qCritical()<<"SAMPLE_FX_CONTROL_CLIPPED"<<name;return false;}
        auto* semantic=QAccessible::queryAccessibleInterface(control);if(!semantic||semantic->text(QAccessible::Name).isEmpty())return false;
        surface->requestActivate();
        control->forceActiveFocus(Qt::TabFocusReason);
        if(!until([&] {return surface->isActive()&&control->hasActiveFocus();})) {qCritical()<<"SAMPLE_FX_FOCUS_MISSING"<<name<<surface->isActive()<<surface->activeFocusItem();return false;}
        QTest::qWait(10);qInfo()<<"SAMPLE_FX_KEY"<<name;
        QTest::keyClick(surface,Qt::Key_Return);return true;
    };
    auto text=[&](const QString& name,const QByteArray& value) {
        auto* surface=views.current();
        auto* field=item(surface->contentItem(),name);if(!withinViewport(field,surface)) {qCritical()<<"SAMPLE_FX_FIELD_CLIPPED"<<name;return false;}
        auto* semantic=QAccessible::queryAccessibleInterface(field);if(!semantic||semantic->text(QAccessible::Name).isEmpty())return false;
        surface->requestActivate();field->forceActiveFocus(Qt::TabFocusReason);QTest::qWait(10);QTest::keyClick(surface,Qt::Key_A,Qt::ControlModifier);
        for(const char character:value)QTest::keyClick(surface,character);
        return field->property("text").toByteArray()==value;
    };
    auto choose=[&](int index) {
        auto* surface=views.current();
        QQuickItem* control=nullptr;
        if(!until([&] {control=item(surface->contentItem(),"newEffectKind");return control&&withinViewport(control,surface);})) {qCritical()<<"SAMPLE_FX_EFFECT_SELECTOR_MISSING";return false;}
        control->forceActiveFocus(Qt::TabFocusReason);QTest::qWait(10);QTest::keyClick(surface,Qt::Key_Home);
        for(int i=0;i<index;++i)QTest::keyClick(surface,Qt::Key_Down);
        return control->property("currentIndex").toInt()==index;
    };
    auto edit=[&](const QString& control) {const auto before=revision();return key(control)&&until([&] {return revision()==before+1&&!session->property("busy").toBool();});};
    auto exportWave=[&](const QString& path,Wave& wave) {return dispatch("project.export",path)&&until([&] {return !session->property("export_active").toBool()&&!session->property("busy").toBool()&&QFileInfo(path).size()>44;})&&decodePcm16(bytes(path),wave);};
    auto closeManager=[&] {QTest::keyClick(views.current(),Qt::Key_Escape);auto* manager=window->findChild<QObject*>("trackManager");return manager&&until([&] {return !manager->property("visible").toBool();});};
    if(!settled()||!project()["tracks"].toArray().isEmpty()) {fail("requires newly created empty project");return;}
    const auto directory=project()["dir"].toString();
    QTemporaryDir sourceDirectory(QDir::tempPath()+"/studio-sample-fx-source-XXXXXX");
    sourceDirectory.setAutoRemove(false); // Preserve fixture provenance after failures and repeated runs.
    if(!sourceDirectory.isValid()) {fail("exclusive external source directory");return;}
    const auto source=sourceDirectory.filePath("sample-fx-original.wav");
    qInfo()<<"SAMPLE_FX_EXTERNAL_SOURCE"<<source;
    if(!sourceWav(source)) {fail("exclusive external WAV fixture");return;}
    const auto originalBytes=bytes(source);
    if(!key("importMenuButton")||!key("importWavCommand")) {fail("native import menu keyboard");return;}
    auto* dialog=window->findChild<QObject*>("sampleImportDialog");
    if(!dialog||!until([&] {return dialog->property("visible").toBool();})) {fail("actual WAV file dialog");return;}
    QQuickWindow* pickerWindow=nullptr;
    if(!until([&] {pickerWindow=qobject_cast<QQuickWindow*>(QGuiApplication::focusWindow());return pickerWindow&&pickerWindow->isVisible();})) {fail("Qt file picker window unavailable");return;}
    qInfo()<<"SAMPLE_FILE_WINDOW"<<pickerWindow<<pickerWindow->activeFocusItem();
    QTest::keyClick(pickerWindow,Qt::Key_L,Qt::ControlModifier);QTest::qWait(40);
    auto* fileName=pickerWindow->activeFocusItem();
    qInfo()<<"SAMPLE_FILE_FOCUS"<<fileName;
    if(!fileName||!fileName->property("cursorPosition").isValid()) {fail("Qt file picker path entry unavailable");return;}
    QTest::keyClick(pickerWindow,Qt::Key_A,Qt::ControlModifier);
    for(const auto character:source.toLatin1()) QTest::keyClick(pickerWindow,character);
    QTest::keyClick(pickerWindow,Qt::Key_Return);
    if(!until([&] {return !dialog->property("visible").toBool()&&project()["clipList"].toArray().size()==1&&!session->property("busy").toBool();})) {
        fail("native file picker typed path import");return;
    }
    const auto original=clip(project()["clipList"].toArray().first().toObject()["id"].toString());
    const auto originalId=original["id"].toString();const auto originalTrack=original["trackId"].toString();
    const auto mediaPath=directory+"/"+original["asset"].toString();
    if(originalId.isEmpty()||originalTrack.isEmpty()||original["kind"].toString()!="Audio"||original["waveform"].toArray().isEmpty()
        ||bytes(mediaPath)!=originalBytes||session->property("selected").toString()!=originalId) {
        qCritical()<<"SAMPLE_FX_IMPORT_STATE"<<originalId<<originalTrack<<original["kind"]<<original["asset"]<<"waveform bins"<<original["waveform"].toArray().size()<<"source size"<<originalBytes.size()<<"media size"<<bytes(mediaPath).size()<<"selected"<<session->property("selected");
        fail("canonical import waveform selection and immutable copied media");return;
    }
    Wave dry;
    if(!exportWave(shot+".dry.wav",dry)||dry.frames()!=24000||dry.peak()<.1||dry.peak()>=.3) {fail("real dry PCM16 stereo export");return;}
    if(!key("sampleEffectsButton")||!choose(2)||!edit("addTrackEffect")
        ||!text("effectFirst_0","250")||!text("effectSecond_0","0,4")||!text("effectThird_0","0,5")||!edit("applyEffect_0")
        ||!choose(6)||!edit("addTrackEffect")||!text("effectFirst_1","0,6")||!text("effectSecond_1","0,35")||!text("effectThird_1","0,45")||!edit("applyEffect_1")) {
        fail("native Delay then Reverb with real numeric keyboard controls");return;
    }
    const auto effects=track(originalTrack)["effects"].toArray();
    if(effects.size()!=2||effects[0].toObject()["program"].toObject()["kind"].toString()!="Delay"
        ||effects[1].toObject()["program"].toObject()["kind"].toString()!="Reverb") {fail("actual canonical Delay Reverb order");return;}
    auto* chain=item(views.current()->contentItem(),"trackSignalPath");
    auto* semantic=chain ? QAccessible::queryAccessibleInterface(chain):nullptr;
    if(!semantic||!semantic->text(QAccessible::Name).contains("Delay stéréo → Réverbération")||!semantic->text(QAccessible::Name).contains("Portée")) {fail("visible semantic chain and edit scope");return;}
    if(!views.current()->grabWindow().save(shot+".effects-ui.png")) {fail("real Delay Reverb controls screenshot");return;}
    if(!edit("bypassEffect_0")||!track(originalTrack)["effects"].toArray()[0].toObject()["bypassed"].toBool()
        ||!edit("managerUndo")||track(originalTrack)["effects"].toArray()!=effects
        ||!key("selectEffect_1")||!edit("effectUp_1")||track(originalTrack)["effects"].toArray()[0].toObject()["id"]!=effects[1].toObject()["id"]
        ||!edit("managerUndo")||track(originalTrack)["effects"].toArray()!=effects) {fail("bypass and effect order one-step exact undo");return;}
    if(!key("selectEffect_0")||!text("effectFirst_0","500")||!edit("applyEffect_0")||!edit("managerUndo")||track(originalTrack)["effects"].toArray()!=effects
        ||!closeManager()) {fail("parameter change undo and manager close");return;}
    auto* duplicate=item(window->contentItem(),"duplicateButton");
    auto* copySemantics=duplicate ? QAccessible::queryAccessibleInterface(duplicate):nullptr;
    if(!copySemantics||!copySemantics->text(QAccessible::Name).contains("effets communs")||!edit("duplicateButton")) {fail("native duplicate clip scope semantics");return;}
    const auto copiedId=session->property("selected").toString();const auto copied=clip(copiedId);
    if(copiedId==originalId||project()["clipList"].toArray().size()!=2||copied["trackId"]!=original["trackId"]||copied["asset"]!=original["asset"]
        ||copied["start"].toDouble()!=original["start"].toDouble()+original["length"].toDouble()
        ||track(originalTrack)["effects"].toArray()!=effects) {fail("new clip ID with shared immutable media and same track FX");return;}
    auto* arrangement=item(window->contentItem(),"arrangementView");
    if(!arrangement) {fail("real arrangement canvas");return;}
    auto clipRect=[&] {QVariant rect;QMetaObject::invokeMethod(arrangement,"clipViewportRect",Q_RETURN_ARG(QVariant,rect),Q_ARG(QVariant,QVariant(copiedId)));return rect.toRectF();};
    if(!until([&] {return !clipRect().isEmpty();})) {fail("duplicate visible in timeline");return;}
    const auto rectangle=clipRect();const auto point=arrangement->mapToScene(QPointF(rectangle.left()+qMin(20.,rectangle.width()/2),rectangle.center().y())).toPoint();
    const int delta=qRound((4.-copied["start"].toDouble())*arrangement->property("pixelsPerBeat").toDouble());
    const auto beforeDrag=revision();
    QTest::mousePress(window,Qt::LeftButton,Qt::NoModifier,point);QTest::mouseMove(window,point+QPoint(delta,0),40);QTest::mouseRelease(window,Qt::LeftButton,Qt::NoModifier,point+QPoint(delta,0),40);
    if(!until([&] {return revision()==beforeDrag+1&&!session->property("busy").toBool()&&std::abs(clip(copiedId)["start"].toDouble()-4.)<1.e-6;})) {fail("one real drag to four beats");return;}
    arrangement->forceActiveFocus();QTest::keyClick(window,Qt::Key_Z,Qt::ControlModifier);
    if(!until([&] {return revision()==beforeDrag+2&&!session->property("busy").toBool()&&clip(copiedId)["start"]==copied["start"];})) {fail("keyboard undo movement");return;}
    QTest::keyClick(window,Qt::Key_Z,Qt::ControlModifier|Qt::ShiftModifier);
    if(!until([&] {return revision()==beforeDrag+3&&!session->property("busy").toBool()&&std::abs(clip(copiedId)["start"].toDouble()-4.)<1.e-6;})) {fail("keyboard redo movement");return;}
    if(!edit("isolateSampleWithFx")) {fail("adjacent Isoler plus FX action");return;}
    const auto isolatedTrack=clip(copiedId)["trackId"].toString();const auto isolated=track(isolatedTrack)["effects"].toArray();
    if(isolatedTrack==originalTrack||isolated.size()!=2||clip(copiedId)["asset"]!=original["asset"]||clip(copiedId)["start"].toDouble()!=4.
        ||isolated[0].toObject()["id"]==effects[0].toObject()["id"]||isolated[1].toObject()["id"]==effects[1].toObject()["id"]
        ||isolated[0].toObject()["program"]!=effects[0].toObject()["program"]||isolated[1].toObject()["program"]!=effects[1].toObject()["program"]
        ||track(originalTrack)["effects"].toArray()!=effects) {fail("isolation keeps clip identity media position and copies devices independently");return;}
    if(!key("sampleEffectsButton")||!key("selectEffect_0")||!text("effectFirst_0","150")||!edit("applyEffect_0")||track(originalTrack)["effects"].toArray()!=effects
        ||track(isolatedTrack)["effects"].toArray()[0].toObject()["program"].toObject()["time_ms"].toDouble()!=150.
        ||!closeManager()) {fail("editing copied Delay never modifies original");return;}
    if(!key("saveButton")||!until([&] {return !session->property("busy").toBool()&&!session->property("dirty").toBool();})) {fail("save receipt acknowledged durable");return;}
    const auto manifestBytes=bytes(directory+"/project.json");const auto manifest=QJsonDocument::fromJson(manifestBytes).object();
    const auto savedTracks=project()["tracks"].toArray();
    if(manifest["document"].toObject()["tracks"].toArray().size()!=2||!window->grabWindow().save(shot)) {fail("actual saved project manifest and capture");return;}
    Wave wet;
    if(!exportWave(shot+".effects.wav",wet)||wet.frames()<=120000||wet.frames()>600000||wet.peak()<.01||wet.peak()>=.999
        ||wet.peak(120000)<2./32768.) {fail("non-silent finite non-clipped processed export with tail after last source");return;}
    bool changed=false;
    for(qsizetype i=0;i<dry.samples.size();++i)if(std::abs(dry.samples[i]-wet.samples[i])>4./32768.) {changed=true;break;}
    if(!changed||bytes(source)!=originalBytes||bytes(mediaPath)!=originalBytes) {fail("actual processed signal difference and unchanged source media");return;}
    if(!dispatch("project.open",directory)||!settled()||project()["tracks"].toArray()!=savedTracks||bytes(directory+"/project.json")!=manifestBytes) {fail("reopen retains canonical clips devices effects routes and exact manifest");return;}
    Wave reopened;
    if(!exportWave(shot+".reopened.wav",reopened)||bytes(shot+".effects.wav")!=bytes(shot+".reopened.wav")) {fail("same engine reopened WAV bit identity");return;}
    const QJsonObject evidence{{"sourceHash",hash(originalBytes)},{"sampleRate",int(wet.rate)},{"channels",int(wet.channels)},
        {"frames",QString::number(wet.frames())},{"peak",wet.peak()},{"tailPeakAfterLastSource",wet.peak(120000)},
        {"lastSourceEndFrame",120000},{"originalClip",originalId},{"copyClip",copiedId},{"originalTrack",originalTrack},{"isolatedTrack",isolatedTrack},
        {"exportHash",hash(bytes(shot+".effects.wav"))},{"nativeFilePicker","Qt Quick fallback popup, Ctrl+L/Ctrl+A/typed path/Enter"},
        {"excluded","Native system picker on Wayland/X11, playback device/listening, Orca; reopen/export file selection uses common command API"}};
    QFile receipt(shot+".audio.json");if(!receipt.open(QIODevice::WriteOnly|QIODevice::NewOnly)||receipt.write(QJsonDocument(evidence).toJson())<=0||!receipt.flush()) {fail("audio evidence receipt");return;}
    qInfo()<<"SAMPLE_FX_SMOKE_PASS: actual Qt file picker import, waveform, Delay Reverb numeric keyboard, scope semantics, bypass/order/parameter undo, duplicate clip, real drag and keyboard undo/redo, adjacent isolation with independent device IDs and parameters, durable save/reopen, common-engine finite stereo PCM16 export, real tail and unchanged media; evidence"<<evidence;
    QCoreApplication::exit(0);
}
