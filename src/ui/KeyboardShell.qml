// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick

// The panel window around the keyboard. The keyboard slides up into it and
// back down; the part KWin takes for the keyboard (the window's input
// region, set by PanelReveal) grows and shrinks with it, so KWin pushes the
// application up step by step, as on a phone, instead of in one jump.
Item {
    id: shell
    objectName: "keyboardShell"
    width: keyboard.width
    height: keyboard.height
    clip: true

    // 0: below the screen edge, 1: fully shown.
    property real reveal: 0
    // Milliseconds for a whole slide; scaled by Plasma's animation speed, 0
    // when animations are off.
    property int duration: 200
    // Settings can turn the slide off; without the bridge (tests) it is on.
    function slideTime() { return (typeof keyboardBridge !== "undefined" && keyboardBridge && !keyboardBridge.panelSlide) ? 0 : duration }
    // What KWin sees of the keyboard, in whole pixels (never 0: an empty
    // input region would be the whole window).
    readonly property int shownHeight: Math.max(1, Math.round(keyboard.height * reveal))
    readonly property alias keyboard: keyboard
    // The slide down has ended: the window can be hidden now.
    signal slidOut()

    function slideIn() {
        slide.stop()
        const time = Math.round(slideTime() * (1 - reveal))
        if (time <= 0) {
            reveal = 1
            return
        }
        slide.to = 1
        slide.duration = time
        slide.easing.type = Easing.OutCubic
        slide.start()
    }

    function slideOut() {
        slide.stop()
        const time = Math.round(slideTime() * reveal)
        if (time <= 0) {
            reveal = 0
            shell.slidOut()
            return
        }
        slide.to = 0
        slide.duration = time
        slide.easing.type = Easing.InCubic
        slide.start()
    }

    NumberAnimation {
        id: slide
        target: shell
        property: "reveal"
        onFinished: if (shell.reveal === 0) shell.slidOut()
    }

    Main {
        id: keyboard
        y: shell.height - shell.shownHeight
    }
}
