import QtQuick
import QtQuick.Layouts
import ChengyiManager

ColumnLayout {
    id: root

    required property string title
    property string description: ""

    Layout.fillWidth: true
    spacing: 3

    Text {
        Layout.fillWidth: true
        text: root.title
        color: Theme.text
        font.pixelSize: Theme.sizeBody
        font.weight: Font.Medium
        wrapMode: Text.Wrap
    }
    Text {
        Layout.fillWidth: true
        visible: text.length > 0
        text: root.description
        color: Theme.textDim
        font.pixelSize: Theme.sizeCaption
        wrapMode: Text.Wrap
    }
}
