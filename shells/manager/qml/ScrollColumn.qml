import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import ChengyiManager

// Scrolling card stack. The scroll bar sits in the page gutter so it never narrows or
// covers the cards. The column is at least as tall as the viewport.
Item {
    id: root

    default property alias content: column.data

    Layout.fillWidth: true
    Layout.fillHeight: true

    Flickable {
        id: flick
        anchors.fill: parent
        contentWidth: width
        contentHeight: column.height
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {
            parent: root
            anchors.top: flick.top
            anchors.bottom: flick.bottom
            anchors.left: flick.right
            anchors.leftMargin: 6
        }

        ColumnLayout {
            id: column
            width: flick.width
            height: Math.max(implicitHeight, flick.height)
            spacing: Theme.gap
        }
    }
}
