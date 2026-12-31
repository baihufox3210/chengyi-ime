import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import ChengyiManager

// The title stays fixed while the cards below it scroll when needed.
Item {
    id: root

    property alias title: header.title
    property alias actions: header.actions
    property alias contentEnabled: viewport.enabled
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
        Item {
            id: viewport
            Layout.fillWidth: true
            Layout.fillHeight: true

            Flickable {
                id: flick
                anchors.fill: parent
                contentWidth: width
                contentHeight: body.height
                clip: true
                boundsBehavior: Flickable.StopAtBounds

                // Keep the scrollbar in the gutter, clear of the cards.
                ScrollBar.vertical: ScrollBar {
                    parent: viewport
                    anchors.top: flick.top
                    anchors.bottom: flick.bottom
                    anchors.left: flick.right
                    anchors.leftMargin: 6
                }

                ColumnLayout {
                    id: body
                    width: flick.width
                    height: implicitHeight
                    spacing: Theme.gap
                }
            }
        }
    }
}
