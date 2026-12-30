import QtQuick
import QtQuick.Layouts
import ChengyiManager

// A bordered surface whose children are stacked vertically with the standard padding.
Card {
    id: root

    default property alias content: column.data

    implicitHeight: column.implicitHeight + 2 * Theme.pad

    ColumnLayout {
        id: column
        anchors.fill: parent
        anchors.margins: Theme.pad
        spacing: 14
    }
}
