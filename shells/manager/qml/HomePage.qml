pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import ChengyiManager

// Dashboard. Cards in a row share a height; rows are only as tall as their content.
Item {
    id: root

    required property Backend backend
    required property Models models
    required property SettingsWriter writer

    signal pageRequested(int index)

    readonly property int manualWords: root.backend.words.filter(w => w.manual).length
    readonly property var topWords: root.backend.words.filter(w => !w.manual)
        .sort((a, b) => b.count - a.count).slice(0, 8)

    function pluginSum(key) {
        return root.backend.plugins.reduce((sum, plugin) => sum + plugin[key], 0)
    }

    ModelState {
        id: modelState
        models: root.models
    }

    function activate() {
        root.writer.load()
        root.backend.refresh()
        root.backend.refreshPlugins()
        root.models.refresh()
    }

    // A grid cell. Every cell takes one equal column.
    component Cell: Panel {
        verticalPad: 18
        spacing: 6
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.preferredWidth: 1
        Layout.minimumWidth: 0
    }

    component Heading: RowLayout {
        id: heading
        property string title: ""
        property string action: ""
        signal triggered()

        Layout.fillWidth: true
        Layout.preferredHeight: 24
        Layout.bottomMargin: 26 - (parent ? parent.spacing : 0)
        spacing: 8

        CardTitle {
            Layout.fillWidth: true
            text: heading.title
            elide: Text.ElideRight
        }
        Btn {
            visible: heading.action.length > 0
            tone: "ghost"
            text: heading.action
            implicitHeight: 24
            Accessible.name: heading.title + "：" + heading.action
            onClicked: heading.triggered()
        }
    }

    component Figure: Text {
        Layout.fillWidth: true
        Layout.preferredHeight: 24
        verticalAlignment: Text.AlignVCenter
        color: Theme.text
        font.pixelSize: 22
        font.weight: Font.DemiBold
        font.features: { "tnum": 1 }
        textFormat: Text.PlainText
        elide: Text.ElideRight
    }

    component Note: GroupLabel {
        Layout.fillWidth: true
        textFormat: Text.PlainText
    }

    PageFrame {
        anchors.fill: parent
        title: "首頁"

        ScrollColumn {
            GridLayout {
                id: grid
                Layout.fillWidth: true
                Layout.fillHeight: false
                columns: width >= 840 ? 3 : 1
                columnSpacing: Theme.gap
                rowSpacing: Theme.gap

                Cell {
                    Heading {
                        title: "個人詞庫"
                        action: "管理"
                        onTriggered: root.pageRequested(1)
                    }
                    Figure { text: root.backend.connected ? root.backend.total + " 詞" : "—" }
                    Note {
                        text: root.backend.connected
                            ? "手動新增 " + root.manualWords + "，自動學到 " + (root.backend.words.length - root.manualWords)
                            : "無法連線到輸入法服務"
                    }
                }

                Cell {
                    Heading {
                        title: "語言模型"
                        action: "管理"
                        onTriggered: root.pageRequested(2)
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 24
                        spacing: 8

                        Rectangle {
                            implicitWidth: 8
                            implicitHeight: 8
                            radius: 4
                            color: modelState.stateColor
                        }
                        Text {
                            Layout.fillWidth: true
                            text: modelState.stateText
                            color: Theme.text
                            font.pixelSize: Theme.sizeBody
                            elide: Text.ElideRight
                        }
                        Text {
                            visible: root.models.connected && root.models.state === 2 && root.models.device.length > 0
                            text: root.models.device
                            color: Theme.accent
                            font.pixelSize: Theme.sizeCaption
                            font.weight: Font.DemiBold
                        }
                    }
                    ModelPicker {
                        implicitHeight: 30
                        Layout.fillWidth: true
                        models: root.models
                        canSwitch: modelState.canSwitch
                    }
                    Note {
                        visible: root.models.local.length === 0
                        text: "沒有本機模型，請到「模型」頁下載。"
                    }
                    Note {
                        visible: root.models.locked && root.models.state !== 0
                        text: "模型由 --model 或 IME_LLAMA_MODEL 指定，無法在這裡切換。"
                    }
                    Note {
                        visible: root.models.error.length > 0
                        text: root.models.error
                        color: Theme.danger
                    }
                }

                Cell {
                    Heading {
                        title: "外掛"
                        action: "管理"
                        onTriggered: root.pageRequested(3)
                    }
                    Figure { text: root.backend.pluginsAvailable ? root.backend.plugins.length + " 個" : "—" }
                    Note {
                        text: root.backend.pluginsAvailable
                            ? "詞彙 " + root.pluginSum("words") + "，片語 " + root.pluginSum("phrases")
                              + "，符號與巨集 " + root.pluginSum("abbrevs")
                            : "無法讀取外掛清單"
                    }
                }

                Cell {
                    spacing: 14

                    Heading {
                        title: "最常用的詞"
                        action: "全部詞彙"
                        onTriggered: root.pageRequested(1)
                    }
                    Note {
                        visible: root.topWords.length === 0
                        text: "打字時選字組成新詞，就會出現在這裡。"
                    }
                    Repeater {
                        model: root.topWords

                        delegate: RowLayout {
                            id: word
                            required property var modelData

                            Layout.fillWidth: true
                            spacing: 12

                            Text {
                                Layout.fillWidth: true
                                text: word.modelData.text
                                textFormat: Text.PlainText
                                color: Theme.text
                                font.pixelSize: 15
                                elide: Text.ElideRight
                            }
                            Text {
                                text: word.modelData.count + " 次"
                                color: Theme.textDim
                                font.pixelSize: Theme.sizeCaption
                                font.features: { "tnum": 1 }
                            }
                        }
                    }
                }

                Cell {
                    enabled: root.writer.ready
                    spacing: 14

                    Heading { title: "快速開關" }
                    ToggleRow {
                        title: "聲調容錯"
                        stored: root.backend.wrongTones
                        onRequested: value => root.writer.save({ wrongTones: value })
                    }
                    Divider {}
                    ToggleRow {
                        title: "按鍵容錯"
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
                        description: "關閉後保留已有的紀錄。"
                        stored: root.backend.history
                        onRequested: value => root.writer.save({ history: value })
                    }
                }

                Cell {
                    Heading { title: "快速新增詞彙" }
                    WordAddForm {
                        Layout.fillWidth: true
                        backend: root.backend
                    }
                }
            }
            Item { Layout.fillHeight: true }
        }
    }
}
