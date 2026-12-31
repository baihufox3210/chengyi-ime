import QtQuick
import ChengyiManager
import QtQuick.Controls.Basic
import QtQuick.Layouts

Sheet {
    id: root

    property string message: ""
    property string confirmText: "確定"
    signal confirmed

    width: Math.min(440, Overlay.overlay ? Overlay.overlay.width - 32 : 440)
    onOpened: cancel.forceActiveFocus()

    contentItem: ColumnLayout {
        spacing: 12

        RowLayout {
            Layout.fillWidth: true
            spacing: 12

            Rectangle {
                implicitWidth: 34
                implicitHeight: 34
                radius: 9
                color: Theme.dangerSoft
                Icon {
                    anchors.centerIn: parent
                    name: "alert"
                    size: 18
                    color: Theme.danger
                }
            }
            Text {
                Layout.fillWidth: true
                text: root.title
                color: Theme.text
                font.pixelSize: 18
                font.weight: Font.DemiBold
                wrapMode: Text.Wrap
                Accessible.role: Accessible.Heading
                Accessible.name: text
            }
        }

        Text {
            Layout.fillWidth: true
            text: root.message
            color: Theme.textDim
            font.pixelSize: Theme.sizeBody
            lineHeight: 1.4
            wrapMode: Text.Wrap
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.topMargin: 8
            spacing: 10
            Item { Layout.fillWidth: true }
            Btn {
                id: cancel
                text: "取消"
                onClicked: root.close()
            }
            Btn {
                text: root.confirmText
                tone: "dangerSolid"
                onClicked: { root.close(); root.confirmed() }
            }
        }
    }
}
