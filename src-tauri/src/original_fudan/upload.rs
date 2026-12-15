use super::{api_at, client_builder, response_error, validated_session, Credential, ORIGIN};
use reqwest::{Method, StatusCode, Url};
use serde_json::{json, Map, Value};
use std::{
    future::Future,
    net::IpAddr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, OnceLock,
    },
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt};

const CHUNK_BYTES: usize = 64 * 1024;
const UPLOAD_UNCERTAIN: &str = "未能核实附件回执，本次尚未发送正式作业";
const FUDAN_STORAGE: &str = "elearning.obs.fudan.edu.cn";

pub(super) async fn scoped_file(
    owner: &str,
    canvas_id: u64,
    course: u64,
    assignment: u64,
    file: std::fs::File,
    name: &str,
    current: &impl Fn() -> Result<(), String>,
) -> Result<Value, String> {
    let scope = UploadScope {
        origin: ORIGIN,
        canvas_id,
        course,
        assignment,
    };
    scoped_file_at(scope, file, name, current, || {
        validated_session(owner, Some(canvas_id))
    })
    .await
}

struct UploadScope<'a> {
    origin: &'a str,
    canvas_id: u64,
    course: u64,
    assignment: u64,
}

async fn scoped_file_at<F, Fut>(
    scope: UploadScope<'_>,
    file: std::fs::File,
    name: &str,
    current: &impl Fn() -> Result<(), String>,
    refresh: F,
) -> Result<Value, String>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<Credential, String>>,
{
    let UploadScope {
        origin,
        canvas_id,
        course,
        assignment,
    } = scope;
    if name.trim().is_empty()
        || name.len() > 1024
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return Err("材料名称无效".into());
    }
    let mut file = tokio::fs::File::from_std(file);
    let metadata = file.metadata().await.map_err(|_| "无法读取所选材料")?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err("请选择非空的文件或压缩包".into());
    }
    file.seek(std::io::SeekFrom::Start(0))
        .await
        .map_err(|_| "无法定位所选材料")?;
    let size = metadata.len();
    current()?;
    let credential = refresh().await?;
    current()?;
    if credential.canvas_id != canvas_id {
        return Err("校方账号已变化，请重新确认交件".into());
    }
    let init = api_at(&credential, Method::POST,
        &format!("{origin}/api/v1/courses/{course}/assignments/{assignment}/submissions/self/files"),
        Some(json!({"name":name,"size":size,"on_duplicate":"rename","content_type":"application/octet-stream"})),
    ).await?;
    current()?;
    let params = init["upload_params"]
        .as_object()
        .ok_or("校方未返回上传参数")?;
    let url = Url::parse(init["upload_url"].as_str().ok_or("校方未返回上传地址")?)
        .map_err(|_| "校方上传地址无效")?;
    let first_party = upload_target(&url, origin)?;

    let form = make_form(params, file, size, name)?;
    let response = transfer(url, form, first_party.then_some(&credential), current).await?;
    current()?;
    let receipt = match (response.status(), response.headers().get("location")) {
        (status, Some(location)) if status.is_redirection() || status == StatusCode::CREATED => {
            let (url, id) =
                receipt_target(location.to_str().map_err(|_| UPLOAD_UNCERTAIN)?, origin)?;
            // create_success can finalize the upload. Fetch it once, with a current school session.
            let fresh = refresh().await?;
            current()?;
            if fresh.canvas_id != canvas_id {
                return Err("校方账号已变化，请先核对原作业".into());
            }
            let response = super::client()?
                .get(url)
                .header("Cookie", &fresh.cookie)
                .header("Accept", "application/json")
                .send()
                .await
                .map_err(|_| UPLOAD_UNCERTAIN)?;
            current()?;
            if !response.status().is_success() {
                return Err(response_error(&response));
            }
            let result = super::super::bounded_json_limit(response, 65536)
                .await
                .map_err(|_| UPLOAD_UNCERTAIN)?;
            if result["id"].as_u64() != Some(id) {
                return Err(UPLOAD_UNCERTAIN.into());
            }
            result
        }
        (status, _) if first_party && status.is_success() => {
            super::super::bounded_json_limit(response, 65536)
                .await
                .map_err(|_| UPLOAD_UNCERTAIN)?
        }
        (_, _) if first_party => return Err(response_error(&response)),
        (_, _) => return Err(UPLOAD_UNCERTAIN.into()),
    };
    current()?;
    if !receipt["id"].as_u64().is_some_and(|id| id > 0)
        || receipt["size"]
            .as_u64()
            .is_some_and(|reported| reported != size)
    {
        return Err(UPLOAD_UNCERTAIN.into());
    }
    Ok(json!({"id":receipt["id"],"name":name,"size":size}))
}

struct UploadForm {
    body: reqwest::Body,
    length: u64,
    boundary: String,
    streamed: Arc<AtomicU64>,
}

fn make_form(
    params: &Map<String, Value>,
    file: impl AsyncRead + Unpin + Send + Sync + 'static,
    size: u64,
    name: &str,
) -> Result<UploadForm, String> {
    let boundary = format!("xmission{}", uuid::Uuid::new_v4().simple());
    let mut prefix = Vec::new();
    for (key, value) in params {
        if key == "file"
            || key.is_empty()
            || key
                .chars()
                .any(|c| c.is_control() || matches!(c, '"' | '\\'))
        {
            return Err("校方上传参数无效".into());
        }
        let value = value.as_str().ok_or("校方上传参数无效")?;
        prefix.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{key}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    // Canvas requires the file part after all signed fields. Only the two framing buffers are allocated.
    let filename = name.replace('"', "%22");
    prefix.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n").as_bytes());
    let suffix = format!("\r\n--{boundary}--\r\n").into_bytes();
    let length = size
        .checked_add((prefix.len() + suffix.len()) as u64)
        .ok_or("材料超过系统可传输大小")?;
    let stream = std::io::Cursor::new(prefix)
        .chain(file.take(size))
        .chain(std::io::Cursor::new(suffix));
    let streamed = Arc::new(AtomicU64::new(0));
    let chunks = futures_util::stream::try_unfold(
        (stream, length, streamed.clone()),
        |(mut stream, remaining, progress)| async move {
            if remaining == 0 {
                return Ok(None);
            }
            let mut chunk = vec![0; remaining.min(CHUNK_BYTES as u64) as usize];
            let read = stream.read(&mut chunk).await?;
            if read == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "upload source changed",
                ));
            }
            chunk.truncate(read);
            progress.fetch_add(read as u64, Ordering::Relaxed);
            let frame = http_body::Frame::data(axum::body::Bytes::from(chunk));
            Ok(Some((frame, (stream, remaining - read as u64, progress))))
        },
    );
    let body = reqwest::Body::wrap(http_body_util::StreamBody::new(chunks));
    Ok(UploadForm {
        body,
        length,
        boundary,
        streamed,
    })
}

// Called only with the authenticated, assignment-scoped Canvas preflight response.
fn upload_target(url: &Url, origin: &str) -> Result<bool, String> {
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err("校方上传地址无效".into());
    }
    if url.origin().ascii_serialization() == origin {
        return Ok(true);
    }
    if url.scheme() != "https" || url.port_or_known_default() != Some(443) {
        return Err("校方上传地址无效".into());
    }
    // Canvas treats provider fields as opaque. Validate the destination, not the field names.
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    if host.contains('.')
        && host.parse::<IpAddr>().is_err()
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        && !host.ends_with(".localhost")
        && !host.ends_with(".local")
    {
        return Ok(false);
    }
    Err("校方使用尚未核实的上传存储，请从官方页面提交".into())
}

fn public_storage_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !matches!(
                (a, b, c),
                (0 | 10 | 127 | 224..=255, _, _)
                    | (100, 64..=127, _)
                    | (169, 254, _)
                    | (172, 16..=31, _)
                    | (192, 0, 0 | 2)
                    | (192, 88, 99)
                    | (192, 168, _)
                    | (198, 18 | 19, _)
                    | (198, 51, 100)
                    | (203, 0, 113)
            )
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && !matches!((a, b), (0x2001, 0..=0x1ff | 0xdb8) | (0x2002 | 0x3fff, _))
        }
    }
}

// Fudan's authenticated upload preflight delegates to its campus-only OBS
// endpoint. The exception applies only to this exact TLS host, never to school
// subdomains in general. Redirects are disabled and no Canvas cookies are sent.
fn storage_address_allowed(host: &str, ip: IpAddr) -> bool {
    public_storage_ip(ip)
        || (host.eq_ignore_ascii_case(FUDAN_STORAGE)
            && matches!(ip, IpAddr::V4(v4) if v4.is_private()))
}

struct PublicStorageDns;

impl reqwest::dns::Resolve for PublicStorageDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let addresses: Vec<_> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|address| storage_address_allowed(name.as_str(), address.ip()))
                .collect();
            if addresses.is_empty() {
                return Err(std::io::Error::other("no permitted storage address").into());
            }
            // The HTTP connector uses these checked addresses directly, without a second lookup.
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

fn receipt_target(location: &str, origin: &str) -> Result<(Url, u64), String> {
    let base = Url::parse(origin).map_err(|_| UPLOAD_UNCERTAIN)?;
    let url = base.join(location).map_err(|_| UPLOAD_UNCERTAIN)?;
    if url.origin() != base.origin()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(UPLOAD_UNCERTAIN.into());
    }
    let segments: Vec<_> = url.path().split('/').collect();
    let id = match segments.as_slice() {
        ["", "api", "v1", "files", id] | ["", "api", "v1", "files", id, "create_success"] => id,
        _ => return Err(UPLOAD_UNCERTAIN.into()),
    }
    .parse::<u64>()
    .ok()
    .filter(|id| *id > 0)
    .ok_or(UPLOAD_UNCERTAIN)?;
    Ok((url, id))
}

async fn transfer(
    url: Url,
    form: UploadForm,
    credential: Option<&Credential>,
    current: &impl Fn() -> Result<(), String>,
) -> Result<reqwest::Response, String> {
    static FIRST_PARTY: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    static STORAGE: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    let slot = if credential.is_some() {
        &FIRST_PARTY
    } else {
        &STORAGE
    };
    let client = slot
        .get_or_init(|| {
            let builder = if credential.is_some() {
                client_builder()
            } else {
                client_builder()
                    .no_proxy()
                    .dns_resolver(Arc::new(PublicStorageDns))
            };
            builder.build().map_err(|_| "无法建立校方上传连接".into())
        })
        .as_ref()
        .map_err(Clone::clone)?;
    let mut request = client
        .post(url)
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={}", form.boundary),
        )
        .header("Content-Length", form.length)
        .body(form.body);
    if let Some(credential) = credential {
        request = request
            .header("Cookie", &credential.cookie)
            .header("X-CSRF-Token", &credential.csrf);
    }
    during_transfer(request.send(), &form.streamed, current)
        .await?
        .map_err(|error| if error.is_connect() {
            "无法连接附件服务器，本次尚未提交作业。请检查校园网络连接。".into()
        } else { UPLOAD_UNCERTAIN.into() })
}

async fn during_transfer<T>(
    task: impl Future<Output = T>,
    streamed: &AtomicU64,
    current: &impl Fn() -> Result<(), String>,
) -> Result<T, String> {
    tokio::pin!(task);
    let mut last_progress = Instant::now();
    let mut last_bytes = 0;
    loop {
        current()?;
        let bytes = streamed.load(Ordering::Relaxed);
        if bytes != last_bytes {
            last_bytes = bytes;
            last_progress = Instant::now();
        } else if last_progress.elapsed() >= Duration::from_secs(90) {
            return Err(UPLOAD_UNCERTAIN.into());
        }
        tokio::select! {
            result = &mut task => return Ok(result),
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    async fn request_head(socket: &mut tokio::net::TcpStream, expected: &str) -> String {
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            assert!(headers.len() < 8192);
            headers.push(socket.read_u8().await.unwrap());
        }
        let headers = String::from_utf8(headers).unwrap().to_ascii_lowercase();
        assert!(
            headers.starts_with(expected),
            "unexpected request: {}",
            headers.lines().next().unwrap()
        );
        headers
    }

    fn body_length(headers: &str) -> u64 {
        headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .unwrap()
            .parse()
            .unwrap()
    }

    async fn json_request(socket: &mut tokio::net::TcpStream, headers: &str) -> Value {
        let mut body = vec![0; usize::try_from(body_length(headers)).unwrap()];
        socket.read_exact(&mut body).await.unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    async fn json_reply(
        socket: &mut tokio::net::TcpStream,
        status: &str,
        extra: &str,
        value: Value,
    ) {
        let body = value.to_string();
        socket.write_all(format!("HTTP/1.1 {status}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
    }

    #[test]
    fn multipart_length_has_no_application_file_size_ceiling() {
        let size = 5_u64 * 1024 * 1024 * 1024;
        let form = make_form(&Map::new(), tokio::io::repeat(0), size, "large.zip").unwrap();
        assert!((size..size + 1024).contains(&form.length));
        assert_eq!(form.streamed.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn scoped_upload_refreshes_session_and_lost_submit_response_recovers_by_read_only() {
        let size = 9_u64 * 1024 * 1024;
        let path =
            std::env::temp_dir().join(format!("xmission-canvas-e2e-{}.bin", uuid::Uuid::new_v4()));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.set_len(size).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let body_url = format!("{origin}/transfer");
        let server = tokio::spawn(async move {
            let (mut preflight, _) = listener.accept().await.unwrap();
            let head = request_head(
                &mut preflight,
                "post /api/v1/courses/7/assignments/42/submissions/self/files http/1.1\r\n",
            )
            .await;
            assert!(head.contains("cookie: synthetic=before\r\n"));
            let init = json_request(&mut preflight, &head).await;
            assert_eq!(init["size"], size);
            assert_eq!(init["name"], "合成作业.zip");
            json_reply(
                &mut preflight,
                "200 OK",
                "",
                json!({"upload_url":body_url,"upload_params":{"policy":"opaque"}}),
            )
            .await;

            let (mut upload, _) = listener.accept().await.unwrap();
            let head = request_head(&mut upload, "post /transfer http/1.1\r\n").await;
            let length = body_length(&head);
            assert!((size..size + 1024).contains(&length));
            assert_eq!(
                tokio::io::copy(&mut (&mut upload).take(length), &mut tokio::io::sink())
                    .await
                    .unwrap(),
                length
            );
            json_reply(
                &mut upload,
                "303 See Other",
                "Location: /api/v1/files/91/create_success?uuid=synthetic\r\n",
                json!({}),
            )
            .await;

            let (mut finalize, _) = listener.accept().await.unwrap();
            let head = request_head(
                &mut finalize,
                "get /api/v1/files/91/create_success?uuid=synthetic http/1.1\r\n",
            )
            .await;
            assert!(head.contains("cookie: synthetic=after\r\n"));
            json_reply(&mut finalize, "200 OK", "", json!({"id":91,"size":size})).await;

            let (mut submit, _) = listener.accept().await.unwrap();
            let head = request_head(
                &mut submit,
                "post /api/v1/courses/7/assignments/42/submissions http/1.1\r\n",
            )
            .await;
            let body = json_request(&mut submit, &head).await;
            assert_eq!(
                body,
                json!({"submission":{"submission_type":"online_upload","file_ids":[91]},"comment":{"text_comment":"老师好，附上说明。"}})
            );
            // Model an accepted write whose response never arrives. The following requests must both be reads.
            drop(submit);
            let receipt_path = "get /api/v1/courses/7/assignments/42/submissions/self http/1.1\r\n";
            let (mut unavailable, _) = listener.accept().await.unwrap();
            request_head(&mut unavailable, receipt_path).await;
            json_reply(&mut unavailable, "503 Service Unavailable", "", json!({})).await;
            let (mut receipt, _) = listener.accept().await.unwrap();
            request_head(&mut receipt, receipt_path).await;
            json_reply(
                &mut receipt,
                "200 OK",
                "",
                json!({"workflow_state":"submitted","attachments":[{"id":91}]}),
            )
            .await;
        });

        let rounds = AtomicU64::new(0);
        let credential = |phase| Credential {
            cookie: format!("synthetic={phase}"),
            csrf: "synthetic".into(),
            canvas_id: 1,
        };
        let upcoming = async {
            let scope = UploadScope {
                origin: &origin,
                canvas_id: 1,
                course: 7,
                assignment: 42,
            };
            let prepared = scoped_file_at(scope, file, "合成作业.zip", &|| Ok(()), || {
                let phase = if rounds.fetch_add(1, Ordering::Relaxed) == 0 {
                    "before"
                } else {
                    "after"
                };
                std::future::ready(Ok(credential(phase)))
            })
            .await
            .unwrap();
            assert_eq!(prepared["id"], 91);
            assert_eq!(rounds.load(Ordering::Relaxed), 2);
            let confirm = super::super::submission_body(
                "online_upload",
                "",
                &[91],
                Some("老师好，附上说明。"),
            );
            let submit_url = format!("{origin}/api/v1/courses/7/assignments/42/submissions");
            let err = api_at(
                &credential("after"),
                Method::POST,
                &submit_url,
                Some(confirm),
            )
            .await
            .unwrap_err();
            assert!(err.contains("请先查询回执"));
            let receipt = super::super::read_json(
                &credential("after"),
                &format!("{submit_url}/self"),
                &|| Ok(()),
            )
            .await
            .unwrap();
            assert_eq!(receipt["attachments"][0]["id"], 91);
            assert!(
                super::super::submission_body("online_upload", "", &[91], None)
                    .get("comment")
                    .is_none()
            );
        };
        let result = tokio::time::timeout(Duration::from_secs(15), upcoming).await;
        let _ = std::fs::remove_file(path);
        result.unwrap();
        server.await.unwrap();
    }

    #[test]
    fn delegated_storage_is_separate_from_authenticated_receipt() {
        let campus_ip = "10.5.80.118".parse().unwrap();
        assert!(storage_address_allowed(FUDAN_STORAGE, campus_ip));
        for host in ["storage.example.org", "other.fudan.edu.cn", "elearning.obs.fudan.edu.cn.example.org"] {
            assert!(!storage_address_allowed(host, campus_ip));
        }
        for blocked in ["127.0.0.1", "169.254.169.254", "::1"] {
            assert!(!storage_address_allowed(FUDAN_STORAGE, blocked.parse().unwrap()));
        }
        assert_eq!(
            upload_target(&format!("{ORIGIN}/files/upload").parse().unwrap(), ORIGIN),
            Ok(true)
        );
        let storage = "https://school-example.s3.us-west-2.amazonaws.com/"
            .parse()
            .unwrap();
        assert_eq!(upload_target(&storage, ORIGIN), Ok(false));
        assert_eq!(
            upload_target(
                &"https://storage.school.example/signed".parse().unwrap(),
                ORIGIN
            ),
            Ok(false)
        );
        for invalid in [
            "http://storage.school.example/signed",
            "https://storage.school.example:444/signed",
            "https://user@storage.school.example/signed",
            "https://storage.school.example/signed#secret",
            "https://storage.local/signed",
            "https://127.1/signed",
            "https://[::1]/signed",
        ] {
            assert!(
                upload_target(&invalid.parse().unwrap(), ORIGIN).is_err(),
                "{invalid}"
            );
        }
        for invalid in [
            "127.0.0.1",
            "169.254.169.254",
            "10.0.0.1",
            "100.64.1.1",
            "::ffff:7f00:1",
            "fe80::1",
            "fc00::1",
            "2002:7f00:1::1",
        ] {
            assert!(!public_storage_ip(invalid.parse().unwrap()), "{invalid}");
        }
        assert!(public_storage_ip("1.1.1.1".parse().unwrap()));
        assert!(public_storage_ip("2606:4700::1111".parse().unwrap()));
        assert_eq!(
            receipt_target("/api/v1/files/9/create_success?uuid=synthetic", ORIGIN)
                .unwrap()
                .1,
            9
        );
        assert!(receipt_target(
            "https://school-example.s3.amazonaws.com/api/v1/files/9",
            ORIGIN
        )
        .is_err());
        assert!(receipt_target("/api/v1/users/self/files/9", ORIGIN).is_err());
    }

    #[tokio::test]
    async fn streams_large_native_file_and_sends_no_school_credentials_to_storage() {
        let size = 9 * 1024 * 1024;
        let name = format!("xmission-upload-test-{}.bin", uuid::Uuid::new_v4());
        let path = std::env::temp_dir().join(&name);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.set_len(size).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/upload", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let fields = json!({"policy":"synthetic"});
        let form = make_form(
            fields.as_object().unwrap(),
            tokio::fs::File::from_std(file),
            size,
            "作业.bin",
        )
        .unwrap();
        let expected_length = form.length;
        let tail = format!("\r\n--{}--\r\n", form.boundary);
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut headers = Vec::new();
            while !headers.ends_with(b"\r\n\r\n") {
                assert!(headers.len() < 4096);
                headers.push(socket.read_u8().await.unwrap());
            }
            let headers = String::from_utf8(headers).unwrap().to_ascii_lowercase();
            assert!(headers.starts_with("post /upload http/1.1\r\n"));
            assert!(headers.contains(&format!("content-length: {expected_length}\r\n")));
            assert!(
                !headers.contains("cookie:")
                    && !headers.contains("x-csrf-token:")
                    && !headers.contains("authorization:")
            );
            let mut prefix = vec![0; (expected_length - size - tail.len() as u64) as usize];
            socket.read_exact(&mut prefix).await.unwrap();
            let prefix = String::from_utf8(prefix).unwrap();
            assert!(
                prefix.find("name=\"policy\"").unwrap() < prefix.find("name=\"file\"").unwrap()
            );
            assert!(prefix.contains("filename=\"作业.bin\""));
            assert_eq!(
                tokio::io::copy(&mut (&mut socket).take(size), &mut tokio::io::sink())
                    .await
                    .unwrap(),
                size
            );
            let mut received_tail = vec![0; tail.len()];
            socket.read_exact(&mut received_tail).await.unwrap();
            assert_eq!(received_tail, tail.as_bytes());
            socket
                .write_all(
                    b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await
                .unwrap();
        });
        let result = tokio::time::timeout(
            Duration::from_secs(15),
            transfer(url, form, None, &|| Ok(())),
        )
        .await;
        let _ = std::fs::remove_file(path);
        assert_eq!(result.unwrap().unwrap().status(), StatusCode::CREATED);
        server.await.unwrap();
    }
}
