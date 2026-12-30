pragma ComponentBehavior: Bound
import QtQuick
import ChengyiManager
import QtQuick.Controls.Basic
import QtQuick.Layouts

Item {
    id: root

    required property Backend backend
    signal saved(bool restartRequired)

    property bool ready: false
    property string rightContext: "fast"
    readonly property int ghostChars: ghost.checked ? Number(ghostLength.text) : 0
    readonly property bool numbersValid: preedit.acceptableInput && llmIdle.acceptableInput &&
        llmThreads.acceptableInput && gpuLayers.acceptableInput && pageSize.acceptableInput &&
        (!ghost.checked || ghostLength.acceptableInput)
    readonly property bool modelChanged: llmIdle.text !== String(backend.llmIdle) ||
        llmThreads.text !== String(backend.llmThreads) || gpuLayers.text !== String(backend.gpuLayers)
    readonly property bool changed: ready &&
        (rightContext !== backend.rightContext || preedit.text !== String(backend.preeditChars) ||
         tones.checked !== backend.wrongTones || typos.checked !== backend.typoFixing ||
         modelChanged || ghost.checked !== (backend.ghostChars > 0) ||
         (ghost.checked && ghostLength.text !== String(backend.ghostChars)) ||
         pageSize.text !== String(backend.pageSize) || history.checked !== backend.history)

    function loadEditor() {
        rightContext = backend.rightContext
        preedit.text = String(backend.preeditChars)
        tones.checked = backend.wrongTones
        typos.checked = backend.typoFixing
        llmIdle.text = String(backend.llmIdle)
        llmThreads.text = String(backend.llmThreads)
        gpuLayers.text = String(backend.gpuLayers)
        ghost.checked = backend.ghostChars > 0
        if (ghost.checked || !ghostLength.acceptableInput)
            ghostLength.text = String(ghost.checked ? backend.ghostChars : backend.defaultGhostChars)
        pageSize.text = String(backend.pageSize)
        history.checked = backend.history
    }

    function activate() {
        if (!changed) {
            ready = backend.refreshInputSettings()
            if (ready) loadEditor()
        }
    }

    function save() {
        if (!changed || !numbersValid) return
        const idle = Number(llmIdle.text)
        const threads = Number(llmThreads.text)
        const layers = Number(gpuLayers.text)
        const restartRequired = idle !== backend.llmIdle || threads !== backend.llmThreads ||
            layers !== backend.gpuLayers
        if (backend.saveInputSettings(rightContext, Number(preedit.text), tones.checked, typos.checked,
                                      idle, threads, layers, ghostChars, Number(pageSize.text), history.checked)) {
            loadEditor()
            saved(restartRequired)
        }
    }

    ConfirmDialog {
        id: clearDialog
        title: "清除輸入紀錄？"
        message: "將刪除選字頻率、詞組搭配和自動學到的詞，保留手動新增的詞。此操作無法復原，也不會變更紀錄開關。"
        confirmText: "清除紀錄"
        onConfirmed: root.backend.clearActivity()
    }

    PageHeader {
        id: header
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: Theme.gutter
        title: "輸入設定"
        subtitle: "輸入選項會在下次聚焦輸入欄位時生效。"

        Btn {
            text: "儲存"
            tone: "primary"
            enabled: root.changed && root.numbersValid
            onClicked: root.save()
        }
    }

    Flickable {
        id: scroll
        anchors.top: header.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Theme.gutter
        contentWidth: width
        contentHeight: content.implicitHeight
        boundsBehavior: Flickable.StopAtBounds
        clip: true
        ScrollBar.vertical: ScrollBar {}

        ColumnLayout {
            id: content
            width: scroll.width
            spacing: 16

            SectionHeading { text: "選字與容錯" }

            Card {
                Layout.fillWidth: true
                implicitHeight: options.implicitHeight + 2 * Theme.pad
                enabled: root.ready

                ColumnLayout {
                    id: options
                    anchors.fill: parent
                    anchors.margins: Theme.pad
                    spacing: 14

                    SettingLabel {
                        title: "右文"
                        description: "用游標右側的文字輔助選字。"
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8

                        Repeater {
                            model: [
                                { value: "off", label: "關閉" },
                                { value: "fast", label: "快速（2 字）" },
                                { value: "full", label: "完整（8 字）" }
                            ]
                            delegate: Btn {
                                required property var modelData
                                Layout.fillWidth: true
                                Layout.preferredWidth: 1
                                readonly property bool selected: root.rightContext === modelData.value
                                text: modelData.label
                                tone: selected ? "primary" : "secondary"
                                Accessible.role: Accessible.RadioButton
                                Accessible.checked: selected
                                onClicked: root.rightContext = modelData.value
                            }
                        }
                    }

                    Divider {}

                    NumberSetting {
                        id: preedit
                        title: "預選字數"
                        description: "預選超過此字數後會自動送出前面的詞。可設為 0–%1，0 表示不依字數自動送出。"
                            .arg(root.backend.maxPreeditChars)
                        maximum: root.backend.maxPreeditChars
                    }

                    Divider {}

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 16
                        SettingLabel {
                            title: "聲調容錯"
                            description: "聲調打錯時，也能選到符合注音的字詞。"
                        }
                        Toggle {
                            id: tones
                            Accessible.name: "聲調容錯"
                        }
                    }

                    Divider {}

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 16
                        SettingLabel {
                            title: "按鍵容錯"
                            description: "單獨輸入一個音節時，也會嘗試修正漏按、按鍵順序或誤按鄰近鍵。"
                        }
                        Toggle {
                            id: typos
                            Accessible.name: "按鍵容錯"
                        }
                    }
                }
            }

            SectionHeading { text: "候選與續寫" }

            Card {
                Layout.fillWidth: true
                implicitHeight: advanced.implicitHeight + 2 * Theme.pad
                enabled: root.ready

                ColumnLayout {
                    id: advanced
                    anchors.fill: parent
                    anchors.margins: Theme.pad
                    spacing: 14

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 16
                        SettingLabel {
                            title: "續寫建議"
                            description: "在游標後顯示語言模型預測的後續文字。"
                        }
                        Toggle {
                            id: ghost
                            Accessible.name: "續寫建議"
                        }
                    }

                    NumberSetting {
                        id: ghostLength
                        visible: ghost.checked
                        title: "續寫建議長度"
                        description: "最多顯示的字數，可設為 1–%1。".arg(maximum)
                        minimum: 1
                        maximum: root.backend.maxGhostChars
                    }

                    Divider {}

                    NumberSetting {
                        id: pageSize
                        title: "候選字每頁數量"
                        description: "每頁顯示的候選字詞數量，可設為 1–%1。".arg(maximum)
                        minimum: 1
                        maximum: root.backend.maxPageSize
                    }

                }
            }

            SectionHeading { text: "歷史紀錄" }

            Card {
                Layout.fillWidth: true
                implicitHeight: privacy.implicitHeight + 2 * Theme.pad
                enabled: root.ready

                ColumnLayout {
                    id: privacy
                    anchors.fill: parent
                    anchors.margins: Theme.pad
                    spacing: 14

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 16
                        SettingLabel {
                            title: "輸入紀錄"
                            description: "關閉後停止新增輸入紀錄，保留既有紀錄。"
                        }
                        Toggle {
                            id: history
                            Accessible.name: "輸入紀錄"
                        }
                    }

                    Divider {}

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 16
                        SettingLabel {
                            title: "清理輸入紀錄"
                            description: "保留手動新增的詞。若也要刪除這些詞，請到「個人詞彙」清除全部紀錄。"
                        }
                        Btn {
                            text: "清除紀錄"
                            tone: "danger"
                            iconName: "trash"
                            enabled: root.backend.connected && !root.backend.busy && !root.backend.updating
                            onClicked: clearDialog.open()
                        }
                    }
                }
            }

            SectionHeading { text: "語言模型資源" }

            Card {
                Layout.fillWidth: true
                implicitHeight: model.implicitHeight + 2 * Theme.pad
                enabled: root.ready

                ColumnLayout {
                    id: model
                    anchors.fill: parent
                    anchors.margins: Theme.pad
                    spacing: 14

                    Text {
                        Layout.fillWidth: true
                        text: "儲存後需重啟輸入法背景服務。"
                        color: Theme.textDim
                        font.pixelSize: Theme.sizeCaption
                        wrapMode: Text.Wrap
                    }

                    Divider {}

                    NumberSetting {
                        id: llmIdle
                        title: "閒置卸載時間"
                        description: "語言模型閒置多少秒後釋放記憶體，可設為 0–%1 秒。0 表示不因閒置而卸載。"
                            .arg(maximum)
                        maximum: root.backend.maxLlmIdle
                    }

                    Divider {}

                    NumberSetting {
                        id: llmThreads
                        title: "CPU 執行緒數"
                        description: "供語言模型推論使用的 CPU 執行緒數，可設為 1–%1。".arg(maximum)
                        minimum: 1
                        maximum: root.backend.maxLlmThreads
                    }

                    Divider {}

                    NumberSetting {
                        id: gpuLayers
                        title: "GPU 模型層數"
                        description: "使用 Vulkan 執行的模型層數，可設為 0–%1。0 表示只用 CPU，%1 表示將全部層交給 GPU。"
                            .arg(maximum)
                        maximum: root.backend.maxGpuLayers
                    }
                }
            }
            Card {
                Layout.fillWidth: true
                implicitHeight: software.implicitHeight + 2 * Theme.pad
                RowLayout {
                    id: software
                    anchors.fill: parent
                    anchors.margins: Theme.pad
                    spacing: 16
                    SettingLabel {
                        title: "澄意注音更新"
                        description: root.backend.updateStatus ||
                            "檢查並下載 GitHub 正式版。授權 pacman 安裝後會重啟背景服務，請先完成輸入。"
                    }
                    Btn {
                        text: root.backend.updating ? "更新中…" : "一鍵更新"
                        tone: "primary"
                        enabled: !root.backend.updating && !root.backend.busy
                        onClicked: root.backend.updateSoftware()
                    }
                }
            }
        }
    }

    component Toggle: Switch {
        id: toggle
        implicitWidth: 48
        implicitHeight: Theme.controlHeight

        indicator: Rectangle {
            width: 42
            height: 24
            anchors.centerIn: parent
            radius: 12
            color: toggle.checked ? Theme.accent : Theme.fill
            border.width: 1
            border.color: toggle.visualFocus ? Theme.accent : Theme.alpha(Theme.textFaint, 0.65)

            Rectangle {
                anchors.verticalCenter: parent.verticalCenter
                x: toggle.checked ? parent.width - width - 4 : 4
                width: 16
                height: 16
                radius: 8
                color: toggle.checked ? Theme.accentText : Theme.textFaint
            }
        }
    }

    component SectionHeading: Text {
        Layout.fillWidth: true
        Layout.topMargin: 4
        color: Theme.text
        font.pixelSize: Theme.sizeHeading
        font.weight: Font.DemiBold
    }

    component NumberSetting: RowLayout {
        id: number
        required property string title
        required property string description
        property int minimum: 0
        required property int maximum
        property alias text: field.text
        readonly property alias acceptableInput: field.acceptableInput
        Layout.fillWidth: true
        spacing: 16

        SettingLabel {
            title: number.title
            description: number.description
        }

        Field {
            id: field
            Layout.preferredWidth: 80
            Accessible.name: number.title
            validator: IntValidator { bottom: number.minimum; top: number.maximum; locale: "C" }
            maximumLength: String(number.maximum).length
            inputMethodHints: Qt.ImhDigitsOnly
            onAccepted: root.save()
        }
    }

    component SettingLabel: ColumnLayout {
        id: label
        required property string title
        required property string description
        Layout.fillWidth: true
        spacing: 4

        Text {
            Layout.fillWidth: true
            text: label.title
            color: Theme.text
            font.pixelSize: Theme.sizeBody
            font.weight: Font.DemiBold
        }
        Text {
            Layout.fillWidth: true
            text: label.description
            color: Theme.textDim
            font.pixelSize: Theme.sizeCaption
            wrapMode: Text.Wrap
        }
    }

    component Divider: Rectangle {
        Layout.fillWidth: true
        implicitHeight: 1
        color: Theme.border
    }
}
