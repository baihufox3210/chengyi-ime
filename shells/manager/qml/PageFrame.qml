import QtQuick
import QtQuick.Layouts
import ChengyiManager

// Common page geometry: a centred column of fixed width (narrower only when the
// window is too small for it), the title row at the top and
// equal gutters above and below. Children are stacked under the title.
Item {
    id: root

    property alias title: header.title
    property alias actions: header.actions
    default property alias content: body.data

    ColumnLayout {
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.topMargin: Theme.gutter
        anchors.bottomMargin: Theme.gutter
        width: Math.min(Theme.columnWidth, root.width - 2 * Theme.gutter)
        spacing: Theme.gap

        PageHeader {
            id: header
            Layout.fillWidth: true
        }
        ColumnLayout {
            id: body
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: Theme.gap
        }
    }
}
