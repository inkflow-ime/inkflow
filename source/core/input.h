#pragma once
#include <stdint.h>
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif
typedef struct InkRuntime InkRuntime;
typedef struct InkSession InkSession;
#include "../bindings/generated/actions.h"
#include "../bindings/generated/panel.h"
// UTF-8, borrowed until the session's next key/reset/destruction. Cursor/range are byte offsets.
typedef struct InkFrame {
    uint64_t token;
    // caret is the active end, focus_end the anchor. Both are UTF-8 display offsets.
    uint32_t handled, composing, caret, focus_end, offset, selected, page_size, count;
    const char *commit, *raw, *display, *words[PANEL_MAX_CANDIDATES];
    uint32_t actions[PANEL_MAX_CANDIDATES], chinese, url, tool, has_next, pending, button_count, transient, trailing, resuming;
    const char *closing, *panel, *status, *annotations[PANEL_MAX_CANDIDATES];
    uint64_t continuation[2];
} InkFrame;
// Single event-loop thread. Absolute UTF-8 paths. NULL profile forces read-only preview.
InkRuntime *ink_runtime_new(const char *resources, const char *work, const char *profile);
// Read published local rules and schemes without learning, events or personal programs.
InkRuntime *ink_runtime_preview(const char *resources, const char *work);
// Final text from an external edit. Copy before the next session operation.
int32_t ink_final_text(InkSession *, const char *, size_t, InkFrame *);
void ink_runtime_free(InkRuntime *);
InkSession *ink_session_new(const InkRuntime *, uint32_t page_limit);
// Borrowed until next route query or session destruction.
const char *ink_routing(InkSession *);
void ink_session_free(InkSession *);
void ink_clear(InkSession *);
// Read once before platform writeback. Delivery IDs are independent of page tokens.
uint32_t ink_can_restore(const InkSession *);
uint64_t ink_receipt(const InkSession *);
void ink_delivery_failed(InkSession *, uint64_t token);
// Call once per focus/field change. Null, unknown or invalid IDs select global packs only.
void ink_focus(InkSession *, const char *app, uint32_t bytes, uint32_t private_field);
uint32_t ink_snapshot_valid(const char *snapshot, size_t bytes);
// invoke=0 checks readiness only. Only command routes accept invoke=1.
uint32_t ink_plugin_route(InkSession *, const char *route, uint32_t bytes, uint32_t invoke);
#ifndef _WIN32
// The worker alone owns the action lock. Dropping the ticket cancels delivery.
// Poll returns -1 on failure, 0 when idle.
// Otherwise: kind (display=1, draft=2, commit=3, cancel=4), level, then four
// NUL-terminated UTF-8 fields: view, hint, preedit, text. Capacity 4*8192+6.
typedef struct InkEdit InkEdit;
InkEdit *ink_edit_begin(InkSession *, const char *spec, size_t bytes);
// U = physical key up, S = explicit stop gesture, C = accepted draft.
uint32_t ink_edit_signal(const InkEdit *, uint8_t signal);
int32_t ink_edit_poll(const InkEdit *, uint8_t *data, size_t capacity);
// Consume a commit once, after checking the original editor and immediately before writing.
uint32_t ink_edit_authorize(const InkEdit *);
void ink_edit_drop(InkEdit *);
#endif
void ink_blur(InkSession *);
// Call only after an idle composition has ended. Releases native candidate caches.
void ink_idle(InkSession *);
uint32_t ink_personal_active(const InkSession *);
// Drops the active engine on transition. No profile, prediction or surrounding context in private mode.
void ink_private(InkSession *, uint32_t enabled);
void ink_pair_closed(InkSession *, uint32_t opening);
// ASCII or InkKey. For INK_PICK or INK_REPLACE pass the visible token and zero-based page index.
// INK_CARET takes a display byte offset and the current token.
// Pointer-triggered INK_PREV and INK_NEXT also take the visible token, with row zero.
// 0 = success, 5 = stale click (ignore), other = cancel composition.
// 10 = engine startup/open timeout, 11 = request timeout. Never replay either.
int32_t ink_key(InkSession *, uint32_t key, uint32_t flags, uint64_t token, uint32_t row,
                InkFrame *);
// Live input only, after privacy checks. Synthetic replay uses ink_key.
int32_t ink_ui_command(InkSession *, uint64_t token, const uint8_t *data, size_t len, InkFrame *);
// before: optional UTF-8 preceding the caret on the first real key (at most 1024 bytes).
// flags: bit 0 Shift, bit 1 paired cursor, bit 2 repeat, bit 3 repeat known,
// bit 4 XKB keycode (evdev + 8), bits 16..31 platform physical code (0 unknown). trailing counts Unicode scalars.
int32_t ink_live_key(InkSession *, uint32_t key, uint32_t flags, uint64_t token, uint32_t row,
                     const char *before, size_t before_bytes, InkFrame *);
enum InkPress { INK_PRESS_TEXT, INK_PRESS_DELETE, INK_PRESS_ENTER };
void ink_committed(InkSession *, uint32_t count, uint64_t token);
void ink_text_press(const InkSession *, uint32_t kind);
void ink_language_changed(const InkSession *, uint32_t chinese);
#ifdef __cplusplus
}
#endif
