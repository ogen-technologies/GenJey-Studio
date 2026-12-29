// Real window drag/drop events and import integration. Production logic stays in Rust/QML.
#define QT_GUI_LIB
#include "audio_import_smoke.h"
#include <QQuickWindow>
#include <QQuickItem>
#include <QCoreApplication>
#include <QGuiApplication>
#include <QTest>
#include <QElapsedTimer>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QMimeData>
#include <QDragEnterEvent>
#include <QDragMoveEvent>
#include <QDropEvent>
#include <QFile>
#include <QProcess>
#include <QDir>
#include <QTemporaryDir>
#include <QCryptographicHash>
#include <QDebug>
#include <functional>
#include <cmath>
namespace {
bool until(const std::function<bool()>& predicate, int timeout=15000) {
    QElapsedTimer timer;timer.start();while(timer.elapsed()<timeout){if(predicate())return true;QTest::qWait(10);}return predicate();
}
QQuickItem* item(QQuickItem* parent, const QString& name) {
    if(parent->objectName()==name)return parent;
    for(auto* child:parent->childItems())if(auto* found=item(child,name))return found;
    return nullptr;
}
QByteArray bytes(const QString& path) {QFile f(path);if(!f.open(QIODevice::ReadOnly))return {};return f.readAll();}
bool audiblePcm16(const QByteArray& wav) {
    if(wav.left(4)!="RIFF"||wav.mid(8,4)!="WAVE")return false;
    for(qsizetype at=12;at+8<=wav.size();) {
        auto u32=[&](qsizetype n){return quint32(quint8(wav[n]))|(quint32(quint8(wav[n+1]))<<8)|(quint32(quint8(wav[n+2]))<<16)|(quint32(quint8(wav[n+3]))<<24);};
        quint32 size=u32(at+4);qsizetype begin=at+8;
        if(quint64(begin)+size>quint64(wav.size()))return false;
        if(wav.mid(at,4)=="data") {double peak=0.;for(quint32 i=0;i+1<size;i+=2){qint16 value=qint16(quint16(quint8(wav[begin+i]))|(quint16(quint8(wav[begin+i+1]))<<8));peak=qMax(peak,std::abs(double(value)/32768.));}return peak>.01&&peak<1.;}
        at=begin+size+(size&1);
    }
    return false;
}
QString hash(const QByteArray& value){return QString::fromLatin1(QCryptographicHash::hash(value,QCryptographicHash::Sha256).toHex());}
}
void runStudioAudioImportSmoke(QQuickWindow* window, QObject* session, const QString& shot) {
    auto fail=[&](const char* reason){qCritical()<<"AUDIO_IMPORT_SMOKE_FAIL"<<reason<<session->property("status");window->grabWindow().save(shot+".failure.png");QCoreApplication::exit(12);};
    auto project=[&]{return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object();};
    auto settled=[&]{return until([&]{return !session->property("busy").toBool();});};
    auto revision=[&]{return project()["revision"].toString().toULongLong();};
    auto command=[&](const QString& id,const QString& target=QString(),double value=0.) {
        bool accepted=false;return QMetaObject::invokeMethod(session,"dispatch_checked",Qt::DirectConnection,Q_RETURN_ARG(bool,accepted),Q_ARG(QString,id),Q_ARG(QString,target),Q_ARG(double,value),Q_ARG(double,0.))&&accepted;
    };
    auto scoped=[&](const QString& id,QJsonObject payload){payload["session"]=project()["session"];return command(id,QString::fromUtf8(QJsonDocument(payload).toJson(QJsonDocument::Compact)));};
    auto clips=[&]{return project()["clipList"].toArray();};
    auto clip=[&](const QString& id){for(const auto& t:project()["tracks"].toArray())for(const auto& c:t.toObject()["clips"].toArray())if(c.toObject()["id"].toString()==id)return c.toObject();return QJsonObject();};
    auto drop=[&](QQuickItem* surface,QPointF local,const QList<QUrl>& urls,Qt::DropActions actions=Qt::CopyAction|Qt::MoveAction) {
        QMimeData mime;mime.setUrls(urls);const auto point=surface->mapToScene(local).toPoint();
        QDragEnterEvent enter(point,actions,&mime,Qt::LeftButton,Qt::NoModifier);enter.setDropAction(Qt::MoveAction);QCoreApplication::sendEvent(window,&enter);
        QDragMoveEvent move(point,actions,&mime,Qt::LeftButton,Qt::NoModifier);QCoreApplication::sendEvent(window,&move);
        QDropEvent event(point,actions,&mime,Qt::LeftButton,Qt::NoModifier);event.setDropAction(Qt::MoveAction);QCoreApplication::sendEvent(window,&event);QCoreApplication::processEvents();
        qInfo()<<"AUDIO_IMPORT_DROP"<<surface->objectName()<<local<<enter.isAccepted()<<event.isAccepted()<<event.dropAction();
        return event.isAccepted()&&event.dropAction()==Qt::CopyAction;
    };
    if(!settled()||!clips().isEmpty()){fail("empty project required");return;}
    QTemporaryDir originals(QDir::tempPath()+"/studio-mp3-source-XXXXXX"); originals.setAutoRemove(false);
    const auto fixture=qEnvironmentVariable("STUDIO_IMPORT_FIXTURE");
    const auto stereo=originals.filePath(QString::fromUtf8("été sample #1.MP3"));
    const auto mono=originals.filePath("mono sample.mp3");
    if(!originals.isValid()||!QFile::copy(fixture+"/synthetic-stereo-48000.mp3",stereo)||!QFile::copy(fixture+"/synthetic-mono-44100.mp3",mono)){fail("synthetic MP3 fixtures");return;}
    const auto sourceHash=hash(bytes(stereo));const auto monoHash=hash(bytes(mono));
    auto* arrangement=item(window->contentItem(),"arrangementView");auto* browser=item(window->contentItem(),"projectBrowser");
    if(!arrangement||!browser){fail("real drop containers");return;}
    auto point=[&](int lane,double beatOffset){return QPointF(arrangement->property("headerWidth").toDouble()+beatOffset*arrangement->property("pixelsPerBeat").toDouble(),arrangement->property("rulerHeight").toDouble()+(lane+.5)*arrangement->property("rowHeight").toDouble());};
    if(!drop(arrangement,point(0,2.),{QUrl::fromLocalFile(stereo)})||!until([&]{return clips().size()==1&&!session->property("busy").toBool();})){fail("external MP3 timeline drop");return;}
    const auto firstId=clips().first().toObject()["id"].toString();const auto first=clip(firstId);const auto target=first["trackId"].toString();
    if(std::abs(first["start"].toDouble()-2.)>.000002||first["waveform"].toArray().isEmpty()||QJsonDocument::fromJson(session->property("selected_clip_projection").toString().toUtf8()).object()["sourceMetadata"].toObject()["sampleRate"].toInt()!=48000){qInfo()<<first;fail("canonical MP3 waveform and sample position");return;}
    const auto lossless = originals.filePath("Test FLAC #1.FLAC");
    if (QProcess::execute("/usr/bin/ffmpeg", {"-loglevel","error","-nostdin","-n","-f","lavfi","-i",
            "aevalsrc=0.25*sin(2*PI*440*t):s=44100:d=0.1","-c:a","flac",lossless}) != 0) {
        fail("create synthetic FLAC"); return;
    }
    const auto originalFlac = bytes(lossless);
    if (originalFlac.isEmpty() || !drop(browser,QPointF(30,30),{QUrl::fromLocalFile(lossless)})
        || !until([&] { return clips().size()==2 && !session->property("busy").toBool(); })
        || QJsonDocument::fromJson(session->property("selected_clip_projection").toString().toUtf8())
            .object()["sourceMetadata"].toObject()["frames"].toString()!="4410"
        || !command("edit.undo") || !settled() || clips().size()!=1 || bytes(lossless)!=originalFlac) {
        fail("FLAC drop, precise length, undo and immutable original"); return;
    }
    qInfo()<<"FLAC_IMPORT_PASS 4410 source frames";
    auto confirmBatch=[&] {
        auto* dialog=window->findChild<QObject*>("importBudget");
        if(!dialog || !until([&]{return dialog->property("visible").toBool();})) return false;
        const auto budget=QJsonDocument::fromJson(session->property("import_estimate").toString().toUtf8()).object();
        if(budget["files"].toInt()!=2 || !budget["reason"].toString().isEmpty() || budget["peak"].toDouble()<=0.) return false;
        qInfo()<<"BATCH_ESTIMATE_PASS"<<budget;
        return QMetaObject::invokeMethod(dialog, "accept");
    };
    const auto beforeBatch=revision();
    if(!drop(browser,QPointF(browser->width()/2,browser->height()/2),{QUrl::fromLocalFile(stereo),QUrl::fromLocalFile(mono)})||!confirmBatch()||!until([&]{return clips().size()==3&&!session->property("busy").toBool();})||revision()!=beforeBatch+1||project()["tracks"].toArray().size()!=3){fail("browser multi-file atomic import");return;}
    if(!command("edit.undo")||!settled()||clips().size()!=1||!command("edit.redo")||!settled()||clips().size()!=3){fail("one undo/redo for entire batch");return;}
    // Actual viewport coordinates after zoom and horizontal scrolling.
    window->setProperty("pixelsPerBeat",140.);
    auto* timeline=item(arrangement,"timeline");if(!timeline){fail("timeline viewport");return;}
    QCoreApplication::processEvents();timeline->setProperty("contentX",90.);QCoreApplication::processEvents();
    if(std::abs(timeline->property("contentX").toDouble()-90.)>.01){fail("nonzero horizontal scroll fixture");return;}
    const auto location=point(0,3.);QVariant projected;
    if(!QMetaObject::invokeMethod(arrangement,"audioDropTarget",Q_RETURN_ARG(QVariant,projected),Q_ARG(QVariant,QVariant(location.x())),Q_ARG(QVariant,QVariant(location.y())))){fail("drop viewport projection");return;}
    const auto expected=projected.toMap();const auto base=revision();
    QStringList existingIds;for(const auto& value:clips())existingIds.append(value.toObject()["id"].toString());
    if(!drop(arrangement,location,{QUrl::fromLocalFile(mono),QUrl::fromLocalFile(stereo)})||!confirmBatch()||!until([&]{return clips().size()==5&&!session->property("busy").toBool();})||revision()!=base+1){fail("targeted sequence drop");return;}
    QList<QJsonObject> added;for(const auto& value:clips()){const auto id=value.toObject()["id"].toString();if(!existingIds.contains(id))added.append(clip(id));}
    if(added.size()!=2){fail("two sequence identities");return;}
    const auto sequenceA=added[0];const auto sequenceB=added[1];
    if(sequenceA["trackId"].toString()!=target||sequenceB["trackId"].toString()!=target||std::abs(sequenceA["start"].toDouble()-expected["start"].toDouble())>.000002||std::abs(sequenceB["start"].toDouble()-sequenceA["start"].toDouble()-sequenceA["length"].toDouble())>.000002){fail("zoom scroll and sequential placement");return;}
    const auto refusedRevision=revision();
    for(const QUrl& invalid:{QUrl("https://example.invalid/test.mp3"),QUrl("file://remote/tmp/test.mp3"),QUrl::fromLocalFile(originals.filePath("not-audio.txt"))}) {
        if(drop(browser,QPointF(30,30),{invalid})||revision()!=refusedRevision||session->property("busy").toBool()){fail("invalid drop must not edit");return;}
    }
    if(drop(browser,QPointF(30,30),{QUrl::fromLocalFile(mono)},Qt::MoveAction)||revision()!=refusedRevision){fail("Move-only drag must never remove source");return;}
    if(!scoped("track.create_bus",{{"name","No audio clips"}})||!settled()){fail("bus fixture");return;}
    const auto busRevision=revision();
    if(drop(arrangement,point(3,1.),{QUrl::fromLocalFile(mono)})||revision()!=busRevision){fail("bus rejects audio clip drop");return;}
    // Dialog filter and path are real Qt UI, independent from external drop.
    auto* dialog=window->findChild<QObject*>("sampleImportDialog");
    if(!dialog||!dialog->property("nameFilters").toStringList().join(" ").contains("*.mp3")||!dialog->property("nameFilters").toStringList().join(" ").contains("*.flac")||!QMetaObject::invokeMethod(dialog,"open")||!until([&]{return dialog->property("visible").toBool();})){fail("WAV MP3 native file picker");return;}
    QQuickWindow* picker=nullptr;
    if(!until([&]{picker=qobject_cast<QQuickWindow*>(QGuiApplication::focusWindow());return picker&&picker!=window&&picker->isVisible()&&picker->isActive()&&picker->activeFocusItem();})){fail("picker focus window");return;}
    QTest::qWait(40);qInfo()<<"AUDIO_IMPORT_PICKER"<<picker<<picker->activeFocusItem();
    QTest::keyClick(picker,Qt::Key_L,Qt::ControlModifier);QTest::qWait(40);QTest::keyClick(picker,Qt::Key_A,Qt::ControlModifier);
    auto* pathField=picker->activeFocusItem();
    if(!pathField||!pathField->property("cursorPosition").isValid()){fail("picker path entry focus");return;}
    for(const char c:mono.toLatin1())QTest::keyClick(picker,c);
    qInfo()<<"AUDIO_IMPORT_PICKER_PATH"<<pathField->property("text")<<dialog->property("generation")<<dialog->property("revision");
    QTest::keyClick(picker,Qt::Key_Return);
    if(!until([&]{return clips().size()==6&&!session->property("busy").toBool();})){fail("MP3 file picker import");return;}
    if(!scoped("effect.add",{{"track",target},{"program",QJsonObject{{"kind","Delay"},{"time_ms",250.},{"feedback",.4},{"mix",.5}}}})||!settled()
       ||!scoped("effect.add",{{"track",target},{"program",QJsonObject{{"kind","Reverb"},{"room_size",.6},{"damping",.35},{"mix",.45}}}})||!settled()
       ||!command("clip.duplicate",firstId,8.)||!settled()){fail("MP3 delay reverb duplicate");return;}
    const auto copyId=session->property("selected").toString();
    if(!command("clip.move",copyId,10.)||!settled()||std::abs(clip(copyId)["start"].toDouble()-10.)>.000002){fail("MP3 duplicate moved");return;}
    if(!command("project.save")||!settled()||session->property("dirty").toBool()){fail("durable MP3 project save");return;}
    const auto saved=project()["tracks"].toArray();const auto directory=project()["dir"].toString();
    auto render=[&](const QString& path){return command("project.export",path)&&until([&]{return !session->property("export_active").toBool()&&!session->property("busy").toBool()&&bytes(path).size()>44;});};
    if(!render(shot+".effects.wav")||!command("project.open",directory)||!settled()||project()["tracks"].toArray()!=saved||!render(shot+".reopened.wav")||bytes(shot+".effects.wav")!=bytes(shot+".reopened.wav")||!audiblePcm16(bytes(shot+".effects.wav"))){fail("MP3 save reopen and same-engine export");return;}
    if(sourceHash!=hash(bytes(stereo))||monoHash!=hash(bytes(mono))||!window->grabWindow().save(shot)){fail("unchanged originals and screenshot");return;}
    const auto userSource=qEnvironmentVariable("STUDIO_USER_MP3_SOURCE");
    QString userHash;
    if(!userSource.isEmpty()) {
        const auto original=bytes(userSource);const auto count=clips().size();
        if(original.isEmpty()||!command("project.import",userSource)||!until([&]{return clips().size()==count+1&&!session->property("busy").toBool();})||!render(shot+".user-source.wav")||bytes(userSource)!=original){fail("actual user MP3 import with original preserved");return;}
        userHash=hash(original);
    }
    QJsonObject report{{"optional_user_source_sha256",userHash},{"stereo_source_sha256",sourceHash},{"mono_source_sha256",monoHash},{"export_sha256",hash(bytes(shot+".effects.wav"))},{"clip_count",clips().size()},{"actions","CopyAction only"},{"sources",originals.path()}};
    QFile evidence(shot+".import.json");if(!evidence.open(QIODevice::WriteOnly)||evidence.write(QJsonDocument(report).toJson())<=0){fail("evidence write");return;}
    qInfo()<<"AUDIO_IMPORT_SMOKE_PASS: actual QMimeData URL enter/move/drop events, CopyAction with Move proposed, timeline/empty/browser, batch undo/redo, zoom/scroll/target sequence, refused remote/non-audio/bus/Move-only, native MP3 picker, Delay Reverb duplicate move, durable reopen and identical export, original source hashes";
    QCoreApplication::exit(0);
}
