
import modules.{module}.application.orchestration.archive_use_case;

fn fake_save(port: ItemRepositoryPort, id: const u8[:]) -> PortError {
    assert(port.repo_handle == 42 && port.timeout_ms == 100);
    assert(id.len == 1);
    if id[0] == 66 { return PortError.NotFound; }
    if id[0] == 67 { return PortError.Timeout; }
    assert(id[0] == 65);
    return PortError.Ok;
}

fn main() {
    let repo = ItemRepositoryPort { repo_handle: 42, timeout_ms: 100 };
    let uc = ArchiveUseCase { port: repo, max_id_len: 64 };
    var n: i64 = -1;
    while n <= 65 {
        if n != 1 {
            let bad = ArchiveItemCommand { item_id: [88], item_id_len: n };
            let empty, invalid = execute_archive_use_case(uc, bad, fake_save);
            assert(invalid == AppError.ValidationFailed && !empty.archived);
        }
        n = n + 1;
    }
    let missing = ArchiveItemCommand { item_id: [66], item_id_len: 1 };
    let absent, miss = execute_archive_use_case(uc, missing, fake_save);
    assert(miss == AppError.NotFound && !absent.archived);
    let timeout = ArchiveItemCommand { item_id: [67], item_id_len: 1 };
    let failed, unavailable = execute_archive_use_case(uc, timeout, fake_save);
    assert(unavailable == AppError.Unavailable && !failed.archived);
    let valid = ArchiveItemCommand { item_id: [65, 88], item_id_len: 1 };
    let archived, ok = execute_archive_use_case(uc, valid, fake_save);
    assert(ok == AppError.Ok && archived.archived);
    assert(archived.item_id.len == 1 && archived.item_id[0] == 65);
}
