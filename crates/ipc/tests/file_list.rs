use clipargo_ipc::file_list::paths;

#[test]
fn paths_skip_comments_and_markers_and_decode_names() {
    let list = b"copy\r\n# comment\r\nfile:///tmp/a%20b.txt\r\n\r\nsmb://host/Share%2Fx\r\n";
    let got: Vec<_> = paths(list).map(|p| p.into_owned()).collect();
    assert_eq!(got, [&b"/tmp/a b.txt"[..], b"smb://host/Share/x"]);
}

#[test]
fn control_bytes_stay_encoded() {
    let list = b"file:///tmp/two%0Alines\nfile:///tmp/%1B%5B201~esc%7F\nfile:///tmp/raw\x1b[201~\x7f\tx\nfile:///tmp/%e2%82%ac%";
    let got: Vec<_> = paths(list).map(|p| p.into_owned()).collect();
    let want = [
        &b"/tmp/two%0Alines"[..],
        b"/tmp/%1B[201~esc%7F",
        b"/tmp/raw%1B[201~%7F%09x",
        "/tmp/€%".as_bytes(),
    ];
    assert_eq!(got, want);
}
