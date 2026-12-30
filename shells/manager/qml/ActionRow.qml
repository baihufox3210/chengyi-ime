import QtQuick
import QtQuick.Layouts
import ChengyiManager

RowLayout {
    id: root

    required property string title
    property string description: ""
    required property string actionText
    property bool available: true

    signal activated()

    Layout.fillWidth: true
    spacing: 16

    SettingLabel {
        title: root.title
        description: root.description
    }
    Btn {
        Layout.alignment: Qt.AlignVCenter
        text: root.actionText
        tone: "dangerSolid"
        // One width, so the buttons share both edges.
        Layout.preferredWidth: 112
        iconName: "trash"
        enabled: root.available
        onClicked: root.activated()
    }
}
