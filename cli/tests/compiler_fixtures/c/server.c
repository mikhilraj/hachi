
#include "lib_app_wiring.h"
#include <assert.h>
#include <string.h>
void check_sdk(void);

typedef struct fake {
    char data[129];
    bool archived, fail_alloc;
    unsigned writes;
} fake_t;

static void *allocate(void *ctx, size_t len, size_t align) {
    fake_t *db = ctx;
    assert(align == _Alignof(char) && len <= sizeof(db->data));
    return db->fail_alloc ? NULL : db->data;
}

static lib_books_domain_status_t query(void *ctx, const char *sql, const char *param,
                                      size_t len, uint32_t timeout, bool *out) {
    fake_t *db = ctx;
    assert(strstr(sql, "$1") && timeout == 500 && len == 1);
    if (*param == 'n') return LIB_BOOKS_DOMAIN_NOT_FOUND;
    if (*param == 'x') return LIB_BOOKS_DOMAIN_UNAVAILABLE;
    *out = db->archived;
    return LIB_BOOKS_DOMAIN_OK;
}

static lib_books_domain_status_t update(void *ctx, const char *sql, const char *param,
                                       size_t len, uint32_t timeout, uint64_t *rows) {
    fake_t *db = ctx;
    assert(strstr(sql, "$1") && strstr(sql, "archived = FALSE") && timeout == 500);
    assert(len == 1 && param == db->data);
    ++db->writes;
    if (*param == 'w') return LIB_BOOKS_DOMAIN_UNAVAILABLE;
    *rows = *param == 'r' ? 0 : 1;
    db->archived = *rows == 1;
    return LIB_BOOKS_DOMAIN_OK;
}

static void expect(lib_wired_app_t *app, const char *id, int expected, const char *code) {
    lib_books_http_response_t resp;
    assert(lib_books_handle_archive(&app->endpoint, id, strlen(id), &resp) == 0);
    assert(resp.status_code == expected);
    if (code) assert(!strcmp(resp.registry_error_code, code));
    else assert(resp.registry_error_code == NULL);
}

int main(void) {
    check_sdk();
    fake_t db = {0};
    lib_arena_t arena = {&db, allocate};
    lib_books_db_vtable_t ops = {query, update};
    lib_server_config_t config = {"localhost", 8080, 0};
    lib_wired_app_t app;
    assert(lib_build_wired_app(&config, &ops, &db, &arena, &app) == LIB_BOOTSTRAP_INVALID_ARGUMENT);
    config.query_timeout_ms = 500;
    assert(lib_build_wired_app(&config, &ops, &db, &arena, &app) == LIB_BOOTSTRAP_OK);
    expect(&app, "", 400, "invalid");
    expect(&app, "n", 404, "missing");
    expect(&app, "x", 503, "offline");
    db.fail_alloc = true;
    expect(&app, "a", 503, "offline");
    db.fail_alloc = false;
    assert(db.writes == 0);
    expect(&app, "w", 503, "offline");
    expect(&app, "r", 409, "conflict");
    expect(&app, "a", 204, NULL);
    expect(&app, "a", 409, "conflict");
    assert(db.writes == 3);
}
