#pragma once
#include <QQuickWindow>

// These tests follow the user from the project into the console and back.
// Always use the actual top-level surface for hit testing, input and captures.
struct SmokeWindows {
    explicit SmokeWindows(QQuickWindow* root)
        : project(root), mixer(root->findChild<QQuickWindow*>("trackManager")) {}

    QQuickWindow* current() const {
        return mixer && mixer->isVisible() ? mixer : project;
    }

    QQuickWindow* const project;
    QQuickWindow* const mixer;
};
