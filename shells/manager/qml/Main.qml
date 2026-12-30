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

    width: 900
    height: 720
    minimumWidth: 720
    minimumHeight: 540
    visible: true
    title: "澄意注音"
    color: Theme.bg
    font.pixelSize: Theme.sizeBody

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
        pages.currentIndex = openPlugins ? 4 : 0
        backend.checkForUpdates()
        Qt.callLater(pages.activate)
    }

    readonly property var sections: [
        { title: "首頁", icon: "home" },
        { title: "個人詞彙", icon: "words" },
        { title: "語言模型", icon: "model" },
        { title: "輸入測試", icon: "keyboard" },
        { title: "外掛", icon: "plugins" },
        { title: "輸入設定", icon: "settings" }
    ]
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

    Connections {
        target: window.backend
        function onFailed(message) { window.toast(message.length > 0 ? message : "操作失敗", true) }
    }

    Rectangle {
        id: sidebar
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.left: parent.left
        width: 196
        color: Theme.sidebar

        Rectangle {
            anchors.right: parent.right
            width: 1
            height: parent.height
            color: Theme.border
        }

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 12
            anchors.rightMargin: 13
            spacing: 2

            RowLayout {
                Layout.fillWidth: true
                Layout.leftMargin: 6
                Layout.topMargin: 8
                Layout.bottomMargin: 24
                spacing: 10

                Logo { size: 36 }
                ColumnLayout {
                    spacing: 0
                    Text {
                        text: "澄意注音"
                        color: Theme.text
                        font.pixelSize: Theme.sizeHeading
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
                    implicitHeight: 40
                    activeFocusOnTab: true

                    Accessible.role: Accessible.PageTab
                    Accessible.name: modelData.title
                    Accessible.onPressAction: pages.currentIndex = index
                    Keys.onSpacePressed: pages.currentIndex = index
                    Keys.onReturnPressed: pages.currentIndex = index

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
                        anchors.leftMargin: 10
                        anchors.rightMargin: 10
                        spacing: 10

                        Icon {
                            name: item.modelData.icon
                            size: 18
                            color: item.current ? Theme.accent : Theme.textDim
                        }
                        Text {
                            Layout.fillWidth: true
                            text: item.modelData.title
                            color: item.current ? Theme.text : Theme.textDim
                            font.pixelSize: Theme.sizeBody
                            font.weight: item.current ? Font.DemiBold : Font.Normal
                        }
                    }
                }
            }

            Item { Layout.fillHeight: true }

            Rectangle {
                Layout.fillWidth: true
                Layout.bottomMargin: 10
                implicitHeight: 1
                color: Theme.border
            }

            Btn {
                Layout.fillWidth: true
                Layout.bottomMargin: 6
                visible: window.backend.reloadPending || window.backend.availableVersion.length > 0 ||
                         window.backend.updating
                enabled: !window.backend.updating && !window.backend.busy &&
                         (window.backend.reloadPending || !window.backend.checkingUpdate)
                iconName: "download"
                tone: "primary"
                text: window.backend.updating ? "處理中…"
                    : window.backend.reloadPending ? "重新載入輸入法" : "更新 " + window.backend.availableVersion
                onClicked: {
                    pages.currentIndex = 0
                    if (window.backend.reloadPending)
                        window.backend.retryReload()
                    else
                        window.backend.updateSoftware()
                }
            }

            ThemeToggle {
                Layout.fillWidth: true
                onModeSelected: mode => {
                    Theme.setMode(mode)
                    backend.setCandidateTheme(mode)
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
            onNavigate: index => pages.currentIndex = index
        }
        WordsPage {
            backend: window.backend
            onNotify: message => window.toast(message)
        }
        ModelsPage {
            models: window.models
            onNotify: message => window.toast(message)
            onFailure: message => window.toast(message, true)
        }
        TestPage {}
        PluginsPage { backend: window.backend }
        InputSettingsPage {
            backend: window.backend
            onSaved: restartRequired => window.toast(restartRequired
                ? "已儲存。重啟輸入法背景服務後套用模型設定。"
                : "已儲存輸入設定")
        }
    }

    Elevated {
        id: toastBox
        property bool shown: false
        property bool error: false
        anchors.horizontalCenter: pages.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: (pages.currentIndex === 3 ? 96 : 28) - (shown ? 0 : 12)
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
