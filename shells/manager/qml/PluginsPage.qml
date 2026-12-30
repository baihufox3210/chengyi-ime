pragma ComponentBehavior: Bound
import QtQuick
import ChengyiManager
import QtQuick.Controls.Basic
import QtQuick.Layouts

Item {
    id: root

    required property Backend backend

    readonly property bool available: root.backend.pluginsAvailable
    readonly property int pluginCount: root.backend.plugins.length

    function activate() { root.backend.refreshPlugins() }

    PageFrame {
        anchors.fill: parent
        title: "外掛"
        actions: [
            Btn {
                iconName: "refresh"
                tone: "ghost"
                ToolTip.text: "重新整理外掛清單"
                onClicked: root.activate()
            },
            Btn {
                text: "開啟外掛資料夾"
                iconName: "folder"
                tone: "secondary"
                onClicked: root.backend.openPluginFolder()
            }
        ]

        Card {
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true

            CardTitle {
                id: heading
                anchors.top: parent.top
                anchors.left: parent.left
                anchors.margins: Theme.pad
                text: root.available ? "已載入 %1 個外掛".arg(root.pluginCount) : "無法讀取外掛清單"
            }

            ListView {
                id: plugins
                anchors.top: heading.bottom
                anchors.bottom: note.top
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.margins: Theme.pad
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                model: root.backend.plugins
                ScrollBar.vertical: ScrollBar {}

                delegate: Item {
                    id: card

                    required property var modelData
                    required property int index

                    width: ListView.view.width
                    height: details.implicitHeight + 24
                    Accessible.role: Accessible.ListItem
                    Accessible.name: card.modelData.name
                    Accessible.description: card.modelData.description
                        ? card.modelData.description + "\n" + counts.text : counts.text

                    ColumnLayout {
                        id: details
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 4

                        Text {
                            Layout.fillWidth: true
                            text: card.modelData.name
                            textFormat: Text.PlainText
                            color: Theme.text
                            font.pixelSize: Theme.sizeBody
                            font.weight: Font.DemiBold
                            wrapMode: Text.Wrap
                        }
                        Text {
                            Layout.fillWidth: true
                            visible: text.length > 0
                            text: card.modelData.description
                            textFormat: Text.PlainText
                            color: Theme.textDim
                            font.pixelSize: Theme.sizeCaption
                            wrapMode: Text.Wrap
                        }
                        Text {
                            id: counts
                            Layout.fillWidth: true
                            text: "詞彙 %1 · 片語 %2 · 符號與巨集 %3"
                                .arg(card.modelData.words).arg(card.modelData.phrases).arg(card.modelData.abbrevs)
                            color: Theme.textFaint
                            font.pixelSize: Theme.sizeCaption
                            font.features: { "tnum": 1 }
                            wrapMode: Text.Wrap
                        }
                    }

                    Divider {
                        anchors.bottom: parent.bottom
                        anchors.left: parent.left
                        anchors.right: parent.right
                        visible: card.index < plugins.count - 1
                    }
                }
            }

            GroupLabel {
                anchors.centerIn: parent
                width: parent.width - 2 * Theme.pad
                visible: plugins.count === 0
                horizontalAlignment: Text.AlignHCenter
                textFormat: Text.PlainText
                text: root.available
                    ? "尚未載入外掛。將含有 plugin.conf 的外掛放進外掛資料夾。"
                    : root.backend.pluginsError || "請確認輸入法服務正在執行，再重新整理。"
            }

            GroupLabel {
                id: note
                anchors.bottom: parent.bottom
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.margins: Theme.pad
                text: "新增或修改外掛後，重啟輸入法服務以載入。"
            }
        }
    }
}
