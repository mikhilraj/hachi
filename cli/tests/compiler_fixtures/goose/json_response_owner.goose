
fn yyjson_write_archive_result(id: const u8[:], archived: bool, out: u8[>..]&) -> i32 {
    assert(archived);
    if id[0] == 66 { return -1; }
    out.push(123);
    out.push(125);
    return 0;
}

fn yyjson_write_error(code: const u8[:], out: u8[>..]&) -> i32 {
    assert(code == "invalid");
    out.push(123);
    out.push(125);
    return 0;
}
