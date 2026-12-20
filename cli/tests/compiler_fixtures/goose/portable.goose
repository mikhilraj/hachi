
import src.runtime;
fn save_in_memory(port: ItemStorePort&, state: ItemState) -> ItemError {
    assert(!state.active);
    port.writes_recorded = port.writes_recorded + 1;
    return ItemError.None;
}

fn main() {
    let port = ItemStorePort { store_handle: 1, writes_recorded: 0 };
    let use_case = CloseItemUseCase { store: port };
    var facade = ItemFacade { close_item: use_case };
    let input = CloseItemInput { item_id: [1], active: true };
    let out, err = item_facade_close(facade, input, save_in_memory);
    assert(err == AppError.None && !out.active);
    assert(facade.close_item.store.writes_recorded == 1);
    let missing = CloseItemInput { item_id: [], active: true };
    let empty, invalid = item_facade_close(facade, missing, save_in_memory);
    assert(invalid == AppError.InvalidArgument);
    let closed = CloseItemInput { item_id: [1], active: false };
    let ignored, conflict = item_facade_close(facade, closed, save_in_memory);
    assert(conflict == AppError.ItemAlreadyClosed);
    assert(facade.close_item.store.writes_recorded == 1);
}
