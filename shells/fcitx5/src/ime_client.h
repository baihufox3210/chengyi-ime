#ifndef CHENGYI_IME_CLIENT_H
#define CHENGYI_IME_CLIENT_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define IME_CAP_PASSWORD (1u << 0)
#define IME_CAP_SENSITIVE (1u << 1)
#define IME_CAP_PREEDIT (1u << 2)
#define IME_CAP_SURROUNDING_TEXT (1u << 3)
#define IME_CAP_TERMINAL (1u << 4)

#define IME_MOD_SHIFT (1u << 0)
#define IME_MOD_CTRL (1u << 1)
#define IME_MOD_ALT (1u << 2)
#define IME_MOD_SUPER (1u << 3)
#define IME_MOD_SYMBOL_GRID (1u << 4)
/* The character comes from the numeric keypad and stands for itself. */
#define IME_MOD_KEYPAD (1u << 5)

enum {
    IME_KEY_NONE = 0,
    IME_KEY_BACKSPACE,
    IME_KEY_ENTER,
    IME_KEY_ESCAPE,
    IME_KEY_TAB,
    IME_KEY_LEFT,
    IME_KEY_RIGHT,
    IME_KEY_UP,
    IME_KEY_DOWN,
    IME_KEY_DELETE,
    IME_KEY_HOME,
    IME_KEY_END,
    IME_KEY_PAGE_UP,
    IME_KEY_PAGE_DOWN,
};

#define IME_STYLE_UNDERLINE (1u << 0)
#define IME_STYLE_HIGHLIGHT (1u << 1)
#define IME_STYLE_AUTO_CORRECTED (1u << 2)
#define IME_STYLE_GHOST (1u << 3)
#define IME_STYLE_SYMBOL_PICKER (1u << 4)

#define IME_ACT_COMMIT 1
#define IME_ACT_PREEDIT_BEGIN 2
#define IME_ACT_PREEDIT_SEG 3
#define IME_ACT_PREEDIT_END 4
#define IME_ACT_CANDS_BEGIN 5
#define IME_ACT_CAND 6
#define IME_ACT_CANDS_END 7
#define IME_ACT_NOTICE 8

#define IME_MODEL_DISABLED 0
#define IME_MODEL_LOADING 1
#define IME_MODEL_READY 2
#define IME_MODEL_IDLE 3
#define IME_MODEL_FAILED 4

typedef struct ImeClient ImeClient;

typedef struct {
    uint32_t kind;
    uint64_t ctx;
    const char *text;
    uint32_t value;
} ImeAction;

typedef void (*ImeActionFn)(void *user, const ImeAction *action);

typedef void (*ImeWordFn)(void *user, const char *zhuyin, const char *text, uint32_t count,
                          int manual);
typedef void (*ImePluginFn)(void *user, const char *name, const char *description, uint32_t words,
                            uint32_t phrases, uint32_t abbrevs);

typedef void (*ImeModelFn)(void *user, const char *path, uint32_t state, const char *device,
                           const char *error, int locked);

ImeClient *ime_client_new(const char *endpoint_or_null);
void ime_client_free(ImeClient *c);

int ime_client_fd(ImeClient *c);
int ime_client_current_fd(ImeClient *c);
int ime_client_poll(ImeClient *c);
/* Identity of the live connection, or zero while disconnected. */
uint64_t ime_client_connection_epoch(ImeClient *c);
void ime_client_read_ready(ImeClient *c);
size_t ime_client_drain(ImeClient *c, ImeActionFn f, void *user);

int ime_focus_in(ImeClient *c, uint64_t ctx, const char *program, uint32_t caps);
int ime_focus_out(ImeClient *c, uint64_t ctx);
int ime_reset(ImeClient *c, uint64_t ctx);
int ime_destroy(ImeClient *c, uint64_t ctx);
size_t ime_surrounding_chars(void);
int ime_surrounding(ImeClient *c, uint64_t ctx, const char *text, uint32_t cursor_bytes);
/* text points to len readable bytes and may contain embedded NULs. */
int ime_surrounding_n(ImeClient *c, uint64_t ctx, const char *text, size_t len, size_t cursor_bytes);
/* Opt-in snapshot with bounded text after the cursor for an active, non-private context.
 * Call only with no selection. text points to len readable bytes. */
int ime_surrounding_with_right_n(ImeClient *c, uint64_t ctx, const char *text, size_t len,
                                 size_t cursor_bytes);
/* Keep the latest bounded snapshot for this active, non-private context and send changes.
 * text points to len readable bytes. right_chars is capped by the protocol, and must be
 * zero while text is selected. Use an empty snapshot to clear earlier surrounding text. */
void ime_sync_surrounding_n(ImeClient *c, uint64_t ctx, const char *text, size_t len,
                            size_t cursor_bytes, size_t right_chars);
int ime_key(ImeClient *c, uint64_t ctx, uint32_t unicode, uint32_t named, uint32_t mods);

int ime_admin_list(ImeClient *c, ImeWordFn f, void *user, uint32_t *total);
int ime_admin_list_plugins(ImeClient *c, ImePluginFn f, void *user);
int ime_admin_add(ImeClient *c, const char *zhuyin, const char *text);
int ime_admin_forget(ImeClient *c, const char *text);
int ime_admin_forget_learned(ImeClient *c);
int ime_admin_clear_activity(ImeClient *c);
int ime_admin_clear_history(ImeClient *c);
int ime_admin_version(ImeClient *c, void (*callback)(void *, const char *), void *user);
int ime_admin_model_status(ImeClient *c, ImeModelFn f, void *user);
int ime_admin_set_model(ImeClient *c, const char *path);
const char *ime_admin_error(ImeClient *c);

#ifdef __cplusplus
}
#endif

#endif
