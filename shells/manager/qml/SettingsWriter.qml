pragma ComponentBehavior: Bound
import QtQuick
import ChengyiManager

// Single write path for input settings (used by 首頁 and 設定). Every save re-reads the
// stored settings first so that untouched values are never overwritten with stale ones.
QtObject {
    id: root

    required property Backend backend

    // False until the stored settings have been read successfully.
    property bool ready: false
    // Last non-zero 續寫建議長度, restored when the feature is switched back on.
    property int rememberedGhost: 0

    signal saved(bool restartRequired)

    function remember() {
        if (root.backend.ghostChars > 0) root.rememberedGhost = root.backend.ghostChars
    }

    function load() {
        root.ready = root.backend.refreshInputSettings()
        if (root.ready) root.remember()
        return root.ready
    }

    function current() {
        return {
            rightContext: root.backend.rightContext,
            preeditChars: root.backend.preeditChars,
            wrongTones: root.backend.wrongTones,
            typoFixing: root.backend.typoFixing,
            llmIdle: root.backend.llmIdle,
            llmThreads: root.backend.llmThreads,
            gpuLayers: root.backend.gpuLayers,
            ghostChars: root.backend.ghostChars,
            pageSize: root.backend.pageSize,
            history: root.backend.history,
            autoSpace: root.backend.autoSpace,
            autoCasing: root.backend.autoCasing,
            autoCorrect: root.backend.autoCorrect
        }
    }

    // Applies `changes` (a partial settings object) and returns false when the settings
    // could not be read or written. The backend has already reported the reason.
    function save(changes) {
        if (!root.backend.refreshInputSettings()) return false
        const before = root.current()
        const next = root.current()
        for (const key in changes) next[key] = changes[key]
        const restartRequired = ["llmIdle", "llmThreads", "gpuLayers"].some(k => next[k] !== before[k])
        const ok = root.backend.saveInputSettings(next.rightContext, next.preeditChars,
            next.wrongTones, next.typoFixing, next.llmIdle, next.llmThreads, next.gpuLayers,
            next.ghostChars, next.pageSize, next.history,
            next.autoSpace, next.autoCasing, next.autoCorrect)
        if (!ok) return false
        root.remember()
        if (restartRequired) root.saved(true)
        return true
    }

    function setGhost(on) {
        const length = root.rememberedGhost > 0 ? root.rememberedGhost : root.backend.defaultGhostChars
        return root.save({ ghostChars: on ? length : 0 })
    }
}
