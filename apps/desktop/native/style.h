#pragma once
#include <QGuiApplication>
#include <QIcon>
#include <QQuickStyle>
#include <QSettings>
#include <QDir>
#include <QFileInfo>
#include <QLockFile>
#include <QHash>
#include <QKeyEvent>
#include <QQuickWindow>

// Handle the key at the studio window boundary, before Qt Quick turns it
// into a click, a popup selection or a shortcut owned by the last focus item.
// Native file pickers and other windows do not opt in to this policy.
class StudioTransportKeys final : public QObject {
public:
    using QObject::QObject;
    bool eventFilter(QObject* object, QEvent* event) override {
        const auto type = event->type();
        if (type != QEvent::KeyPress && type != QEvent::KeyRelease
            && type != QEvent::ShortcutOverride)
            return false;
        const auto* key = static_cast<QKeyEvent*>(event);
        if (key->key() != Qt::Key_Space || key->modifiers() != Qt::NoModifier
            || !qobject_cast<QQuickWindow*>(object)
            || !object->property("handlesTransportSpace").toBool())
            return false;
        event->accept();
        if (type == QEvent::KeyPress && !key->isAutoRepeat())
            QMetaObject::invokeMethod(object, "routeSpace", Qt::DirectConnection);
        return true;
    }
};

// These lists have a lifetime independent from the workspace. Closing an old
// window must never replace a newer bank saved by another instance.
inline QString studioLibrary(bool effects, const QString* expected = nullptr,
                             const QString* next = nullptr) {
    // The seven-band EQ stores up to seven points per insert. Editors that
    // only support legacy programs keep their own banks.
    const QString key = effects ? QStringLiteral("library/inserts-v4")
                                : QStringLiteral("library/bookmarks-v1");
    const qsizetype limit = effects ? 131072 : 32768;
    if (QCoreApplication::arguments().contains(QStringLiteral("--smoke"))) {
        static QHash<QString, QString> memory;
        if (next && next->size() <= limit && memory.value(key) == *expected)
            memory.insert(key, *next);
        return memory.value(key);
    }
    QSettings prefs(QSettings::IniFormat, QSettings::UserScope,
                    QStringLiteral("GenJey"), QStringLiteral("Studio"));
    QLockFile lock(prefs.fileName() + QStringLiteral(".library.lock"));
    if (next && (next->size() > limit || !QDir().mkpath(QFileInfo(prefs.fileName()).absolutePath())
                 || !lock.tryLock(0))) return {};
    prefs.sync();
    const QString previous = QStringLiteral("library/inserts-v3");
    const QString legacy = QStringLiteral("library/inserts-v2");
    const QString fallback = prefs.contains(previous) ? previous :
                            prefs.contains(legacy) ? legacy : QStringLiteral("library/inserts-v1");
    const QString raw = prefs.value(effects && !prefs.contains(key) ? fallback : key).toString();
    if (prefs.status() != QSettings::NoError || raw.size() > limit) return {};
    if (!next || raw != *expected) return raw;
    prefs.setValue(key, *next);
    prefs.sync();
    return prefs.status() == QSettings::NoError ? *next : QString();
}
inline QString readStudioLibrary(bool effects) { return studioLibrary(effects); }
inline bool saveStudioLibrary(bool effects, const QString& expected, const QString& next) {
    return !next.isEmpty() && studioLibrary(effects, &expected, &next) == next;
}

// Run before constructing the first window. The embedded icon also works
// from the checkout, where the system icon theme has no GenJey Studio entry.
inline void configureStudioStyle(const QString &version) {
    qGuiApp->installEventFilter(new StudioTransportKeys(qGuiApp));
    QQuickStyle::setStyle(QStringLiteral("Basic"));
    QCoreApplication::setApplicationName(QStringLiteral("GenJey Studio"));
    QCoreApplication::setApplicationVersion(version);
    QGuiApplication::setApplicationDisplayName(QCoreApplication::applicationName());
    QGuiApplication::setDesktopFileName(QStringLiteral("io.github.ogensec.genjeystudio"));
    QGuiApplication::setWindowIcon(QIcon(QStringLiteral(":/qt/qml/Studio/Native/qml/brand/genjey.svg")));
}

// Keep the original settings key so existing users retain their layout.
// Automated sessions cannot touch personal settings.
inline QString readStudioWorkspace() {
    if (QCoreApplication::arguments().contains(QStringLiteral("--smoke"))) return {};
    QSettings prefs(QSettings::IniFormat, QSettings::UserScope,
                    QStringLiteral("GenJey"), QStringLiteral("Studio"));
    const QString raw=prefs.value(QStringLiteral("workspace/v1")).toString();
    return raw.size()<=1024 ? raw : QString();
}
inline void saveStudioWorkspace(const QString &layout) {
    if (layout.size()>1024 || QCoreApplication::arguments().contains(QStringLiteral("--smoke"))) return;
    QSettings prefs(QSettings::IniFormat, QSettings::UserScope,
                    QStringLiteral("GenJey"), QStringLiteral("Studio"));
    prefs.setValue(QStringLiteral("workspace/v1"),layout);
}
