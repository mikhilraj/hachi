
#include "demo_runtime_wiring.h"
#include <assert.h>

void exercise_public_api(demo_loan_facade_t facade);

int main(void) {
    const char id[] = {'a', '\0', 'b'};
    demo_runtime_context_t first, second;
    demo_loan_facade_t facade = {0};
    demo_close_loan_input_t input = {id, sizeof id, true};
    demo_close_loan_output_t out = {0};
    assert(demo_build_runtime_facade(&first, id, 0, &facade) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    assert(demo_loan_facade_close(&facade, &input, &out) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);

    assert(demo_build_runtime_facade(&first, id, sizeof id, &facade) == DEMO_RUNTIME_APP_ERROR_NONE);
    const demo_loan_store_vtable_t *valid = first.port.vtable;
    const demo_loan_store_vtable_t broken = {0};
    first.port.vtable = &broken;
    assert(demo_loan_facade_close(&facade, &input, &out) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    first.port.vtable = valid;
    exercise_public_api(facade);
    assert(first.memory.writes_recorded == 1 && !first.memory.state.active);
    assert(first.memory.state.loan_id.ptr == id);

    assert(demo_build_runtime_facade(&second, id, sizeof id, &facade) == DEMO_RUNTIME_APP_ERROR_NONE);
    exercise_public_api(facade);
    assert(second.memory.writes_recorded == 1 && first.memory.writes_recorded == 1);
    return 0;
}
