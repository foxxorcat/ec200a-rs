//! Process tests with synthetic bytes and a loopback client. No SDK, external
//! diff software, USB enumeration, or live Port3 operations.
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    process::{Child, Command, Output, Stdio},
    time::Duration,
};

fn fixture() -> (tempfile::TempDir, Vec<u8>, Value) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    fs::create_dir_all(&root).unwrap();
    let tmp = tempfile::Builder::new()
        .prefix("fota-")
        .tempdir_in(root)
        .unwrap();
    let bytes: Vec<_> = (0..5216).map(|i| i as u8).collect();
    let manifest = json!({
        "len": bytes.len(), "sha256": "a151129a7c33fa5010ef035f7eadbfee88a7cef0538d50077cf6fb1c70854a88",
        "base_fw": "EC200ACNHAR01A01M16_OCPU_QPY_BETA0905",
        "old_app_sha256": "a".repeat(64), "new_app_sha256": "b".repeat(64),
    });
    fs::write(tmp.path().join("payload"), &bytes).unwrap();
    fs::write(tmp.path().join("manifest.json"), manifest.to_string()).unwrap();
    (tmp, bytes, manifest)
}

fn cli(dir: &Path, command: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ec200a-cli"));
    cmd.env_remove("EC200A_OUTPUT")
        .current_dir(dir)
        .env("EC200A_HOME", dir.join("absent"))
        .env_remove("EC200A_FOTA_TOOL")
        .stdin(Stdio::null())
        .args(["fota", command, "--pkg", "payload"]);
    cmd
}

fn invoke(dir: &Path, command: &str, args: &[&str], success: bool) -> Output {
    let result = cli(dir, command).args(args).output().unwrap();
    assert_eq!(result.status.success(), success, "{result:?}");
    assert!(!dir.join("absent").exists());
    result
}

#[test]
fn inspect_and_simulate_without_sdk_or_devices() {
    let (tmp, _, manifest) = fixture();
    let dir = tmp.path();
    let json = invoke(dir, "inspect", &["--json"], true);
    assert_eq!(
        serde_json::from_slice::<Value>(&json.stdout).unwrap(),
        manifest
    );
    let port = if cfg!(windows) {
        "COM999"
    } else {
        "/dev/no-such-port"
    };
    let result = invoke(
        dir,
        "push",
        &["--dry-run", "--port", port, "--manifest", "manifest.json"],
        true,
    );
    let log = String::from_utf8(result.stdout).unwrap();
    for phrase in [
        "wait=300 s",
        "FOTA RECV CONFIRM 5216",
        "41 HEX blocks",
        "FOTA VERIFY",
        "FOTA COMMIT CONFIRM",
        "FOTA REBOOT CONFIRM",
        "USB disconnected",
        "VER FOTA-TEST-B",
        "DRY RUN PASS",
    ] {
        assert!(log.contains(phrase), "missing {phrase} in {log}");
    }
    fs::rename(dir.join("manifest.json"), dir.join("custom.json")).unwrap();
    let measured = invoke(dir, "inspect", &["--json"], true);
    assert_eq!(
        serde_json::from_slice::<Value>(&measured.stdout).unwrap(),
        json!({"len":5216,"sha256":manifest["sha256"]})
    );
    let named = invoke(
        dir,
        "inspect",
        &["--manifest", "custom.json", "--json"],
        true,
    );
    assert_eq!(named.stdout, json.stdout);
    invoke(dir, "inspect", &["--manifest", "missing"], false);
}

#[test]
fn reject_tamper_alignment_bounds_and_invalid_metadata() {
    let (tmp, mut data, manifest) = fixture();
    let dir = tmp.path();
    data[2] ^= 1;
    fs::write(dir.join("payload"), &data).unwrap();
    for (command, args) in [("inspect", "--json"), ("push", "--dry-run")] {
        let output = invoke(dir, command, &[args], false);
        assert!(String::from_utf8_lossy(&output.stderr).contains("SHA-256 mismatch"));
    }
    data[2] ^= 1;
    fs::write(dir.join("payload"), data).unwrap();
    let path = dir.join("manifest.json");
    for (key, value) in [
        ("len", json!(2056)),
        ("base_fw", json!("BETA0606")),
        ("old_app_sha256", json!("not a digest")),
        ("new_app_sha256", manifest["old_app_sha256"].clone()),
        ("extra", json!(0)),
    ] {
        let mut bad = manifest.clone();
        bad[key] = value;
        fs::write(&path, bad.to_string()).unwrap();
        invoke(dir, "inspect", &[], false);
    }
    fs::write(&path, b"{").unwrap();
    invoke(dir, "inspect", &[], false);
    fs::remove_file(path).unwrap();
    for size in [0, 2048, 2056, 2057, 0x3a0000, 0x3a0008] {
        fs::write(dir.join("payload"), vec![0; size]).unwrap();
        invoke(dir, "inspect", &[], matches!(size, 2056 | 0x3a0000));
    }
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn loopback_get_head_and_only_two_static_routes() {
    let (tmp, bytes, manifest) = fixture();
    let dir = tmp.path();
    let mut server = Server(
        cli(dir, "serve")
            .args(["--bind", "127.0.0.1:0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(server.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let endpoint: SocketAddr = line
        .split_once("http://")
        .unwrap()
        .1
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(endpoint.ip().is_loopback());
    // Files changed after the check cannot become new HTTP response bytes.
    fs::write(dir.join("payload"), b"replacement").unwrap();
    fs::remove_file(dir.join("manifest.json")).unwrap();
    let fetch = |request: &str, code: u16| {
        let mut client = TcpStream::connect_timeout(&endpoint, Duration::from_secs(5)).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(client, "{request} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        let mut response = Vec::new();
        client.read_to_end(&mut response).unwrap();
        let pos = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let headers = std::str::from_utf8(&response[..pos]).unwrap();
        assert!(
            headers.starts_with(&format!("HTTP/1.1 {code} ")),
            "{headers}"
        );
        let length: usize = headers
            .lines()
            .find_map(|s| s.strip_prefix("Content-Length: "))
            .unwrap()
            .parse()
            .unwrap();
        let body = response[pos + 4..].to_vec();
        assert_eq!(
            body.len(),
            if request.starts_with("HEAD ") {
                0
            } else {
                length
            }
        );
        (length, body)
    };
    assert_eq!(fetch("GET /package.bin", 200).1, bytes);
    assert_eq!(fetch("HEAD /package.bin", 200).0, bytes.len());
    let (length, body) = fetch("GET /manifest.json", 200);
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), manifest);
    assert_eq!(fetch("HEAD /manifest.json", 200).0, length);
    for request in [
        "GET /",
        "GET /../payload",
        "GET /package.bin?raw",
        "HEAD /payload",
    ] {
        fetch(request, 404);
    }
    fetch("POST /package.bin", 405);
    fetch("PUT /manifest.json", 405);
}
