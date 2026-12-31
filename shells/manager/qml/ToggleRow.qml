pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import ChengyiManager

// `stored` is the value the backend holds. A click emits `requested`; the switch then
// re-binds to `stored`, so a failed save shows the real value again.
RowLayout {
    id: root

    required property string title
    property string description: ""
    required property bool stored

    signal requested(bool value)

    Layout.fillWidth: true
    spacing: 16

    SettingLabel {
        title: root.title
        description: root.description
    }

    Toggle {
        id: toggle
        Accessible.name: root.title
        Accessible.description: root.description
        checked: root.stored
        onToggled: {
            root.requested(toggle.checked)
            toggle.checked = Qt.binding(() => root.stored)
        }
    }
}
