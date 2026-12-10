// SPDX-License-Identifier: GPL-3.0-or-later

#include "panelreveal.h"
#include "panelvisibility.h"

#include <QMetaObject>
#include <QQmlProperty>
#include <QQuickItem>
#include <QQuickView>
#include <QRegion>
#include <QSettings>
#include <QStandardPaths>

#include <cmath>

namespace Tastra
{

PanelReveal::PanelReveal(QQuickView *view, PanelVisibility *panel, QObject *parent)
    : QObject(parent)
    , m_view(view)
    , m_panel(panel)
    , m_shell(view->rootObject())
{
    if (!m_shell) return;
    QQmlProperty(m_shell, QStringLiteral("shownHeight")).connectNotifySignal(this, SLOT(update()));
    QQmlProperty(m_shell, QStringLiteral("reveal")).connectNotifySignal(this, SLOT(update()));
    connect(m_view, &QWindow::heightChanged, this, &PanelReveal::update);
    connect(m_view, &QWindow::widthChanged, this, &PanelReveal::update);
    if (m_panel) connect(m_panel, &PanelVisibility::visibleChanged, this, &PanelReveal::setVisible);
    update();
    setVisible(m_panel && m_panel->visible());
}

int PanelReveal::plasmaDuration(int baseMs)
{
    const QString file = QStandardPaths::locate(QStandardPaths::GenericConfigLocation, QStringLiteral("kdeglobals"));
    double factor = 1.0;
    if (!file.isEmpty()) {
        bool ok = false;
        const double value = QSettings(file, QSettings::IniFormat).value(QStringLiteral("KDE/AnimationDurationFactor")).toDouble(&ok);
        if (ok) factor = value;
    }
    if (!std::isfinite(factor) || factor <= 0.0) return 0;
    return int(std::lround(baseMs * std::min(factor, 4.0)));
}

void PanelReveal::setVisible(bool visible)
{
    if (!m_shell) {
        m_view->setVisible(visible);
        return;
    }
    if (visible) {
        m_view->setVisible(true);
        update();
        QMetaObject::invokeMethod(m_shell, "slideIn");
    } else {
        QMetaObject::invokeMethod(m_shell, "slideOut");
    }
}

void PanelReveal::update()
{
    if (!m_shell) return;
    const int shown = m_shell->property("shownHeight").toInt();
    const int height = m_view->height();
    const int width = m_view->width();
    m_view->setMask(QRegion(0, std::max(0, height - shown), width, std::min(shown, height)));
    // Down and not asked for again while sliding: now the window goes.
    if (m_shell->property("reveal").toDouble() <= 0.0 && m_view->isVisible() && !(m_panel && m_panel->visible())) {
        m_view->setVisible(false);
    }
}

}
