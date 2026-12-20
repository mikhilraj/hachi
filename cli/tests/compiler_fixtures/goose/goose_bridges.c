/* Offline Goose v2026.6 owner doubles. Letters select cases in the rendered test drivers. */
#include "goose.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* const u8[:] borrows this slice. Goose scalar references may be unaligned. */
typedef struct { uint8_t *data; int64_t len; } sl_u8;

static int same(sl_u8 value, const char *text) {
    return value.len == (int64_t)strlen(text) && !memcmp(value.data, text, (size_t)value.len);
}

int32_t demo_http_fetch_resource_state(sl_u8 id, uint32_t timeout, int32_t *out) {
    assert(out && id.len > 0);
    if (id.data[0] == 'H') {
        assert(id.len == 64 && id.data[63] == 'Z' && timeout == 9000);
    } else {
        assert(id.len == 1 && timeout == 100);
    }
    int32_t active = 1;
    switch (id.data[0]) {
        case 'A': case 'H': break;
        case 'B': active = 0; break;
        case 'C': return 0; /* Missing output. */
        case 'D': active = 2; break;
        case 'E': return 1;
        case 'F': return 2;
        case 'G': break; /* Valid-looking output on failure. */
        default: return -1;
    }
    memcpy(out, &active, sizeof(active));
    return id.data[0] == 'G' ? -1 : 0;
}

uint64_t gs_host_uv_monotonic_ms(void) { return 99; }

/* The native entry opens a loop and store, polls synchronously, then closes in reverse. */
static const char *runtime_case;
static int loop_open, store_open, polls, saves;

static int scenario(const char *name) { return !strcmp(runtime_case, name); }

static void verify_runtime(void) {
    assert(!loop_open && !store_open);
    if (scenario("open") || scenario("store")) assert(polls == 0 && saves == 0);
    else if (scenario("stop") || scenario("poll")) assert(polls == 1 && saves == 0);
    else if (scenario("save")) assert(polls == 1 && saves == 1);
    else assert(polls == 3 && saves == 2);
    puts("runtime verified");
    fflush(stdout);
}

int64_t gs_host_uv_open(void) {
    assert(!runtime_case);
    runtime_case = getenv("GOOSE_TEST_RUNTIME");
    if (!runtime_case) abort();
    if (scenario("open")) {
        verify_runtime();
        return 0;
    }
    loop_open = 1;
    return 17;
}

int64_t gs_host_store_open(void) {
    assert(loop_open && !store_open);
    if (scenario("store")) return 0;
    store_open = 1;
    return 41;
}

int32_t gs_host_uv_next(int64_t handle, gs_rref id, int32_t *active) {
    assert(handle == 17 && loop_open && store_open && polls == saves);
    ++polls;
    if (scenario("poll")) return -1;
    if (scenario("stop") || polls == 3) return 0;
    int32_t value = 1;
    memcpy(active, &value, sizeof(value));
    gs_bld_append(id, polls == 1 ? "X" : "Y", 1);
    return 1;
}

int32_t gs_host_store_close(int64_t handle) {
    assert(handle == 41 && loop_open && store_open);
    store_open = 0;
    return scenario("close") ? -1 : 0;
}

int32_t gs_host_uv_close(int64_t handle) {
    assert(handle == 17 && loop_open && !store_open);
    loop_open = 0;
    verify_runtime();
    return 0;
}

int32_t gs_host_store_persist_item(int64_t store, sl_u8 id, uint8_t active, gs_rref diag) {
    if (runtime_case) {
        assert(store == 41 && loop_open && store_open && !active && polls == saves + 1);
        ++saves;
        assert(same(id, saves == 1 ? "X" : "Y"));
        return scenario("save") ? -1 : 0;
    }
    assert(store == 1 && id.len == 1 && !active);
    if (id.data[0] == 2) {
        gs_bld_append(diag, "offline", 7);
        return -1;
    }
    assert(id.data[0] == 1);
    return 0;
}

int32_t gs_platform_clock_now_ms(int64_t *out) {
    int64_t now = 99;
    memcpy(out, &now, sizeof(now));
    return 0;
}

int32_t gs_libpq_exec_param_archive(uint64_t pool, sl_u8 sql, sl_u8 id, uint32_t timeout,
                                   uint64_t *rows) {
    assert(pool == 42 && timeout == 100 && id.len == 1 && rows);
    assert(same(sql, "UPDATE catalog_items SET archived = TRUE WHERE id = $1 AND archived = FALSE"));
    if (id.data[0] == 'C') return -2;
    if (id.data[0] == 'F') return -1;
    uint64_t count = id.data[0] == 'B' ? 0 : 1;
    memcpy(rows, &count, sizeof(count));
    return 0;
}

int32_t gs_yyjson_encode_snapshot(sl_u8 id, uint8_t archived, gs_rref out) {
    assert(same(id, "A") && !archived);
    gs_bld_append(out, "{}", 2);
    return 0;
}

int32_t gs_yyjson_write_archive_result(sl_u8 id, uint8_t archived, gs_rref out) {
    assert(id.len == 1 && archived);
    if (id.data[0] == 'D') {
        gs_bld_append(out, "partial", 7);
        return -1;
    }
    gs_bld_append(out, "{}", 2);
    return 0;
}

int32_t gs_yyjson_write_error(sl_u8 code, gs_rref out) {
    if (same(code, "invalid")) {
        gs_bld_append(out, "partial", 7);
        return -1;
    }
    assert(same(code, "missing") || same(code, "offline"));
    gs_bld_append(out, "{\"code\":\"", 9);
    gs_bld_append(out, code.data, code.len);
    gs_bld_append(out, "\"}", 2);
    return 0;
}

/* The server polls one request at a time and releases its host before its pool. */
static const char *backend_case;
static int pool_open, host_open, requests, responses;

static int server_case(const char *name) { return !strcmp(backend_case, name); }

static void verify_backend(void) {
    assert(!host_open && !pool_open);
    if (server_case("pool") || server_case("bind")) assert(!requests && !responses);
    else if (server_case("stop") || server_case("poll") || server_case("handle"))
        assert(requests == 1 && !responses);
    else if (server_case("send")) assert(requests == 1 && responses == 1);
    else assert(requests == 5 && responses == 4);
    puts("backend verified");
    fflush(stdout);
}

uint64_t gs_open_archive_pool(uint32_t timeout) {
    assert(!backend_case && timeout == 100);
    backend_case = getenv("GOOSE_TEST_BACKEND");
    if (!backend_case) abort();
    if (server_case("pool")) {
        verify_backend();
        return 0;
    }
    pool_open = 1;
    return 42;
}

void gs_close_archive_pool(uint64_t pool) {
    assert(pool == 42 && pool_open && !host_open);
    pool_open = 0;
    verify_backend();
}

uint64_t gs_h2o_open_host(uint16_t port, int64_t limit) {
    assert(pool_open && !host_open && port == 8080 && limit == 65536);
    if (server_case("bind")) return 0;
    host_open = 1;
    return 77;
}

void gs_h2o_close_host(uint64_t host) {
    assert(host == 77 && pool_open && host_open);
    host_open = 0;
}

int32_t gs_h2o_next_archive(uint64_t host, uint64_t *request, int64_t *size, gs_rref id) {
    assert(host == 77 && pool_open && host_open && requests == responses);
    ++requests;
    if (server_case("stop") || requests == 5) return 0;
    if (server_case("poll")) return -1;
    if (server_case("handle")) return 1; /* Missing handle. */
    uint8_t key = server_case("send") ? 'E' : (uint8_t)('A' + requests - 1);
    uint64_t handle = key;
    int64_t length = 10;
    memcpy(request, &handle, sizeof(handle));
    memcpy(size, &length, sizeof(length));
    gs_bld_append(id, &key, 1);
    return 1;
}

int32_t gs_h2o_send_json_response(uint64_t handle, uint16_t status, sl_u8 body) {
    if (backend_case) {
        assert(pool_open && host_open && requests == responses + 1);
        ++responses;
    }
    switch (handle) {
        case 'A': case 'E': assert(status == 200 && same(body, "{}")); break;
        case 'B': assert(status == 404 && same(body, "{\"code\":\"missing\"}")); break;
        case 'C': assert(status == 503 && same(body, "{\"code\":\"offline\"}")); break;
        case 'D': case 'F':
            assert(status == 500 && same(body, "{\"status\":\"error\",\"error\":{\"code\":\"internal\","
                                               "\"message\":\"Internal error\",\"details\":[]}}"));
            break;
        default: assert(0);
    }
    return handle == 'E' ? -1 : 0;
}
