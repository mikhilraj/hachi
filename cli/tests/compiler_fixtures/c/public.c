
#include "sample/runtime.h"
#include <assert.h>

/* A host may already use the SDK's application error type. */
typedef struct demo_app_error_s demo_app_error_t;

void exercise_public_api(demo_loan_facade_t facade) {
    const char id[] = {'a', '\0', 'b'};
    demo_close_loan_input_t input = {id, sizeof id, true};
    demo_close_loan_output_t out = {NULL, 0, true};
    assert(demo_loan_facade_close(NULL, &input, &out) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    assert(demo_loan_facade_close(&facade, NULL, &out) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    assert(demo_loan_facade_close(&facade, &input, NULL) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    demo_close_loan_input_t invalid = {NULL, 3, true};
    assert(demo_loan_facade_close(&facade, &invalid, &out) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    demo_close_loan_input_t other = {"a\0x", 3, true};
    assert(demo_loan_facade_close(&facade, &other, &out) == DEMO_RUNTIME_APP_ERROR_LOAN_NOT_FOUND);
    input.active = false;
    assert(demo_loan_facade_close(&facade, &input, &out) == DEMO_RUNTIME_APP_ERROR_LOAN_ALREADY_CLOSED);
    assert(out.loan_id_ptr == NULL && out.loan_id_len == 0 && out.active);
    input.active = true;
    assert(demo_loan_facade_close(&facade, &input, &out) == DEMO_RUNTIME_APP_ERROR_NONE);
    assert(out.loan_id_ptr == id && out.loan_id_len == sizeof id && !out.active);
    out.active = true;
    assert(demo_loan_facade_close(&facade, &input, &out) == DEMO_RUNTIME_APP_ERROR_LOAN_ALREADY_CLOSED);
    assert(out.active);
}
