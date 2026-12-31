import QtQuick
import QtQuick.Layouts
import ChengyiManager

// Common page geometry: the full width of the page area inside equal gutters, with
// the title row at the top. Children are stacked under the title.
Item {
    id: root

    property alias title: header.title
    property alias actions: header.actions
    default property alias content: body.data

    ColumnLayout {
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.gutter
        anchors.rightMargin: Theme.gutter
        anchors.topMargin: Theme.gutter
        anchors.bottomMargin: Theme.gutter
        spacing: Theme.gap

        PageHeader {
            id: header
            Layout.fillWidth: true
            Layout.bottomMargin: 8
        }
        ColumnLayout {
            id: body
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: Theme.gap
        }
    }
}
