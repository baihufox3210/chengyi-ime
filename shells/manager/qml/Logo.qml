import QtQuick

Item {
    id: root

    property real size: 36
    implicitWidth: size
    implicitHeight: size

    Image {
        anchors.fill: parent
        source: "qrc:/brand/chengyi-ime.svg"
        sourceSize: Qt.size(root.size, root.size)
        fillMode: Image.PreserveAspectFit
    }
}
