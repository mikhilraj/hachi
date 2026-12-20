
import modules.books.presentation.endpoints.archive_endpoint;

fn save(port: ItemRepositoryPort, id: const u8[:]) -> PortError {
    assert(id[0] != 88);
    return PortError.Ok;
}

fn main() {
    let cfg = HttpEndpointConfig { max_body_bytes: 32, h2o_host_handle: 1 };
    let port = ItemRepositoryPort { repo_handle: 1, timeout_ms: 100 };
    let uc = ArchiveUseCase { port: port, max_id_len: 64 };
    let request, poll = next_archive_request(cfg);
    assert(poll == RequestPoll.Ready && request.command.item_id.len == 0);
    let bad = ArchiveItemCommand { item_id: [88], item_id_len: 1 };
    let rejected, sent = handle_archive_request(cfg, 1, 33, bad, uc, save);
    assert(rejected.status_code == 400 && sent == DispatchError.Ok);
    let valid = ArchiveItemCommand { item_id: [65], item_id_len: 1 };
    let frame, err = handle_archive_request(cfg, 2, 32, valid, uc, save);
    assert(frame.status_code == 200 && err == DispatchError.SendFailed);
    let fail = ArchiveItemCommand { item_id: [66], item_id_len: 1 };
    let fallback, failed = handle_archive_request(cfg, 1, 32, fail, uc, save);
    assert(fallback.status_code == 500 && failed == DispatchError.EncodeFailed);
}
