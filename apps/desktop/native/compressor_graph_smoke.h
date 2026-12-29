#pragma once

#include <QAccessible>
#include <QElapsedTimer>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QQuickItem>
#include <QQuickWindow>
#include <QTest>
#include <cmath>

// F5, second track, fourth insert. Restore the Bus preset after every edit so
// the caller can continue testing the same session and selection.
inline bool verifyCompressorGraph(QQuickWindow* window, QObject* session, const QString& shot) {
    auto projection = [&] {
        return QJsonDocument::fromJson(session->property("projection").toString().toUtf8()).object();
    };
    auto revision = [&] { return projection()["revision"].toString().toULongLong(); };
    auto program = [&] {
        return projection()["tracks"].toArray().at(1).toObject()["effects"].toArray()
                .at(3).toObject()["program"].toObject();
    };
    auto fail = [&](const char* reason) {
        qCritical() << "COMPRESSOR_GRAPH_FAIL" << reason << revision() << program()
                    << session->property("status");
        return false;
    };
    auto find = [](auto&& self, QQuickItem* parent, const QString& name) -> QQuickItem* {
        if (!parent->isVisible()) return nullptr;
        if (parent->objectName() == name) return parent;
        for (auto* child : parent->childItems())
            if (auto* match = self(self, child, name)) return match;
        return nullptr;
    };
    auto control = [&](const QString& name) {
        return find(find, window->contentItem(), name);
    };
    auto center = [](QQuickItem* item) {
        return item->mapToScene(item->boundingRect().center()).toPoint();
    };
    auto settle = [&](qulonglong expected) {
        QElapsedTimer timer;
        timer.start();
        do {
            QTest::qWait(25);
            if (!session->property("busy").toBool() && revision() == expected)
                return control("compressorGraph") != nullptr;
        } while (timer.elapsed() < 2000);
        return false;
    };
    QTest::qWait(60);
    const auto baseline = program();
    if (baseline["kind"] != "Compressor" || baseline["threshold_db"].toDouble() != -12.0
        || baseline["ratio"].toDouble() != 2.0 || baseline["makeup_db"].toDouble() != 1.0)
        return fail("expected Bus preset");
    const QRectF screen(0, 0, window->width(), window->height());
    for (const auto* name : {"compressorThreshold", "compressorRatio", "compressorMakeup", "compressorProbe"}) {
        auto* item = control(name);
        if (!item || !item->isEnabled() || item->width() < 23 || item->height() < 23
            || !screen.contains(item->mapRectToScene(item->boundingRect()))) return fail(name);
        const auto* access = QAccessible::queryAccessibleInterface(item);
        if (!access || access->text(QAccessible::Name).isEmpty()) return fail(name);
    }
    auto restore = [&] {
        const auto before = revision();
        QTest::keyClick(window, Qt::Key_Z, Qt::ControlModifier);
        return settle(before + 1) && program() == baseline;
    };
    // Two pointer moves, but one transaction only at release. Escape and Ctrl+Z
    // consume a draft without closing the editor or undoing an earlier edit.
    for (bool ratio : {false, true}) {
        for (bool cancel : {true, false}) {
            auto* handle = control(ratio ? "compressorRatio" : "compressorThreshold");
            if (!handle) return fail("missing handle after revision");
            const auto before = revision();
            const auto from = center(handle);
            const auto step = ratio ? QPoint(0, 13) : QPoint(-28, 0);
            QTest::mousePress(window, Qt::LeftButton, Qt::NoModifier, from);
            QTest::mouseMove(window, from + step, 20);
            QTest::mouseMove(window, from + step * 2, 20);
            auto* graph = control("compressorGraph");
            const bool preview = graph && graph->property("editing").toBool()
                && (ratio ? graph->property("ratio").toDouble() > 2.0
                          : graph->property("threshold").toDouble() < -12.0)
                && revision() == before && program() == baseline;
            if (cancel)
                QTest::keyClick(window, ratio ? Qt::Key_Z : Qt::Key_Escape,
                                ratio ? Qt::ControlModifier : Qt::NoModifier);
            QTest::mouseRelease(window, Qt::LeftButton, Qt::NoModifier, from + step * 2);
            if (!preview || !settle(before + (cancel ? 0 : 1))
                || control("compressorGraph")->property("editing").toBool())
                return fail("draft or transaction count");
            if (cancel) {
                if (program() != baseline) return fail("cancel changed insert");
            } else {
                const auto changed = program();
                if ((ratio ? changed["ratio"].toDouble() <= 2.0
                           : changed["threshold_db"].toDouble() >= -12.0) || !restore())
                    return fail("handle edit or undo");
            }
        }
    }
    auto* handle = control("compressorThreshold");
    if (!handle) return fail("threshold focus");
    handle->forceActiveFocus();
    const auto beforeKey = revision();
    QTest::keyClick(window, Qt::Key_Right, Qt::ShiftModifier);
    if (!settle(beforeKey + 1) || std::abs(program()["threshold_db"].toDouble() + 11.9) > 1e-5
        || !restore()) return fail("fine keyboard adjustment or undo");

    auto* plot = control("compressorPlot");
    if (!plot) return fail("transfer plot");
    const auto beforeProbe = revision();
    const auto pos = plot->mapToScene(QPointF(plot->width() * .95, plot->height() * .77)).toPoint();
    QTest::mouseClick(window, Qt::LeftButton, Qt::NoModifier, pos);
    if (!settle(beforeProbe) || program() != baseline) return fail("probe edited project");
    const auto input = control("compressorGraph")->property("probe").toDouble();
    auto* makeup = control("compressorMakeup");
    if (std::abs(input + 3.0) > .2 || !makeup || !makeup->isEnabled())
        return fail("probe level or compensation unavailable");
    QTest::mouseClick(window, Qt::LeftButton, Qt::NoModifier, center(makeup));
    QTest::mouseMove(window, QPoint(19, 19));
    if (!settle(beforeProbe + 1) || std::abs(program()["makeup_db"].toDouble() - (input + 12) / 2) > .051
        || !window->grabWindow().save(shot + ".compressor-graph.png") || !restore())
        return fail("manual compensation, screenshot or undo");
    qInfo() << "COMPRESSOR_GRAPH_PASS threshold, ratio, cancel, fine keys, probe, makeup, undo";
    return true;
}
