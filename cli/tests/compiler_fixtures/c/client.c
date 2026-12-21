
#include "demo/sdk.h"
#include <assert.h>
#include <string.h>

void check_sdk(void) {
    lib_sdk_t *sdk = NULL;
    lib_sdk_config_t bad = {.base_url = "https://invalid.example"};
    lib_sdk_config_t cfg = {.base_url = "memory://"};
    assert(lib_sdk_create(NULL, &sdk) == LIB_STATUS_INVALID_ARGUMENT);
    assert(lib_sdk_create(&bad, &sdk) == LIB_STATUS_UNAVAILABLE && sdk == NULL);
    assert(lib_sdk_create(&cfg, &sdk) == LIB_STATUS_OK && sdk != NULL);
    lib_resource_surface_t *surface = lib_sdk_resource_surface(sdk);
    char bytes[7];
    memset(bytes, '-', sizeof bytes);
    lib_resource_view_t view = {bytes, 5, 17, false};
    lib_error_t error;
    assert(lib_resource_surface_get(NULL, "sample", 6, &view, NULL) == LIB_STATUS_INVALID_ARGUMENT);
    assert(lib_resource_surface_get(surface, "sample", 6, &view, &error)
           == LIB_STATUS_BUFFER_TOO_SMALL);
    assert(error.status == LIB_STATUS_BUFFER_TOO_SMALL && !strcmp(error.code, "invalid"));
    assert(lib_resource_surface_get(surface, "missing", 7, &view, &error) == LIB_STATUS_NOT_FOUND);
    assert(!strcmp(error.code, "missing") && !error.retryable);
    assert(view.id_len == 17 && !view.active && !memcmp(bytes, "-------", 7));
    view.id_cap = 6;
    assert(lib_resource_surface_get(surface, "sample", 6, &view, NULL) == LIB_STATUS_OK);
    assert(view.id_len == 6 && view.active && !memcmp(bytes, "sample-", 7));
    lib_sdk_destroy(sdk);
    lib_sdk_destroy(NULL);
}
