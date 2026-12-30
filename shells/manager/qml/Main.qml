pragma ComponentBehavior: Bound
import QtQuick
import ChengyiManager
import QtQuick.Controls.Basic
import QtQuick.Layouts

ApplicationWindow {
    id: window

    required property Backend backend
    required property Models models
    property bool openPlugins: false

    width: Theme.windowWidth
    height: 800
    minimumWidth: 720
    minimumHeight: 540
    visible: true
    title: "澄意注音"
    color: Theme.bg
    font.pixelSize: Theme.sizeBody

    // Index into `sections` and the StackLayout below.
    readonly property var sections: [
        { title: "首頁", icon: "home" },
        { title: "詞彙", icon: "words" },
        { title: "模型", icon: "model" },
        { title: "外掛", icon: "plugins" },
        { title: "設定", icon: "settings" }
    ]
    readonly property int pluginsIndex: 3

    onClosing: close => {
        if (backend.updating) {
            close.accepted = false
            toast("更新進行中，請稍候再關閉視窗。")
        }
    }

    readonly property string themeMode: Theme.mode
    onThemeModeChanged: backend.applyColorScheme(themeMode)
    Component.onCompleted: {
        backend.applyColorScheme(themeMode)
        pages.currentIndex = openPlugins ? window.pluginsIndex : 0
        backend.checkForUpdates()
        Qt.callLater(pages.activate)
    }

    Timer {
        interval: 6 * 60 * 60 * 1000
        running: true
        repeat: true
        onTriggered: window.backend.checkForUpdates()
    }

    function toast(message, error) {
        toastText.text = message
        toastBox.error = error === true
        toastBox.shown = true
        toastTimer.restart()
    }

    // Every notice and failure from the backends is shown here, once.
    Connections {
        target: window.backend
        function onFailed(message) { window.toast(message.length > 0 ? message : "操作失敗", true) }
        function onNotice(message) { window.toast(message) }
        function onWordAdded(zhuyin, text) { window.toast("已新增「" + text + "」") }
    }

    Connections {
        target: window.models
        function onFailed(message) { window.toast(message.length > 0 ? message : "操作失敗", true) }
        function onNotice(message) { window.toast(message) }
    }

    SettingsWriter {
        id: settingsWriter
        backend: window.backend
        onSaved: window.toast("已儲存。重啟輸入法背景服務後套用模型設定。")
    }

    Rectangle {
        id: sidebar
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.left: parent.left
        width: Theme.sidebarWidth
        color: Theme.sidebar

        Rectangle {
            anchors.right: parent.right
            width: 1
            height: parent.height
            color: Theme.border
        }

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 16
            anchors.topMargin: Theme.gutter
            anchors.rightMargin: 17
            anchors.bottomMargin: Theme.gutter
            spacing: 4

            RowLayout {
                Layout.fillWidth: true
                Layout.leftMargin: 6
                Layout.preferredHeight: 44
                Layout.bottomMargin: Theme.gap - parent.spacing
                spacing: 12

                Logo { size: 44 }
                ColumnLayout {
                    spacing: 0
                    Text {
                        text: "澄意注音"
                        color: Theme.text
                        font.pixelSize: 18
                        font.weight: Font.DemiBold
                    }
                    Text {
                        text: "輸入法設定"
                        color: Theme.textDim
                        font.pixelSize: Theme.sizeCaption
                    }
                }
            }

            Repeater {
                model: window.sections
                delegate: Item {
                    id: item
                    required property var modelData
                    required property int index
                    readonly property bool current: pages.currentIndex === index
                    Layout.fillWidth: true
                    implicitHeight: 48
                    activeFocusOnTab: true

                    Accessible.role: Accessible.PageTab
                    Accessible.name: item.modelData.title
                    Accessible.onPressAction: pages.currentIndex = item.index
                    Keys.onSpacePressed: pages.currentIndex = item.index
                    Keys.onReturnPressed: pages.currentIndex = item.index

                    HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
                    TapHandler { onTapped: pages.currentIndex = item.index }

                    Rectangle {
                        anchors.fill: parent
                        radius: Theme.radius
                        color: item.current ? Theme.accentSoft
                               : hover.hovered ? Theme.alpha(Theme.text, 0.05) : "transparent"
                        border.width: item.activeFocus ? 2 : 0
                        border.color: Theme.alpha(Theme.accent, 0.55)
                        Behavior on color { ColorAnimation { duration: 120 } }
                    }

                    Rectangle {
                        visible: item.current
                        x: 0
                        anchors.verticalCenter: parent.verticalCenter
                        width: 3
                        height: 18
                        radius: 1.5
                        color: Theme.brandOrange
                    }

                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: 16
                        anchors.rightMargin: 16
                        spacing: 14

                        Icon {
                            name: item.modelData.icon
                            size: 20
                            color: item.current ? Theme.accent : Theme.textDim
                        }
                        Text {
                            Layout.fillWidth: true
                            text: item.modelData.title
                            color: item.current ? Theme.text : Theme.textDim
                            font.pixelSize: 15
                            font.weight: item.current ? Font.DemiBold : Font.Normal
                        }
                    }
                }
            }

            Item { Layout.fillHeight: true }

            Rectangle {
                Layout.fillWidth: true
                Layout.bottomMargin: 12
                implicitHeight: 1
                color: Theme.border
            }

            UpdatePanel {
                backend: window.backend
                Layout.bottomMargin: 12
            }

            Segmented {
                Layout.fillWidth: true
                iconOnly: true
                value: Theme.mode
                options: [
                    { value: "light", label: "淺色", icon: "sun" },
                    { value: "dark", label: "深色", icon: "moon" },
                    { value: "system", label: "跟隨系統", icon: "monitor" }
                ]
                onSelected: mode => {
                    Theme.setMode(mode)
                    window.backend.setCandidateTheme(mode)
                }
            }
        }
    }

    StackLayout {
        id: pages
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.left: sidebar.right
        anchors.right: parent.right

        function activate() {
            const page = children[currentIndex]
            if (page) page.activate()
        }

        onCurrentIndexChanged: Qt.callLater(activate)

        HomePage {
            backend: window.backend
            models: window.models
            writer: settingsWriter
            onPageRequested: index => pages.currentIndex = index
        }
        WordsPage {
            backend: window.backend
        }
        ModelsPage {
            models: window.models
        }
        PluginsPage {
            backend: window.backend
        }
        SettingsPage {
            backend: window.backend
            writer: settingsWriter
        }
    }

    Elevated {
        id: toastBox
        property bool shown: false
        property bool error: false
        anchors.horizontalCenter: pages.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 28 - (shown ? 0 : 12)
        width: Math.min(toastRow.implicitWidth + 36, pages.width - 48)
        height: 40
        radius: Theme.radius
        color: Theme.raised
        border.width: 1
        depth: 1.4
        opacity: shown ? 1 : 0
        visible: opacity > 0

        Behavior on opacity { NumberAnimation { duration: 180; easing.type: Easing.OutCubic } }
        Behavior on anchors.bottomMargin { NumberAnimation { duration: 220; easing.type: Easing.OutCubic } }

        Row {
            id: toastRow
            anchors.centerIn: parent
            spacing: 8

            Icon {
                anchors.verticalCenter: parent.verticalCenter
                name: toastBox.error ? "alert" : "check"
                size: 16
                weight: 1.6
                color: toastBox.error ? Theme.danger : Theme.success
            }
            Text {
                id: toastText
                anchors.verticalCenter: parent.verticalCenter
                width: Math.min(implicitWidth, pages.width - 100)
                elide: Text.ElideRight
                color: Theme.text
                font.pixelSize: 13
                font.weight: Font.Medium
            }
        }
        Timer {
            id: toastTimer
            interval: 2600
            onTriggered: toastBox.shown = false
        }
    }
}
