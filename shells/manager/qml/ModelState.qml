pragma ComponentBehavior: Bound
import QtQuick
import ChengyiManager

// Shared state text and colour for the language model (used by 首頁 and 模型).
QtObject {
    id: root

    required property Models models

    readonly property bool busy: root.models.pending || root.models.state === 1
    readonly property bool canSwitch: root.models.connected && !root.models.locked
        && root.models.state !== 0 && !root.busy

    readonly property string stateText: {
        if (!root.models.connected) return "無法連線到輸入法服務"
        switch (root.models.state) {
        case 0: return "已用 --no-llm 停用"
        case 1: return "載入中…"
        case 2: return "使用中"
        case 3: return "閒置中，打字時自動載入"
        default: return "未載入"
        }
    }

    readonly property color stateColor: {
        if (!root.models.connected) return Theme.danger
        switch (root.models.state) {
        case 1: return Theme.warning
        case 2: return Theme.success
        case 4: return Theme.danger
        default: return Theme.idle
        }
    }
}
