
fn main() {
    let cfg = ServerBootstrapConfig { listen_port: 8080, query_timeout_ms: 100, max_body_bytes: 32 };
    let graph, boot = assemble_wired_server(cfg, 42, 1);
    assert(boot == BootstrapError.Ok);
    var key: u8 = 'A';
    while key <= 'F' {
        let cmd = ArchiveItemCommand { item_id: [key], item_id_len: 1 };
        let frame, err = dispatch_archive(graph, key, 10, cmd);
        assert(frame.body_len > 0);
        if key == 'A' { assert(frame.status_code == 200 && err == DispatchError.Ok); }
        if key == 'B' { assert(frame.status_code == 404 && err == DispatchError.Ok); }
        if key == 'C' { assert(frame.status_code == 503 && err == DispatchError.Ok); }
        if key == 'D' { assert(frame.status_code == 500 && err == DispatchError.EncodeFailed); }
        if key == 'E' { assert(frame.status_code == 200 && err == DispatchError.SendFailed); }
        if key == 'F' { assert(frame.status_code == 500 && err == DispatchError.EncodeFailed); }
        key = key + 1;
    }
    let item, domain_err = create_domain_item("A");
    assert(domain_err == DomainError.Ok);
    var output: u8[>..] = [];
    let encoded = encode_outbound_snapshot(graph.codec, snapshot_from_item(item), output);
    assert(encoded == CodecError.Ok && output[..] == "{}");
    let clock = SystemClockFacade { offset_ms: 1 };
    let ms, clock_status = system_clock_now_ms(clock);
    assert(clock_status == ClockStatus.Ok && ms == 100);
}
