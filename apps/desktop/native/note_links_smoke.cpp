// Real Qt menus and piano; the canonical Rust controller owns every edit.
#ifndef QT_GUI_LIB
#define QT_GUI_LIB
#endif
#include "note_links_smoke.h"
#include <QAccessible>
#include <QCoreApplication>
#include <QCryptographicHash>
#include <QDebug>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QQuickItem>
#include <QQuickWindow>
#include <QSet>
#include <QTest>
#include <algorithm>
#include <cmath>
#include <functional>

namespace {
bool until(const std::function<bool()>& predicate, int timeout = 15000) {
    QElapsedTimer timer;
    timer.start();
    while (timer.elapsed() < timeout) {
        if (predicate()) return true;
        QTest::qWait(10);
    }
    return predicate();
}
QQuickItem* item(QQuickItem* parent, const QString& name) {
    if (parent->objectName() == name && parent->isVisible()) return parent;
    for (auto* child : parent->childItems())
        if (auto* found = item(child, name)) return found;
    return nullptr;
}
bool reachable(QQuickItem* control) {
    if (!control || !control->isVisible() || !control->isEnabled() || !control->window()
        || control->width() <= 0 || control->height() <= 0) return false;
    const auto rectangle = control->mapRectToScene(control->boundingRect());
    if (!QRectF(0, 0, control->window()->width(), control->window()->height()).contains(rectangle)) return false;
    for (auto* parent = control->parentItem(); parent; parent = parent->parentItem())
        if (parent->clip() && !parent->mapRectToScene(parent->boundingRect()).contains(rectangle)) return false;
    return true;
}
QByteArray bytes(const QString& path) {
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly) || file.size() > 64 * 1024 * 1024) return {};
    return file.readAll();
}
QString hash(const QByteArray& value) {
    return QString::fromLatin1(QCryptographicHash::hash(value, QCryptographicHash::Sha256).toHex());
}
QJsonArray valuesWithoutIds(const QJsonArray& notes) {
    QJsonArray result;
    for (const auto& value : notes) {
        auto note = value.toObject();
        note.remove("id");
        result.append(note);
    }
    return result;
}
QSet<QString> identities(const QJsonArray& notes) {
    QSet<QString> result;
    for (const auto& value : notes) result.insert(value.toObject()["id"].toString());
    return result;
}
quint16 read16(const QByteArray& data, qsizetype at) {
    return quint8(data[at]) | (quint16(quint8(data[at + 1])) << 8);
}
quint32 read32(const QByteArray& data, qsizetype at) {
    return read16(data, at) | (quint32(read16(data, at + 2)) << 16);
}
bool audiblePcm16(const QString& path, quint64& frames, double& peak) {
    const auto data = bytes(path);
    if (data.size() < 44 || data.left(4) != "RIFF" || data.mid(8, 4) != "WAVE"
        || quint64(read32(data, 4)) + 8 != quint64(data.size())) return false;
    bool format = false;
    qsizetype audio = -1;
    quint32 count = 0;
    for (qsizetype at = 12; at + 8 <= data.size();) {
        const auto size = read32(data, at + 4);
        const auto begin = at + 8;
        if (quint64(begin) + size > quint64(data.size())) return false;
        if (data.mid(at, 4) == "fmt ") {
            if (size < 16 || read16(data, begin) != 1 || read16(data, begin + 2) != 2
                || read32(data, begin + 4) != 48000 || read16(data, begin + 12) != 4
                || read16(data, begin + 14) != 16) return false;
            format = true;
        } else if (data.mid(at, 4) == "data") {
            audio = begin;
            count = size;
        }
        at = begin + qsizetype(size) + (size & 1);
    }
    if (!format || audio < 0 || count == 0 || count % 4) return false;
    frames = count / 4;
    peak = 0;
    for (quint32 offset = 0; offset < count; offset += 2) {
        const auto raw = read16(data, audio + offset);
        const auto value = qint32(raw) - ((raw & 0x8000) ? 65536 : 0);
        peak = std::max(peak, std::abs(double(value) / 32768.));
    }
    return peak > .01 && peak < 1.;
}
}

void runStudioNoteLinksSmoke(QQuickWindow* window, QObject* session, const QString& shot) {
    window->resize(1280, 720);
    QTest::qWait(50);
    auto fail = [&](const char* reason) {
        qCritical() << "NOTE_LINKS_SMOKE_FAIL" << reason << session->property("status");
        window->grabWindow().save(shot + ".failure.png");
        QCoreApplication::exit(15);
    };
    auto project = [&] { return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object(); };
    auto detail = [&] { return QJsonDocument::fromJson(session->property("selected_clip_projection").toString().toUtf8()).object(); };
    auto revision = [&] { return project()["revision"].toString().toULongLong(); };
    auto settled = [&] { return until([&] { return !session->property("busy").toBool(); }); };
    auto command = [&](const QString& id, const QString& target = QString(), double value = 0.) {
        bool accepted = false;
        return QMetaObject::invokeMethod(session, "dispatch_checked", Qt::DirectConnection,
            Q_RETURN_ARG(bool, accepted), Q_ARG(QString, id), Q_ARG(QString, target), Q_ARG(double, value), Q_ARG(double, 0.)) && accepted;
    };
    // clipList is intentionally minimal. Musical data come from the canonical
    // track summaries, then full note identities from the selected detail.
    auto clip = [&](const QString& id) {
        for (const auto& track : project()["tracks"].toArray())
            for (const auto& value : track.toObject()["clips"].toArray())
                if (value.toObject()["id"].toString() == id) return value.toObject();
        return QJsonObject();
    };
    auto select = [&](const QString& id) {
        return command("select", id) && until([&] { return !session->property("busy").toBool() && detail()["id"].toString() == id; });
    };
    auto click = [&](const QString& name) {
        QQuickItem* control = nullptr;
        if (!until([&] { control = item(window->contentItem(), name); return reachable(control); }, 3000)) return false;
        QTest::mouseClick(control->window(), Qt::LeftButton, Qt::NoModifier,
            control->mapToScene(QPointF(control->width() / 2, control->height() / 2)).toPoint());
        QCoreApplication::processEvents();
        QTest::qWait(10);
        return true;
    };
    auto text = [&](const QString& name, const QString& value) {
        auto* field = item(window->contentItem(), name);
        if (!reachable(field)) return false;
        auto* accessible = QAccessible::queryAccessibleInterface(field);
        if (!accessible || accessible->text(QAccessible::Name).isEmpty()) return false;
        field->forceActiveFocus();
        QTest::keyClick(field->window(), Qt::Key_A, Qt::ControlModifier);
        for (const auto c : value) {
            if (c.unicode() > 127) return false;
            QTest::keyClick(field->window(), c.toLatin1());
        }
        return field->hasActiveFocus() && field->property("text").toString() == value;
    };
    auto render = [&](const QString& path) {
        return command("project.export", path) && until([&] {
            return !session->property("export_active").toBool() && !session->property("busy").toBool() && QFileInfo(path).size() > 44;
        });
    };
    auto scope = [&](const QString& id) { return QJsonObject{{"session", project()["session"]}, {"revision", project()["revision"]}, {"clip", id}}; };
    if (!settled() || project()["tracks"].toArray().size() != 5 || project()["clipList"].toArray().size() != 5) { fail("real reference-demo five tracks and clips required"); return; }
    QString original;
    for (const auto& track : project()["tracks"].toArray()) {
        for (const auto& value : track.toObject()["clips"].toArray()) {
            const auto c = value.toObject();
            if (c["kind"].toString() == "Notes" && (original.isEmpty() || c["length"].toDouble() < clip(original)["length"].toDouble())) original = c["id"].toString();
        }
    }
    if (original.isEmpty() || !select(original) || detail()["notes"].toArray().isEmpty()) { fail("canonical reference note pattern"); return; }
    const auto source = clip(original);
    const auto sourcePattern = source["pattern"].toString();
    const auto originalNotes = detail()["notes"].toArray();
    const auto directory = project()["dir"].toString();
    const auto initialDocument = QJsonDocument::fromJson(bytes(directory + "/project.json")).object()["document"].toObject();
    QJsonObject mediaHashes;
    for (const auto& value : initialDocument["assets"].toArray()) {
        const auto asset = value.toObject();
        const auto path = asset["relative_path"].toString();
        const auto content = bytes(directory + "/" + path);
        if (content.isEmpty() || hash(content) != asset["hash"].toString()) { fail("original project media hashes"); return; }
        mediaHashes[path] = hash(content);
    }
    auto* arrangement = item(window->contentItem(), "arrangementView");
    auto* piano = item(window->contentItem(), "pianoEditor");
    if (!arrangement || !piano || sourcePattern.isEmpty()) { fail("real timeline and piano surfaces"); return; }
    auto openMenu = [&](const QString& id) {
        if (!select(id) || !QMetaObject::invokeMethod(arrangement, "revealClip", Q_ARG(QVariant, QVariant(id)))) return false;
        QRectF rectangle;
        if (!until([&] {
            QVariant value;
            if (!QMetaObject::invokeMethod(arrangement, "clipViewportRect", Q_RETURN_ARG(QVariant, value), Q_ARG(QVariant, QVariant(id)))) return false;
            rectangle = value.toRectF();
            return rectangle.width() > 2 && rectangle.height() > 2;
        })) return false;
        const auto position = arrangement->mapToScene(QPointF(rectangle.left() + std::min(12., rectangle.width() / 2), rectangle.center().y())).toPoint();
        QTest::mouseClick(window, Qt::RightButton, Qt::NoModifier, position);
        return until([&] { return arrangement->property("clipMenuOpen").toBool(); });
    };
    if (!openMenu(original)) { fail("right-click original musical clip"); return; }
    // Selection can change without changing this captured menu target.
    QString other;
    for (const auto& value : project()["clipList"].toArray()) if (value.toObject()["id"].toString() != original) { other = value.toObject()["id"].toString(); break; }
    const auto beforeDuplicate = revision();
    if (other.isEmpty() || !command("select", other) || !click("clipContextDuplicateLinked")
        || !until([&] { return revision() == beforeDuplicate + 1 && !session->property("busy").toBool(); })) { fail("native linked duplicate uses captured target rather than unrelated selection"); return; }
    const auto copy = session->property("selected").toString();
    if (copy.isEmpty() || copy == original || !select(copy) || project()["tracks"].toArray().size() != 5
        || project()["clipList"].toArray().size() != 6 || clip(copy)["trackId"] != source["trackId"]
        || clip(copy)["pattern"].toString() != sourcePattern || clip(copy)["start"].toDouble() != source["start"].toDouble() + source["length"].toDouble()
        || clip(copy)["length"] != source["length"] || detail()["notes"].toArray() != originalNotes
        || clip(original)["linkedCount"].toInt() != 2 || clip(copy)["linkedCount"].toInt() != 2) { fail("distinct linked instance preserves local span and shared pattern"); return; }
    auto badgeCorrect = [&] {
        auto* badge = item(window->contentItem(), "pianoLinkedScope");
        auto* accessible = badge ? QAccessible::queryAccessibleInterface(badge) : nullptr;
        const auto affected = detail()["linkedClips"].toArray();
        return badge && reachable(badge) && badge->property("text").toString().contains("2") && accessible
            && accessible->text(QAccessible::Name).contains(original) && accessible->text(QAccessible::Name).contains(copy)
            && affected.size() == 2 && affected.contains(original) && affected.contains(copy);
    };
    if (!badgeCorrect() || !click("pianoTab")) { fail("visible linked scope badge with affected identities"); return; }
    auto* canvas = item(window->contentItem(), "pianoCanvas");
    if (!canvas || !reachable(canvas)) { fail("real visible piano canvas"); return; }
    const auto firstKey = piano->property("firstKey").toInt();
    const auto key = firstKey + 12;
    const double beat = .375;
    const auto local = QPointF(50 + (beat - piano->property("viewStart").toDouble()) / piano->property("viewLength").toDouble() * (canvas->width() - 50), canvas->height() * .5 / 13.);
    if (!canvas->boundingRect().contains(local) || std::any_of(originalNotes.begin(), originalNotes.end(), [&](const QJsonValue& value) {
        const auto n = value.toObject();
        return n["key"].toInt() == key && n["start"].toDouble() <= beat && n["start"].toDouble() + n["length"].toDouble() > beat;
    })) { fail("new piano note must target an actually empty visible cell"); return; }
    const auto beforeNote = revision();
    QTest::mouseClick(window, Qt::LeftButton, Qt::NoModifier, canvas->mapToScene(local).toPoint());
    if (!until([&] { return revision() == beforeNote + 1 && !session->property("busy").toBool(); })) { fail("actual piano mouse note creation"); return; }
    const auto linkedNotes = detail()["notes"].toArray();
    if (linkedNotes.size() != originalNotes.size() + 1 || !select(original) || detail()["notes"].toArray() != linkedNotes
        || clip(original)["noteCount"].toInt() != linkedNotes.size() || clip(copy)["noteCount"].toInt() != linkedNotes.size()
        || clip(original)["notePreview"] != clip(copy)["notePreview"] || !badgeCorrect()
        || !window->grabWindow().save(shot + ".linked.png")) { fail("one real piano edit propagates to both canonical instances and preview"); return; }

    if (!openMenu(copy)) { fail("captured detach menu"); return; }
    const auto stale = scope(copy);
    if (!command("clip.move", original, source["start"].toDouble() + .125) || !settled()) { fail("concurrent edit invalidates menu"); return; }
    const auto staleRevision = revision();
    if (!until([&] { return !arrangement->property("clipMenuOpen").toBool(); })
        || !QMetaObject::invokeMethod(window, "handleClipAction", Q_ARG(QVariant, QVariant("clip.makeIndependent")), Q_ARG(QVariant, QJsonDocument(stale).toVariant()))
        || command("clip.makeIndependentScoped", QString::fromUtf8(QJsonDocument(stale).toJson(QJsonDocument::Compact)))
        || revision() != staleRevision || clip(copy)["pattern"].toString() != sourcePattern) { fail("stale menu and scoped detach cannot mutate a later revision"); return; }
    arrangement->forceActiveFocus();
    QTest::keyClick(window, Qt::Key_Z, Qt::ControlModifier);
    if (!until([&] { return revision() == staleRevision + 1 && !session->property("busy").toBool(); })
        || clip(original)["start"] != source["start"] || !render(shot + ".linked.wav")) { fail("restore concurrent move before audible linked reference"); return; }
    if (!command("project.save") || !until([&] { return !session->property("busy").toBool() && !session->property("dirty").toBool(); })) { fail("durable save while link is active"); return; }
    const auto linkedTracks = project()["tracks"].toArray();
    const auto linkedManifest = bytes(directory + "/project.json");
    if (!command("project.open", directory) || !settled() || project()["tracks"].toArray() != linkedTracks
        || bytes(directory + "/project.json") != linkedManifest || !select(copy) || detail()["notes"].toArray() != linkedNotes
        || clip(copy)["pattern"].toString() != sourcePattern || clip(original)["pattern"].toString() != sourcePattern
        || !badgeCorrect()) { fail("active musical link and exact point identities survive save/reopen"); return; }
    const auto beforeDetach = revision();
    if (!openMenu(copy) || !click("clipContextMakeIndependent")
        || !until([&] { return revision() == beforeDetach + 1 && !session->property("busy").toBool(); }) || !select(copy)) { fail("native menu make independent"); return; }
    const auto detachedPattern = clip(copy)["pattern"].toString();
    const auto detachedNotes = detail()["notes"].toArray();
    const auto oldIds = identities(linkedNotes);
    const auto newIds = identities(detachedNotes);
    if (detachedPattern.isEmpty() || detachedPattern == sourcePattern || oldIds.intersects(newIds)
        || newIds.size() != linkedNotes.size() || valuesWithoutIds(detachedNotes) != valuesWithoutIds(linkedNotes)
        || clip(copy)["linkedCount"].toInt() != 1 || clip(original)["linkedCount"].toInt() != 1
        || detail()["linkedClips"].toArray() != QJsonArray{copy} || item(window->contentItem(), "pianoLinkedScope")
        || !render(shot + ".detached.wav") || bytes(shot + ".detached.wav") != bytes(shot + ".linked.wav")) { fail("detach creates fresh identities with bit-identical actual audio"); return; }
    arrangement->forceActiveFocus();
    QTest::keyClick(window, Qt::Key_Z, Qt::ControlModifier);
    if (!until([&] { return revision() == beforeDetach + 2 && !session->property("busy").toBool(); })
        || !select(copy) || clip(copy)["pattern"].toString() != sourcePattern || detail()["notes"].toArray() != linkedNotes || !badgeCorrect()) { fail("detach undo restores shared pattern and exact note identities"); return; }
    arrangement->forceActiveFocus();
    QTest::keyClick(window, Qt::Key_Z, Qt::ControlModifier | Qt::ShiftModifier);
    if (!until([&] { return revision() == beforeDetach + 3 && !session->property("busy").toBool(); })
        || !select(copy) || clip(copy)["pattern"].toString() != detachedPattern || detail()["notes"].toArray() != detachedNotes) { fail("detach redo restores same fresh identity set"); return; }
    const auto beforeLocal = revision();
    if (!text("noteKey", QString::number(firstKey + 11)) || !text("noteVelocity", "91")
        || !text("noteStart", "0.125") || !text("noteLength", "0.375") || !click("addNoteButton")
        || !until([&] { return revision() == beforeLocal + 1 && !session->property("busy").toBool(); })) { fail("real numeric off-grid note creation after detach"); return; }
    const auto localNotes = detail()["notes"].toArray();
    if (localNotes.size() != detachedNotes.size() + 1 || !select(original) || detail()["notes"].toArray() != linkedNotes
        || clip(original)["noteCount"].toInt() != linkedNotes.size() || clip(copy)["noteCount"].toInt() != localNotes.size()
        || !select(copy) || detail()["notes"].toArray() != localNotes || item(window->contentItem(), "pianoLinkedScope")
        || !render(shot + ".edited.wav") || bytes(shot + ".edited.wav") == bytes(shot + ".detached.wav")) { fail("detached edit remains local and changes real audio"); return; }
    quint64 frames = 0;
    double peak = 0;
    if (!audiblePcm16(shot + ".edited.wav", frames, peak) || !command("project.save")
        || !until([&] { return !session->property("busy").toBool() && !session->property("dirty").toBool(); })) { fail("audible finite stereo export and durable save"); return; }
    const auto savedTracks = project()["tracks"].toArray();
    const auto savedManifest = bytes(directory + "/project.json");
    const auto savedDocument = QJsonDocument::fromJson(savedManifest).object()["document"].toObject();
    if (savedDocument["version"].toInt() != 12 || !command("project.open", directory) || !settled()
        || project()["tracks"].toArray() != savedTracks || !select(copy) || detail()["notes"].toArray() != localNotes
        || clip(copy)["pattern"].toString() != detachedPattern || !select(original) || detail()["notes"].toArray() != linkedNotes
        || !render(shot + ".reopened.wav") || bytes(shot + ".reopened.wav") != bytes(shot + ".edited.wav")
        || bytes(directory + "/project.json") != savedManifest) { fail("save reopen preserves both contents and common-engine audio"); return; }
    for (auto entry = mediaHashes.begin(); entry != mediaHashes.end(); ++entry)
        if (hash(bytes(directory + "/" + entry.key())) != entry.value().toString()) { fail("original media unchanged"); return; }
    if (!select(copy) || !window->grabWindow().save(shot)) { fail("final actual interface capture"); return; }
    if (!click("controllerTab") || !text("controllerNumber", "64") || !text("controllerPosition", "0,25")
        || !text("controllerValue", "98") || !click("addController") || !settled()) {
        fail("piano controller fields and insertion"); return;
    }
    const auto events = detail()["controllers"].toArray();
    const auto cc = events.isEmpty() ? QJsonObject() : events.first().toObject();
    if (events.size() != 1 || cc["controller"].toInt() != 64 || cc["value"].toInt() != 98
        || cc["position"].toDouble() != 0.25 || cc["id"].toString().isEmpty()
        || !window->grabWindow().save(shot + ".controllers.png")
        || !command("edit.undo") || !settled() || !select(copy) || !detail()["controllers"].toArray().isEmpty()
        || detail()["notes"].toArray() != localNotes) { fail("controller projection and independent undo"); return; }
    qInfo() << "CONTROLLER_EDIT_PASS";
    const QJsonObject report{
        {"controller_editor", true}, {"schema", 12}, {"source_clip", original}, {"linked_copy", copy}, {"shared_pattern", sourcePattern},
        {"detached_pattern", detachedPattern}, {"shared_note_count", linkedNotes.size()}, {"local_note_count", localNotes.size()},
        {"fresh_note_ids", true}, {"detach_audio_identical", true}, {"stale_scope_rejected", true},
        {"active_link_reopened", true},
        {"original_media_sha256", mediaHashes}, {"linked_sha256", hash(bytes(shot + ".linked.wav"))},
        {"detached_sha256", hash(bytes(shot + ".detached.wav"))}, {"edited_sha256", hash(bytes(shot + ".edited.wav"))},
        {"frames", QString::number(frames)}, {"sample_rate", 48000}, {"peak", peak},
        {"excluded", "Native Wayland/X11, physical playback/listening/latency, Orca and hardware performance"}
    };
    QFile evidence(shot + ".note-links.json");
    if (!evidence.open(QIODevice::WriteOnly | QIODevice::NewOnly) || evidence.write(QJsonDocument(report).toJson()) <= 0 || !evidence.flush()) { fail("evidence receipt"); return; }
    qInfo() << "NOTE_LINKS_SMOKE_PASS: captured native linked-copy menu, badge and affected IDs, actual piano edit shared by canonical instances, stale scopes rejected, native detach with fresh IDs and bit-identical audio, undo/redo, local offgrid edit, durable schema12 reopen and identical export, immutable media" << report;
    QCoreApplication::exit(0);
}
