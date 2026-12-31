pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import ChengyiManager

ColumnLayout {
    id: root

    required property string title
    property string description: ""
    required property string stored
    // [{ value, label }]
    property var options: []

    signal requested(string value)

    Layout.fillWidth: true
    spacing: 10

    SettingLabel {
        title: root.title
        description: root.description
    }
    Segmented {
        Layout.fillWidth: true
        options: root.options
        value: root.stored
        onSelected: value => root.requested(value)
    }
}
