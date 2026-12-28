#include "leptoskit_bridge.h"
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <pthread.h>
#include <stdatomic.h>
#include <unistd.h>

struct lk_app {
    int identifier;
    int build;
    int rendered;
    int status;
    int requested;
    int service_polled;
    lk_service_callbacks callbacks;
};
struct lk_closing_app { lk_app *app; };
struct lk_updates { int launch; };
enum { owner_limit = 32, service_failure = -77, joined_failure = -88 };
static int scenario;
static int next_identifier;
static int hold;
static int releases[owner_limit];
static int polls[owner_limit];
static lk_app *owners[owner_limit];

/* Scenario 5 is a quiet update store. Its state outlives store handles, like
   the store directory, so closing the process session and opening the store
   again is a cold start. Counters record every store call; the hold switches
   park the release worker inside sync or confirm until released. */
enum {
    quiet_launches, quiet_syncs, quiet_confirms, quiet_rejects, quiet_abandoned,
    quiet_hold_sync, quiet_hold_confirm, quiet_fail_sync, quiet_fail_build,
    quiet_confirmed, quiet_staged, quiet_trial,
    quiet_dirty, quiet_busy, quiet_snoozed, quiet_invalid, quiet_notices, quiet_hold_notice, quiet_opens, quiet_fields
};
static _Atomic int quiet[quiet_fields];
static uint32_t quiet_run;

int fixture_quiet(int field) { return atomic_load(&quiet[field]); }
void fixture_quiet_set(int field, int value) { atomic_store(&quiet[field], value); }

static void quiet_wait(int field) {
    while (atomic_load(&quiet[field])) usleep(1000);
}

static lk_buffer bytes(const char *text) {
    char *copy = strdup(text);

    return (lk_buffer){(const uint8_t *)copy, strlen(copy), copy};
}

void lk_log_write(uint32_t level, const uint8_t *target, size_t target_len,
    const uint8_t *message, size_t message_len) {
    fprintf(stderr, "[%u] ", level);
    fwrite(target, 1, target_len, stderr);
    fputs(": ", stderr);
    fwrite(message, 1, message_len, stderr);
    fputc('\n', stderr);
}

void fixture_reset(int mode) {
    quiet_run = arc4random();
    scenario = mode;
    next_identifier = 0;
    hold = 0;
    memset(releases, 0, sizeof(releases));
    memset(polls, 0, sizeof(polls));
    memset(owners, 0, sizeof(owners));

    for (int field = 0; field < quiet_fields; field++) atomic_store(&quiet[field], 0);
    atomic_store(&quiet[quiet_confirmed], 1);
}

int fixture_releases(int identifier) { return releases[identifier]; }
int fixture_polls(int identifier) { return polls[identifier]; }
void fixture_hold(int value) { hold = value; }
void fixture_finish(void) {
    hold = 0;

    for (int index = 1; index < owner_limit; index++) {
        lk_app *app = owners[index];

        if (app) app->callbacks.wake(app->callbacks.context);
    }
}

lk_app *leptoskit_app_create_with_context(const uint8_t *wasm, size_t len,
    const lk_app_context *context, lk_buffer *error) {
    lk_app *app = calloc(1, sizeof(lk_app));
    app->identifier = ++next_identifier;
    owners[app->identifier] = app;

    if (len > 8 && memcmp(wasm, "fixture-", 8) == 0) app->build = atoi((const char *)wasm + 8);

    return app;
}

int32_t lk_app_activate_service(lk_app *app, lk_service_callbacks callbacks) {
    app->callbacks = callbacks;

    return 0;
}

int32_t lk_app_poll_service(lk_app *app) {
    app->service_polled = 1;

    if (scenario == 5) return app->build && app->build == fixture_quiet(quiet_fail_build) ? service_failure : 0;

    return scenario == 1 && app->identifier == 1 ? service_failure : 0;
}

/* Wake reasons do not change this fixture's scripted service state. */
int32_t lk_app_set_service_wake_reason(lk_app *app, int32_t reason) { return 0; }

lk_closing_app *lk_app_begin_close(lk_app *app) {
    lk_closing_app *closing = malloc(sizeof(lk_closing_app));
    closing->app = app;
    app->status = 1;

    return closing;
}

int32_t lk_app_close_poll(lk_closing_app *closing) {
    polls[closing->app->identifier]++;

    if (hold) return 0;
    return (scenario == 1 || scenario == 2) && closing->app->identifier == 1 ? joined_failure : 1;
}

void lk_app_close_release(lk_closing_app *closing) {
    lk_app *app = closing->app;
    releases[app->identifier]++;
    owners[app->identifier] = NULL;
    app->callbacks.release(app->callbacks.context);
    free(app);
    free(closing);
}

void lk_app_destroy(lk_app *app) {
    lk_closing_app *closing = lk_app_begin_close(app);
    app->callbacks.close(app->callbacks.context, closing);
}

lk_buffer lk_app_error(lk_app *app) { return bytes("candidate service failed"); }
lk_bridge *lk_app_plugins(lk_app *app) { return (lk_bridge *)app; }
int64_t lk_bridge_register(lk_bridge *bridge, const uint8_t *name, size_t name_len,
    const uint32_t *methods, size_t method_count) {
    const char *rollout = "leptoskit.rollout";
    if (!bridge || name_len != strlen(rollout) || memcmp(name, rollout, name_len) || method_count != 7) abort();
    for (size_t i = 0; i < method_count; ++i) if (methods[i] != i) abort();
    return 1;
}
int32_t lk_bridge_grant(lk_bridge *bridge, uint32_t plugin, uint32_t method, bool allowed) {
    if (!bridge || plugin != 1 || method >= 7 || !allowed) abort();
    return 0;
}
int32_t lk_app_start(lk_app *app, float width, float height) { return 0; }
int32_t lk_app_resize(lk_app *app, float width, float height, bool dark) { return 0; }
int32_t lk_app_set_scroll_bar_width(lk_app *app, float width) { return 0; }
int32_t lk_app_wake(lk_app *app) { return 0; }
/* The fixture guest never schedules a timer. */
int32_t lk_app_enable_timers(lk_app *app) { return 0; }
int32_t lk_app_poll_timers(lk_app *app) { return 0; }
/* The fixture guest never waits for a display frame, so the link stays paused. */
int32_t lk_app_enable_frames(lk_app *app) { return 0; }
int32_t lk_app_enable_lifecycle(lk_app *app, int32_t state) { return 0; }
int32_t lk_app_frame_requested(lk_app *app) { return 0; }
int32_t lk_app_frame(lk_app *app, uint64_t timestamp_ns, uint64_t period_ns) { return 0; }
int32_t lk_app_event(lk_app *app, size_t node, uint32_t kind, const uint8_t *text, size_t len) { return 0; }
int32_t lk_app_key(lk_app *app, size_t node, const uint8_t *text, size_t len) { return 0; }
int64_t lk_app_next_cancelled(lk_app *app) { return 0; }
int32_t lk_app_next_request(lk_app *app, lk_request *request) {
    if (scenario != 3 || app->requested++) return 0;

    if (!app->service_polled) abort();
    *request = (lk_request){.id = 1, .plugin = 0, .method = 1, .payload = bytes("async")};

    return 1;
}

lk_rust_worker *lk_app_worker(lk_app *app, const lk_request *request) { return NULL; }

/* Every pump renders, as before the check existed. */
int32_t lk_app_render_pending(lk_app *app) { return 1; }
lk_buffer lk_app_render(lk_app *app) {
    if (app->rendered++) return bytes("{\"version\":1,\"mutations\":[]}");
    char json[512];
    // Guest 2's root paints an opaque slate-950 (#020617) canvas and asks for
    // `rounded-full`; guest 1 has neither.
    const char *background = app->identifier == 2 ? ",\"background\":33953791,\"corner_radius\":9999" : "";
    snprintf(json, sizeof(json), "{\"version\":1,\"root\":1,\"mutations\":[{\"Create\":{\"id\":1,\"kind\":\"text\",\"props\":{\"text\":\"Guest %d\",\"accessibility_label\":\"guest-%d\"%s}}},{\"UpdateLayout\":{\"id\":1,\"x\":0,\"y\":0,\"width\":200,\"height\":80}}]}", app->identifier, app->identifier, background);

    return bytes(json);
}

/* lk_app_render's transactions in lk_app_render_binary's layout. */
typedef struct {
    uint8_t data[256];
    size_t len;
} transaction;

static void put(transaction *out, const void *data, size_t len) {
    memcpy(out->data + out->len, data, len);
    out->len += len;
}

static void put_u32(transaction *out, uint32_t value) { put(out, &value, sizeof(value)); }

static void put_text(transaction *out, const char *text) {
    put_u32(out, (uint32_t)strlen(text));
    put(out, text, strlen(text));
}

lk_buffer lk_app_render_binary(lk_app *app) {
    transaction out = {.len = 0};
    put(&out, "LKB1", 4);

    if (app->rendered++) {
        int64_t none = -1;
        put(&out, &none, sizeof(none));
        put_u32(&out, 0);
    } else {
        int64_t root = 1;
        put(&out, &root, sizeof(root));
        put_u32(&out, 2);

        // Create: text 0, accessibility label 4; guest 2 adds background 6
        // and corner radius 11.
        put(&out, (const uint8_t[]){1}, 1);
        put_u32(&out, 1);
        char text[32], label[32];
        snprintf(text, sizeof(text), "Guest %d", app->identifier);
        snprintf(label, sizeof(label), "guest-%d", app->identifier);

        // Scenario 5 renders an editable field the guest leaves to the person.
        int editable = scenario == 5;
        int painted = !editable && app->identifier == 2;

        if (editable) {
            put(&out, (const uint8_t[]){10}, 1);
            put(&out, "text_input", 10);
            put_u32(&out, 1u << 4);
        } else {
            put(&out, (const uint8_t[]){4}, 1);
            put(&out, "text", 4);
            put_u32(&out, (1u << 0) | (1u << 4) | (painted ? (1u << 6) | (1u << 11) : 0));
            put_text(&out, text);
        }

        put_text(&out, label);

        if (painted) {
            put_u32(&out, 33953791u);
            float radius = 9999;
            put(&out, &radius, sizeof(radius));
        }

        // UpdateLayout 1: 0, 0, 200, 80.
        put(&out, (const uint8_t[]){3}, 1);
        put_u32(&out, 1);
        float frame[4] = {0, 0, 200, 80};
        put(&out, frame, sizeof(frame));
    }

    uint8_t *copy = malloc(out.len);
    memcpy(copy, out.data, out.len);

    return (lk_buffer){copy, out.len, copy};
}

lk_updates *lk_updates_open(const uint8_t *config, size_t config_len,
    const uint8_t *embedded, size_t embedded_len,
    const uint8_t *directory, size_t directory_len, lk_buffer *error) {
    atomic_fetch_add(&quiet[quiet_opens], 1);
    return calloc(1, sizeof(lk_updates));
}
void lk_updates_destroy(lk_updates *updates) { free(updates); }
static int32_t quiet_launch(lk_buffer *wasm, lk_buffer *metadata) {
    atomic_fetch_add(&quiet[quiet_launches], 1);

    // Launching again abandons an unconfirmed trial, as the real store does.
    if (fixture_quiet(quiet_trial)) {
        atomic_fetch_add(&quiet[quiet_abandoned], 1);
        fixture_quiet_set(quiet_trial, 0);
    }

    int staged = fixture_quiet(quiet_dirty) || fixture_quiet(quiet_snoozed) ? 0 : fixture_quiet(quiet_staged);
    int build = staged ? staged : fixture_quiet(quiet_confirmed);

    if (staged) {
        fixture_quiet_set(quiet_trial, staged);
        fixture_quiet_set(quiet_staged, 0);
    }

    char text[160];
    snprintf(text, sizeof(text), "fixture-%d", build);
    *wasm = bytes(text);
    snprintf(text, sizeof(text), "{\"receipt\":\"quiet-%d\",\"version\":\"%d\",\"build\":%d,\"candidate\":%s}",
        fixture_quiet(quiet_launches), build, build, staged ? "true" : "false");
    *metadata = bytes(text);

    return 0;
}

int32_t lk_updates_launch(lk_updates *updates, lk_buffer *wasm, lk_buffer *metadata) {
    if (scenario == 5) return quiet_launch(wasm, metadata);
    updates->launch++;
    *wasm = bytes("fixture");
    *metadata = bytes(updates->launch == 1
        ? "{\"receipt\":\"first\",\"version\":\"1\",\"build\":1,\"candidate\":true}"
        : "{\"receipt\":\"next\",\"version\":\"2\",\"build\":2,\"candidate\":false}");

    return 0;
}
int32_t lk_updates_sync(lk_updates *updates, lk_buffer *metadata) {
    if (scenario == 5) {
        atomic_fetch_add(&quiet[quiet_syncs], 1);
        quiet_wait(quiet_hold_sync);

        if (fixture_quiet(quiet_fail_sync)) return -1;

        if (!fixture_quiet(quiet_staged)) fixture_quiet_set(quiet_staged, fixture_quiet(quiet_confirmed) + 1);
        char text[96];
        int staged = fixture_quiet(quiet_staged);
        snprintf(text, sizeof(text), "{\"status\":\"staged\",\"version\":\"%d\",\"build\":%d}", staged, staged);
        *metadata = bytes(text);

        return 0;
    }

    *metadata = bytes("{\"status\":\"staged\",\"version\":\"2\",\"build\":2}");

    return 0;
}

int32_t lk_updates_observe_rollout(lk_updates *updates, const uint8_t *request, size_t len, lk_buffer *report) {
    if (scenario != 5 || !request || !len || len >= 256) return -1;
    char input[256] = {0};
    memcpy(input, request, len);
    if (strstr(input, "\"notice\"")) {
        int staged = fixture_quiet(quiet_staged);
        bool eligible = staged && !fixture_quiet(quiet_dirty) && !fixture_quiet(quiet_snoozed);
        atomic_fetch_add(&quiet[quiet_notices], 1);
        quiet_wait(quiet_hold_notice);
        if (fixture_quiet(quiet_invalid)) return -1;
        char text[128];
        snprintf(text, sizeof(text), "{\"eligible\":\"%056x%08x\"}", quiet_run, staged);
        *report = bytes(eligible ? text : "{\"eligible\":null}");
        return 0;
    }
    if (strstr(input, "\"in_flight\"") || strstr(input, "\"unsaved\"")) {
        fixture_quiet_set(quiet_dirty, 1);
        int index = atomic_fetch_add(&quiet[quiet_busy], 1);
        *report = bytes(index ? "{\"decision\":null,\"token\":\"two\"}" : "{\"decision\":null,\"token\":\"one\"}");
        return 0;
    }
    if (strstr(input, "\"completed\"")) atomic_fetch_sub(&quiet[quiet_busy], 1);
    if (strstr(input, "\"capture_recovery\"")) {
        if (fixture_quiet(quiet_busy) || !strstr(input, "\"offline\"")) return -1;
        *report = bytes("{\"decision\":null,\"token\":\"0123456789abcdef0123456789abcdef\"}");
        return 0;
    }
    if (strstr(input, "\"acknowledge_recovery\"")) {
        if (!strstr(input, "\"token\":\"0123456789abcdef0123456789abcdef\"")) return -1;
    }
    if (strstr(input, "\"saved_or_recovered\"") || strstr(input, "\"acknowledge_recovery\"")) {
        if (fixture_quiet(quiet_busy)) return -1;
        fixture_quiet_set(quiet_dirty, 0);
    }
    *report = bytes("{\"decision\":{\"action\":\"recovery\",\"urgency\":\"grace\",\"deadline_unix\":4000000000,\"prompt\":false}}");
    return 0;
}

int32_t lk_updates_snooze_rollout_until(lk_updates *updates, uint64_t until) {
    if (scenario != 5 || (until && until != 4000000000)) return -1;
    fixture_quiet_set(quiet_snoozed, until != 0);
    return 0;
}

int32_t lk_updates_confirm(lk_updates *updates, const uint8_t *receipt, size_t len) {
    if (scenario != 5) return 0;
    atomic_fetch_add(&quiet[quiet_confirms], 1);
    quiet_wait(quiet_hold_confirm);
    int trial = fixture_quiet(quiet_trial);

    if (trial) {
        fixture_quiet_set(quiet_confirmed, trial);
        fixture_quiet_set(quiet_trial, 0);
    }

    return 0;
}

int32_t lk_updates_reject(lk_updates *updates, const uint8_t *receipt, size_t len) {
    if (scenario != 5) return 0;
    atomic_fetch_add(&quiet[quiet_rejects], 1);
    fixture_quiet_set(quiet_trial, 0);

    return 0;
}
lk_buffer lk_updates_error(lk_updates *updates) { return bytes("release fixture failure"); }
int32_t lk_bundle_entry(const uint8_t *embedded, size_t len, lk_buffer *wasm, lk_buffer *error) {
    *wasm = bytes("fixture");

    return 0;
}
void lk_buffer_release(lk_buffer buffer) { free(buffer.owner); }

struct lk_async_cancellation { atomic_int references; atomic_int cancelled; };
struct lk_async_job { lk_async_cancellation *token; };
static lk_async_job *pending_job;
static void *pending_context;
static void (*pending_callback)(void *, lk_worker_reply *);
static atomic_int async_started;
static atomic_int async_cancelled;

int fixture_async_started(void) { return atomic_load(&async_started); }
int fixture_async_cancelled(void) { return atomic_load(&async_cancelled); }

lk_async_job *lk_app_async(lk_app *app, const lk_request *request) {
    if (scenario != 3 || !app->service_polled || request->id != 1) abort();
    lk_async_job *job = calloc(1, sizeof(lk_async_job));
    job->token = calloc(1, sizeof(lk_async_cancellation));
    atomic_store(&job->token->references, 1);

    return job;
}

lk_async_cancellation *lk_async_cancellation_retain(const lk_async_job *job) {
    atomic_fetch_add(&job->token->references, 1);

    return job->token;
}

void lk_async_cancel(const lk_async_cancellation *token) {
    lk_async_cancellation *owned = (lk_async_cancellation *)token;

    if (owned && !atomic_exchange(&owned->cancelled, 1)) atomic_fetch_add(&async_cancelled, 1);
}

void lk_async_cancellation_release(lk_async_cancellation *token) {
    if (token && atomic_fetch_sub(&token->references, 1) == 1) free(token);
}

void lk_async_release(lk_async_job *job) {
    if (!job) return;
    lk_async_cancellation_release(job->token);
    free(job);
}

void lk_async_start(lk_async_job *job, void *context, void (*completed)(void *, lk_worker_reply *)) {
    pending_job = job;
    pending_context = context;
    pending_callback = completed;
    atomic_fetch_add(&async_started, 1);
}

static void *finish_async(void *unused) {
    lk_async_release(pending_job);
    pending_job = NULL;
    pending_callback(pending_context, NULL);

    return NULL;
}

void fixture_async_finish(void) {
    pthread_t thread;

    if (pthread_create(&thread, NULL, finish_async, NULL) != 0) abort();

    if (pthread_join(thread, NULL) != 0) abort();
}

/* The guest-thread ABI over the fixture app, run in place: each input does
 * its step at once, then notifies, as the guest thread does when a step ends.
 * The notification only posts a main-queue turn, so calling it here is safe. */
struct lk_guest {
    lk_app *app;
    lk_guest_callbacks callbacks;
    int render;
    int failed;
};

static int32_t guest_step(const lk_guest *guest) {
    lk_guest *owned = (lk_guest *)guest;

    if (!owned->failed && lk_app_poll_service(owned->app) < 0) owned->failed = 1;
    owned->render = 1;
    owned->callbacks.notify(owned->callbacks.context);

    return 0;
}

lk_guest *lk_guest_spawn(lk_app *app, lk_guest_callbacks callbacks) {
    lk_guest *guest = calloc(1, sizeof(lk_guest));
    guest->app = app;
    guest->callbacks = callbacks;

    return guest;
}

int32_t lk_guest_stop(lk_guest *guest) {
    guest->callbacks.release(guest->callbacks.context);
    free(guest);

    return 0;
}

void lk_guest_ack(const lk_guest *guest) {}

int32_t lk_guest_start(const lk_guest *guest, float width, float height) { return guest_step(guest); }
int32_t lk_guest_resize(const lk_guest *guest, float width, float height, bool dark) { return guest_step(guest); }
int32_t lk_guest_set_text_scale(const lk_guest *guest, float factor) { return guest_step(guest); }
int32_t lk_guest_fonts_changed(const lk_guest *guest) { return guest_step(guest); }
int32_t lk_guest_event(const lk_guest *guest, size_t node, uint32_t kind, const uint8_t *text, size_t len) {
    return 0;
}
int32_t lk_guest_key(const lk_guest *guest, size_t node, const uint8_t *text, size_t len, bool typing) {
    return 0;
}
int32_t lk_guest_events_settled(const lk_guest *guest) { return 1; }
/* The fixture guest never waits for a display frame, so the link stays paused. */
int32_t lk_guest_frame(const lk_guest *guest, uint64_t timestamp_ns, uint64_t period_ns) { return 0; }
int32_t lk_guest_frame_requested(const lk_guest *guest) { return 0; }
int32_t lk_guest_set_lifecycle(const lk_guest *guest, int32_t state) { return 0; }
int32_t lk_guest_wake(const lk_guest *guest) { return guest_step(guest); }
int32_t lk_guest_complete(const lk_guest *guest, uint64_t id, int32_t error, const uint8_t *data, size_t len) {
    abort();
}
int32_t lk_guest_complete_worker(const lk_guest *guest, uint64_t id, lk_worker_reply *reply) { abort(); }

lk_buffer lk_guest_take_render(const lk_guest *guest) {
    lk_guest *owned = (lk_guest *)guest;

    if (!owned->render || owned->failed) return (lk_buffer){NULL, 0, NULL};
    owned->render = 0;

    return lk_app_render_binary(owned->app);
}

int32_t lk_guest_next_request(const lk_guest *guest, lk_request *out, lk_rust_worker **worker,
    lk_async_job **job) {
    if (guest->failed || lk_app_next_request(guest->app, out) != 1) return 0;
    *worker = lk_app_worker(guest->app, out);
    *job = lk_app_async(guest->app, out);

    return 1;
}

int64_t lk_guest_next_cancelled(const lk_guest *guest) { return lk_app_next_cancelled(guest->app); }
int32_t lk_guest_has_rive(const lk_guest *guest) { return 0; }
int32_t lk_guest_rive_tick(const lk_guest *guest, double elapsed, float scale, uint32_t flags,
    const size_t *visible, size_t count) {
    abort();
}
lk_buffer lk_guest_take_rive_frame(const lk_guest *guest, size_t *node, uint32_t *width, uint32_t *height) {
    return (lk_buffer){NULL, 0, NULL};
}

int32_t lk_guest_failed(const lk_guest *guest) { return guest->failed; }
lk_buffer lk_guest_error(const lk_guest *guest) { return lk_app_error(guest->app); }
