pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import ChengyiManager

Item {
    id: root
    required property Backend backend
    signal navigate(int index)

    function activate() {}

    ColumnLayout {
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: Theme.gutter
        spacing: 16

        PageHeader {
            Layout.fillWidth: true
            title: "首頁"
        }

        Card {
            Layout.fillWidth: true
            implicitHeight: updateRow.implicitHeight + 2 * Theme.pad

            RowLayout {
                id: updateRow
                anchors.fill: parent
                anchors.margins: Theme.pad
                spacing: 12

                Icon {
                    name: "download"
                    size: 22
                    color: Theme.accent
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 4

                    Text {
                        Layout.fillWidth: true
                        text: root.backend.availableVersion.length > 0
                            ? "有新版 " + root.backend.availableVersion : "程式更新"
                        color: Theme.text
                        font.pixelSize: Theme.sizeHeading
                        font.weight: Font.DemiBold
                    }

                    Text {
                        Layout.fillWidth: true
                        visible: text.length > 0
                        text: root.backend.checkingUpdate ? "正在檢查更新…" : root.backend.updateStatus
                        color: Theme.textDim
                        font.pixelSize: Theme.sizeCaption
                        wrapMode: Text.Wrap
                    }
                }

                Btn {
                    text: root.backend.updating ? "更新中…" :
                          root.backend.availableVersion.length > 0 ? "一鍵更新" : "檢查更新"
                    tone: root.backend.availableVersion.length > 0 ? "primary" : "secondary"
                    enabled: !root.backend.updating && !root.backend.checkingUpdate && !root.backend.busy
                    onClicked: {
                        if (root.backend.availableVersion.length > 0)
                            root.backend.updateSoftware()
                        else
                            root.backend.checkForUpdates(true)
                    }
                }
            }
        }

        Text {
            text: "快捷操作"
            color: Theme.text
            font.pixelSize: Theme.sizeHeading
            font.weight: Font.DemiBold
        }

        GridLayout {
            Layout.fillWidth: true
            columns: 2
            columnSpacing: 12
            rowSpacing: 10

            Repeater {
                model: [
                    { label: "個人詞彙", icon: "words", page: 1 },
                    { label: "輸入測試", icon: "keyboard", page: 3 },
                    { label: "語言模型", icon: "model", page: 2 },
                    { label: "輸入設定", icon: "settings", page: 5 }
                ]

                delegate: Btn {
                    required property var modelData
                    Layout.fillWidth: true
                    Layout.preferredWidth: 1
                    implicitHeight: 50
                    iconName: modelData.icon
                    text: modelData.label
                    onClicked: root.navigate(modelData.page)
                }
            }
        }
    }
}
