pragma ComponentBehavior: Bound
import QtQuick
import ChengyiManager

// Segmented choice. options: [{ value, label, icon? }]. `label` is always used as the
// accessible name; with iconOnly only the icon is drawn.
Rectangle {
    id: root

    property var options: []
    property string value: ""
    property bool iconOnly: false
    readonly property int currentIndex: Math.max(0, options.findIndex(o => o.value === value))

    signal selected(string value)

    implicitHeight: 32
    radius: Theme.radius
    color: Theme.fill

    Rectangle {
        y: 2
        height: root.height - 4
        width: (root.width - 4) / Math.max(1, root.options.length)
        x: 2 + root.currentIndex * width
        radius: Theme.radius - 2
        color: Theme.dark ? Theme.fillHover : Theme.surface
        border.width: Theme.dark ? 0 : 1
        border.color: Theme.border

        Behavior on x { NumberAnimation { duration: 200; easing.type: Easing.OutCubic } }
    }

    Row {
        anchors.fill: parent
        anchors.margins: 2

        Repeater {
            model: root.options

            delegate: Item {
                id: segment
                required property var modelData
                required property int index
                readonly property bool isCurrent: root.currentIndex === index
                readonly property bool hasIcon: modelData.icon !== undefined
                readonly property bool hasText: !root.iconOnly && modelData.label !== undefined

                width: (root.width - 4) / Math.max(1, root.options.length)
                height: root.height - 4
                activeFocusOnTab: true

                Accessible.role: Accessible.RadioButton
                Accessible.name: modelData.label
                Accessible.checked: segment.isCurrent
                Accessible.onPressAction: root.selected(segment.modelData.value)
                Keys.onSpacePressed: root.selected(segment.modelData.value)
                Keys.onReturnPressed: root.selected(segment.modelData.value)

                HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: root.selected(segment.modelData.value) }

                Row {
                    anchors.centerIn: parent
                    spacing: 6

                    Icon {
                        visible: segment.hasIcon
                        anchors.verticalCenter: parent.verticalCenter
                        name: segment.hasIcon ? segment.modelData.icon : ""
                        size: 16
                        color: segment.isCurrent || hover.hovered ? Theme.text : Theme.textFaint
                    }
                    Text {
                        visible: segment.hasText
                        anchors.verticalCenter: parent.verticalCenter
                        text: segment.hasText ? segment.modelData.label : ""
                        font.pixelSize: 13
                        font.weight: segment.isCurrent ? Font.DemiBold : Font.Medium
                        color: segment.isCurrent || hover.hovered ? Theme.text : Theme.textDim
                    }
                }

                Rectangle {
                    anchors.fill: parent
                    radius: Theme.radius - 2
                    color: "transparent"
                    border.width: 2
                    border.color: Theme.alpha(Theme.accent, 0.55)
                    visible: segment.activeFocus
                }
            }
        }
    }
}
