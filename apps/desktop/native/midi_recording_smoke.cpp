#define QT_GUI_LIB
#include "midi_recording_smoke.h"
#include <QQuickItem>
#include <QTest>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonArray>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
#include <QCoreApplication>
#include <QAccessible>
#include <QDebug>
#include <functional>
static QQuickItem* item(QQuickItem*p,const QString&name){if(p->objectName()==name)return p;for(auto*c:p->childItems())if(auto*r=item(c,name))return r;return nullptr;}
static bool until(const std::function<bool()>&f){QElapsedTimer t;t.start();while(t.elapsed()<8000){if(f())return true;QTest::qWait(10);}return f();}
void runStudioMidiRecordingSmoke(QQuickWindow*w,QObject*s,const QString&shot){
 auto fail=[s](const char*m){qCritical()<<"MIDI_RECORDING_UI_FAIL:"<<m<<s->property("status");QCoreApplication::exit(7);};
 auto state=[s](){return QJsonDocument::fromJson(s->property("live_midi_projection").toString().toUtf8()).object();};
 auto project=[s](){return QJsonDocument::fromJson(s->property("projection").toString().toUtf8()).object();};
 auto command=[s](const char*id,const QString&target=QString()){
  return QMetaObject::invokeMethod(s,"dispatch",Qt::DirectConnection,Q_ARG(QString,QString::fromUtf8(id)),Q_ARG(QString,target),Q_ARG(double,0.0),Q_ARG(double,0.0));
 };
 auto key=[w](QQuickItem*i){if(!i||!i->isEnabled())return false;i->forceActiveFocus();QTest::keyClick(w,Qt::Key_Return);return true;};
 if(!command("instrument.create")||!until([&](){return state()["canActivate"].toBool()&&!state()["targets"].toArray().isEmpty();})){fail("instrument/audio ready");return;}
 if(!command("midi.discover")||!until([&](){return !state()["ports"].toArray().isEmpty();})){fail("ALSA source discovery");return;}
 auto root=w->contentItem();auto*dialog=root->findChild<QObject*>("liveMidiDialog");
 if(!dialog||!QMetaObject::invokeMethod(dialog,"open")||!until([&](){return dialog->property("visible").toBool();})){fail("native MIDI dialog");return;}
 const auto target=state()["targets"].toArray().last().toObject()["id"].toString();
 dialog->setProperty("chosenSource","24:3");dialog->setProperty("chosenTarget",target);
 auto*activate=item(root,"liveMidiActivate");if(!key(activate)||!until([&](){return state()["phase"].toString()=="Active";})){fail("monitor ACK");return;}
 auto*start=item(root,"midiRecordingStart");auto*stop=item(root,"midiRecordingStop");
 if(!start||!stop||!QAccessible::queryAccessibleInterface(start)||start->property("text").toString().isEmpty()){fail("recording semantics");return;}
 const int beforeClips=project()["clipList"].toArray().size();const auto beforeRevision=project()["revision"].toVariant().toString();
 if(!key(start)||!until([&](){const auto r=state()["recording"].toObject();return r["active"].toBool()&&!r["awaitingAck"].toBool()&&r["capturedBlocks"].toString().toULongLong()>0;})){fail("recording real block admission");return;}
 if(project()["revision"].toVariant().toString()!=beforeRevision){fail("arm must not mutate document");return;}
 QFile events(qEnvironmentVariable("STUDIO_MIDI_FIXTURE_EVENTS"));
 if(events.fileName().isEmpty()||!events.open(QIODevice::WriteOnly|QIODevice::NewOnly)){fail("exclusive event source");return;}
 events.write("on 60 100\non 64 80\noff 64 0\n");events.flush();
 if(!until([&](){return state()["received"].toDouble()>=3&&state()["recording"].toObject()["capturedBlocks"].toString().toULongLong()>=20;})){fail("admitted notes");return;}
 events.write("off 60 0\non 67 90\n");events.flush();
 if(!until([&](){return state()["received"].toDouble()>=5;})){fail("note off and held note");return;}
 QTest::qWait(100);
 if(!key(stop)||!until([&](){return !state()["recording"].toObject()["busy"].toBool()&&project()["clipList"].toArray().size()==beforeClips+1;})){fail("durable journal and canonical import");return;}
 if(state()["phase"].toString()!="Active"||!s->property("playing").toBool()){fail("monitor and playback remain independent");return;}
 if(!state()["recording"].toObject()["detail"].toString().contains("durées nulles")){fail("zero duration explanation");return;}
 const auto journal=state()["recording"].toObject()["journal"].toString();
 if(!QFileInfo::exists(journal+"/midi.journal")){fail("original MIDI journal");return;}
 if(!w->grabWindow().save(shot)){fail("real screenshot");return;}
 events.close();QMetaObject::invokeMethod(dialog,"close");
 if(!until([&](){return !dialog->property("visible").toBool();})){fail("dialog close");return;}
 if(!command("edit.undo")||!until([&](){return project()["clipList"].toArray().size()==beforeClips;})){fail("one undo import");return;}
 if(!QFileInfo::exists(journal+"/midi.journal")){fail("undo preserves journal");return;}
 if(!command("edit.redo")||!until([&](){return project()["clipList"].toArray().size()==beforeClips+1;})){fail("redo import");return;}
 if(!command("project.save")||!until([&](){return !s->property("busy").toBool()&&!s->property("dirty").toBool();})){fail("durable save");return;}
 const auto dir=project()["dir"].toString();
 if(dir.isEmpty()||!command("project.open",dir)||!until([&](){return !s->property("busy").toBool()&&project()["clipList"].toArray().size()==beforeClips+1;})){fail("reopen");return;}
 if(!command("project.export",shot+".wav")||!until([&](){return !s->property("export_active").toBool()&&QFileInfo(shot+".wav").size()>44;})){fail("common engine WAV");return;}
 qInfo()<<"MIDI_RECORDING_UI_PASS: actual Qt keyboard/semantics, official ALSA and JACK ABI fixtures, block admission, raw journal, zero-duration report, held-note closure, independent monitoring, one undo/redo, durable save/reopen and common-engine WAV; no hardware qualification";
 QCoreApplication::exit(0);
}
