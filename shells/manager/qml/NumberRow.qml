pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import ChengyiManager

// Commits on editingFinished (Enter or focus loss) when the input is valid and changed.
// Otherwise the field returns to the stored value.
RowLayout {
    id: root

    required property string title
    property string description: ""
    required property int stored
    property int minimum: 0
    required property int maximum

    signal requested(int value)

    readonly property string storedText: String(root.stored)

    Layout.fillWidth: true
    spacing: 16

    SettingLabel {
        title: root.title
        description: root.description
    }

    Field {
        id: field
        Layout.preferredWidth: 88
        Layout.alignment: Qt.AlignVCenter
        text: root.storedText
        validator: IntValidator { bottom: root.minimum; top: root.maximum; locale: "C" }
        maximumLength: String(root.maximum).length
        inputMethodHints: Qt.ImhDigitsOnly
        Accessible.name: root.title
        Accessible.description: root.description

        onEditingFinished: {
            if (acceptableInput && text !== root.storedText)
                root.requested(Number(text))
            text = Qt.binding(() => root.storedText)
        }
    }
}
