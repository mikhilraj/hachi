
fn main() {
    let cfg = SdkConfig { timeout_ms: 100, max_connections: 1, tls_verify_peer: true, wal_mode: true };
    let sdk, status = create_sdk(cfg);
    assert(status == SdkStatus.ok);
    let surface = sdk_resource_surface(sdk);
    var view = ResourceView { id: [], id_len: 0, active: false };
    var err = SdkError { status: status, code: [], code_len: 0, retryable: false };
    var key: u8 = 'A';
    while key <= 'G' {
        let id = ResourceId { value: [key, 88], len: 1 };
        let ok, result = resource_surface_get(surface, id, view, err);
        if key <= 'B' {
            assert(ok && result == SdkStatus.ok);
            if key == 'A' { assert(view.active); } else { assert(!view.active); }
            assert(view.id_len == 1 && view.id[0] == key);
        } else {
            assert(!ok && err.status == result);
            assert(view.id_len == 1 && view.id[0] == 'B' && !view.active);
            if key == 'E' {
                assert(result == SdkStatus.not_found && !err.retryable && err.code[..] == "missing");
            } else if key == 'F' {
                assert(result == SdkStatus.conflict && !err.retryable && err.code[..] == "conflict");
            } else {
                assert(result == SdkStatus.unavailable && err.retryable && err.code[..] == "offline");
            }
        }
        key = key + 1;
    }
    var output: u8[>..] = [];
    assert(resource_surface_export_id(view, output) == SdkStatus.ok && output[..] == "B");
    let app_err = AppResourceError {
        kind: AppErrorKind.none, registry_code: [], registry_code_len: 0, retryable: false,
    };
    assert(!app_error_is_retryable(app_err));
}
