pragma ComponentBehavior: Bound
import QtQuick
import ChengyiManager
import QtQuick.Controls.Basic
import QtQuick.Layouts

Item {
    id: root

    required property Backend backend

    readonly property bool available: backend.pluginsAvailable
    readonly property int pluginCount: backend.plugins.length

    function activate() { backend.refreshPlugins() }

    ColumnLayout {
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.topMargin: Theme.gutter
        anchors.bottomMargin: Theme.gutter
        width: Math.min(parent.width - 2 * Theme.gutter, 820)
        spacing: 16

        PageHeader {
            Layout.fillWidth: true
            title: "外掛"
            subtitle: root.available ? "已載入 %1 個外掛".arg(root.pluginCount) : ""

            Btn {
                iconName: "refresh"
                tone: "ghost"
                ToolTip.text: "重新整理外掛清單"
                onClicked: root.activate()
            }
            Btn {
                text: "開啟外掛資料夾"
                iconName: "folder"
                tone: "primary"
                onClicked: root.backend.openPluginFolder()
            }
        }

        ListView {
            id: plugins
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: count > 0
            clip: true
            spacing: 12
            boundsBehavior: Flickable.StopAtBounds
            model: root.backend.plugins
            ScrollBar.vertical: ScrollBar {}

            delegate: Card {
                id: card

                required property var modelData

                readonly property string counts: "詞彙 %1 · 片語 %2 · 符號與巨集 %3"
                    .arg(modelData.words).arg(modelData.phrases).arg(modelData.abbrevs)

                width: ListView.view.width
                height: details.implicitHeight + 2 * Theme.pad
                Accessible.role: Accessible.ListItem
                Accessible.name: modelData.name
                Accessible.description: modelData.description ? modelData.description + "\n" + counts : counts

                ColumnLayout {
                    id: details
                    anchors.top: parent.top
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.margins: Theme.pad
                    spacing: 14

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 12

                        IconTile {
                            Layout.alignment: Qt.AlignTop
                            glyph: "plugins"
                        }

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 4

                            Text {
                                Layout.fillWidth: true
                                text: card.modelData.name
                                textFormat: Text.PlainText
                                color: Theme.text
                                font.pixelSize: Theme.sizeHeading + 2
                                font.weight: Font.DemiBold
                                wrapMode: Text.Wrap
                            }
                            Text {
                                Layout.fillWidth: true
                                visible: text.length > 0
                                text: card.modelData.description
                                textFormat: Text.PlainText
                                color: Theme.textDim
                                font.pixelSize: Theme.sizeBody
                                wrapMode: Text.Wrap
                            }
                        }
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: metrics.implicitHeight + 16
                        radius: Theme.radius
                        color: Theme.fill

                        RowLayout {
                            id: metrics
                            anchors.fill: parent
                            anchors.margins: 8
                            spacing: 0

                            Metric { label: "詞彙"; count: card.modelData.words }
                            Metric { label: "片語"; count: card.modelData.phrases; separator: true }
                            Metric { label: "符號與巨集"; count: card.modelData.abbrevs; separator: true }
                        }
                    }
                }
            }
        }

        Card {
            id: status
            Layout.fillWidth: true
            Layout.preferredHeight: statusContent.implicitHeight + 48
            visible: plugins.count === 0

            readonly property string heading: root.available ? "尚未載入外掛" : "無法讀取外掛清單"
            readonly property string message: root.available
                ? "將含有 plugin.conf 的外掛放進外掛資料夾。"
                : root.backend.pluginsError || "請確認輸入法服務正在執行，再重新整理。"

            Accessible.role: Accessible.StaticText
            Accessible.name: heading
            Accessible.description: message

            ColumnLayout {
                id: statusContent
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                anchors.margins: Theme.pad
                spacing: 8

                IconTile {
                    Layout.alignment: Qt.AlignHCenter
                    glyph: root.available ? "plugins" : "alert"
                    tint: root.available ? Theme.accent : Theme.danger
                }
                Text {
                    Layout.fillWidth: true
                    text: status.heading
                    color: Theme.text
                    font.pixelSize: Theme.sizeHeading
                    font.weight: Font.DemiBold
                    horizontalAlignment: Text.AlignHCenter
                }
                Text {
                    Layout.fillWidth: true
                    text: status.message
                    textFormat: Text.PlainText
                    color: Theme.textDim
                    font.pixelSize: Theme.sizeBody
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                }
            }
        }

        Item {
            Layout.fillHeight: true
            visible: !plugins.visible
        }

        Rectangle {
            Layout.fillWidth: true
            visible: root.available
            implicitHeight: 1
            color: Theme.border
        }

        Text {
            Layout.fillWidth: true
            visible: root.available
            text: "新增或修改外掛後，重啟輸入法服務以載入。"
            color: Theme.textDim
            font.pixelSize: Theme.sizeCaption
            wrapMode: Text.Wrap
        }
    }

    component IconTile: Rectangle {
        id: tile
        required property string glyph
        property color tint: Theme.accent
        implicitWidth: 40
        implicitHeight: 40
        radius: Theme.radius
        color: Theme.alpha(tint, Theme.dark ? 0.16 : 0.10)

        Icon {
            anchors.centerIn: parent
            name: tile.glyph
            size: 21
            color: tile.tint
        }
    }

    component Metric: Item {
        id: metric
        required property string label
        required property int count
        property bool separator: false
        Layout.fillWidth: true
        implicitHeight: value.implicitHeight

        Rectangle {
            anchors.left: parent.left
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            anchors.margins: 4
            width: 1
            visible: metric.separator
            color: Theme.border
        }

        ColumnLayout {
            id: value
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.margins: 8
            spacing: 2

            Text {
                Layout.fillWidth: true
                text: metric.count.toLocaleString(Qt.locale(), "f", 0)
                color: metric.count > 0 ? Theme.accent : Theme.textDim
                font.pixelSize: Theme.sizeHeading + 2
                font.weight: Font.DemiBold
                horizontalAlignment: Text.AlignHCenter
                elide: Text.ElideRight
            }
            Text {
                Layout.fillWidth: true
                text: metric.label
                color: Theme.textDim
                font.pixelSize: Theme.sizeCaption
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
            }
        }
    }
}
