
fn h2o_next_archive(host: u64, handle: u64&, body_len: i64&, id: u8[>..]&) -> i32 {
    handle = host;
    body_len = 100;
    var i: i64 = 0;
    while i < 65 {
        id.push(65);
        i = i + 1;
    }
    return 1;
}

fn h2o_send_json_response(handle: u64, status: u16, body: const u8[:]) -> i32 {
    assert(body.len > 0 && body[0] == 123);
    if handle == 2 { return -1; }
    return 0;
}
