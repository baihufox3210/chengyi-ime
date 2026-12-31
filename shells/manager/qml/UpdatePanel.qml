pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import ChengyiManager

// The only update surface in the app. It lives at the bottom of the sidebar and never
// changes the current page.
ColumnLayout {
    id: root

    required property Backend backend

    readonly property bool hasUpdate: root.backend.availableVersion.length > 0
    readonly property bool showPrimary: root.backend.reloadPending || root.hasUpdate || root.backend.updating
    readonly property bool canAct: !root.backend.updating && !root.backend.busy
        && (root.backend.reloadPending || !root.backend.checkingUpdate)
    readonly property bool captionIsError: !root.backend.updating && !root.backend.reloadPending
        && root.backend.updateCheckError.length > 0
    readonly property string caption: {
        if (root.backend.updating || root.backend.reloadPending) return root.backend.updateStatus
        if (root.backend.updateCheckError.length > 0) return root.backend.updateCheckError
        if (root.backend.updateStatus.length > 0) return root.backend.updateStatus
        if (Qt.platform.os === "windows" && !root.hasUpdate && !root.backend.checkingUpdate)
            return "請到發布頁下載最新的 Windows 預覽版。"
        if (!root.hasUpdate && !root.backend.checkingUpdate && root.backend.installedVersion.length > 0)
            return "已是最新版本。"
        return ""
    }

    Layout.fillWidth: true
    spacing: 8

    Btn {
        Layout.fillWidth: true
        visible: Qt.platform.os === "windows" && !root.showPrimary
        text: "下載 Windows 預覽版"
        iconName: "download"
        onClicked: Qt.openUrlExternally("https://github.com/baihufox3210/chengyi-ime/releases")
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: 6
        visible: !root.showPrimary

        Text {
            Layout.fillWidth: true
            visible: root.backend.installedVersion.length > 0
            text: "版本 " + root.backend.installedVersion
            color: Theme.textDim
            font.pixelSize: Theme.sizeCaption
            elide: Text.ElideRight
        }
        Item {
            Layout.fillWidth: true
            visible: root.backend.installedVersion.length === 0
        }
        Btn {
            text: root.backend.checkingUpdate ? "正在檢查…"
                : Qt.platform.os === "windows" ? "檢查正式版" : "檢查更新"
            implicitHeight: 26
            enabled: !root.backend.updating && !root.backend.busy && !root.backend.checkingUpdate
            onClicked: root.backend.checkForUpdates()
        }
    }

    Btn {
        Layout.fillWidth: true
        visible: root.showPrimary
        tone: "primary"
        iconName: "download"
        text: root.backend.updating ? "處理中…"
            : root.backend.reloadPending ? "重新載入輸入法"
            : "更新 " + root.backend.availableVersion
        enabled: root.canAct
        onClicked: {
            if (root.backend.reloadPending)
                root.backend.retryReload()
            else
                root.backend.updateSoftware()
        }
    }

    Text {
        Layout.fillWidth: true
        visible: text.length > 0
        text: root.caption
        color: root.captionIsError ? Theme.danger : Theme.textDim
        font.pixelSize: Theme.sizeCaption
        wrapMode: Text.Wrap
    }
}
