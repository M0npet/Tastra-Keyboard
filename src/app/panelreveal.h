// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once

#include <QObject>
#include <QPointer>

class QQuickView;

namespace Tastra
{

class PanelVisibility;

// Shows and hides the panel window with KeyboardShell.qml's slide: on show
// the window appears and the keyboard slides up, on hide it slides down
// and the window goes when it is down. The window's input region follows
// the visible part of the keyboard; KWin places an input panel by that
// region and resizes the application above it to fit.
class PanelReveal : public QObject
{
    Q_OBJECT

public:
    PanelReveal(QQuickView *view, PanelVisibility *panel, QObject *parent = nullptr);

    // A slide of `baseMs` at Plasma's animation speed (kdeglobals
    // [KDE] AnimationDurationFactor): 0 when animations are off.
    static int plasmaDuration(int baseMs);

private Q_SLOTS:
    void update();

private:
    void setVisible(bool visible);

    QQuickView *m_view;
    QPointer<PanelVisibility> m_panel;
    QPointer<QObject> m_shell;
};

}
