
import modules.{module}.api.surfaces.surface;

fn fake_fetch(query: const ResourceFetchQuery&, out: ResourceEntity&) -> ResourceErrorKind {
    assert(query.timeout_ms == 100 && query.id_len == 1 && query.id.len == 1);
    if query.id[0] == 66 {
        return ResourceErrorKind.not_found;
    }
    if query.id[0] == 67 {
        out.id = [];
        out.id_len = 1;
        return ResourceErrorKind.none;
    }
    assert(query.id[0] == 65);
    out.id = query.id;
    out.id_len = query.id_len;
    out.active = false;
    return ResourceErrorKind.none;
}

fn main() {
    let gateway = ResourceGatewayPort { endpoint_id: 1, default_timeout_ms: 100 };
    let loader = LoadResourceUseCase { gateway: gateway, max_retries: 0 };
    let surface = ResourceSurface { load_resource: loader };
    var view = ResourceView { id: [88], id_len: 1, active: true };
    var err = SdkError { status: SdkStatus.ok, code: [], code_len: 0, retryable: false };
    var output: u8[>..] = [];
    var n: i64 = -1;
    while n <= 65 {
        if n != 1 {
            let bad = ResourceId { value: [65], len: n };
            let ok, status = resource_surface_get_with(surface, bad, view, err, fake_fetch);
            assert(!ok && status == SdkStatus.invalid_argument && view.id[0] == 88);
            assert(err.code_len == 7 && err.code[..] == "invalid" && !err.retryable);
            let malformed = ResourceView { id: [65], id_len: n, active: true };
            assert(resource_surface_export_id(malformed, output) == SdkStatus.invalid_argument);
            assert(output.len == 0);
        }
        n = n + 1;
    }
    let missing = ResourceId { value: [66], len: 1 };
    let absent, failure = resource_surface_get_with(surface, missing, view, err, fake_fetch);
    assert(!absent && failure == SdkStatus.not_found && view.id[0] == 88);
    assert(err.code_len == 7 && err.code[..] == "missing");
    let corrupt = ResourceId { value: [67], len: 1 };
    let accepted, bad_data = resource_surface_get_with(surface, corrupt, view, err, fake_fetch);
    assert(!accepted && bad_data == SdkStatus.unavailable && err.retryable && view.id[0] == 88);
    let valid = ResourceId { value: [65, 88], len: 1 };
    let found, status = resource_surface_get_with(surface, valid, view, err, fake_fetch);
    assert(found && status == SdkStatus.ok && !view.active);
    assert(resource_surface_export_id(view, output) == SdkStatus.ok);
    assert(output.len == 1 && output[0] == 65);
}
