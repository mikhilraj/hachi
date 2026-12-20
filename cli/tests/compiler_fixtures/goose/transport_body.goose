 {
    assert(timeout_ms == 100 && resource_id.len == 1);
    if resource_id[0] == 65 { out_active = 1; return 0; }
    if resource_id[0] == 66 { out_active = 0; return 0; }
    if resource_id[0] == 67 { return 0; }
    if resource_id[0] == 68 { out_active = 2; return 0; }
    if resource_id[0] == 69 { return 1; }
    if resource_id[0] == 70 { return 2; }
    out_active = 1;
    return -1;
}