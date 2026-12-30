pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import ChengyiManager

Switch {
    id: root

    implicitWidth: 36
    padding: 0
    implicitHeight: Theme.controlHeight
    focusPolicy: Qt.StrongFocus
    hoverEnabled: true

    HoverHandler { cursorShape: root.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor }

    indicator: Rectangle {
        anchors.centerIn: parent
        width: 36
        height: 20
        radius: 10
        opacity: root.enabled ? 1 : 0.5
        color: root.checked ? Theme.accent : Theme.fill
        border.width: root.visualFocus ? 2 : 1
        border.color: root.visualFocus ? Theme.accent : Theme.alpha(Theme.textFaint, 0.65)

        Behavior on color { ColorAnimation { duration: 120 } }

        Rectangle {
            anchors.verticalCenter: parent.verticalCenter
            x: root.checked ? parent.width - width - 3 : 3
            width: 14
            height: 14
            radius: 7
            color: root.checked ? Theme.accentText : Theme.textFaint

            Behavior on x { NumberAnimation { duration: 120; easing.type: Easing.OutCubic } }
        }
    }
}
