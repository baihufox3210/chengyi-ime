import QtQuick
import QtQuick.Layouts
import ChengyiManager

// A bordered surface whose children are stacked vertically with the standard padding.
Card {
    id: root

    default property alias content: column.data
    property alias spacing: column.spacing
    property int verticalPad: Theme.pad

    implicitHeight: column.implicitHeight + 2 * root.verticalPad

    ColumnLayout {
        id: column
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: Theme.pad
        anchors.topMargin: root.verticalPad
        spacing: 14
    }
}
