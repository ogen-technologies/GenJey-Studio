#include "smoke_windows.h"
#define QT_GUI_LIB
#include "groups_smoke.h"
#include <QAccessible>
#include <QCoreApplication>
#include <QDebug>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QMetaProperty>
#include <QPair>
#include <QQuickItem>
#include <QSignalSpy>
#include <QTest>
#include <functional>

namespace {
QQuickItem* findItem(QQuickItem* parent, const QString& name) {
    if (parent->objectName() == name) return parent;
    for (auto* child : parent->childItems()) {
        if (auto* found = findItem(child, name)) return found;
    }
    return nullptr;
}
bool until(const std::function<bool()>& ready) {
    QElapsedTimer time;
    time.start();
    while (time.elapsed() < 8000) {
        if (ready()) return true;
        QTest::qWait(10);
    }
    return ready();
}
QByteArray bytes(const QString& path) {
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly)) return {};
    return file.readAll();
}
bool literalText(QQuickItem* item, const QString& fragment, bool& found) {
    if (!item) return false;
    const auto text = item->property("text");
    const auto format = item->property("textFormat");
    if (text.isValid() && text.toString().contains(fragment)
        && (format.isValid() || item->property("cursorPosition").isValid())) {
        found = true;
        if (format.isValid()) {
            const auto property = item->metaObject()->property(item->metaObject()->indexOfProperty("textFormat"));
            const auto enumeration = property.enumerator();
            bool converted = false;
            const auto value = format.toInt(&converted);
            const auto plain = enumeration.keyToValue("PlainText");
            qInfo() << "GROUPS_LITERAL_TEXT" << item->metaObject()->className() << text << format
                << "value" << value << "converted" << converted << "PlainText" << plain;
            if (!enumeration.isValid() || !converted || plain < 0 || value != plain) return false;
        } else {
            qInfo() << "GROUPS_LITERAL_TEXT" << item->metaObject()->className() << text << "native TextInput";
        }
    }
    for (auto* child : item->childItems()) {
        if (!literalText(child, fragment, found)) return false;
    }
    return true;
}
bool textLeafReady(QQuickItem* item, const QString& fragment) {
    if (!item) return false;
    if (item->property("text").toString().contains(fragment)
        && (item->property("textFormat").isValid() || item->property("cursorPosition").isValid())) return true;
    for (auto* child : item->childItems()) {
        if (textLeafReady(child, fragment)) return true;
    }
    return false;
}
}

// Real Qt controls and the canonical Session; this is also runnable offscreen.
// It neither proves physical audio nor substitutes a fake project in the UI.
void runStudioGroupsSmoke(QQuickWindow* window, QObject* session, const QString& shot) {
    const SmokeWindows views(window);
    auto fail = [&](const char* reason) {
        qCritical() << "GROUPS_SMOKE_FAIL:" << reason << session->property("status");
        views.current()->grabWindow().save(shot + ".failure.png");
        QFile proof(shot + ".failure.json");
        if (proof.open(QIODevice::WriteOnly)) {
            proof.write(QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).toJson());
        }
        QCoreApplication::exit(8);
    };
    auto project = [&] {
        return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object();
    };
    auto revision = [&] { return project()["revision"].toString().toULongLong(); };
    auto settled = [&] { return until([&] { return !session->property("busy").toBool(); }); };
    auto dispatch = [&](const QString& id, const QString& target = QString()) {
        return QMetaObject::invokeMethod(session, "dispatch", Qt::DirectConnection,
            Q_ARG(QString, id), Q_ARG(QString, target), Q_ARG(double, 0.), Q_ARG(double, 0.));
    };
    auto payload = [&](const QJsonObject& fields) {
        auto result = fields;
        result["session"] = project()["session"];
        return QString::fromUtf8(QJsonDocument(result).toJson(QJsonDocument::Compact));
    };
    auto track = [&](const QString& id) {
        for (const auto& value : project()["tracks"].toArray()) {
            const auto item = value.toObject();
            if (item["id"].toString() == id) return item;
        }
        return QJsonObject();
    };
    auto order = [&] {
        QStringList ids;
        for (const auto& value : project()["tracks"].toArray()) ids.push_back(value.toObject()["id"].toString());
        return ids;
    };
    auto select = [&](const QString& id) {
        return dispatch("track.select", payload({{"track", id}}))
            && until([&] { return session->property("selected_track").toString() == id; });
    };
    auto key = [&](const QString& name) {
        QQuickItem* control = nullptr;
        if (!until([&] {
            control = findItem(views.current()->contentItem(), name);
            if (!control || !control->isVisible() || !control->isEnabled()
                || control->width() <= 0 || control->height() <= 0) return false;
            const auto rectangle = control->mapRectToScene(QRectF(0, 0, control->width(), control->height()));
            if (!QRectF(0, 0, control->window()->width(), control->window()->height()).contains(rectangle)) return false;
            for (auto* parent = control->parentItem(); parent; parent = parent->parentItem()) {
                if (parent->clip() && !parent->mapRectToScene(QRectF(0, 0, parent->width(), parent->height())).contains(rectangle)) return false;
            }
            return true;
        })) {
            qCritical() << "GROUPS_CONTROL_NOT_READY" << name;
            return false;
        }
        auto* semantic = QAccessible::queryAccessibleInterface(control);
        if (!semantic || semantic->text(QAccessible::Name).isEmpty()) return false;
        auto* surface = control->window();
        surface->requestActivate();
        control->forceActiveFocus(Qt::TabFocusReason);
        if (!until([&] { return surface->isActive() && control->hasActiveFocus(); })) return false;
        qInfo() << "GROUPS_KEY_FOCUS" << name << "controlActive" << control->hasActiveFocus()
            << "windowActive" << surface->isActive() << "activeFocusItem" << surface->activeFocusItem();
        QSignalSpy clicked(control, SIGNAL(clicked()));
        QTest::keyClick(control->window(), Qt::Key_Return);
        if (name == "routingApplyOutput") {
            qInfo() << "GROUPS_ROUTING_KEY_RETURN" << "clicked" << clicked.size()
                << "revision" << revision() << "busy" << session->property("busy")
                << "selected" << session->property("selected_track");
        }
        // A generic idle flag cannot acknowledge a keyboard activation.
        return clicked.isValid() && until([&] { return clicked.size() == 1; });
    };
    auto choose = [&](const QString& name, const QString& id) {
        QQuickItem* control = nullptr;
        QString display;
        if (!until([&] {
            control = findItem(views.current()->contentItem(), name);
            if (!control) return false;
            const auto model = control->property("model").toList();
            for (int index = 0; index < model.size(); ++index) {
                if (model[index].toMap().value("id").toString() == id) {
                    display = model[index].toMap().value("name").toString();
                    return control->setProperty("currentIndex", index);
                }
            }
            return false;
        })) return false;
        control->forceActiveFocus(Qt::TabFocusReason);
        QTest::qWait(10);
        QTest::keyClick(control->window(), Qt::Key_Return);
        auto* popup = qvariant_cast<QObject*>(control->property("popup"));
        if (!popup || !until([&] { return popup->property("visible").toBool(); })) return false;
        QTest::qWait(40);
        auto* content = qobject_cast<QQuickItem*>(qvariant_cast<QObject*>(popup->property("contentItem")));
        bool found = false;
        const bool valid = literalText(content, display, found);
        qInfo() << "GROUPS_COMBO_POPUP_LITERAL" << name << display << "found" << found << "valid" << valid;
        QTest::keyClick(control->window(), Qt::Key_Escape);
        return until([&] { return !popup->property("visible").toBool(); }) && valid && found;
    };
    auto literal = [&](const QString& name, const QString& fragment) {
        bool found = false;
        QQuickItem* control = nullptr;
        if (!until([&] {
            control = findItem(views.current()->contentItem(), name);
            return control && control->isVisible() && textLeafReady(control, fragment);
        })) {
            qCritical() << "GROUPS_LITERAL_NOT_READY" << name << fragment << control;
            return false;
        }
        const bool valid = literalText(control, fragment, found);
        qInfo() << "GROUPS_LITERAL_CHECK" << name << fragment << control << "found" << found << "valid" << valid;
        return valid && found;
    };
    auto exportTo = [&](const QString& path) {
        return dispatch("project.export", path) && until([&] {
            return !session->property("export_active").toBool() && !session->property("busy").toBool()
                && QFileInfo(path).size() > 44;
        });
    };
    const auto supplied = project()["tracks"].toArray();
    if (supplied.size() < 3) { fail("requires the three-track demo fixture"); return; }
    const auto source = supplied[0].toObject()["id"].toString();
    const auto second = supplied[1].toObject()["id"].toString();
    const auto third = supplied[2].toObject()["id"].toString();
    const auto clip = supplied[0].toObject()["clips"].toArray().first().toObject()["id"].toString();
    for (const auto& identity : {qMakePair(source, QString("Kick")), qMakePair(second, QString("<b>Kick</b>"))}) {
        if (!dispatch("track.rename", payload({{"track", identity.first}, {"name", identity.second},
                {"color", track(identity.first)["color"]}})) || !settled()
            || track(identity.first)["name"].toString() != identity.second) {
            fail("literal names keep separate stable track identities"); return;
        }
    }
    const auto initial = project()["tracks"].toArray();
    const auto midiBefore = QJsonDocument::fromJson(session->property("live_midi_projection").toString().toUtf8()).object();
    if (!exportTo(shot + ".baseline.wav") || !dispatch("select", clip)
        || !key("trackManagerButton") || !key("createTrackGroup")) {
        fail("baseline export and keyboard group editor"); return;
    }
    auto* dialog = window->findChild<QObject*>("trackGroupDialog");
    if (!dialog || !until([&] { return dialog->property("opened").toBool(); })) {
        fail("group dialog opened"); return;
    }
    auto* apply = findItem(views.current()->contentItem(), "applyCreateTrackGroup");
    if (!apply || apply->isEnabled()) { fail("members must be chosen explicitly"); return; }
    if (!literal("groupMember_" + source, "Kick") || !literal("groupMember_" + second, "<b>Kick</b>")) {
        fail("checkbox content renders literal names in installed Qt style"); return;
    }
    auto* newName = findItem(views.current()->contentItem(), "newGroupName");
    if (!newName || !newName->setProperty("text", "<b>Mix</b>")) { fail("literal group name editor"); return; }
    const auto beforeGroup = revision();
    const auto playingBefore = session->property("playing");
    if (!key("groupMember_" + source) || !key("groupMember_" + second)
        || !key("applyCreateTrackGroup") || !settled()) {
        fail("explicit checkbox members and preserve creation"); return;
    }
    if (dialog->property("visible").toBool()) {
        QMetaObject::invokeMethod(dialog, "close");
        if (!until([&] { return !dialog->property("visible").toBool(); })) { fail("group dialog close"); return; }
    }
    QString group;
    for (const auto& value : project()["tracks"].toArray()) {
        const auto candidate = value.toObject();
        if (candidate["kind"].toString() == "Group") group = candidate["id"].toString();
    }
    const auto midiAfter = QJsonDocument::fromJson(session->property("live_midi_projection").toString().toUtf8()).object();
    if (group.isEmpty() || revision() != beforeGroup + 1
        || track(source)["groupParent"].toString() != group || track(second)["groupParent"].toString() != group
        || track(source)["output"] != initial[0].toObject()["output"]
        || track(second)["output"] != initial[1].toObject()["output"]
        || session->property("selected_track").toString() != source || session->property("selected").toString() != clip
        || session->property("playing") != playingBefore || midiAfter["source"] != midiBefore["source"]
        || midiAfter["target"] != midiBefore["target"]) {
        fail("group preserve identity selection routing and monitoring"); return;
    }
    if (!literal("managerTrack_" + second, "<b>Kick</b>")) { fail("manager delegate keeps literal track name"); return; }
    if (!key("managerUndo") || !settled() || !track(group).isEmpty() || !key("managerRedo")
        || !settled() || track(source)["groupParent"].toString() != group) {
        fail("single create undo and redo"); return;
    }
    // The arrows operate on siblings even though the flattened list includes a parent.
    const auto beforeMove = revision();
    qInfo() << "GROUPS_SIBLING_BEFORE" << order() << "selection" << session->property("selected_track");
    if (!select(source) || findItem(views.current()->contentItem(), "managerTrackUp")->isEnabled()
        || !key("managerTrackDown") || !until([&] {
            return !session->property("busy").toBool() && revision()==beforeMove+1
                && project()["tracks"].toArray()[1].toObject()["id"].toString()==second;
        })
        || !key("managerUndo") || !settled()) {
        qCritical() << "GROUPS_SIBLING_AFTER" << order() << "selection" << session->property("selected_track")
            << "revision" << revision() << "before" << beforeMove;
        fail("sibling-only move and exact undo"); return;
    }
    if (!select(third) || !choose("trackGroupParent", group) || !literal("trackGroupParent", "<b>Mix</b>") || !key("applyTrackGroupParent")
        || !settled() || track(third)["groupParent"].toString() != group
        || track(third)["output"] != initial[2].toObject()["output"]
        || !key("managerUndo") || !settled()) {
        fail("explicit reparent preserves audio routing"); return;
    }
    if (!select(group) || !key("managerMute") || !settled() || track(source)["muted"].toBool()
        || !track(source)["familyMute"].toBool() || !track(second)["effectiveMute"].toBool()
        || findItem(views.current()->contentItem(), "dissolveTrackGroup")->isEnabled()
        || !key("managerUndo") || !settled()) {
        fail("family mute without rewriting member flags"); return;
    }
    if (!key("managerSolo") || !settled() || track(source)["effectiveMute"].toBool()
        || !track(third)["effectiveMute"].toBool() || !key("managerUndo") || !settled()) {
        fail("group solo descendant scope"); return;
    }
    auto* scope = findItem(views.current()->contentItem(), "trackGroupScope");
    auto* accessible = scope ? QAccessible::queryAccessibleInterface(scope) : nullptr;
    if (!accessible || !accessible->text(QAccessible::Name).contains("descendants")) {
        fail("visible and semantic group scope"); return;
    }
    const auto beforeNested = project()["tracks"].toArray();
    if (!key("createTrackGroup") || !until([&] { return dialog->property("opened").toBool(); })
        || !key("groupMember_" + source) || !key("groupMember_" + second)
        || !literal("groupMemberCount", "<b>Mix</b>")) {
        fail("nested group explicit sibling selection"); return;
    }
    auto* routingPolicy = findItem(views.current()->contentItem(), "newGroupRouting");
    auto* groupName = findItem(views.current()->contentItem(), "newGroupName");
    if (!routingPolicy || !groupName) { fail("nested group editors"); return; }
    routingPolicy->forceActiveFocus(Qt::TabFocusReason);
    QTest::keyClick(routingPolicy->window(), Qt::Key_End);
    groupName->setProperty("text", "Sous-groupe");
    if (routingPolicy->property("currentIndex").toInt() != 1 || !choose("newGroupOutput", group)
        || !key("applyCreateTrackGroup") || !settled()) {
        fail("route direct member mains through nested group"); return;
    }
    if (dialog->property("visible").toBool()) {
        QMetaObject::invokeMethod(dialog, "close");
        if (!until([&] { return !dialog->property("visible").toBool(); })) { fail("nested dialog close"); return; }
    }
    QString nested;
    for (const auto& value : project()["tracks"].toArray()) {
        const auto candidate = value.toObject();
        if (candidate["kind"].toString() == "Group" && candidate["id"].toString() != group) {
            nested = candidate["id"].toString();
        }
    }
    if (nested.isEmpty() || track(nested)["groupParent"].toString() != group
        || track(nested)["output"].toString() != group || track(source)["output"].toString() != nested
        || track(second)["output"].toString() != nested || track(source)["groupDepth"].toInt() != 2) {
        fail("nested hierarchy and actual routed mains"); return;
    }
    const auto beforeCycle = revision();
    if (!dispatch("track.group_parent", payload({{"track", group}, {"parent", nested}}))
        || revision() != beforeCycle || !track(group)["groupParent"].toString().isEmpty()) {
        fail("hierarchy cycle rejected atomically"); return;
    }
    if (!key("managerUndo") || !settled() || project()["tracks"].toArray() != beforeNested) {
        fail("nested routing and membership restored by one undo"); return;
    }
    if (!key("routingManagerButton") || !until([&] {
        auto* manager = window->findChild<QObject*>("routingManager");
        return manager && manager->property("opened").toBool();
    }) || !select(source) || !choose("routingOutput", group)) {
        fail("prepare Group output destination"); return;
    }
    auto routingState = [&](const QString& stage, quint64 expectedRevision, const std::function<bool()>& postcondition) {
        QElapsedTimer elapsed; elapsed.start();
        const auto ready = until([&] {
            return revision() == expectedRevision && !session->property("busy").toBool() && postcondition();
        });
        auto* destination = findItem(views.current()->contentItem(), "routingOutput");
        qInfo() << "GROUPS_ROUTING_STAGE" << stage << "ready" << ready << "elapsedMs" << elapsed.elapsed()
            << "expectedRevision" << expectedRevision << "revision" << revision()
            << "selected" << session->property("selected_track") << "sourceOutput" << track(source)["output"].toString()
            << "expectedGroup" << group << "sendCount" << track(source)["sends"].toArray().size()
            << "controlIndex" << (destination ? destination->property("currentIndex") : QVariant())
            << "busy" << session->property("busy") << "status" << session->property("status");
        return ready;
    };
    const auto beforeOutput = revision();
    const auto beforeRouting = project()["tracks"].toArray();
    if (!key("routingApplyOutput") || !routingState("output applied", beforeOutput + 1, [&] {
        return session->property("selected_track").toString() == source && track(source)["output"].toString() == group;
    })) { fail("Group is a real routable output: apply"); return; }
    if (!key("routingUndo") || !routingState("output undo", beforeOutput + 2, [&] {
        return project()["tracks"].toArray() == beforeRouting;
    })) { fail("Group output exact undo"); return; }
    const auto beforeSend = revision();
    if (!choose("newSendBus", group) || !key("routingAddSend") || !routingState("send applied", beforeSend + 1, [&] {
        const auto sends = track(source)["sends"].toArray();
        return sends.size() == 1 && sends.first().toObject()["destination"].toString() == group;
    })) { fail("Group send destination: apply"); return; }
    if (!key("routingUndo") || !routingState("send undo", beforeSend + 2, [&] {
        return project()["tracks"].toArray() == beforeRouting;
    }) || !key("routingEffects") || !select(group)) {
        fail("Group send exact undo and effect panel"); return;
    }
    if (!key("dissolveTrackGroup") || !settled() || track(group)["kind"].toString() != "Bus"
        || !track(source)["groupParent"].toString().isEmpty()
        || track(source)["output"] != initial[0].toObject()["output"]
        || !key("managerUndo") || !settled() || track(group)["kind"].toString() != "Group") {
        fail("dissolve preserves bus identity and restores through undo"); return;
    }
    if (!views.current()->grabWindow().save(shot)) { fail("real group screenshot"); return; }
    const auto saved = project()["tracks"].toArray();
    const auto directory = project()["dir"].toString();
    if (!dispatch("project.save") || !settled() || session->property("dirty").toBool()
        || !dispatch("project.open", directory) || !settled() || project()["tracks"].toArray() != saved
        || !exportTo(shot + ".groups.wav") || bytes(shot + ".groups.wav") != bytes(shot + ".baseline.wav")) {
        fail("durable hierarchy reopen and preserve-render identity"); return;
    }
    qInfo() << "GROUPS_SMOKE_PASS: keyboard explicit member checkboxes, preserve group, selection and monitoring unchanged, one undo/redo, sibling order, reparent without rerouting, own/family mute, descendant solo, semantic scope, nested group with routed mains and cycle rejection, Group main/send destination, dissolve as same bus, save/reopen, common-engine WAV identical to baseline; capture" << shot;
    QCoreApplication::exit(0);
}
