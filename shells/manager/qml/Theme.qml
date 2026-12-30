pragma Singleton
import QtQuick
import QtCore

QtObject {
    id: root

    property string savedMode: "system"
    property Settings store: Settings {
        category: "appearance"
        property alias mode: root.savedMode
    }

    readonly property string mode: savedMode === "light" || savedMode === "dark" ? savedMode : "system"
    readonly property bool dark: mode === "dark"
                                 || (mode === "system" && Application.styleHints.colorScheme === Qt.ColorScheme.Dark)

    function setMode(value) {
        root.savedMode = value
        store.setValue("mode", value)
        store.sync()
    }

    function alpha(c, a) {
        return Qt.rgba(c.r, c.g, c.b, a)
    }

    readonly property color sidebar: dark ? "#141820" : "#EDF0F5"
    readonly property color bg: dark ? "#191E27" : "#F6F7FA"
    readonly property color surface: dark ? "#202632" : "#FFFFFF"
    readonly property color surfaceHover: dark ? "#283141" : "#F0F3F8"
    readonly property color raised: dark ? "#252C39" : "#FFFFFF"
    readonly property color fill: dark ? "#2D3544" : "#E7EBF2"
    readonly property color fillHover: dark ? "#394355" : "#DCE2EC"
    readonly property color border: dark ? "#384252" : "#D8E0EB"
    readonly property color separator: dark ? "#303948" : "#E8ECF2"
    readonly property color text: dark ? "#F2F5FA" : "#182335"
    readonly property color textDim: dark ? "#B2BCCD" : "#4C5B70"
    readonly property color textFaint: dark ? "#929FB3" : "#64738A"
    readonly property color accent: dark ? "#ADCAFB" : "#355C8C"
    readonly property color accentHover: dark ? "#C9DCFF" : "#274971"
    readonly property color accentText: dark ? "#142540" : "#FFFFFF"
    readonly property color accentSoft: alpha(accent, dark ? 0.12 : 0.09)
    readonly property color danger: dark ? "#F5A5AF" : "#AC3447"
    readonly property color dangerText: dark ? "#F5A5AF" : "#AC3447"
    readonly property color dangerSoft: alpha(danger, dark ? 0.13 : 0.08)
    readonly property color warning: dark ? "#F0C88A" : "#86551F"
    readonly property color success: dark ? "#79D5AE" : "#176C51"
    readonly property color idle: dark ? "#929FB3" : "#64738A"
    readonly property color shadow: dark ? "#80000000" : "#30203350"
    readonly property color scrim: dark ? "#B00C1017" : "#66132238"
    readonly property color brandOrange: dark ? "#EBA36B" : "#AA5124"

    readonly property int radius: 10
    readonly property int pad: 18
    readonly property int gutter: 24
    // Space between cards, horizontally and vertically.
    readonly property int gap: 16
    readonly property int sidebarWidth: 196
    // Every page uses the same column, so cards never change width between pages.
    readonly property int columnWidth: 656
    readonly property int windowWidth: sidebarWidth + columnWidth + 2 * gutter
    readonly property int controlHeight: 36

    readonly property int sizeTitle: 26
    readonly property int sizeHeading: 15
    readonly property int sizeBody: 14
    readonly property int sizeCaption: 12
}
