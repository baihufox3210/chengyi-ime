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
        if (root.backend.updatesSupported && !root.hasUpdate && !root.backend.checkingUpdate && root.backend.installedVersion.length > 0)
            return "已是最新版本。"
        return ""
    }

    Layout.fillWidth: true
    spacing: 8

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
            visible: root.backend.updatesSupported
            text: root.backend.checkingUpdate ? "正在檢查…" : "檢查更新"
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
