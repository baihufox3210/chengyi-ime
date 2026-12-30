pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import ChengyiManager

Item {
    id: root

    required property Backend backend
    required property Models models
    required property SettingsWriter writer

    readonly property int maxTestLines: 5

    ListModel { id: testLines }

    ModelState {
        id: modelState
        models: root.models
    }

    function activate() {
        root.writer.load()
        root.backend.refresh()
        root.models.refresh()
    }

    function addTestLine() {
        const text = testInput.text.trim()
        if (text.length === 0) return
        if (testLines.count >= root.maxTestLines) testLines.remove(0)
        testLines.append({ body: text })
        testInput.clear()
    }

    PageFrame {
        anchors.fill: parent
        title: "首頁"

        ScrollColumn {
                Panel {
                    Layout.fillWidth: true

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 2

                            CardTitle { text: "試打" }
                            GroupLabel { text: "試打內容不會寫入輸入紀錄。" }
                        }
                        Btn {
                            tone: "ghost"
                            text: "清除"
                            visible: testLines.count > 0
                            onClicked: testLines.clear()
                        }
                    }

                    Column {
                        Layout.fillWidth: true
                        spacing: 6
                        visible: testLines.count > 0

                        Repeater {
                            model: testLines

                            delegate: Text {
                                id: line
                                required property string body
                                width: line.parent ? line.parent.width : 0
                                text: line.body
                                textFormat: Text.PlainText
                                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                                color: Theme.text
                                font.pixelSize: 15
                            }
                        }
                    }
                    ImeInput {
                        id: testInput
                        Layout.fillWidth: true
                        placeholderText: "輸入訊息，按 Enter 加入上方"
                        onAccepted: root.addTestLine()
                    }
                }

                // Two equal columns at full width, one below the other when narrow.
                GridLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    columns: width >= 560 ? 2 : 1
                    columnSpacing: Theme.gap
                    rowSpacing: Theme.gap

                    Panel {
                        Layout.fillWidth: true
                        // Matches the right column's height; stacked, it keeps its own.
                        Layout.fillHeight: parent.columns === 2
                        Layout.preferredWidth: 1
                        enabled: root.writer.ready

                        CardTitle { text: "快速開關" }
                        ToggleRow {
                            title: "聲調容錯"
                            stored: root.backend.wrongTones
                            onRequested: value => root.writer.save({ wrongTones: value })
                        }
                        Divider {}
                        ToggleRow {
                            title: "按鍵容錯"
                            description: "修正單一音節的漏按、順序或鄰近鍵誤按"
                            stored: root.backend.typoFixing
                            onRequested: value => root.writer.save({ typoFixing: value })
                        }
                        Divider {}
                        ToggleRow {
                            title: "續寫建議"
                            stored: root.backend.ghostChars > 0
                            onRequested: value => root.writer.setGhost(value)
                        }
                        Divider {}
                        ToggleRow {
                            title: "輸入紀錄"
                            description: "關閉後不再新增紀錄，已有的紀錄會保留。"
                            stored: root.backend.history
                            onRequested: value => root.writer.save({ history: value })
                        }
                        Item { Layout.fillHeight: true }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        Layout.preferredWidth: 1
                        spacing: Theme.gap

                        Panel {
                            Layout.fillWidth: true

                            CardTitle { text: "語言模型" }
                            RowLayout {
                                Layout.fillWidth: true
                                spacing: 8

                                Rectangle {
                                    Layout.alignment: Qt.AlignVCenter
                                    implicitWidth: 8
                                    implicitHeight: 8
                                    radius: 4
                                    color: modelState.stateColor
                                }
                                Text {
                                    Layout.fillWidth: true
                                    text: modelState.stateText
                                    color: Theme.textDim
                                    font.pixelSize: Theme.sizeCaption
                                    elide: Text.ElideRight
                                }
                            }
                            ModelPicker {
                            Layout.fillWidth: true
                            models: root.models
                            canSwitch: modelState.canSwitch
                        }
                        GroupLabel {
                                Layout.fillWidth: true
                                visible: root.models.local.length === 0
                                text: "沒有本機模型，請到「模型」頁下載。"
                            }
                            GroupLabel {
                                Layout.fillWidth: true
                                visible: root.models.locked && root.models.state !== 0
                                text: "模型由 --model 或 IME_LLAMA_MODEL 指定，無法在這裡切換。"
                            }
                            GroupLabel {
                                Layout.fillWidth: true
                                visible: root.models.error.length > 0
                                text: root.models.error
                                color: Theme.danger
                            }
                        }

                        Panel {
                            Layout.fillWidth: true
                            Layout.fillHeight: true

                            CardTitle { text: "快速新增詞彙" }
                            WordAddForm {
                                Layout.fillWidth: true
                                backend: root.backend
                            }
                            GroupLabel {
                                Layout.fillWidth: true
                                text: root.backend.connected
                                    ? "已收錄 " + root.backend.total + " 個詞"
                                    : "無法連線到輸入法服務"
                            }
                            Item { Layout.fillHeight: true }
                        }
                    }
                }
        }
    }
}
