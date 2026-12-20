
#include "app_wiring.hpp"
#include "books/infrastructure/adapters/json_payload_adapter.hpp"
#include <cassert>
#include <type_traits>

using namespace demo::books;
void check_sdk();

struct FakeDb final : infrastructure::persistence::ParameterizedDbClient {
    mutable bool archived = false;
    mutable int writes = 0;

    std::optional<bool> query_archived_state(std::string_view sql, std::string_view id,
                                             std::chrono::milliseconds limit) const override {
        assert(sql.contains("$1") && limit.count() > 0);
        if (id == "missing") return std::nullopt;
        if (id == "offline") throw 1;
        return archived;
    }

    bool archive_if_active(std::string_view sql, std::string_view id,
                           std::chrono::milliseconds limit) const override {
        assert(sql.contains("$1") && sql.contains("archived = FALSE") && limit.count() > 0);
        ++writes;
        if (id == "concurrent") return false;
        archived = true;
        return true;
    }
};

int main() {
    check_sdk();

    static_assert(!std::is_aggregate_v<domain::models::CatalogItem>);
    assert(!domain::models::CatalogItem::create(""));
    auto db = std::make_shared<FakeDb>();
    auto controller = demo::bootstrap::build_catalog_controller(db);
    assert(controller.handle_archive("").http_status == 400);
    assert(controller.handle_archive("missing").registry_error_code == "missing");
    assert(controller.handle_archive("offline").http_status == 503);
    assert(db->writes == 0);
    assert(controller.handle_archive("concurrent").http_status == 409);
    assert(controller.handle_archive("A").http_status == 204);
    assert(controller.handle_archive("A").registry_error_code == "conflict");
    assert(db->writes == 2);

    infrastructure::adapters::JsonPayloadAdapter codec;
    const auto parsed = codec.decode_id("{}", [](auto) { return std::string("A"); });
    assert(parsed && parsed->item_id == "A");
    assert(!codec.decode_id("{}", [](auto) -> std::string { throw 1; }));
}
