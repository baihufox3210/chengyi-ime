import QtQuick
import QtQuick.Layouts
import ChengyiManager

// Fixed height, so the first card starts at the same position on every page.
Item {
    id: header

    property string title: ""
    property alias actions: actionRow.data

    implicitHeight: Theme.controlHeight

    RowLayout {
        anchors.fill: parent
        spacing: 12

        Text {
            Layout.fillWidth: true
            text: header.title
            color: Theme.text
            font.pixelSize: Theme.sizeTitle
            font.weight: Font.DemiBold
            elide: Text.ElideRight
        }
        RowLayout {
            id: actionRow
            spacing: 8
        }
    }
}
