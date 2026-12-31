pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import ChengyiManager

Item {
    id: root

    required property Backend backend

    function activate() {
        root.backend.refresh()
        addForm.focusWord()
    }

    PageFrame {
        anchors.fill: parent
        title: "詞彙"
        actions: Btn {
            tone: "ghost"
            iconName: "refresh"
            ToolTip.text: "重新整理"
            enabled: !root.backend.busy
            onClicked: root.backend.refresh()
        }

        Panel {
            Layout.fillWidth: true

            CardTitle { text: "快速新增詞彙" }

            WordAddForm {
                id: addForm
                Layout.fillWidth: true
                backend: root.backend
            }
        }

        Panel {
            Layout.fillWidth: true

            CardTitle {
                text: root.backend.connected ? "已收錄 " + root.backend.total + " 個詞" : "詞彙"
            }

            GridView {
                id: list
                readonly property int columns: Math.max(1, Math.floor(width / 360))
                cellWidth: width / columns
                cellHeight: 58
                Layout.fillWidth: true
                // Keep large dictionaries virtualized in a compact list.
                implicitHeight: Math.min(6, Math.ceil(count / columns)) * cellHeight
                visible: count > 0
                interactive: contentHeight > height
                clip: true
                model: root.backend.words
                boundsBehavior: Flickable.StopAtBounds
                ScrollBar.vertical: ScrollBar { policy: list.interactive ? ScrollBar.AsNeeded : ScrollBar.AlwaysOff }

                delegate: Item {
                    id: row
                    required property var modelData
                    width: list.cellWidth
                    height: list.cellHeight

                    HoverHandler { id: hover }

                    Rectangle {
                        anchors.fill: parent
                        radius: Theme.radius
                        color: hover.hovered ? Theme.surfaceHover : "transparent"
                    }

                    RowLayout {
                        anchors.fill: parent
                        anchors.rightMargin: 12
                        spacing: 12

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 1

                            Text {
                                Layout.fillWidth: true
                                text: row.modelData.text
                                color: Theme.text
                                font.pixelSize: 15
                                font.weight: Font.Medium
                                elide: Text.ElideRight
                            }
                            Text {
                                Layout.fillWidth: true
                                text: row.modelData.zhuyin
                                color: Theme.textDim
                                font.pixelSize: Theme.sizeCaption
                                elide: Text.ElideRight
                            }
                        }
                        Text {
                            text: row.modelData.manual ? "手動新增" : "學到 " + row.modelData.count + " 次"
                            color: Theme.textFaint
                            font.pixelSize: Theme.sizeCaption
                            font.features: { "tnum": 1 }
                        }
                        Btn {
                            text: "忘記"
                            implicitHeight: 30
                            enabled: !root.backend.busy
                            onClicked: root.backend.forgetWord(row.modelData.text)
                        }
                    }

                    Divider {
                        anchors.bottom: parent.bottom
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.rightMargin: 12
                        visible: !hover.hovered
                    }
                }
            }

            ColumnLayout {
                Layout.fillWidth: true
                visible: list.count === 0
                spacing: 6

                Text {
                    text: root.backend.busy ? "讀取中…"
                        : root.backend.connected ? "還沒有詞彙" : "無法連線到輸入法服務"
                    color: Theme.text
                    font.pixelSize: Theme.sizeBody
                    font.weight: Font.DemiBold
                }
                GroupLabel {
                    Layout.fillWidth: true
                    visible: !root.backend.busy
                    text: root.backend.connected
                        ? "在上方新增，或打字時選字組成新詞，就會出現在這裡。"
                        : "確認 chengyi-ime-daemon 已啟動後，再按右上角的重新整理按鈕。"
                }
            }
        }
    }
}
