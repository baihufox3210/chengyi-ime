pragma ComponentBehavior: Bound
import QtQuick
import ChengyiManager
import QtQuick.Controls.Basic
import QtQuick.Layouts

Item {
    id: root

    required property Models models

    readonly property bool downloading: root.models.downloading.length > 0

    ModelState {
        id: modelState
        models: root.models
    }

    function activate() {
        root.models.refresh()
    }

    function megabytes(bytes) {
        return Math.round(bytes / 1000000) + " MB"
    }

    function transferRate(bytesPerSecond) {
        if (bytesPerSecond >= 1000000)
            return (bytesPerSecond / 1000000).toFixed(1) + " MB/s"
        return Math.round(bytesPerSecond / 1000) + " KB/s"
    }

    function transferText() {
        if (root.models.progress >= 1) return "驗證及儲存中…"
        const percent = Math.floor(root.models.progress * 100) + "%"
        const progress = root.models.downloadAttempt > 1 ? "重試中 " + percent : percent
        return root.models.downloadSpeed > 0
            ? progress + " · " + root.transferRate(root.models.downloadSpeed) : progress
    }

    component Track: Item {
        property real value: 0
        property bool running: false
        implicitHeight: 4
        clip: true

        Rectangle {
            anchors.fill: parent
            radius: 2
            color: Theme.fill
        }
        Rectangle {
            visible: !parent.running
            width: parent.width * Math.max(0, Math.min(1, parent.value))
            height: parent.height
            radius: 2
            color: Theme.accent
            Behavior on width { NumberAnimation { duration: 200 } }
        }
        Rectangle {
            id: sweep
            visible: parent.running
            width: parent.width * 0.3
            height: parent.height
            radius: 2
            color: Theme.accent
            NumberAnimation on x {
                running: sweep.visible
                loops: Animation.Infinite
                from: -sweep.width
                to: sweep.parent.width
                duration: 1100
                easing.type: Easing.InOutQuad
            }
        }
    }

    component Radio: Rectangle {
        property bool on: false
        implicitWidth: 18
        implicitHeight: 18
        radius: 9
        color: on ? Theme.accent : "transparent"
        border.width: on ? 0 : 1.5
        border.color: Theme.textFaint

        Rectangle {
            anchors.centerIn: parent
            width: 7
            height: 7
            radius: 3.5
            color: Theme.accentText
            visible: parent.on
        }
    }

    PageFrame {
        anchors.fill: parent
        title: "模型"
        actions: [
            Btn {
                tone: "ghost"
                iconName: "refresh"
                ToolTip.text: "重新整理"
                onClicked: root.models.refresh()
            },
            Btn {
                text: "開啟資料夾"
                iconName: "folder"
                tone: "ghost"
                onClicked: root.models.openFolder()
            },
            Btn {
                text: root.downloading ? "下載中 " + Math.floor(root.models.progress * 100) + "%" : "下載模型"
                iconName: "download"
                tone: "primary"
                onClicked: downloadDialog.open()
            }
        ]

        Card {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: Math.min(160, Layout.preferredHeight)
            Layout.preferredHeight: localList.count > 0 ? localList.contentHeight + 12 : 160
            Layout.maximumHeight: Layout.preferredHeight
            clip: true

            ListView {
                id: localList
                anchors.fill: parent
                anchors.margins: 6
                clip: true
                model: root.models.local
                boundsBehavior: Flickable.StopAtBounds
                ScrollBar.vertical: ScrollBar {}

                delegate: Item {
                    id: localRow
                    required property var modelData
                    required property int index
                    readonly property bool pickable: modelState.canSwitch && !localRow.modelData.active
                        && !localRow.modelData.wrongSize
                    width: ListView.view.width
                    height: 62

                    HoverHandler {
                        id: hover
                        cursorShape: localRow.pickable ? Qt.PointingHandCursor : Qt.ArrowCursor
                    }
                    TapHandler {
                        enabled: localRow.pickable
                        onTapped: root.models.use(localRow.modelData.path)
                    }

                    Rectangle {
                        anchors.fill: parent
                        anchors.leftMargin: 2
                        anchors.rightMargin: 2
                        radius: Theme.radius
                        color: hover.hovered && localRow.pickable ? Theme.surfaceHover : "transparent"
                    }

                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: Theme.pad - 6
                        anchors.rightMargin: Theme.pad - 6
                        spacing: 14

                        Radio { on: localRow.modelData.active }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 2
                            Text {
                                Layout.fillWidth: true
                                text: localRow.modelData.name
                                color: Theme.text
                                font.pixelSize: 15
                                font.weight: Font.Medium
                                elide: Text.ElideRight
                            }
                            Text {
                                Layout.fillWidth: true
                                text: localRow.modelData.file + "，" + root.megabytes(localRow.modelData.size)
                                    + "，" + (localRow.modelData.system ? "系統內建" : "個人")
                                color: localRow.modelData.wrongSize ? Theme.danger : Theme.textDim
                                font.pixelSize: Theme.sizeCaption
                                elide: Text.ElideMiddle
                            }
                        }
                        Btn {
                            visible: !localRow.modelData.active
                            text: "使用"
                            implicitHeight: 30
                            enabled: localRow.pickable
                            onClicked: root.models.use(localRow.modelData.path)
                        }
                        Btn {
                            visible: !localRow.modelData.system && !localRow.modelData.active
                            enabled: root.models.connected && !modelState.busy
                            iconName: "trash"
                            tone: "danger"
                            implicitHeight: 30
                            ToolTip.text: "刪除"
                            onClicked: {
                                removeDialog.path = localRow.modelData.path
                                removeDialog.name = localRow.modelData.name
                                removeDialog.open()
                            }
                        }
                    }
                }
            }

            Text {
                anchors.centerIn: parent
                visible: root.models.local.length === 0
                text: "找不到任何 .gguf 模型，按「下載模型」取得"
                color: Theme.textDim
                font.pixelSize: 13
            }
        }

        Panel {
            Layout.fillWidth: true

            RowLayout {
                Layout.fillWidth: true
                spacing: 8

                Rectangle {
                    id: dot
                    Layout.alignment: Qt.AlignVCenter
                    implicitWidth: 8
                    implicitHeight: 8
                    radius: 4
                    color: modelState.stateColor
                    SequentialAnimation on opacity {
                        running: modelState.busy
                        loops: Animation.Infinite
                        onRunningChanged: if (!running) dot.opacity = 1
                        NumberAnimation { to: 0.3; duration: 600; easing.type: Easing.InOutSine }
                        NumberAnimation { to: 1; duration: 600; easing.type: Easing.InOutSine }
                    }
                }
                Text {
                    Layout.fillWidth: true
                    text: (root.models.activeName.length > 0 ? root.models.activeName : "沒有語言模型")
                        + "　" + modelState.stateText
                    color: Theme.text
                    font.pixelSize: 13
                    font.weight: Font.Medium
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
            Track {
                Layout.fillWidth: true
                visible: modelState.busy
                running: true
            }
            Text {
                Layout.fillWidth: true
                visible: root.models.error.length > 0
                text: root.models.error
                color: Theme.danger
                font.pixelSize: Theme.sizeCaption
                wrapMode: Text.Wrap
            }
            Text {
                Layout.fillWidth: true
                visible: root.models.locked && root.models.state !== 0
                text: "模型由 --model 或 IME_LLAMA_MODEL 指定，無法在這裡切換。"
                color: Theme.textDim
                font.pixelSize: Theme.sizeCaption
                wrapMode: Text.Wrap
            }
        }

        Item {
            Layout.fillHeight: true
            Layout.preferredHeight: 0
        }
    }

    Sheet {
        id: downloadDialog
        width: Math.min(520, Overlay.overlay ? Overlay.overlay.width - 48 : 520)

        contentItem: ColumnLayout {
            spacing: 0

            RowLayout {
                Layout.fillWidth: true
                Text {
                    Layout.fillWidth: true
                    text: "下載模型"
                    color: Theme.text
                    font.pixelSize: 17
                    font.weight: Font.DemiBold
                }
                Btn {
                    tone: "ghost"
                    iconName: "close"
                    implicitHeight: 30
                    ToolTip.text: "關閉"
                    onClicked: downloadDialog.close()
                }
            }
            Card {
                Layout.fillWidth: true
                Layout.topMargin: 16
                implicitHeight: catalogList.implicitHeight
                color: Theme.dark ? Theme.surface : Theme.bg

                ColumnLayout {
                    id: catalogList
                    width: parent.width
                    spacing: 0

                    Repeater {
                        model: root.models.catalog
                        delegate: Item {
                            id: remoteRow
                            required property var modelData
                            required property int index
                            readonly property bool active: root.models.downloading === remoteRow.modelData.file
                            readonly property bool failed: root.models.retryFile === remoteRow.modelData.file
                            Layout.fillWidth: true
                            implicitHeight: remoteColumn.implicitHeight + 26

                            ColumnLayout {
                                id: remoteColumn
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.verticalCenter: parent.verticalCenter
                                anchors.leftMargin: 16
                                anchors.rightMargin: 12
                                spacing: 10

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 12

                                    ColumnLayout {
                                        Layout.fillWidth: true
                                        spacing: 2
                                        Text {
                                            Layout.fillWidth: true
                                            text: remoteRow.modelData.title
                                            color: Theme.text
                                            font.pixelSize: 14
                                            font.weight: Font.Medium
                                            elide: Text.ElideRight
                                        }
                                        Text {
                                            Layout.fillWidth: true
                                            text: root.megabytes(remoteRow.modelData.size) + "，" + remoteRow.modelData.detail
                                            color: Theme.textDim
                                            font.pixelSize: Theme.sizeCaption
                                            elide: Text.ElideRight
                                        }
                                    }
                                    Btn {
                                        visible: remoteRow.active
                                        text: "取消"
                                        implicitHeight: 30
                                        onClicked: root.models.cancelDownload()
                                    }
                                    RowLayout {
                                        visible: !remoteRow.active && remoteRow.modelData.installed &&
                                                 !remoteRow.modelData.wrongSize
                                        spacing: 4
                                        Icon {
                                            name: "check"
                                            size: 14
                                            weight: 1.6
                                            color: Theme.accent
                                        }
                                        Text {
                                            text: "已在本機"
                                            color: Theme.textDim
                                            font.pixelSize: Theme.sizeCaption
                                        }
                                    }
                                    Btn {
                                        visible: !remoteRow.active && (!remoteRow.modelData.installed ||
                                                                      remoteRow.modelData.replaceable)
                                        text: remoteRow.failed ? "重試" :
                                              remoteRow.modelData.wrongSize ? "修復" :
                                              remoteRow.modelData.personal ? "重新下載" : "下載"
                                        iconName: "download"
                                        implicitHeight: 30
                                        enabled: !root.downloading && (!remoteRow.modelData.personal ||
                                                 (remoteRow.modelData.replaceable && root.models.connected && !modelState.busy))
                                        onClicked: {
                                            if (remoteRow.modelData.personal) {
                                                replaceDialog.file = remoteRow.modelData.file
                                                replaceDialog.name = remoteRow.modelData.title
                                                replaceDialog.open()
                                            } else {
                                                root.models.download(remoteRow.modelData.file)
                                            }
                                        }
                                    }
                                }
                                Text {
                                    Layout.fillWidth: true
                                    visible: remoteRow.active
                                    text: root.transferText()
                                    color: Theme.textDim
                                    font.pixelSize: Theme.sizeCaption
                                    font.features: { "tnum": 1 }
                                }
                                Track {
                                    Layout.fillWidth: true
                                    visible: remoteRow.active
                                    value: root.models.progress
                                }
                                Text {
                                    Layout.fillWidth: true
                                    visible: remoteRow.failed
                                    text: visible ? root.models.downloadError : ""
                                    color: Theme.danger
                                    font.pixelSize: Theme.sizeCaption
                                    wrapMode: Text.Wrap
                                }
                            }

                            Rectangle {
                                anchors.bottom: parent.bottom
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.leftMargin: 16
                                height: 1
                                color: Theme.separator
                                visible: remoteRow.index < root.models.catalog.length - 1
                            }
                        }
                    }
                }
            }
        }
    }

    ConfirmDialog {
        id: replaceDialog
        property string file: ""
        property string name: ""
        title: "重新下載「" + name + "」？"
        message: "下載並驗證完成後，會取代個人資料夾中同名的模型檔。"
        confirmText: "重新下載"
        onConfirmed: root.models.download(replaceDialog.file, true)
    }

    ConfirmDialog {
        id: removeDialog
        property string path: ""
        property string name: ""
        title: "刪除「" + name + "」？"
        message: "模型檔會從個人資料夾刪除，之後需要時可以再下載。"
        confirmText: "刪除"
        onConfirmed: root.models.remove(path)
    }
}
