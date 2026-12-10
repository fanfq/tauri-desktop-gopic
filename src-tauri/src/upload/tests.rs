use super::*;
use std::sync::{Arc, Mutex};

pub(super) fn profile(endpoint: &str, provider: &str) -> Profile {
    Profile {
        id: "test".into(),
        provider: provider.into(),
        name: "测试".into(),
        enabled: true,
        account: String::new(),
        access: "access".into(),
        secret: "secret".into(),
        bucket: "bucket".into(),
        endpoint: endpoint.into(),
        region: "auto".into(),
        domain: "https://cdn.example.com".into(),
        prefix: "files/".into(),
        path_style: true,
    }
}

#[test]
fn filenames_and_keys_keep_the_four_contract_patterns() {
    assert_eq!(
        naming::object_name("保持原文件名", "a photo.pdf", "20261121", "abc123", "uuid"),
        "a_photo.pdf"
    );
    assert_eq!(
        naming::object_name(
            "{YYYYMMDD}/{HASH}_{FILENAME}",
            "a.txt",
            "20261121",
            "abc123",
            "uuid"
        ),
        "20261121/abc123_a.txt"
    );
    assert_eq!(
        naming::object_name(
            "{YYYYMMDD}/{UUID}.{EXT}",
            "a.pdf",
            "20261121",
            "abc123",
            "uuid"
        ),
        "20261121/uuid.pdf"
    );
    assert_eq!(
        naming::object_name("{UUID}.{EXT}", "README", "20261121", "abc123", "uuid"),
        "uuid"
    );
}

#[test]
fn s3_urls_and_signatures_encode_once_and_sort_queries() {
    let p = profile("https://example.com/base", "r2");
    let url = naming::object_url(&p, "files/a space中文.png").unwrap();
    assert_eq!(
        url.as_str(),
        "https://example.com/base/bucket/files/a%20space%E4%B8%AD%E6%96%87.png"
    );
    let headers =
        signing::s3_headers(&p, "PUT", &url, 3, "text/plain", "20261121T000000Z").unwrap();
    assert_eq!(headers.get("x-amz-date").unwrap(), "20261121T000000Z");
    assert!(
        headers
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Credential=access/20261121/auto/s3/aws4_request")
    );
    assert_eq!(
        signing::canonical_query(
            &url::Url::parse("https://example.com/?z=hello+world&a=%2F").unwrap()
        ),
        "a=%2F&z=hello%20world"
    );
}

#[test]
fn qiniu_token_keeps_padding_and_scopes_object() {
    use base64::Engine;
    let p = profile("https://up.example.com", "qiniu");
    let token = signing::qiniu_token(&p, "files/a.txt", 123, false).unwrap();
    let parts: Vec<_> = token.split(':').collect();
    assert_eq!(parts[0], "access");
    let policy: serde_json::Value = serde_json::from_slice(
        &base64::engine::general_purpose::URL_SAFE
            .decode(parts[2])
            .unwrap(),
    )
    .unwrap();
    assert_eq!(policy["scope"], "bucket:files/a.txt");
    assert_eq!(policy["deadline"], 123);
}

#[tokio::test]
async fn arbitrary_files_use_a_snapshot_and_are_never_compressed() {
    let f = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
    std::fs::write(f.path(), b"arbitrary non-image bytes").unwrap();
    let prepared = prepare::prepare(
        f.path(),
        &Compression {
            enabled: true,
            threshold: 0.0,
            quality: 70,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read(&prepared.source_path).unwrap(),
        b"arbitrary non-image bytes"
    );
    assert!(prepared.temporary.is_some());
    std::fs::write(f.path(), b"changed original").unwrap();
    assert_eq!(
        std::fs::read(&prepared.source_path).unwrap(),
        b"arbitrary non-image bytes"
    );
}

#[tokio::test]
async fn decode_failure_keeps_original_and_small_images_do_not_grow() {
    let f = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
    std::fs::write(f.path(), b"not an image").unwrap();
    let result = prepare::prepare(
        f.path(),
        &Compression {
            enabled: true,
            threshold: 0.0,
            quality: 70,
        },
    )
    .await
    .unwrap();
    assert_eq!(result.size_bytes, 12);
    assert!(result.name.ends_with(".png"));
}

/// A minimal local service checks real HTTP requests without credentials or external clouds.
async fn server<S: AsRef<str> + Send + 'static>(
    statuses: Vec<S>,
) -> (String, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let handle = tokio::spawn(async move {
        for response in statuses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut buf = [0u8; 8192];
            let (head_end, len) = loop {
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&buf[..n]);
                if let Some(end) = bytes.windows(4).position(|x| x == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&bytes[..end]);
                    let len = head
                        .lines()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|s| s.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    break (end + 4, len);
                }
            };
            while bytes.len() < head_end + len {
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&buf[..n]);
            }
            log.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&bytes).into_owned());
            let response: &str = response.as_ref();
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });
    (format!("http://{addr}"), seen, handle)
}

#[tokio::test]
async fn small_s3_put_streams_any_file_and_emits_progress() {
    for provider in ["s3", "bitiful"] {
        let (endpoint, seen, server) = server(vec![
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ])
        .await;
        let file = tempfile::Builder::new()
            .prefix("document")
            .suffix(".pdf")
            .tempfile()
            .unwrap();
        std::fs::write(file.path(), b"pdf-content").unwrap();
        let progress = Arc::new(Mutex::new(Vec::new()));
        let sink = progress.clone();
        let result = upload_file(
            &profile(&endpoint, provider),
            &Compression {
                enabled: false,
                threshold: 1.0,
                quality: 70,
            },
            "保持原文件名",
            file.path(),
            move |n, total| sink.lock().unwrap().push((n, total)),
        )
        .await
        .unwrap();
        server.await.unwrap();
        assert_eq!(result.size_bytes, 11);
        assert_eq!(progress.lock().unwrap().last(), Some(&(11, 11)));
        let requests = seen.lock().unwrap();
        assert!(requests[0].starts_with("PUT /bucket/files/"));
        assert!(requests[0].ends_with("pdf-content"));
        assert!(
            requests[0]
                .to_lowercase()
                .contains("authorization: aws4-hmac-sha256")
        );
    }
}

#[tokio::test]
async fn qiniu_small_form_includes_key_token_and_file() {
    let (endpoint, seen, server) = server(vec![
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
    ])
    .await;
    let file = tempfile::Builder::new().suffix(".txt").tempfile().unwrap();
    std::fs::write(file.path(), b"hello").unwrap();
    upload_file(
        &profile(&endpoint, "qiniu"),
        &Compression {
            enabled: false,
            threshold: 1.0,
            quality: 70,
        },
        "保持原文件名",
        file.path(),
        |_, _| {},
    )
    .await
    .unwrap();
    server.await.unwrap();
    let requests = seen.lock().unwrap();
    assert!(requests[0].contains("name=\"token\""));
    assert!(requests[0].contains("name=\"key\""));
    assert!(requests[0].contains("name=\"file\""));
    assert!(requests[0].contains("hello"));
}

#[tokio::test]
async fn redirects_and_cloud_errors_are_not_followed_or_exposed() {
    let (endpoint,_,server)=server(vec!["HTTP/1.1 302 Found\r\nLocation: https://secret.example.com/token\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"]).await;
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), b"data").unwrap();
    let result = upload_file(
        &profile(&endpoint, "s3"),
        &Compression {
            enabled: false,
            threshold: 1.0,
            quality: 70,
        },
        "保持原文件名",
        file.path(),
        |_, _| {},
    )
    .await
    .err()
    .unwrap();
    server.await.unwrap();
    assert!(result.contains("302"));
    assert!(!result.contains("secret.example"));
}

pub(super) fn response(status: &str, body: &str, headers: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
        body.len()
    )
}

#[tokio::test]
async fn s3_multipart_orders_parts_and_confirms_the_merge_body() {
    for provider in ["s3", "bitiful"] {
        let created = "<InitiateMultipartUploadResult><UploadId>id=&amp;test</UploadId></InitiateMultipartUploadResult>";
        let (endpoint, seen, service) = server(vec![
            response("200 OK", created, ""),
            response("200 OK", "", "ETag: \"part-a\"\r\n"),
            response("200 OK", "", "ETag: \"part-b\"\r\n"),
            response("200 OK", "", "ETag: \"part-c\"\r\n"),
            response(
                "200 OK",
                "<CompleteMultipartUploadResult><Key>test</Key></CompleteMultipartUploadResult>",
                "",
            ),
        ])
        .await;
        let file = tempfile::Builder::new().suffix(".zip").tempfile().unwrap();
        file.as_file().set_len(10 * 1024 * 1024 + 1).unwrap();
        let result = upload_file(
            &profile(&endpoint, provider),
            &Compression {
                enabled: false,
                threshold: 1.0,
                quality: 70,
            },
            "保持原文件名",
            file.path(),
            |_, _| {},
        )
        .await;
        assert!(result.is_ok(), "{provider}: {:?}", result.err());
        service.await.unwrap();
        let requests = seen.lock().unwrap();
        assert!(requests[0].starts_with("POST /bucket/files/"));
        assert!(requests[0].contains("?uploads="));
        assert!(requests[4].contains("?uploadId=id%3D%26test"));
        let complete = &requests[4];
        assert!(complete.contains("<PartNumber>1</PartNumber>"));
        assert!(complete.find("<PartNumber>1").unwrap() < complete.find("<PartNumber>3").unwrap());
    }
}

#[tokio::test]
async fn s3_multipart_aborts_when_a_part_fails_and_waits_for_all_inflight_parts() {
    let created = "<InitiateMultipartUploadResult><UploadId>abort-me</UploadId></InitiateMultipartUploadResult>";
    let (endpoint, seen, service) = server(vec![
        response("200 OK", created, ""),
        response("403 Forbidden", "secret token leaked upstream", ""),
        response("200 OK", "", "ETag: part-b\r\n"),
        response("200 OK", "", "ETag: part-c\r\n"),
        response("204 No Content", "", ""),
    ])
    .await;
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(10 * 1024 * 1024 + 1).unwrap();
    let result = upload_file(
        &profile(&endpoint, "r2"),
        &Compression {
            enabled: false,
            threshold: 1.0,
            quality: 70,
        },
        "保持原文件名",
        file.path(),
        |_, _| {},
    )
    .await
    .err()
    .unwrap();
    service.await.unwrap();
    let requests = seen.lock().unwrap();
    assert!(result.contains("403"));
    assert!(!result.contains("secret"));
    assert!(requests[4].starts_with("DELETE "));
    assert!(requests[4].contains("uploadId=abort-me"));
}

#[tokio::test]
async fn s3_multipart_does_not_treat_http_200_error_as_success() {
    let created = "<InitiateMultipartUploadResult><UploadId>bad-merge</UploadId></InitiateMultipartUploadResult>";
    let (endpoint, seen, service) = server(vec![
        response("200 OK", created, ""),
        response("200 OK", "", "ETag: a\r\n"),
        response("200 OK", "", "ETag: b\r\n"),
        response("200 OK", "", "ETag: c\r\n"),
        response("200 OK", "<Error><Code>InternalError</Code></Error>", ""),
        response("204 No Content", "", ""),
    ])
    .await;
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(10 * 1024 * 1024 + 1).unwrap();
    let result = upload_file(
        &profile(&endpoint, "oss"),
        &Compression {
            enabled: false,
            threshold: 1.0,
            quality: 70,
        },
        "保持原文件名",
        file.path(),
        |_, _| {},
    )
    .await;
    service.await.unwrap();
    assert!(result.is_err());
    assert!(seen.lock().unwrap()[5].starts_with("DELETE "));
}

#[tokio::test]
async fn qiniu_large_upload_uses_text_contexts_and_padded_base64_key() {
    let (endpoint, seen, service) = server(vec![
        response("200 OK", "{\"ctx\":\"one\"}", ""),
        response("200 OK", "{\"ctx\":\"two\"}", ""),
        response("200 OK", "{\"ctx\":\"three\"}", ""),
        response("200 OK", "{}", ""),
    ])
    .await;
    let file = tempfile::Builder::new().suffix(".zip").tempfile().unwrap();
    file.as_file().set_len(10 * 1024 * 1024 + 1).unwrap();
    let result = upload_file(
        &profile(&endpoint, "qiniu"),
        &Compression {
            enabled: false,
            threshold: 1.0,
            quality: 70,
        },
        "保持原文件名",
        file.path(),
        |_, _| {},
    )
    .await
    .unwrap();
    service.await.unwrap();
    let requests = seen.lock().unwrap();
    for req in &requests[..3] {
        assert!(req.starts_with("POST /mkblk/"));
        assert!(
            req.to_lowercase()
                .contains("authorization: uptoken access:")
        );
    }
    let finalize = &requests[3];
    use base64::Engine;
    assert!(finalize.contains(&format!(
        "/mkfile/{}/key/{}",
        10 * 1024 * 1024 + 1,
        base64::engine::general_purpose::URL_SAFE.encode(result.object_key)
    )));
    assert!(finalize.to_lowercase().contains("content-type: text/plain"));
    // This sequential test service assigns contexts by TCP arrival order, which
    // does not identify file offsets. The range-marked concurrent service in
    // multipart_tests separately verifies exact original-file context ordering.
    let mut contexts: Vec<_> = finalize
        .split("\r\n\r\n")
        .nth(1)
        .unwrap()
        .split(',')
        .collect();
    contexts.sort_unstable();
    assert_eq!(contexts, ["one", "three", "two"]);
}

#[tokio::test]
async fn compresses_only_when_jpeg_is_smaller_and_caches_final_jpeg_bytes() {
    let file = tempfile::Builder::new().suffix(".bmp").tempfile().unwrap();
    let image = image::RgbImage::from_pixel(256, 256, image::Rgb([100, 140, 210]));
    image
        .save_with_format(file.path(), image::ImageFormat::Bmp)
        .unwrap();
    let original = std::fs::metadata(file.path()).unwrap().len();
    let result = prepare::prepare(
        file.path(),
        &Compression {
            enabled: true,
            threshold: 0.0,
            quality: 70,
        },
    )
    .await
    .unwrap();
    assert!(result.size_bytes < original);
    assert!(result.name.ends_with(".jpg"));
    assert_eq!(result.content_type, "image/jpeg");
    assert!(
        std::fs::read(&result.source_path)
            .unwrap()
            .starts_with(&[0xff, 0xd8])
    );
    let small = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
    image::RgbImage::from_pixel(1, 1, image::Rgb([255, 0, 0]))
        .save_with_format(small.path(), image::ImageFormat::Png)
        .unwrap();
    let prepared = prepare::prepare(
        small.path(),
        &Compression {
            enabled: true,
            threshold: 0.0,
            quality: 70,
        },
    )
    .await
    .unwrap();
    assert!(prepared.name.ends_with(".png"));
    assert_eq!(
        std::fs::read(prepared.source_path).unwrap(),
        std::fs::read(small.path()).unwrap()
    );
}

#[test]
fn bitiful_validates_and_signs_both_addressing_styles_with_s3_scope() {
    let mut p = profile("https://s3.bitiful.net", "bitiful");
    p.region = "cn-east-1".into();
    validate(&p).unwrap();
    p.domain.clear();
    for (path_style, expected) in [
        (true, "https://s3.bitiful.net/bucket/files/a%20b.txt"),
        (false, "https://bucket.s3.bitiful.net/files/a%20b.txt"),
    ] {
        p.path_style = path_style;
        let url = naming::object_url(&p, "files/a b.txt").unwrap();
        assert_eq!(url.as_str(), expected);
        assert_eq!(
            naming::public_url(&p, "files/a b.txt", Some(&url)).unwrap(),
            expected
        );
        let headers =
            signing::s3_headers(&p, "PUT", &url, 3, "text/plain", "20261125T000000Z").unwrap();
        assert!(
            headers["authorization"]
                .to_str()
                .unwrap()
                .contains("Credential=access/20261125/cn-east-1/s3/aws4_request")
        );
    }
    p.secret.clear();
    assert!(validate(&p).is_err());
}

#[tokio::test]
async fn cloud_listing_refresh_uses_metadata_and_cover_cache_tracks_version() {
    use super::cloud::{cover, delete, export, list, stats};
    use std::io::Cursor;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let xml = |etag: &str| {
        format!(
            "<ListBucketResult><EncodingType>url</EncodingType><IsTruncated>false</IsTruncated><Contents><Key>folder%2Fcover.png</Key><Size>64</Size><ETag>&quot;{etag}&quot;</ETag><LastModified>2026-12-10T00:00:00Z</LastModified></Contents></ListBucketResult>"
        )
    };
    let mut image = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(640, 320)
        .write_to(&mut image, image::ImageFormat::Png)
        .unwrap();
    let image = image.into_inner();
    let responses = [
        xml("v1").into_bytes(),
        xml("v1").into_bytes(),
        image.clone(),
        xml("v2").into_bytes(),
        image,
        b"original bytes".to_vec(),
        vec![],
    ];
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let service = tokio::spawn(async move {
        let mut requests = Vec::new();
        for response in responses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            while !request.ends_with(b"\r\n\r\n") {
                let len = socket.read(&mut chunk).await.unwrap();
                assert_ne!(len, 0);
                request.extend_from_slice(&chunk[..len]);
            }
            requests.push(String::from_utf8(request).unwrap());
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        response.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            socket.write_all(&response).await.unwrap();
        }
        requests
    });

    let dir = tempfile::tempdir().unwrap();
    let store = crate::store::Store::open(dir.path().to_path_buf()).unwrap();
    let profile = profile(&endpoint, "s3");
    let generation = store.cover_generation();
    let first = list(&profile, "folder/", None, false)
        .await
        .unwrap()
        .files
        .remove(0);
    let totals = serde_json::to_value(stats(&profile, "").await.unwrap()).unwrap();
    assert_eq!(totals["directories"]["folder/"]["bytes"], 64);
    assert_eq!(store.cache_summary().unwrap().file_count, 0);
    let first_cover = cover(&store, &profile, &first, generation).await.unwrap();
    assert_eq!(image::open(&first_cover).unwrap().width(), 320);
    assert_eq!(
        cover(&store, &profile, &first, generation).await.unwrap(),
        first_cover
    );
    let second = list(&profile, "folder/", None, false)
        .await
        .unwrap()
        .files
        .remove(0);
    assert_ne!(
        cover(&store, &profile, &second, generation).await.unwrap(),
        first_cover
    );
    let destination = tempfile::tempdir().unwrap();
    let mut selected = second.clone();
    selected.bytes = 14;
    let result = export(&profile, &[selected.clone(), selected], destination.path())
        .await
        .unwrap();
    assert_eq!((result.exported, result.skipped, result.failed), (1, 1, 0));
    assert_eq!(
        std::fs::read(destination.path().join("cover.png")).unwrap(),
        b"original bytes"
    );
    assert_eq!(std::fs::read_dir(destination.path()).unwrap().count(), 1);
    delete(&profile, &second.key).await.unwrap();
    let requests = service.await.unwrap();
    assert!(
        requests[0].starts_with("GET ")
            && requests[0].contains("list-type=2")
            && requests[0].contains("delimiter=%2F")
    );
    assert!(requests[1].contains("list-type=2") && !requests[1].contains("delimiter"));
    assert!(requests[2].contains("if-match: \"v1\""));
    assert!(requests[3].contains("list-type=2"));
    assert!(requests[4].contains("if-match: \"v2\""));
    assert!(requests[5].starts_with("GET ") && requests[5].contains("if-match: \"v2\""));
    assert!(requests[6].starts_with("DELETE ") && requests[6].contains("/folder/cover.png "));
}

#[tokio::test]
async fn folder_upload_keeps_relative_path_and_rejects_a_concurrent_object() {
    let (endpoint, seen, server) = server(vec![
        "HTTP/1.1 412 Precondition Failed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    ])
    .await;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("原图.Txt");
    std::fs::write(&path, b"contents").unwrap();
    let result = upload_target(
        &profile(&endpoint, "s3"),
        &Compression::default(),
        "uuid",
        &path,
        Some("旅行 (2)/原图.Txt"),
        |_, _| {},
    )
    .await;
    assert!(result.err().unwrap().contains("已存在"));
    server.await.unwrap();
    let requests = seen.lock().unwrap();
    assert!(requests[0].contains("/%E6%97%85%E8%A1%8C%20%282%29/%E5%8E%9F%E5%9B%BE.Txt"));
    assert!(requests[0].to_lowercase().contains("if-none-match: *"));
}

#[tokio::test]
async fn folder_root_allocation_checks_exact_keys_suffixes_and_same_batch_reservations() {
    let (endpoint, seen, service) = server(vec![
        response("200 OK", "<ListBucketResult><CommonPrefixes><Prefix>files/photos/</Prefix></CommonPrefixes></ListBucketResult>", ""),
        response("200 OK", "<ListBucketResult><Contents><Key>files/photos(1)</Key><Size>0</Size></Contents></ListBucketResult>", ""),
        response("200 OK", "<ListBucketResult><CommonPrefixes><Prefix>files/photos(2)-backup/</Prefix></CommonPrefixes></ListBucketResult>", ""),
        response("200 OK", "<ListBucketResult><CommonPrefixes><Prefix>files/photos/</Prefix></CommonPrefixes></ListBucketResult>", ""),
        response("200 OK", "<ListBucketResult><Contents><Key>files/photos(1)</Key><Size>0</Size></Contents></ListBucketResult>", ""),
        response("200 OK", "<ListBucketResult/>", ""),
    ]).await;
    let local = tempfile::tempdir().unwrap();
    let first = local.path().join("a/photos");
    let second = local.path().join("b/photos");
    let empty = local.path().join("empty");
    std::fs::create_dir_all(first.join("子目录/empty")).unwrap();
    std::fs::create_dir_all(&second).unwrap();
    std::fs::create_dir(&empty).unwrap();
    std::fs::write(first.join("子目录/原图.JPG"), b"a").unwrap();
    std::fs::write(second.join("README"), b"b").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&first, first.join("cycle")).unwrap();
    let inputs = folder::scan(
        [first, second, empty]
            .into_iter()
            .map(|path| path.into_os_string().into_string().unwrap())
            .collect(),
    )
    .await
    .unwrap();
    let jobs = folder::allocate(inputs, &profile(&endpoint, "s3")).await;
    assert_eq!(jobs.len(), 2);
    assert_eq!(
        jobs[0].target.as_ref().unwrap().as_deref(),
        Some("files/photos(2)/子目录/原图.JPG")
    );
    assert_eq!(
        jobs[1].target.as_ref().unwrap().as_deref(),
        Some("files/photos(3)/README")
    );
    service.await.unwrap();
    let requests = seen.lock().unwrap();
    assert!(requests[2].contains("prefix=files%2Fphotos%282%29"));
    assert!(requests[5].contains("prefix=files%2Fphotos%283%29"));
}

#[tokio::test]
async fn folder_png_compression_keeps_format_name_and_pixels() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("透明.PNG");
    let pixels = image::RgbaImage::from_pixel(256, 256, image::Rgba([0, 100, 200, 20]));
    let mut file = std::fs::File::create(&path).unwrap();
    use image::{ImageEncoder, codecs::png::*};
    PngEncoder::new_with_quality(
        &mut file,
        CompressionType::Uncompressed,
        FilterType::NoFilter,
    )
    .write_image(pixels.as_raw(), 256, 256, image::ExtendedColorType::Rgba8)
    .unwrap();
    let prepared = prepare::prepare_with_format(
        &path,
        &Compression {
            enabled: true,
            threshold: 0.0,
            quality: 70,
        },
        true,
    )
    .await
    .unwrap();
    let bytes = std::fs::read(prepared.source_path).unwrap();
    assert!(prepared.size_bytes < file.metadata().unwrap().len());
    assert_eq!(prepared.name, "透明.PNG");
    assert_eq!(prepared.content_type, "image/png");
    assert_eq!(
        image::guess_format(&bytes).unwrap(),
        image::ImageFormat::Png
    );
    assert_eq!(
        image::load_from_memory(&bytes).unwrap().into_rgba8(),
        pixels
    );
}

#[tokio::test]
async fn folder_multipart_conditions_the_completion_and_aborts_after_conflict() {
    let (endpoint, seen, service) = server(vec![
        response("200 OK", "<InitiateMultipartUploadResult><UploadId>folder-test</UploadId></InitiateMultipartUploadResult>", ""),
        response("200 OK", "", "ETag: part\r\n"),
        response("200 OK", "", "ETag: part\r\n"),
        response("200 OK", "", "ETag: part\r\n"),
        response("412 Precondition Failed", "", ""),
        response("204 No Content", "", ""),
    ]).await;
    let file = tempfile::Builder::new().suffix(".bin").tempfile().unwrap();
    file.as_file().set_len(MULTIPART_THRESHOLD + 1).unwrap();
    let result = upload_target(
        &profile(&endpoint, "bitiful"),
        &Compression::default(),
        "uuid",
        file.path(),
        Some("files/photos(1)/large.bin"),
        |_, _| {},
    )
    .await;
    assert!(result.err().unwrap().contains("已存在"));
    service.await.unwrap();
    let requests = seen.lock().unwrap();
    assert!(
        !requests[1..4]
            .iter()
            .any(|part| part.contains("if-none-match"))
    );
    assert!(requests[4].starts_with("POST /bucket/files/photos%281%29/large.bin?uploadId="));
    assert!(requests[4].to_lowercase().contains("if-none-match: *"));
    assert!(requests[5].starts_with("DELETE "));
}

#[tokio::test]
async fn folder_retry_reuses_the_failed_key_and_queue_row_without_relisting() {
    let (endpoint, seen, service) = server(vec![
        response("200 OK", "<ListBucketResult/>", ""),
        response("503 Service Unavailable", "", ""),
        response("200 OK", "", ""),
    ])
    .await;
    let local = tempfile::tempdir().unwrap();
    let dir = local.path().join("folder");
    let file = dir.join("note.md");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(&file, b"retry").unwrap();
    let scheduler = batch::UploadScheduler::default();
    let events = Arc::new(Mutex::new(Vec::new()));
    let config = |id: &str| batch::BatchConfig {
        profile: profile(&endpoint, "s3"),
        compression: Compression::default(),
        naming: "uuid".into(),
        batch_id: id.into(),
    };
    let sink = events.clone();
    let first = batch::run_with_retry(
        vec![dir.to_str().unwrap().into()],
        None,
        config("first"),
        scheduler.clone(),
        move |event| sink.lock().unwrap().push(event),
        |_| panic!("failed upload must not write history"),
    )
    .await;
    assert_eq!(first.failed, 1);
    let ticket = events
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .folder_retry
        .clone()
        .unwrap();
    let mut changed = config("changed").profile;
    changed.prefix = "other/".into();
    assert!(folder::retry_key(&changed, file.to_str().unwrap(), &ticket).is_err());
    let sink = events.clone();
    let second = batch::run_with_retry(
        vec![file.to_str().unwrap().into()],
        Some(ticket),
        config("retry"),
        scheduler,
        move |event| sink.lock().unwrap().push(event),
        |uploaded| {
            assert_eq!(uploaded.object_key, "files/folder/note.md");
            Err("模拟本地写入失败".into())
        },
    )
    .await;
    assert_eq!(second.failed, 1);
    service.await.unwrap();
    let events = events.lock().unwrap();
    assert!(events.iter().all(|event| event.task_id == "first:0"));
    assert!(events.last().unwrap().folder_retry.is_none());
    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[1].lines().next(), requests[2].lines().next());
    assert!(requests[2].contains("if-none-match: *"));
}

#[test]
fn folder_kodo_token_forbids_overwrite_for_the_exact_key() {
    use base64::Engine;
    let p = profile("https://up.example.com", "qiniu");
    let token = signing::qiniu_token(&p, "files/照片(1)/原图.jpg", 123, true).unwrap();
    let policy: serde_json::Value = serde_json::from_slice(
        &base64::engine::general_purpose::URL_SAFE
            .decode(token.rsplit(':').next().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(policy["scope"], "bucket:files/照片(1)/原图.jpg");
    assert_eq!(policy["insertOnly"], 1);
}

#[tokio::test]
async fn folder_jpeg_compression_retains_exif_rotation_and_original_extension() {
    use image::{
        ImageDecoder, ImageEncoder,
        codecs::jpeg::{JpegDecoder, JpegEncoder},
    };
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("手机照片.JPEG");
    let pixels = image::RgbImage::from_fn(192, 104, |x, y| {
        let value = ((x * y + x + 127 * y) % 256) as u8;
        image::Rgb([value, 255 - value, value / 3])
    });
    // TIFF header and one IFD entry, orientation 6 (rotate 90 degrees).
    let exif = vec![
        0x49, 0x49, 0x2a, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
    ];
    let mut encoder = JpegEncoder::new_with_quality(std::fs::File::create(&path).unwrap(), 100);
    encoder.set_exif_metadata(exif.clone()).unwrap();
    encoder.encode_image(&pixels).unwrap();
    let result = prepare::prepare_with_format(
        &path,
        &Compression {
            enabled: true,
            threshold: 0.0,
            quality: 20,
        },
        true,
    )
    .await
    .unwrap();
    assert_eq!(result.name, "手机照片.JPEG");
    assert!(result.size_bytes < std::fs::metadata(path).unwrap().len());
    let output = std::io::BufReader::new(std::fs::File::open(&result.source_path).unwrap());
    assert_eq!(
        JpegDecoder::new(output).unwrap().exif_metadata().unwrap(),
        Some(exif)
    );
}
