pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import ChengyiManager

// Shared "add word" row (首頁 and 詞彙). Only the instance that submitted clears its
// fields, and only if the user has not edited them since submitting.
GridLayout {
    id: root

    required property Backend backend

    property bool pending: false
    property string pendingWord: ""
    property string pendingZhuyin: ""

    // Stacks the fields when the form sits in a narrow card.
    columns: width < 440 ? 1 : 3
    columnSpacing: 8
    rowSpacing: 8

    function focusWord() {
        wordField.forceActiveFocus()
    }

    function submit() {
        const text = wordField.text.trim()
        if (text.length === 0) {
            wordField.forceActiveFocus()
            return
        }
        if (root.backend.busy || !root.backend.connected) return
        root.pending = true
        root.pendingWord = text
        root.pendingZhuyin = zhuyinField.text
        root.backend.addWord(zhuyinField.text, text)
    }

    Connections {
        target: root.backend
        function onWordAdded(zhuyin, text) {
            if (!root.pending || text !== root.pendingWord || zhuyin !== root.pendingZhuyin) return
            root.pending = false
            if (wordField.text.trim() !== text || zhuyinField.text !== zhuyin || wordField.composing) return
            wordField.clear()
            zhuyinField.clear()
            if (root.visible) wordField.forceActiveFocus()
        }
    }

    ImeInput {
        id: wordField
        Layout.fillWidth: true
        Layout.preferredWidth: 2
        Layout.minimumWidth: 120
        placeholderText: "詞，例如 王小明"
        onAccepted: root.submit()
    }
    ZhuyinField {
        id: zhuyinField
        Layout.fillWidth: true
        Layout.preferredWidth: 3
        Layout.minimumWidth: 120
        placeholderText: "注音（可留空）"
        Accessible.description: "一聲按空白鍵，留空使用最常用讀音"
        onAccepted: root.submit()
    }
    Btn {
        Layout.alignment: Qt.AlignRight
        text: "新增"
        iconName: "plus"
        tone: "primary"
        implicitHeight: Theme.controlHeight + 2
        enabled: !root.backend.busy && root.backend.connected && wordField.text.trim().length > 0
        onClicked: root.submit()
    }
}
