pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import ChengyiManager

Item {
    id: root

    required property Backend backend
    required property SettingsWriter writer

    property bool advancedOpen: true

    function activate() {
        root.writer.load()
    }

    ConfirmDialog {
        id: activityDialog
        title: "清除輸入紀錄？"
        message: "將刪除選字頻率、詞組搭配和自動學到的詞，保留手動新增的詞。此操作無法復原，也不會變更紀錄開關。"
        confirmText: "清除紀錄"
        onConfirmed: root.backend.clearActivity()
    }

    ConfirmDialog {
        id: learnedDialog
        title: "清除所有已學到的詞？"
        message: "自動學到的詞和手動新增的詞都會被刪除。選字頻率與詞組搭配不受影響。"
        confirmText: "清除"
        onConfirmed: root.backend.forgetLearned()
    }

    ConfirmDialog {
        id: historyDialog
        title: "清除全部輸入紀錄？"
        message: "選字頻率、詞組搭配、已學到的詞與手動新增的詞都會被刪除，無法復原。"
        confirmText: "全部清除"
        onConfirmed: root.backend.clearHistory()
    }

    PageFrame {
        anchors.fill: parent
        title: "設定"

        contentEnabled: root.writer.ready
        GridLayout {
            Layout.fillWidth: true
            columns: width >= 840 ? 2 : 1
            columnSpacing: Theme.gap
            rowSpacing: Theme.gap

            Panel {
                Layout.fillWidth: true
                Layout.fillHeight: true

                CardTitle { text: "打字" }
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
                    title: "中英文空格"
                    description: "在中文與英文、數字之間加上空格"
                    stored: root.backend.autoSpace
                    onRequested: value => root.writer.save({ autoSpace: value })
                }
                Divider {}
                ToggleRow {
                    title: "專有名詞大小寫"
                    description: "小寫打出的名稱改成慣用寫法，例如 GitHub"
                    stored: root.backend.autoCasing
                    onRequested: value => root.writer.save({ autoCasing: value })
                }
                Divider {}
                ToggleRow {
                    title: "英文自動修正"
                    description: "修正明確的拼錯，並判讀和注音同鍵的名稱，例如 AI"
                    stored: root.backend.autoCorrect
                    onRequested: value => root.writer.save({ autoCorrect: value })
                }
                Divider {}
                NumberRow {
                    title: "預選字數"
                    description: "0–%1，0 為不限".arg(root.backend.maxPreeditChars)
                    stored: root.backend.preeditChars
                    maximum: root.backend.maxPreeditChars
                    onRequested: value => root.writer.save({ preeditChars: value })
                }
                Divider {}
                ChoiceRow {
                    title: "參考後方文字"
                    description: "選字時參考游標後方的文字，只用於候選評分，不會輸出或寫入紀錄。"
                    stored: root.backend.rightContext
                    options: [
                        { value: "off", label: "關閉" },
                        { value: "fast", label: "快速（2 字）" },
                        { value: "full", label: "完整（8 字）" }
                    ]
                    onRequested: value => root.writer.save({ rightContext: value })
                }
            }

            Panel {
                Layout.fillWidth: true
                Layout.fillHeight: true

                CardTitle { text: "候選" }
                NumberRow {
                    title: "候選字每頁數量"
                    description: "1–%1".arg(root.backend.maxPageSize)
                    stored: root.backend.pageSize
                    minimum: 1
                    maximum: root.backend.maxPageSize
                    onRequested: value => root.writer.save({ pageSize: value })
                }
                Divider {}
                ToggleRow {
                    title: "續寫建議"
                    stored: root.backend.ghostChars > 0
                    onRequested: value => root.writer.setGhost(value)
                }
                Divider {
                    visible: ghostLength.visible
                }
                NumberRow {
                    id: ghostLength
                    visible: root.backend.ghostChars > 0
                    title: "續寫長度"
                    description: "1–%1 字".arg(root.backend.maxGhostChars)
                    stored: root.backend.ghostChars
                    minimum: 1
                    maximum: root.backend.maxGhostChars
                    onRequested: value => root.writer.save({ ghostChars: value })
                }
            }

            Panel {
                Layout.fillWidth: true
                Layout.fillHeight: true

                CardTitle { text: "資料" }
                ToggleRow {
                    title: "輸入紀錄"
                    description: "記錄選字與詞組，用來改善之後的候選排序。關閉後不再新增紀錄，已有的紀錄會保留。"
                    stored: root.backend.history
                    onRequested: value => root.writer.save({ history: value })
                }
                Divider {}
                ActionRow {
                    title: "清除輸入紀錄"
                    description: "刪除選字頻率、詞組搭配和自動學到的詞，保留手動新增的詞。無法復原，不會變更紀錄開關。"
                    actionText: "清除紀錄"
                    available: root.backend.connected && !root.backend.busy && !root.backend.updating
                    onActivated: activityDialog.open()
                }
                Divider {}
                ActionRow {
                    title: "清除所有已學到的詞"
                    description: "刪除自動學到的詞和手動新增的詞，選字頻率與詞組搭配不受影響。"
                    actionText: "清除詞彙"
                    available: root.backend.connected && !root.backend.busy && root.backend.total > 0
                    onActivated: learnedDialog.open()
                }
                Divider {}
                ActionRow {
                    title: "清除全部輸入紀錄"
                    description: "刪除選字頻率、詞組搭配、已學到的詞與手動新增的詞。無法復原，不會變更紀錄開關。"
                    actionText: "全部清除"
                    available: root.backend.connected && !root.backend.busy
                    onActivated: historyDialog.open()
                }
            }

            Panel {
                Layout.fillWidth: true
                Layout.fillHeight: true

                RowLayout {
                    Layout.fillWidth: true
                    spacing: 8

                    CardTitle { text: "進階" }
                    Item { Layout.fillWidth: true }
                    Btn {
                        implicitHeight: 28
                        text: root.advancedOpen ? "收合" : "展開"
                        Accessible.name: root.advancedOpen ? "收合進階設定" : "展開進階設定"
                        Accessible.checked: root.advancedOpen
                        onClicked: root.advancedOpen = !root.advancedOpen
                    }
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    visible: root.advancedOpen
                    spacing: 14

                    GroupLabel {
                        Layout.fillWidth: true
                        text: "下列設定儲存後，需重啟輸入法背景服務才會套用。"
                    }
                    NumberRow {
                        title: "閒置回收時間"
                        description: "0–%1 秒後卸載模型，Linux 也會回收詞庫頁面。設為 0 停用兩者。".arg(root.backend.maxLlmIdle)
                        stored: root.backend.llmIdle
                        maximum: root.backend.maxLlmIdle
                        onRequested: value => root.writer.save({ llmIdle: value })
                    }
                    Divider {}
                    NumberRow {
                        title: "CPU 執行緒數"
                        description: "0 自動調節，1–%1 固定".arg(root.backend.maxLlmThreads)
                        stored: root.backend.llmThreads
                        minimum: 0
                        maximum: root.backend.maxLlmThreads
                        onRequested: value => root.writer.save({ llmThreads: value })
                    }
                    Divider {}
                    NumberRow {
                        title: "GPU 模型層數"
                        description: "Vulkan · 0–%1，0 為 CPU，%1 為全層".arg(root.backend.maxGpuLayers)
                        stored: root.backend.gpuLayers
                        maximum: root.backend.maxGpuLayers
                        onRequested: value => root.writer.save({ gpuLayers: value })
                    }
                }
            }
        }
    }
}
