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

#[test]
fn preview_export_rejects_invalid_pdf() {
    let dir = tempfile::tempdir().expect("download folder");
    let data = STANDARD.encode(b"<h1>Not a PDF</h1>");
    assert!(save_preview_export(dir.path(), "graph.pdf", PreviewExport::Pdf, &data).is_err());
    assert_eq!(dir.path().read_dir().expect("download entries").count(), 0);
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
fn preview_entry_paths_encode_spaces_and_percent_signs() {
    let pages = kept_pages();
    let src = pages.keep(
        b"page".to_vec(),
        place(),
        "reports/100% done.html".into(),
        None,
        "main",
    );
    assert!(src.ends_with("reports/100%25%20done.html"));
    assert_eq!(done(&pages, &src).body(), &with_pane_script(b"page"));
}

#[test]
fn a_kept_page_is_served_with_its_sandbox_and_others_are_not() {
    let pages = kept_pages();
    let src = pages.keep(b"<p>hi</p>".to_vec(), place(), String::new(), None, "main");
    assert!(src.ends_with('/'), "relative links resolve under {src}");
    let page = done(&pages, &src);
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.body(), &with_pane_script(b"<p>hi</p>"));
    let csp = page.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .expect("ASCII");
    assert!(csp.ends_with("sandbox allow-scripts"), "{csp}");
    assert!(
        csp.contains("img-src data: blob: https: beepview://localhost"),
        "{csp}"
    );
    // The URL without its slash still finds the page.
    assert_eq!(
        done(&pages, src.trim_end_matches('/')).status(),
        StatusCode::OK
    );
    let missing = |path: &str| done(&pages, &format!("{ORIGIN}{path}")).status();
    assert_eq!(missing("/not-a-token"), StatusCode::NOT_FOUND);
    assert_eq!(
        missing(&format!("/{}", Uuid::new_v4())),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        missing(&format!("/{}/chart.png", Uuid::new_v4())),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_relative_image_is_read_from_beside_the_page() {
    let pages = kept_pages();
    let src = pages.keep(
        b"<img src=\"chart.png\">".to_vec(),
        place(),
        String::new(),
        None,
        "main",
    );
    let image = fetch(&pages, &format!("{src}chart.png")).await;
    assert_eq!(image.status(), StatusCode::OK);
    assert_eq!(image.body(), b"\x89PNG");
    assert_eq!(image.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(
        fetch(&pages, &format!("{src}gone.png")).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_page_lists_the_files_it_loaded_once_each() {
    let pages = kept_pages();
    let src = pages.keep(
        b"<img src=\"chart.png\">".to_vec(),
        place(),
        String::new(),
        None,
        "main",
    );
    assert!(pages.loaded(&src).is_empty());
    fetch(&pages, &format!("{src}chart.png")).await;
    fetch(&pages, &format!("{src}chart.png")).await;
    fetch(&pages, &format!("{src}css/site.css")).await;
    assert_eq!(
        pages.loaded(&src),
        [
            "/srv/project/reports/chart.png",
            "/srv/project/reports/css/site.css"
        ]
    );
    assert!(pages.loaded(&format!("{ORIGIN}/not-a-token/")).is_empty());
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

#[test]
fn files_resolve_under_the_page_folder() {
    let rel = |raw: &str| RelPath::parse(raw).expect("a path under the folder");
    assert_eq!(
        place().file(&rel("css/site%20main.css")).path,
        "/srv/project/reports/css/site main.css"
    );
    let bare = Place::of("m1".into(), "/srv/project".into(), "usage.html");
    assert_eq!(bare.file(&rel("chart.png")).path, "chart.png");
    assert_eq!(RelPath::parse(".."), None);
    assert_eq!(RelPath::parse(&"a/".repeat(MAX_REL_DEPTH + 1)), None);
}

#[tokio::test]
async fn a_page_loads_a_bounded_number_of_files() {
    let pages = kept_pages();
    let src = pages.keep(b"<p>hi</p>".to_vec(), place(), String::new(), None, "main");

    const { assert!(MAX_PAGE_FILES > 100, "large mocks need more than 64 assets") };
    for _ in 0..MAX_PAGE_FILES {
        assert_eq!(
            fetch(&pages, &format!("{src}chart.png")).await.status(),
            StatusCode::OK
        );
    }

    assert_eq!(
        done(&pages, &format!("{src}chart.png")).status(),
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[test]
fn pages_include_the_pane_script_after_their_doctype() {
    let served = |html: &[u8]| String::from_utf8(with_pane_script(html)).expect("UTF-8");
    let script = std::str::from_utf8(PANE_SCRIPT).expect("UTF-8");
    assert_eq!(
        served(b"\n<!DOCTYPE html><p>hi</p>"),
        format!("\n<!DOCTYPE html>{script}<p>hi</p>")
    );
    assert_eq!(served(b"<p>hi</p>"), format!("{script}<p>hi</p>"));
    assert_eq!(
        served(b"\xEF\xBB\xBF<!doctype html>"),
        format!("\u{FEFF}<!doctype html>{script}")
    );
}

#[test]
fn comparing_several_pages_keeps_the_primary_preview_available() {
    let pages = kept_pages();
    let primary = pages.keep(b"primary".to_vec(), place(), String::new(), None, "main");
    for _ in 0..=KEPT_PAGES {
        let comparison = pages.keep(
            b"comparison".to_vec(),
            place(),
            String::new(),
            Some(&primary),
            "main",
        );
        assert_eq!(done(&pages, &comparison).status(), StatusCode::OK);
    }
    assert_eq!(done(&pages, &primary).status(), StatusCode::OK);
    assert_eq!(lock(&pages.kept).len(), KEPT_PAGES);
}

/// Each browser tab is a window of its own, and keeps its previews whatever the others show.
#[test]
fn pages_kept_per_window_do_not_push_out_another_windows() {
    let pages = Pages::new(origin()).per_window(true);
    let keep = |owner| pages.keep(b"page".to_vec(), place(), String::new(), None, owner);
    let first = [keep("web-1"), keep("web-1"), keep("web-1")];

    for _ in 0..KEPT_PAGES {
        keep("web-2");
    }
    for src in &first {
        assert_eq!(done(&pages, src).status(), StatusCode::OK);
    }

    let next = keep("web-1");
    assert_eq!(done(&pages, &first[0]).status(), StatusCode::NOT_FOUND);
    assert_eq!(done(&pages, &next).status(), StatusCode::OK);
    assert_eq!(lock(&pages.kept).len(), 2 * KEPT_PAGES);
}

#[tokio::test]
async fn the_page_policy_names_the_managed_origin() {
    let origin = PreviewOrigin::new("https://beep.example.com/preview").expect("an origin");
    let pages = Pages::new(origin);
    let src = pages.keep(b"<p>hi</p>".to_vec(), place(), String::new(), None, "main");
    assert!(
        src.starts_with("https://beep.example.com/preview/"),
        "{src}"
    );
    assert!(!src.contains("preview//"), "{src}");

    let page = done(&pages, &src);
    let csp = page.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .expect("ASCII");
    assert!(
        csp.contains("img-src data: blob: https: https://beep.example.com/preview/;"),
        "{csp}"
    );
    assert!(!csp.contains("beepview"), "{csp}");

    fetch(&pages, &format!("{src}chart.png")).await;
    assert_eq!(pages.loaded(&src), ["/srv/project/reports/chart.png"]);
    // Only what is under the origin's path names a page.
    assert_eq!(
        done(&pages, &src.replace("/preview/", "/")).status(),
        StatusCode::NOT_FOUND
    );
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
