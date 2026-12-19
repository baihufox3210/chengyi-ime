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

    readonly property color sidebar: dark ? "#141110" : "#f4f1ed"
    readonly property color bg: dark ? "#181513" : "#faf8f6"
    readonly property color surface: dark ? "#1f1b18" : "#ffffff"
    readonly property color surfaceHover: dark ? "#27221e" : "#f7f4f1"
    readonly property color raised: dark ? "#27221e" : "#ffffff"
    readonly property color fill: dark ? "#2c2622" : "#f1ede9"
    readonly property color fillHover: dark ? "#352e29" : "#e8e3de"
    readonly property color border: dark ? "#322b26" : "#e7e1db"
    readonly property color separator: dark ? "#28231f" : "#f1ede9"
    readonly property color text: dark ? "#efe9e4" : "#1c1714"
    readonly property color textDim: dark ? "#a8a099" : "#675e57"
    readonly property color textFaint: dark ? "#776f68" : "#a19890"
    readonly property color accent: dark ? "#ff8a3d" : "#b53c0a"
    readonly property color accentHover: dark ? "#ffa263" : "#963108"
    readonly property color accentText: dark ? "#1f0e02" : "#ffffff"
    readonly property color accentSoft: alpha(accent, dark ? 0.16 : 0.10)
    readonly property color danger: dark ? "#ff6f8a" : "#c41d48"
    readonly property color dangerText: dark ? "#2a0710" : "#ffffff"
    readonly property color dangerSoft: alpha(danger, dark ? 0.14 : 0.09)
    readonly property color warning: dark ? "#f3c25b" : "#a16207"
    readonly property color success: dark ? "#4cc38a" : "#1f9d5c"
    readonly property color idle: dark ? "#776f68" : "#aca39b"
    readonly property color shadow: dark ? "#99000000" : "#261c1714"
    readonly property color scrim: dark ? "#99090706" : "#4d1c1714"
    readonly property color brandOrange: "#ea6516"
    readonly property color brandGlow: "#ff9a52"
    readonly property color brandInk: "#2b1608"
    readonly property color brandCream: "#fff6ee"

    readonly property int radius: 8
    readonly property int pad: 16
    readonly property int gutter: 28
    readonly property int controlHeight: 34

    readonly property int sizeTitle: 22
    readonly property int sizeHeading: 15
    readonly property int sizeBody: 14
    readonly property int sizeCaption: 12
}
