use super::*;

#[test]
fn preview_exports_save_under_safe_names_without_overwriting() {
    let dir = tempfile::tempdir().expect("download folder");
    let pdf = b"%PDF-1.7\n%%EOF";
    let data = STANDARD.encode(pdf);
    let save = || {
        save_preview_export(dir.path(), "../sub\\graph?.pdf", PreviewExport::Pdf, &data)
            .expect("saved PDF")
    };
    let first = save();
    let second = save();
    assert_eq!(first, dir.path().join("graph_.pdf"));
    assert_eq!(second, dir.path().join("graph_ 2.pdf"));
    assert_eq!(std::fs::read(first).expect("read PDF"), pdf);
    assert_eq!(std::fs::read(second).expect("read copy"), pdf);
}

const PAGE: &str = "/srv/project/reports/usage.html";

/// The origin the app on macOS and Linux manages.
const ORIGIN: &str = "beepview://localhost";

/// The policy of a page served from `ORIGIN`, as it has always been sent.
const PAGE_CSP: &str = "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' https: \
    beepview://localhost; style-src 'unsafe-inline' https: beepview://localhost; img-src data: \
    blob: https: beepview://localhost; font-src data: https: beepview://localhost; media-src \
    data: blob: https: beepview://localhost; connect-src https: beepview://localhost blob: data:; \
    frame-src 'none'; form-action 'none'; base-uri 'none'; sandbox allow-scripts";

fn origin() -> PreviewOrigin {
    PreviewOrigin::new(ORIGIN).expect("an origin")
}

fn kept_pages() -> Pages {
    Pages::new(origin())
}

fn place() -> Place {
    Place::of("m1".into(), "/srv/project".into(), PAGE)
}

fn request(url: &str) -> Request<Vec<u8>> {
    Request::builder()
        .uri(url)
        .body(Vec::new())
        .expect("a valid request")
}

/// The answer `route` gives now; panics on a file to read.
fn done(pages: &Pages, url: &str) -> Response<Vec<u8>> {
    match route(pages, &request(url)) {
        Route::Done(response) => response,
        Route::Read(file) => panic!("{url} reads {:?}", file.file),
    }
}

/// Serves `url` with a machine that has only `/srv/project/reports/chart.png`.
async fn fetch(pages: &Pages, url: &str) -> Response<Vec<u8>> {
    match route(pages, &request(url)) {
        Route::Done(response) => response,
        Route::Read(file) => {
            file.serve(|at| async move {
                assert_eq!(at.machine_id, "m1");
                assert_eq!(at.root, "/srv/project");
                if at.path == "/srv/project/reports/chart.png" {
                    Ok(b"\x89PNG".to_vec())
                } else {
                    Err(DesktopError::BadRequest("not there".into()))
                }
            })
            .await
        }
    }
}

#[tokio::test]
async fn file_previews_load_scripts_fonts_and_parent_assets_inside_the_project() {
    let pages = kept_pages();
    let mut at = place();
    at.folder.clear();
    let src = pages.keep(
        b"<script src='../mermaid.js'></script>".to_vec(),
        at,
        "mockups/desktop/index.html".into(),
        None,
        "main",
    );
    let page = done(&pages, &src);
    assert_eq!(page.headers()[header::CONTENT_SECURITY_POLICY], PAGE_CSP);
    assert!(PAGE_CSP.contains("script-src"));
    assert!(PAGE_CSP.contains("font-src data: https: beepview://localhost"));
    assert!(PAGE_CSP.ends_with("sandbox allow-scripts"));
    let url = url::Url::parse(&src).expect("preview URL");
    let asset = url.join("../mermaid.js").expect("relative URL");
    let Route::Read(file) = route(&pages, &request(asset.as_str())) else {
        panic!("parent asset must load");
    };
    let response = file
        .serve(|file| async move {
            assert_eq!(file.root, "/srv/project");
            assert_eq!(file.path, "mockups/mermaid.js");
            Ok(b"window.mermaid = {};".to_vec())
        })
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/javascript; charset=utf-8"
    );
    assert_eq!(
        done(
            &pages,
            url.join("../../../secret").expect("relative URL").as_str()
        )
        .status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn a_path_out_of_the_folder_is_refused() {
    let pages = kept_pages();
    let src = pages.keep(b"<p>hi</p>".to_vec(), place(), String::new(), None, "main");
    for escape in [
        "%2e%2e/secret.txt",
        "..%2fsecret.txt",
        "css/%2E%2E/%2E%2E/secret.txt",
        "%2e%2e%5csecret.txt",
        "./chart.png",
        "css//site.css",
        "css/",
    ] {
        assert_eq!(
            done(&pages, &format!("{src}{escape}")).status(),
            StatusCode::NOT_FOUND,
            "{escape}"
        );
    }
}

/// A prefix that looks like a token is not taken for one.
#[tokio::test]
async fn a_relative_origin_serves_on_the_host_that_asks() {
    let prefix = format!("/{}/preview/", Uuid::new_v4());
    let pages = Pages::new(PreviewOrigin::new(&prefix).expect("an origin"));
    let src = pages.keep(b"<p>hi</p>".to_vec(), place(), String::new(), None, "web-1");
    let token = src
        .strip_prefix(&prefix)
        .expect("a path")
        .trim_end_matches('/');
    let url = format!("https://beep.example.com{src}");

    let page = done(&pages, &url);
    let csp = page.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .expect("ASCII");
    assert!(
        csp.contains(&format!(
            "connect-src https: https://beep.example.com{prefix}{token}/ blob: data:;"
        )),
        "{csp}"
    );
    assert_eq!(pages.made_by(&request(&url)).as_deref(), Some("web-1"));

    // The page lists what it loaded, asked with the address or with the whole one.
    fetch(&pages, &format!("{url}chart.png")).await;
    assert_eq!(pages.loaded(&src), pages.loaded(&url));
    assert_eq!(pages.loaded(&src), ["/srv/project/reports/chart.png"]);

    pages.closed("web-2");
    assert_eq!(done(&pages, &url).status(), StatusCode::OK);
    pages.closed("web-1");
    assert_eq!(done(&pages, &url).status(), StatusCode::NOT_FOUND);
}
