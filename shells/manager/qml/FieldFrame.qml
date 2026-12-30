import QtQuick
import ChengyiManager

Rectangle {
    property bool focused: false

    radius: Theme.radius
    color: focused ? Qt.tint(Theme.fill, Theme.alpha(Theme.accent, Theme.dark ? 0.10 : 0.07)) : Theme.fill

    border.width: 1
    border.color: focused ? Theme.accent : Theme.alpha(Theme.textFaint, 0.64)

    Behavior on color { ColorAnimation { duration: 120 } }
}
