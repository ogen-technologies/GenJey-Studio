#define QT_GUI_LIB
#include "launcher_smoke.h"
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
void runStudioLauncherSmoke(QQuickWindow* window, QObject* session, const QString& shot) {
    auto project=[&] {return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object();};
    auto state=[&] {return QJsonDocument::fromJson(session->property("launcher_projection").toString().toUtf8()).object();};
    auto revision=[&] {return project()["revision"].toString().toULongLong();};
    auto fail=[&](const char* reason) {qCritical()<<"LAUNCHER_UI_FAIL"<<reason<<session->property("status")<<"revision"<<revision()<<"selected"<<session->property("selected");window->grabWindow().save(shot+".failure.png");QFile f(shot+".failure.json");if(f.open(QIODevice::WriteOnly))f.write(QJsonDocument(project()).toJson());QCoreApplication::exit(10);};
    auto dispatch=[&](const QString& id,const QString& target=QString()) {return QMetaObject::invokeMethod(session,"dispatch",Qt::DirectConnection,Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,0.),Q_ARG(double,0.));};
    auto track=[&](const QString& id) {for(const auto& v:project()["tracks"].toArray())if(v.toObject()["id"].toString()==id)return v.toObject();return QJsonObject();};
    auto slot=[&](const QString& t,const QString& scene) {for(const auto& v:track(t)["launcherSlots"].toArray())if(v.toObject()["sceneId"].toString()==scene)return v.toObject();return QJsonObject();};
    auto arranged=[&](const QString& id) {for(const auto& t:project()["tracks"].toArray())for(const auto& c:t.toObject()["clips"].toArray())if(c.toObject()["id"].toString()==id)return c.toObject();return QJsonObject();};
    auto key=[&](const QString& name) {
        QQuickItem* c=nullptr;
        if(!until([&] {c=item(window->contentItem(),name);return c&&withinViewport(c,window);})) {qCritical()<<"LAUNCHER_CONTROL_UNAVAILABLE"<<name;return false;}
        auto* semantic=QAccessible::queryAccessibleInterface(c);if(!semantic||semantic->text(QAccessible::Name).isEmpty())return false;
        window->requestActivate();c->forceActiveFocus(Qt::TabFocusReason);
        if(!until([&] {return window->isActive()&&c->hasActiveFocus();}))return false;
        QTest::qWait(20);QTest::keyClick(window,Qt::Key_Return);return true;
    };
    auto text=[&](const QString& name,const QByteArray& value) {
        auto* c=item(window->contentItem(),name);if(!withinViewport(c,window))return false;
        auto* semantic=QAccessible::queryAccessibleInterface(c);if(!semantic||semantic->text(QAccessible::Name).isEmpty())return false;
        window->requestActivate();c->forceActiveFocus(Qt::TabFocusReason);if(!until([&] {return c->hasActiveFocus()&&window->isActive();}))return false;
        QTest::keyClick(window,Qt::Key_A,Qt::ControlModifier);for(const char ch:value)QTest::keyClick(window,ch);
        return c->property("text").toByteArray()==value;
    };
    auto choose=[&](const QString& name,int index) {
        auto* c=item(window->contentItem(),name);if(!withinViewport(c,window))return false;
        window->requestActivate();c->forceActiveFocus(Qt::TabFocusReason);QTest::qWait(20);
        qInfo()<<"LAUNCHER_CHOOSE"<<name<<"before"<<c->property("currentIndex")<<"desired"<<index<<"ownsHome"<<window->property("controlOwnsHome");
        QTest::keyClick(window,Qt::Key_Home);
        for(int i=0;i<index;++i)QTest::keyClick(window,Qt::Key_Down);
        return until([&] {return c->property("currentIndex").toInt()==index;});
    };
    auto edit=[&](const QString& name) {const auto before=revision();return key(name)&&until([&] {return revision()==before+1&&!session->property("busy").toBool();});};
    auto history=[&](bool redo) {const auto before=revision();if(!key("launcherTab"))return false;QTest::keyClick(window,Qt::Key_Z,redo ? Qt::ControlModifier|Qt::ShiftModifier : Qt::ControlModifier);return until([&] {return revision()==before+1&&!session->property("busy").toBool();});};
    auto selectClip=[&](const QString& id) {
        const auto list=project()["clipList"].toArray();int at=-1;for(int i=0;i<list.size();++i)if(list[i].toObject()["id"].toString()==id)at=i;
        auto* c=item(window->contentItem(),"clipList");if(at<0||!withinViewport(c,window))return false;
        c->forceActiveFocus(Qt::TabFocusReason);QTest::qWait(20);QTest::keyClick(window,Qt::Key_Home);for(int i=0;i<at;++i)QTest::keyClick(window,Qt::Key_Down);QTest::keyClick(window,Qt::Key_Return);
        return until([&] {return session->property("selected").toString()==id;});
    };
    auto selectScene=[&](int index) {if(!choose("launcherScene",index))return false;const auto id=project()["scenes"].toArray()[index].toObject()["id"].toString();return until([&] {auto* c=item(window->contentItem(),"launcherView");return c&&c->property("activeScene").toString()==id;});};
    auto exportWave=[&](const QString& path,Wave& wave) {return dispatch("project.export",path)&&until([&] {return !session->property("export_active").toBool()&&!session->property("busy").toBool()&&QFileInfo(path).size()>44;})&&decodePcm16(bytes(path),wave);};
    if(!until([&] {return !session->property("busy").toBool()&&project()["tracks"].toArray().size()>=3;})) {fail("requires canonical three-track audio demo");return;}
    if(!project()["scenes"].toArray().isEmpty()||!qEnvironmentVariableIsSet("STUDIO_NO_AUDIO")) {fail("requires fresh scene-less project and declared no-device profile");return;}
    const auto initialTracks=project()["tracks"].toArray();const auto first=initialTracks[0].toObject();const auto second=initialTracks[1].toObject();
    const auto firstTrack=first["id"].toString(),secondTrack=second["id"].toString();const auto original=first["clips"].toArray().first().toObject();const auto originalId=original["id"].toString();
    const auto dir=project()["dir"].toString();const auto originalMedia=bytes(dir+"/"+original["asset"].toString());
    Wave baseline;if(!exportWave(shot+".before.wav",baseline)||baseline.peak()<=.01) {fail("actual initial Arrangement PCM");return;}
    if(!key("launcherTab")||!key("launcherCreateScene")||!text("launcherSceneName","<b>Scene</b>")||!choose("launcherQuantization",1)||!edit("launcherOperationApply")) {fail("create semantic literal scene with quarter quantization");return;}
    const auto sceneA=project()["scenes"].toArray()[0].toObject()["id"].toString();
    if(!key("launcherCreateScene")||!text("launcherSceneName","Scene")||!choose("launcherQuantization",2)||!edit("launcherOperationApply")||!selectScene(0)) {fail("second scene and keyboard scene navigation");return;}
    const auto sceneB=project()["scenes"].toArray()[1].toObject()["id"].toString();
    auto* picker=item(window->contentItem(),"launcherScene");auto* content=qobject_cast<QQuickItem*>(picker->property("contentItem").value<QObject*>());
    if(!content||content->property("text").toString()!="<b>Scene</b>"||content->property("textFormat").toInt()!=Qt::PlainText||sceneA.isEmpty()||sceneA==sceneB) {fail("literal scene name without rich-text ambiguity and stable string IDs");return;}
    if(!key("launcherScene")||!until([&] {
        auto* popup=picker->property("popup").value<QObject*>();auto* list=popup ? qobject_cast<QQuickItem*>(popup->property("contentItem").value<QObject*>()):nullptr;
        bool first=false,second=false;return list&&literalLeaf(list,"<b>Scene</b>",first)&&literalLeaf(list,"Scene",second)&&first&&second;
    })) {fail("real scene popup names rendered literally");return;}
    QTest::keyClick(window,Qt::Key_Escape);
    if(!key("launcherEditScene")||!text("launcherSceneName","<b>Scene</b>")||!choose("launcherQuantization",0)||!edit("launcherOperationApply")||project()["scenes"].toArray()[0].toObject()["quantization"].toString()!="Immediate"||!history(false)) {fail("scene quantization one-step undo");return;}
    if(!selectClip(originalId)||!key("launcherTab")||!key("launcherMove")||!edit("launcherOperationApply")) {fail("real clip list selection and canonical move to Launcher");return;}
    const auto moved=slot(firstTrack,sceneA);const auto slotId=moved["id"].toString();
    if(moved["clip"].toObject()["id"].toString()!=originalId||!moved["clip"].toObject()["start"].isNull()||moved["clip"].toObject()["context"].toString()!="Launcher"||!arranged(originalId).isEmpty()||first["effects"]!=track(firstTrack)["effects"]) {fail("one context, same clip media track and FX, no fabricated start");return;}
    if(!key("launcherCell_"+firstTrack)) {fail("canonical launcher clip cell selection");return;}
    const auto selectionRevision=revision();
    auto* move=item(window->contentItem(),"moveButton");auto* split=item(window->contentItem(),"splitButton");
    if(!move||!split||move->isEnabled()||split->isEnabled()||state()["available"].toBool()||!state()["lastReceipt"].isNull()) {fail("Launcher absolute edits disabled and no fabricated audio receipt");return;}
    for(const auto& name:{"launcherLaunch","launcherStop","launcherResume"}) {auto* c=item(window->contentItem(),name);if(!c||c->isEnabled()) {fail("playback explicitly unavailable without device");return;}}
    auto* availability=item(window->contentItem(),"launcherAvailability");if(!availability||!availability->property("text").toString().contains("indisponible")) {fail("explicit reason for unavailable playback");return;}
    Wave without;if(!exportWave(shot+".without-launcher.wav",without)||without.peak()<=.01||bytes(shot+".without-launcher.wav")==bytes(shot+".before.wav")) {fail("actual Arrangement export excludes moved source");return;}
    if(!key("launcherCopy")||!choose("launcherDestinationScene",1)||!edit("launcherOperationApply")) {fail("copy existing Launcher clip to another scene");return;}
    const auto copied=slot(firstTrack,sceneB);const auto copyId=copied["clip"].toObject()["id"].toString();
    if(copyId.isEmpty()||copyId==originalId||copied["clip"].toObject()["asset"]!=original["asset"]||track(firstTrack)["effects"]!=first["effects"]) {fail("independent instance with immutable binary and shared track inserts");return;}
    Wave copiedWave;if(!exportWave(shot+".launcher-copy.wav",copiedWave)||bytes(shot+".launcher-copy.wav")!=bytes(shot+".without-launcher.wav")) {fail("copy in Launcher cannot leak into Arrangement render");return;}
    if(!key("launcherCell_"+firstTrack)) {fail("cell focus before arrow navigation");return;}
    QTest::keyClick(window,Qt::Key_Down);
    if(!until([&] {return window->activeFocusItem()&&window->activeFocusItem()->objectName()=="launcherCell_"+secondTrack;})||!key("launcherCell_"+secondTrack)||revision()!=selectionRevision+1||!slot(secondTrack,sceneA).isEmpty()) {fail("arrow navigation to empty cell is selection only, no edit or playback");return;}
    if(!edit("launcherStopSlot")||slot(secondTrack,sceneA)["kind"].toString()!="Stop") {fail("explicit StopSlot in empty cell");return;}
    const auto stopId=slot(secondTrack,sceneA)["id"].toString();
    if(!edit("launcherClear")||!slot(secondTrack,sceneA).isEmpty()||!history(false)||slot(secondTrack,sceneA)["id"].toString()!=stopId) {fail("clear slot exact undo preserves identity");return;}
    if(!key("launcherCell_"+firstTrack)||!key("launcherArrange")||!text("launcherArrangementStart","4")||!edit("launcherOperationApply")||arranged(originalId)["start"].toDouble()!=4||!slot(firstTrack,sceneA).isEmpty()) {fail("numeric return Arrangement without double instance");return;}
    if(!history(false)||slot(firstTrack,sceneA)["id"].toString()!=slotId||!arranged(originalId).isEmpty()||!history(true)||arranged(originalId)["start"].toDouble()!=4) {fail("context return undo and redo exact positions and IDs");return;}
    if(!selectScene(1)||!key("launcherCell_"+firstTrack)||!key("duplicateButton")) {fail("Launcher duplicate to explicit Arrangement cursor");return;}
    if(!until([&] {return track(firstTrack)["clips"].toArray().size()==2&&!session->property("busy").toBool();})) {fail("cursor duplication actual placement");return;}
    bool cursorCopy=false;for(const auto& c:track(firstTrack)["clips"].toArray())if(c.toObject()["id"].toString()!=originalId&&c.toObject()["start"].toDouble()==session->property("position").toDouble())cursorCopy=true;
    if(!cursorCopy||slot(firstTrack,sceneB)["clip"].toObject()["id"].toString()!=copyId||!history(false)) {fail("explicit cursor copy remains independent and undoable");return;}
    const auto beforeDelete=slot(firstTrack,sceneB);
    if(!key("launcherRemoveScene")||!edit("launcherOperationApply")||project()["scenes"].toArray().size()!=1||!slot(firstTrack,sceneB).isEmpty()||!history(false)||project()["scenes"].toArray().size()!=2||slot(firstTrack,sceneB)!=beforeDelete) {fail("delete nonempty scene and clips, one undo restores exact slot");return;}
    if(!selectClip(copyId)||!until([&] {return window->property("launcherVisible").toBool();})) {fail("clip list reveals Launcher context at scene without launching");return;}
    auto* list=item(window->contentItem(),"clipList");auto* semantic=QAccessible::queryAccessibleInterface(list);
    auto* current=list ? list->property("currentItem").value<QObject*>():nullptr;auto* rowSemantic=current ? QAccessible::queryAccessibleInterface(current):nullptr;
    if(!semantic||semantic->text(QAccessible::Description).isEmpty()||!rowSemantic||!rowSemantic->text(QAccessible::Name).contains("Lanceur, scène Scene")||rowSemantic->text(QAccessible::Name).contains("null")||state()["lastReceipt"].isObject()||bytes(dir+"/"+original["asset"].toString())!=originalMedia) {fail("accessible contextual list and unchanged media");return;}
    if(!key("saveButton")||!until([&] {return !session->property("busy").toBool()&&!session->property("dirty").toBool();})) {fail("native durable save");return;}
    const auto saved=project();const auto manifest=bytes(dir+"/project.json");const auto oldSession=saved["session"].toString();
    Wave final;if(!exportWave(shot+".arrangement.wav",final)||final.peak()<=.01) {fail("actual final Arrangement WAV");return;}
    if(!dispatch("project.open",dir)||!until([&] {return project()["session"].toString()!=oldSession&&!session->property("busy").toBool();})||project()["tracks"]!=saved["tracks"]||project()["scenes"]!=saved["scenes"]||bytes(dir+"/project.json")!=manifest) {fail("save reopen exact slots identities positions and original files");return;}
    Wave reopened;if(!exportWave(shot+".reopened.wav",reopened)||bytes(shot+".arrangement.wav")!=bytes(shot+".reopened.wav")) {fail("reopened Arrangement render bit-identical");return;}
    if(!key("launcherTab")||!window->grabWindow().save(shot)) {fail("actual native launcher capture");return;}
    const QJsonObject evidence{{"project",project()},{"audio",state()},{"sampleRate",int(final.rate)},{"frames",QString::number(final.frames())},{"peak",final.peak()},{"arrangementSha256",hash(bytes(shot+".arrangement.wav"))},{"mediaSha256",hash(originalMedia)},{"excluded",QJsonArray{"native Wayland/X11", "hardware playback and quantized ACK", "Orca", "file pickers for save/reopen/export"}}};
    QFile proof(shot+".json");if(!proof.open(QIODevice::WriteOnly)||proof.write(QJsonDocument(evidence).toJson())<0) {fail("proof JSON");return;}
    qInfo()<<"LAUNCHER_UI_PASS: keyboard scenes/slots/context/undo/save/reopen and Arrangement-only PCM"<<"frames"<<final.frames()<<"peak"<<final.peak();QCoreApplication::quit();
}
