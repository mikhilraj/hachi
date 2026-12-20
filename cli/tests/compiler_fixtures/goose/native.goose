
import src.wiring.wiring;
import modules.shared.clock.infrastructure.clock_adapter;
fn main() {
    let store = HostItemStore { store_handle: 1, writes_recorded: 0 };
    var facade = build_runtime_facade(store);
    let input = CloseItemInput { item_id: [1], active: true };
    let out, err = runtime_close_item(facade, input);
    assert(err == AppError.None && !out.active);
    assert(facade.close_item.store.writes_recorded == 1);
    let bad = CloseItemInput { item_id: [2], active: true };
    let empty, failed = runtime_close_item(facade, bad);
    assert(failed == AppError.Unavailable && facade.close_item.store.writes_recorded == 1);
    let clock = ClockAdapter { monotonic_offset_ms: 1 };
    assert(clock_adapter_monotonic_ms(clock) == 100);
}
