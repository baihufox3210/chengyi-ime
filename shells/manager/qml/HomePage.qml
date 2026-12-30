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
                        text: root.backend.reloadPending ? "等待重新載入輸入法"
                            : root.backend.availableVersion.length > 0
                                ? "有新版 " + root.backend.availableVersion : "程式更新"
                        color: Theme.text
                        font.pixelSize: Theme.sizeHeading
                        font.weight: Font.DemiBold
                    }

                    Text {
                        Layout.fillWidth: true
                        visible: text.length > 0
                        text: {
                            const details = []
                            if (root.backend.installedVersion.length > 0)
                                details.push("已安裝 " + root.backend.installedVersion)
                            const checked = root.backend.lastUpdateCheck
                            if (checked && !isNaN(checked.getTime()))
                                details.push("上次檢查 " + Qt.formatDateTime(checked, "MM/dd HH:mm"))
                            return details.join(" · ")
                        }
                        color: Theme.textDim
                        font.pixelSize: Theme.sizeCaption
                        wrapMode: Text.Wrap
                    }

                    Text {
                        Layout.fillWidth: true
                        visible: text.length > 0
                        text: {
                            if (root.backend.updating || root.backend.reloadPending)
                                return root.backend.updateStatus
                            if (root.backend.checkingUpdate) return "正在檢查更新…"
                            if (root.backend.updateCheckError.length > 0) return root.backend.updateCheckError
                            if (root.backend.updateStatus.length > 0) return root.backend.updateStatus
                            if (root.backend.availableVersion.length === 0 &&
                                    root.backend.installedVersion.length > 0) return "已是最新版本。"
                            return ""
                        }
                        color: Theme.textDim
                        font.pixelSize: Theme.sizeCaption
                        wrapMode: Text.Wrap
                    }
                }

                Btn {
                    text: root.backend.updating ? "處理中…"
                        : root.backend.reloadPending ? "重新載入"
                        : root.backend.availableVersion.length > 0 ? "一鍵更新" : "檢查更新"
                    tone: root.backend.reloadPending || root.backend.availableVersion.length > 0
                        ? "primary" : "secondary"
                    enabled: !root.backend.updating && !root.backend.busy &&
                             (root.backend.reloadPending || !root.backend.checkingUpdate)
                    onClicked: {
                        if (root.backend.reloadPending)
                            root.backend.retryReload()
                        else if (root.backend.availableVersion.length > 0)
                            root.backend.updateSoftware()
                        else
                            root.backend.checkForUpdates()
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
