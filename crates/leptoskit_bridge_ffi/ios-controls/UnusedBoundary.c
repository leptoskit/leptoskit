#include "leptoskit_bridge.h"
#include <stdlib.h>

lk_bridge *lk_bridge_create(void) { abort(); }
void lk_bridge_destroy(lk_bridge *bridge) { abort(); }
int64_t lk_bridge_submit(lk_bridge *bridge, uint32_t plugin, uint32_t method,
    const uint8_t *data, size_t len) { abort(); }
int32_t lk_bridge_next_request(lk_bridge *bridge, lk_request *out) { abort(); }
int32_t lk_bridge_complete(lk_bridge *bridge, uint64_t id, int32_t error,
    const uint8_t *data, size_t len) { abort(); }
int32_t lk_bridge_complete_owned(lk_bridge *bridge, uint64_t id, lk_buffer buffer) { abort(); }
int32_t lk_bridge_take_result(lk_bridge *bridge, uint64_t id, lk_buffer *out) { abort(); }
int32_t lk_bridge_cancel(lk_bridge *bridge, uint64_t id) { abort(); }
int64_t lk_bridge_next_cancelled(lk_bridge *bridge) { abort(); }
int32_t lk_bridge_emit(lk_bridge *bridge, uint32_t plugin, uint32_t kind,
                       const uint8_t *data, size_t len) { abort(); }
bool lk_worker_is_main_thread(const lk_rust_worker *worker) { abort(); }
lk_worker_cancellation_token *lk_worker_cancellation(const lk_rust_worker *worker) { abort(); }
void lk_worker_cancel(const lk_worker_cancellation_token *token) { abort(); }
void lk_worker_cancellation_release(lk_worker_cancellation_token *token) { abort(); }

lk_worker_reply *lk_worker_execute(lk_rust_worker *worker) { abort(); }
void lk_worker_release(lk_rust_worker *worker) { abort(); }

int32_t lk_worker_complete(lk_bridge *bridge, uint64_t id, lk_worker_reply *reply) { abort(); }
void lk_worker_reply_release(lk_worker_reply *reply) { abort(); }

lk_dev *lk_dev_open(const uint8_t *url, size_t url_len, const uint8_t *running,
    size_t running_len, lk_buffer *error) { abort(); }
int32_t lk_dev_next(lk_dev *development, lk_buffer *wasm) { abort(); }
lk_buffer lk_dev_error(lk_dev *development) { abort(); }
void lk_dev_destroy(lk_dev *development) { abort(); }

/* Only the Mac host swaps a staged release into a running app. */
int32_t lk_updates_launch_staged(lk_updates *updates, lk_buffer *wasm, lk_buffer *metadata) { abort(); }
int32_t lk_updates_cleanup(lk_updates *updates, lk_buffer *report) { abort(); }

/* These lifecycle fixtures have no DevTools hub. Overlay calls are unexpected. */
int32_t lk_devtools_active(void) { return 0; }
int32_t lk_devtools_highlight(lk_devtools_frame *out) { abort(); }
lk_buffer lk_devtools_overlay(void) { abort(); }
int32_t lk_devtools_press(const uint8_t *a, size_t b, const uint8_t *c, size_t d) { abort(); }
int32_t lk_devtools_picking(void) { abort(); }
int32_t lk_devtools_pick(size_t view, float x, float y) { abort(); }

/* These lifecycle fixtures contain no Rive scenes. Unexpected drawing aborts. */
int32_t lk_app_has_rive(const lk_app *app) { return 0; }
int32_t lk_app_rive_tick(lk_app *app, double elapsed, float scale, uint32_t flags,
    void *context, lk_rive_visible_fn visible, lk_rive_present_fn present) { abort(); }

/* These controls use system fonts and have no bundled font or theme manifest. */
int32_t lk_fonts_install(const uint8_t *manifest, size_t len,
    const uint8_t *root, size_t root_len) { abort(); }
int32_t lk_fonts_select(uint32_t family, uint32_t weight, bool italic, uint32_t *out) { abort(); }
int32_t lk_theme_install(const uint8_t *manifest, size_t len) { return 0; }

/* These controls have no 3D scenes. Discovery is inert; drawing is unexpected. */
int32_t lk_app_enable_scene3d(lk_app *app) { return 0; }
int32_t lk_scene3d_available(void) { return 0; }
lk_buffer lk_scene3d_error(void) { abort(); }
int32_t lk_scene3d_set_asset_directory(const uint8_t *path, size_t len) { abort(); }
int32_t lk_scene3d_pointer(uint32_t scene, uint32_t phase, float x, float y,
    float dx, float dy) { abort(); }
lk_scene3d_view *lk_scene3d_view_attach_layer(uint32_t scene, void *layer,
    uint32_t width, uint32_t height) { abort(); }
void lk_scene3d_view_set_waker(lk_scene3d_view *view, void *context,
    lk_scene3d_wake_fn wake) { abort(); }
void lk_scene3d_view_resize(lk_scene3d_view *view, uint32_t width, uint32_t height) { abort(); }
void lk_scene3d_view_set_rotation(lk_scene3d_view *view, uint32_t quarter_turns) { abort(); }
int32_t lk_scene3d_view_frame(lk_scene3d_view *view, double time) { abort(); }
void lk_scene3d_view_detach(lk_scene3d_view *view) { abort(); }
