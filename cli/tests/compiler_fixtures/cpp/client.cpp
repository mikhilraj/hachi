
#include "demo/runtime.hpp"

#include <cassert>
#include <type_traits>
#include <utility>

using namespace demo::runtime::loans;
using application::RuntimeAppError;
using presentation::build_runtime_facade;
static_assert(std::is_same_v<decltype(build_runtime_facade("a")), presentation::RuntimeLoanFacade>);

int main() {
    auto facade = build_runtime_facade("a");
    const auto missing = facade.close_loan("b");
    assert(!missing && missing.error() == RuntimeAppError::LoanNotFound);
    assert(application::error_code(missing.error()) == "missing");
    const auto result = facade.close_loan("a");
    static_assert(std::is_same_v<decltype(result)::value_type, application::RuntimeLoanView>);
    assert(result && result->loan_id == "a" && !result->active);
    auto moved = std::move(facade);
    const auto repeated = moved.close_loan("a");
    assert(!repeated && repeated.error() == RuntimeAppError::LoanAlreadyClosed);
    assert(application::error_code(repeated.error()) == "conflict");
    const auto empty = facade.close_loan("a");
    assert(!empty && empty.error() == RuntimeAppError::Unavailable);
    assert(application::error_code(empty.error()) == "unavailable");
    auto other = build_runtime_facade("a");
    assert(other.close_loan("a").has_value());
}
