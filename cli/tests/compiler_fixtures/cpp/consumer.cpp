
#include "demo/sdk.hpp"
#include <cassert>
#include <type_traits>
#include <utility>

using namespace demo::sdk::books::api;

void check_sdk() {
    const demo::sdk::kernel::ResourceId id{"A"};
    assert(!id.empty() && id.view() == "A");
    static_assert(!std::is_copy_constructible_v<ResourceSurface>);
    auto sdk = create_resource_surface();
    assert(sdk);
    auto surface = std::move(*sdk);
    assert(sdk->get_resource("A").error().code == "internal");
    const auto found = surface.get_resource("A");
    assert(found && found->resource_id == "A" && found->active);
    assert(surface.get_resource("").error().code == "missing");
}
