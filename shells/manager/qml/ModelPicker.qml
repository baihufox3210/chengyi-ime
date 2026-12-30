pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls.Basic
import ChengyiManager

// Themed drop-down that switches between the models found on this machine.
ComboBox {
    id: root

    required property Models models
    required property bool canSwitch

    function activeIndex() {
        const list = root.models.local
        for (let i = 0; i < list.length; ++i) {
            if (list[i].active) return i
        }
        return -1
    }

    implicitHeight: Theme.controlHeight
    leftPadding: 12
    rightPadding: 36
    textRole: "name"
    model: root.models.local
    enabled: root.canSwitch && root.models.local.length > 0
    opacity: enabled ? 1 : 0.55
    currentIndex: activeIndex()
    font.pixelSize: Theme.sizeBody
    Accessible.name: "切換語言模型"
    Accessible.description: "目前使用：" + root.models.activeName
    onActivated: index => {
        const item = root.models.local[index]
        if (item && !item.active && !item.wrongSize) root.models.use(item.path)
        // Selecting breaks the binding; restore it so the box follows the
        // stored model again (also after a failed switch).
        currentIndex = Qt.binding(() => root.activeIndex())
    }

    contentItem: Text {
        text: root.displayText
        font: root.font
        color: Theme.text
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }

    indicator: Text {
        x: root.width - width - 14
        y: (root.height - height) / 2
        text: "▾"
        color: Theme.textDim
        font.pixelSize: Theme.sizeBody
    }

    background: FieldFrame { focused: root.visualFocus }

    delegate: ItemDelegate {
        id: option
        required property var modelData
        required property int index
        width: ListView.view.width
        implicitHeight: Theme.controlHeight
        enabled: !option.modelData.wrongSize
        highlighted: root.highlightedIndex === option.index
        contentItem: Text {
            text: option.modelData.name + (option.modelData.wrongSize ? "（大小不符）" : "")
            font: root.font
            color: option.enabled ? Theme.text : Theme.textFaint
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }
        background: Rectangle {
            radius: Theme.radius - 2
            color: option.highlighted ? Theme.accentSoft : "transparent"
        }
    }

    popup: Popup {
        y: root.height + 4
        width: root.width
        padding: 4
        implicitHeight: Math.min(contentItem.implicitHeight + 8, 240)
        contentItem: ListView {
            clip: true
            implicitHeight: contentHeight
            model: root.popup.visible ? root.delegateModel : null
            currentIndex: root.highlightedIndex
        }
        background: Rectangle {
            radius: Theme.radius
            color: Theme.raised
            border.color: Theme.border
        }
    }
}
