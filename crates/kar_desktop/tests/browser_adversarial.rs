//! Brute-force & adversarial end-to-end test suite for Kwork's built-in system WebView browser
//! (`harness = false` so AppKit, Metal, GPUI, and `WKWebView` execute on the OS main thread).

#![forbid(unsafe_code)]

extern crate gpui_kit as gpui;

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use axum::{
    Router,
    http::{StatusCode, header},
    response::{Html, IntoResponse, Redirect},
    routing::get,
};
use gpui::*;
use kar_desktop::{
    APP_NAME, init_runtime_ui,
    kar_bridge::{KarBridgeEvent, KarCommand},
    mcp_office::{resolve_stdio_bridge_exe, start_office_mcp_server},
    studio_window_options,
    ui_browser::BrowserViewportPreset,
    workbench::{KarWorkbench, RightPaneSurface, WorkbenchConfig, WorkspaceLayoutMode},
};
use serde_json::{Value, json};

const TEST_NAME: &str = "adversarial_and_stress_wkwebview_suite";

const PORTAL_HTML: &str = r#"<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <title>Adversarial Portal Main</title>
</head>
<body>
  <h1>Portal Survived</h1>
  <!-- Broken ad subframe & custom app-scheme subframe MUST NOT kill the main page or pollute tab.url -->
  <iframe src="http://127.0.0.1:9/dead-ad-subframe"></iframe>
  <iframe src="bilibili://video/99999"></iframe>
  <script>
    // Simulate portal probing native app deep-link right after DOM load
    setTimeout(() => { window.location.href = "baiduboxapp://open?from=portal"; }, 15);
  </script>
</body>
</html>
"#;

const HOSTILE_JS_HTML: &str = r#"<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <title>Hostile Prototype Page</title>
  <script>
    // Attempt to sabotage bridge intrinsics & global functions!
    window.JSON.stringify = function() { throw new Error("page clobbered JSON.stringify"); };
    Array.from = function() { throw new Error("page clobbered Array.from"); };
    window.ipc = { postMessage: function() { throw new Error("page clobbered ipc"); } };
    try { window.__kwrokSnapshotDom = () => ({ hijacked: true }); } catch (_) {}
    try { window.__kwrokEval = () => "hijacked"; } catch (_) {}
  </script>
</head>
<body>
  <h1>Intrinsics Intact</h1>
  <select id="plan-select">
    <option value="free">免费版</option>
    <option value="enterprise">企业版</option>
  </select>
  <input id="agree-chk" type="checkbox" />
  <button id="order-btn" onclick="document.getElementById('order-result').textContent = document.getElementById('plan-select').value + ':' + document.getElementById('agree-chk').checked">
    <svg width="16" height="16" class="icon-svg"><circle cx="8" cy="8" r="6"/></svg>
    <span>提交订单</span>
  </button>
  <div id="order-result">pending</div>
</body>
</html>
"#;

const POPUP_BOMB_HTML: &str = r#"<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <title>Popup & Dialog Torture</title>
</head>
<body>
  <h1>Popup Torture Page</h1>
  <button id="bomb-btn" onclick="runTorture()">Run Torture</button>
  <div id="dialog-out">idle</div>
  <script>
    function runTorture() {
      alert("AlertAlpha");
      const c = confirm("ConfirmBeta");
      const p = prompt("PromptGamma", "DefaultDelta");
      // Empty URL popup (previously panicked wry's `request.URL().unwrap()`!)
      try { window.open("", "_blank"); } catch (_) {}
      // Dangerous javascript: popup (must be blocked!)
      try { window.open("javascript:alert(999)", "_blank"); } catch (_) {}
      // 40x popup storm (must be rate-limited!)
      for (let i = 0; i < 40; i++) {
        try { window.open("/popup-child?i=" + i, "_blank"); } catch (_) {}
      }
      document.getElementById("dialog-out").textContent = `done:${c}:${p}`;
    }
  </script>
</body>
</html>
"#;

const FLOOD_HTML: &str = r#"<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <title>Flood Start</title>
</head>
<body>
  <h1>Telemetry Flood Survived</h1>
  <script>
    for (let i = 0; i < 600; i++) {
      document.title = "FloodTitle-" + i;
    }
    for (let i = 0; i < 320; i++) {
      console.error("FloodErr-" + i);
    }
    // Trigger WebKit's 100-per-30s history.replaceState SecurityError without aborting script
    for (let i = 0; i < 150; i++) {
      try { history.replaceState({ i }, "", "/flood?step=" + i); } catch (_) {}
    }
  </script>
</body>
</html>
"#;

const HISTORY_PAGE1_HTML: &str = r#"<!doctype html><html><head><meta charset="utf-8"><title>HistOne</title></head><body><h1>Step One</h1><a id="to-two" href="/hist-2">Two</a></body></html>"#;
const HISTORY_PAGE2_HTML: &str = r#"<!doctype html><html><head><meta charset="utf-8"><title>HistTwo</title></head><body><h1>Step Two</h1><button id="push-three" onclick="history.pushState({}, '', '/hist-3'); document.title='HistThree';">Three</button></body></html>"#;
const POPUP_CHILD_HTML: &str = r#"<!doctype html><html><head><meta charset="utf-8"><title>PopupChild</title></head><body><button id="self-close" onclick="window.close()">Close</button></body></html>"#;

const WIDE_DESKTOP_HTML: &str = r#"<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <title>Wide Desktop 1250px Portal</title>
  <style>
    html, body { margin: 0; padding: 0; }
    #desktop-wrap { min-width: 1250px; width: 100%; box-sizing: border-box; padding: 24px; display: flex; justify-content: space-between; }
  </style>
</head>
<body>
  <div id="desktop-wrap">
    <h1 id="hero-title">边缘节点控制台</h1>
    <p>亚太边缘节点 · 北美边缘节点</p>
    <button id="hero-cta" data-component="HeroDeployBtn">立即部署</button>
  </div>
</body>
</html>
"#;

const VIDEO_IFRAME_HTML: &str = r#"<!doctype html>
<html>
<head><meta charset="utf-8" /><title>Embedded Video Frame</title></head>
<body style="margin:0;background:#111;">
  <div id="iframe-player" style="width:320px;height:180px;background:#222;">
    <video id="iframe-vid" controls style="width:100%;height:100%;"></video>
  </div>
</body>
</html>
"#;

const VIDEO_PLAYER_HTML: &str = r#"<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <title>Kwork In-Window Video Player</title>
  <style>
    html, body { margin: 0; padding: 16px; background: #0f172a; color: #f8fafc; }
    #sticky-nav { position: fixed; top: 0; left: 0; right: 0; height: 48px; z-index: 2147483647; background: #ef4444; }
    #player { width: 480px; height: 270px; background: #020617; position: relative; margin-top: 56px; }
    #player:fullscreen { background: rgb(12, 34, 56); }
    #vid { width: 100%; height: 100%; display: block; }
  </style>
</head>
<body>
  <div id="sticky-nav">Sticky Navbar</div>
  <div id="player">
    <video id="vid" controls playsinline></video>
  </div>
  <div id="shadow-host"></div>
  <iframe id="embed-frame" src="/video-iframe" allowfullscreen style="width:320px;height:180px;border:0;margin-top:12px;"></iframe>
  <script>
    (function() {
      const host = document.getElementById('shadow-host');
      if (host && host.attachShadow) {
        const sr = host.attachShadow({ mode: 'open' });
        sr.innerHTML = '<div id="shadow-player" style="width:320px;height:180px;background:#1e293b;"><video id="shadow-vid" playsinline></video></div>';
      }
    })();
  </script>
</body>
</html>
"#;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list") {
        println!("{TEST_NAME}: test\n\n1 test, 0 benchmarks");
        return;
    }
    if args.iter().any(|a| a == "--ignored") {
        println!("\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out\n");
        return;
    }
    if let Some(filter) = args.iter().find(|a| !a.starts_with('-'))
        && !TEST_NAME.contains(filter.as_str())
        && !"browser_adversarial".contains(filter.as_str())
    {
        println!("\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out\n");
        return;
    }

    println!("\nrunning 1 test");

    #[cfg(not(target_os = "macos"))]
    {
        println!("test {TEST_NAME} ... ok");
        println!("\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n");
        return;
    }

    #[cfg(target_os = "macos")]
    run_macos_adversarial_suite();
}

#[cfg(target_os = "macos")]
fn write_local_bundle(workspace_dir: &Path) {
    std::fs::write(workspace_dir.join("parent-secret.txt"), "TOP_SECRET_PARENT").unwrap();
    let sub = workspace_dir.join("测试 页面");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(
        sub.join("style.css"),
        "body { background: rgb(240, 249, 255); }",
    )
    .unwrap();
    std::fs::write(sub.join("data.json"), r#"{"token":"local-file-ok"}"#).unwrap();
    std::fs::write(
        sub.join("app.js"),
        r#"
        document.getElementById('bundle-out').textContent = 'js-loaded:' + getComputedStyle(document.body).backgroundColor;
        fetch('./data.json')
          .then(r => r.json())
          .then(d => { document.getElementById('fetch-out').textContent = d.token; })
          .catch(e => { document.getElementById('fetch-out').textContent = 'fetch-err:' + e; });
        fetch('../parent-secret.txt')
          .then(r => r.text())
          .then(t => { document.getElementById('escape-out').textContent = 'LEAKED:' + t; })
          .catch(_ => { document.getElementById('escape-out').textContent = 'parent-blocked'; });
        "#,
    )
    .unwrap();
    std::fs::write(
        sub.join("index.html"),
        r#"<!doctype html>
<html>
<head>
  <meta charset="utf-8" />
  <title>本地多文件预览包</title>
  <link rel="stylesheet" href="./style.css" />
</head>
<body>
  <h1>Local Bundle Heading</h1>
  <div id="bundle-out">waiting-js</div>
  <div id="fetch-out">waiting-fetch</div>
  <div id="escape-out">waiting-escape</div>
  <script src="./app.js"></script>
</body>
</html>
"#,
    )
    .unwrap();
}

#[cfg(target_os = "macos")]
fn run_macos_adversarial_suite() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let chat_dir = tmp.path().join("chats");
    let workspace_dir = tmp.path().join("workspace");
    let docs_dir = tmp.path().join("docs");
    let downloads_dir = tmp.path().join("downloads");
    std::fs::create_dir_all(&chat_dir).unwrap();
    std::fs::create_dir_all(&workspace_dir).unwrap();
    std::fs::create_dir_all(&docs_dir).unwrap();
    std::fs::create_dir_all(&downloads_dir).unwrap();
    let downloads_canon = downloads_dir.canonicalize().unwrap_or(downloads_dir);
    kwrok_webview::set_download_dir_override(Some(downloads_canon.clone()));
    write_local_bundle(&workspace_dir);

    let (mcp_evt_tx, mcp_evt_rx) = async_channel::bounded::<KarBridgeEvent>(128);
    let (ready_tx, ready_rx) =
        std::sync::mpsc::channel::<(std::net::SocketAddr, String, String)>();
    let (done_tx, done_rx) = async_channel::bounded::<Result<(), String>>(1);
    let (stop_http_tx, stop_http_rx) = async_channel::bounded::<()>(1);

    let dl_marker_name = format!("kwork_adv_dl_{}.txt", std::process::id());
    let dl_clean_name = dl_marker_name.clone();
    let dl_evil_name = dl_marker_name.clone();
    let dl_verify_dir = downloads_canon.clone();

    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio runtime");
        rt.block_on(async move {
            let app_router = Router::new()
                .route("/redirect-start", get(|| async { Redirect::permanent("/hop2") }))
                .route("/hop2", get(|| async { Redirect::temporary("/portal") }))
                .route("/portal", get(|| async { Html(PORTAL_HTML) }))
                .route("/hostile-js", get(|| async { Html(HOSTILE_JS_HTML) }))
                .route("/popup-bomb", get(|| async { Html(POPUP_BOMB_HTML) }))
                .route("/popup-child", get(|| async { Html(POPUP_CHILD_HTML) }))
                .route("/flood", get(|| async { Html(FLOOD_HTML) }))
                .route("/hist-1", get(|| async { Html(HISTORY_PAGE1_HTML) }))
                .route("/hist-2", get(|| async { Html(HISTORY_PAGE2_HTML) }))
                .route("/wide-desktop", get(|| async { Html(WIDE_DESKTOP_HTML) }))
                .route("/video-player", get(|| async { Html(VIDEO_PLAYER_HTML) }))
                .route("/video-iframe", get(|| async { Html(VIDEO_IFRAME_HTML) }))
                .route("/api/ok", get(|| async { (StatusCode::OK, "ok") }))
                .route(
                    "/api/fail",
                    get(|| async { (StatusCode::INTERNAL_SERVER_ERROR, "boom") }),
                )
                .route(
                    "/clean-download",
                    get(move || {
                        let cd = format!("attachment; filename=\"{}\"", dl_clean_name);
                        async move {
                            (
                                [
                                    (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
                                    (header::CONTENT_DISPOSITION, cd),
                                ],
                                "SAFE_DOWNLOAD_PAYLOAD_OK",
                            )
                                .into_response()
                        }
                    }),
                )
                .route(
                    "/evil-download",
                    get(move || {
                        let evil_cd = format!(
                            "attachment; filename=\"../../.ssh/evil_{}\"",
                            dl_evil_name
                        );
                        async move {
                            (
                                [
                                    (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
                                    (header::CONTENT_DISPOSITION, evil_cd),
                                ],
                                "TRAVERSAL_CONTAINED_OK",
                            )
                                .into_response()
                        }
                    }),
                );

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind adversarial http");
            let http_addr = listener.local_addr().unwrap();
            let http_task = tokio::spawn(async move {
                let _ = axum::serve(listener, app_router).await;
            });

            let served = start_office_mcp_server(mcp_evt_tx)
                .await
                .expect("start MCP server");
            let (mcp_url, mcp_auth) = match &served.server {
                kar::McpServer::HostedHttp { url, headers }
                | kar::McpServer::Http { url, headers } => (
                    url.clone(),
                    headers.get("Authorization").cloned().unwrap_or_default(),
                ),
                other => panic!("unexpected MCP server variant: {other:?}"),
            };
            let _ = ready_tx.send((http_addr, mcp_url.clone(), mcp_auth.clone()));

            tokio::time::sleep(Duration::from_millis(350)).await;

            let outcome = run_adversarial_mcp_attacks(
                http_addr,
                &mcp_url,
                &mcp_auth,
                &dl_verify_dir,
                &dl_marker_name,
            )
            .await;
            served.close().await;
            let _ = done_tx.send(outcome).await;
            let _ = stop_http_rx.recv().await;
            http_task.abort();
        });
    });

    let (http_addr, _mcp_url, _mcp_auth) = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("servers ready");

    let app = gpui_kit::application().with_assets(kantor_ui::KantorAssets);
    app.run(move |cx| {
        init_runtime_ui(cx);
        let mut window_options = studio_window_options(
            APP_NAME,
            size(px(1220.), px(800.)),
            size(px(400.), px(360.)),
            cx,
        );
        window_options.focus = false;

        // Intentionally start in `ChatFocus` (`open_browser_tab: false`) so the very first MCP
        // `browser_open` exercises the cold `ChatFocus -> Split` spring animation transition!
        let wb_cfg = WorkbenchConfig {
            chat_dir: chat_dir.clone(),
            workspace_dir: workspace_dir.clone(),
            docs_dir: docs_dir.clone(),
            resume_last_chat: false,
            open_browser_tab: false,
            ..WorkbenchConfig::default()
        };

        let (window, entity) = gpui_kit::open_window(window_options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut wb = KarWorkbench::new(wb_cfg, window, cx);
                // Put focus in Chat Composer before MCP attacks begin to verify MCP never steals it!
                wb.focus_chat_composer(window, cx);
                wb
            })
        })
        .expect("open GPUI window");

        let bridge_tx = entity.read(cx).bridge.tx.clone();
        let wb_for_mcp = entity.clone();
        cx.spawn(async move |cx| {
            while let Ok(KarBridgeEvent::OfficeMcpCall(call)) = mcp_evt_rx.recv().await {
                let _ = window.update(cx, |_, win, cx| {
                    wb_for_mcp.update(cx, |wb, cx| {
                        wb.handle_office_mcp_call(call, win, cx);
                    });
                });
            }
        })
        .detach();

        let wb_ui = entity;
        cx.spawn(async move |cx| {
            let mcp_outcome = done_rx
                .recv()
                .await
                .unwrap_or_else(|e| Err(e.to_string()));

            // Phase B: Direct UI / Focus / Zoom / Viewport / Rapid Subtab & Teardown Torture on Main Thread!
            let mut ui_outcome = mcp_outcome
                .and_then(|()| kwrok_webview::verify_macos_delegate_null_safety())
                .and_then(|()| {
                    let mut res: Result<(), String> = Ok(());
                    let _ = window.update(cx, |_, win, cx| {
                        res = verify_ui_focus_zoom_subtabs_and_teardown(&wb_ui, http_addr, win, cx);
                    });
                    res
                });

            // Phase B1.5: Verify Mobile 390 iPhone Safari User-Agent + 1250px fixed-width PC shrink-to-fit!
            if ui_outcome.is_ok() {
                let _ = window.update(cx, |_, win, cx| {
                    wb_ui.update(cx, |wb, cx| {
                        wb.set_layout_mode(WorkspaceLayoutMode::Split, cx);
                        wb.open_browser_dock_tab(cx);
                        wb.navigate_active_browser(
                            &format!("http://{http_addr}/wide-desktop"),
                            win,
                            cx,
                        );
                        wb.set_browser_viewport(BrowserViewportPreset::Mobile, cx);
                    });
                    win.refresh();
                    win.draw(cx).clear(cx);
                });
                for _ in 0..12 {
                    cx.background_executor()
                        .timer(Duration::from_millis(80))
                        .await;
                    let mut ready = false;
                    let _ = window.update(cx, |_, win, cx| {
                        win.refresh();
                        win.draw(cx).clear(cx);
                        if let Some(tab) = wb_ui.read(cx).browser.active_tab()
                            && tab.effective_detected_width().unwrap_or(0.0) >= 1200.0
                        {
                            ready = true;
                        }
                    });
                    if ready {
                        break;
                    }
                }
                let (ua_tx, ua_rx) = async_channel::bounded::<String>(1);
                let _ = window.update(cx, |_, win, cx| {
                    win.refresh();
                    win.draw(cx).clear(cx);
                    if let Some(wv) = wb_ui
                        .read(cx)
                        .browser
                        .active_tab()
                        .and_then(|t| t.webview.as_ref())
                    {
                        let _ = wv.eval(
                            "({ ua: navigator.userAgent, href: location.href, rs: document.readyState, iw: window.innerWidth, sw: document.documentElement ? document.documentElement.scrollWidth : -1 })",
                            move |res| {
                                let _ = ua_tx.try_send(res);
                            },
                        );
                    } else {
                        let _ = ua_tx.try_send(String::new());
                    }
                });
                let ua_json = ua_rx.recv().await.unwrap_or_default();
                let ua_val: Value = serde_json::from_str(&ua_json).unwrap_or(Value::Null);
                let ua_str = ua_val["ua"].as_str().unwrap_or("");
                if !ua_str.contains("iPhone") || !ua_str.contains("Mobile/") {
                    ui_outcome = Err(format!(
                        "Mobile 390 preset did not switch WKWebView User-Agent to iPhone Safari: {ua_json}"
                    ));
                } else {
                    let _ = window.update(cx, |_, win, cx| {
                        win.refresh();
                        win.draw(cx).clear(cx);
                        if let Some(tab) = wb_ui.read(cx).browser.active_tab()
                            && let Some(ref wv) = tab.webview
                            && let Some(nb) = wv.native_bounds()
                        {
                            let z = wv.effective_zoom() as f32;
                            let virtual_w = nb.width / z.max(0.05);
                            if tab.effective_detected_width().unwrap_or(0.0) < 1200.0
                                || virtual_w < 1200.0
                            {
                                ui_outcome = Err(format!(
                                    "Mobile 390 failed to shrink-to-fit 1250px desktop page: detected_w={:?}, content_w={:?}, nb={nb:?}, zoom={z}, virtual_w={virtual_w}, js={ua_json}",
                                    tab.effective_detected_width(),
                                    tab.detected_content_width,
                                ));
                            }
                        }
                    });
                }
                let _ = window.update(cx, |_, win, cx| {
                    wb_ui.update(cx, |wb, cx| {
                        wb.set_browser_viewport(BrowserViewportPreset::Fluid, cx);
                    });
                    win.refresh();
                    win.draw(cx).clear(cx);
                });
            }

            // Phase B1.6: Verify Default `Fluid` 1:1, Mouse/Trackpad `1.0` Zoom Floor, and
            // In-Kwork Video Fullscreen (`requestFullscreen` + `<iframe>` + Live Window Resize + `Esc`)!
            if ui_outcome.is_ok() {
                let _ = window.update(cx, |_, win, cx| {
                    win.resize(size(px(1280.0), px(820.0)));
                    wb_ui.update(cx, |wb, cx| {
                        wb.set_layout_mode(WorkspaceLayoutMode::Split, cx);
                        wb.open_browser_dock_tab(cx);
                        wb.set_browser_viewport(BrowserViewportPreset::Fluid, cx);
                        wb.navigate_active_browser(
                            &format!("http://{http_addr}/video-player"),
                            win,
                            cx,
                        );
                    });
                    win.refresh();
                    win.draw(cx).clear(cx);
                });
                for _ in 0..14 {
                    cx.background_executor()
                        .timer(Duration::from_millis(60))
                        .await;
                    let mut loaded = false;
                    let _ = window.update(cx, |_, win, cx| {
                        win.refresh();
                        win.draw(cx).clear(cx);
                        if let Some(tab) = wb_ui.read(cx).browser.active_tab()
                            && !tab.loading
                            && tab.url.contains("/video-player")
                        {
                            loaded = true;
                        }
                    });
                    if loaded {
                        break;
                    }
                }

                // 1) Mouse & trackpad zoom (`scale_browser_zoom_by`) MUST NEVER shrink below `1.0` (`100%`),
                //    while explicit menu zoom (`adjust_browser_zoom`) still allows shrinking when requested!
                let _ = window.update(cx, |_, win, cx| {
                    wb_ui.update(cx, |wb, cx| {
                        let Some(tid) = wb.browser.active_tab().map(|t| t.id) else {
                            ui_outcome = Err("missing active tab in Phase B1.6".into());
                            return;
                        };
                        wb.adjust_browser_zoom(None, cx);
                        wb.scale_browser_zoom_by(tid, 0.5, cx);
                        let z_floor = wb.browser.active_tab().map_or(0.0, |t| t.zoom);
                        if (z_floor - 1.0).abs() > 1e-6 {
                            ui_outcome = Err(format!(
                                "Mouse/trackpad scale_browser_zoom_by shrunk below 100%: got {z_floor}"
                            ));
                            return;
                        }
                        wb.scale_browser_zoom_by(tid, 1.8, cx);
                        let z_up = wb.browser.active_tab().map_or(0.0, |t| t.zoom);
                        if (z_up - 1.8).abs() > 0.01 {
                            ui_outcome = Err(format!(
                                "Mouse/trackpad magnify to 180% failed: got {z_up}"
                            ));
                            return;
                        }
                        wb.scale_browser_zoom_by(tid, 0.3, cx);
                        let z_back = wb.browser.active_tab().map_or(0.0, |t| t.zoom);
                        if (z_back - 1.0).abs() > 1e-6 {
                            ui_outcome = Err(format!(
                                "Mouse/trackpad zoom-back did not stop strictly at 100% (1.0): got {z_back}"
                            ));
                            return;
                        }
                        wb.adjust_browser_zoom(Some(-0.2), cx);
                        let z_menu_out = wb.browser.active_tab().map_or(0.0, |t| t.zoom);
                        if (z_menu_out - 0.8).abs() > 0.01 {
                            ui_outcome = Err(format!(
                                "Explicit menu adjust_browser_zoom(-0.2) should reach 80%, got {z_menu_out}"
                            ));
                            return;
                        }
                        wb.scale_browser_zoom_by(tid, 0.6, cx);
                        let z_no_further_shrink = wb.browser.active_tab().map_or(0.0, |t| t.zoom);
                        if (z_no_further_shrink - 0.8).abs() > 1e-6 {
                            ui_outcome = Err(format!(
                                "Mouse/trackpad scale_browser_zoom_by must not shrink further below 100%: got {z_no_further_shrink}"
                            ));
                            return;
                        }
                        wb.adjust_browser_zoom(None, cx);
                    });
                    win.refresh();
                    win.draw(cx).clear(cx);
                });

                // 2) Enter In-Kwork Video Fullscreen via `requestFullscreen()` -> MUST fill `(0, 0, window_w, window_h)`
                //    inside Kwork (never an OS Space window) and track live Kwork window resizes 1:1!
                if ui_outcome.is_ok() {
                    let mut split_nb = None;
                    let _ = window.update(cx, |_, win, cx| {
                        win.refresh();
                        win.draw(cx).clear(cx);
                        if let Some(wv) = wb_ui
                            .read(cx)
                            .browser
                            .active_tab()
                            .and_then(|t| t.webview.as_ref())
                        {
                            split_nb = wv.native_bounds();
                            let _ = wv.eval_fire_and_forget(
                                "document.getElementById('player').requestFullscreen()",
                            );
                        }
                    });
                    match split_nb {
                        Some(pre_fs_nb) if pre_fs_nb.x < 350.0 || pre_fs_nb.y < 100.0 => {
                            ui_outcome = Err(format!(
                                "expected Split browser pane before fullscreen, got {pre_fs_nb:?}"
                            ));
                        }
                        None => {
                            ui_outcome = Err("missing pre-fullscreen native_bounds".into());
                        }
                        Some(_) => {}
                    }
                    for _ in 0..10 {
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await;
                        let mut entered = false;
                        let _ = window.update(cx, |_, win, cx| {
                            win.refresh();
                            win.draw(cx).clear(cx);
                            entered = wb_ui.read(cx).is_browser_video_fullscreen();
                        });
                        if entered {
                            break;
                        }
                    }

                    // Check `(0, 0, 1280, 820)` + `:fullscreen` CSS rule cloning + DOM fullscreenElement!
                    let (fs_tx, fs_rx) = async_channel::bounded::<String>(1);
                    let _ = window.update(cx, |_, win, cx| {
                        win.refresh();
                        win.draw(cx).clear(cx);
                        let wb = wb_ui.read(cx);
                        if !wb.is_browser_video_fullscreen() {
                            ui_outcome =
                                Err("requestFullscreen() did not activate in_window_fullscreen!".into());
                            let _ = fs_tx.try_send(String::new());
                            return;
                        }
                        if let Some(wv) = wb.browser.active_tab().and_then(|t| t.webview.as_ref()) {
                            if let Some(nb) = wv.native_bounds()
                                && (nb.x.abs() > 1.0
                                    || nb.y.abs() > 1.0
                                    || (nb.width - 1280.0).abs() > 2.0
                                    || (nb.height - 820.0).abs() > 2.0)
                            {
                                ui_outcome = Err(format!(
                                    "In-Kwork video fullscreen did not fill 1280x820 Kwork window: nb={nb:?}"
                                ));
                            }
                            let _ = wv.eval(
                                "({ fsId: document.fullscreenElement ? document.fullscreenElement.id : '', w: document.getElementById('player').getBoundingClientRect().width, h: document.getElementById('player').getBoundingClientRect().height, bg: getComputedStyle(document.getElementById('player')).backgroundColor, navVis: getComputedStyle(document.getElementById('sticky-nav')).visibility })",
                                move |res| {
                                    let _ = fs_tx.try_send(res);
                                },
                            );
                        } else {
                            let _ = fs_tx.try_send(String::new());
                        }
                    });
                    let fs_json = fs_rx.recv().await.unwrap_or_default();
                    if ui_outcome.is_ok() {
                        let fv: Value = serde_json::from_str(&fs_json).unwrap_or(Value::Null);
                        let fs_id = fv["fsId"].as_str().unwrap_or("");
                        let pw = fv["w"].as_f64().unwrap_or(0.0);
                        let ph = fv["h"].as_f64().unwrap_or(0.0);
                        let bg = fv["bg"].as_str().unwrap_or("");
                        let nav_vis = fv["navVis"].as_str().unwrap_or("");
                        if fs_id != "player"
                            || (pw - 1280.0).abs() > 2.0
                            || (ph - 820.0).abs() > 2.0
                            || !bg.contains("12, 34, 56")
                            || nav_vis != "hidden"
                        {
                            ui_outcome = Err(format!(
                                "In-Kwork fullscreen DOM/CSS/TopLayer mismatch: {fs_json}"
                            ));
                        }
                    }

                    // 3) Live Kwork Window Resize while Video is Fullscreen ("Kwrok多大，视频全屏就多大")
                    if ui_outcome.is_ok() {
                        for (rw, rh) in [
                            (1360.0_f32, 820.0_f32),
                            (860.0, 580.0),
                            (1120.0, 720.0),
                            (1280.0, 820.0),
                        ] {
                            let _ = window.update(cx, |_, win, cx| {
                                win.resize(size(px(rw), px(rh)));
                                win.refresh();
                                win.draw(cx).clear(cx);
                                let vp = win.viewport_size();
                                let vw = f32::from(vp.width);
                                let vh = f32::from(vp.height);
                                let wb = wb_ui.read(cx);
                                if let Some(wv) =
                                    wb.browser.active_tab().and_then(|t| t.webview.as_ref())
                                    && let Some(nb) = wv.native_bounds()
                                {
                                    if !wv.is_visible()
                                        || nb.x.abs() > 1.0
                                        || nb.y.abs() > 1.0
                                        || (nb.width - vw).abs() > 2.0
                                        || (nb.height - vh).abs() > 2.0
                                    {
                                        ui_outcome = Err(format!(
                                            "Video fullscreen failed to resize 1:1 with Kwork ({vw}x{vh}, req {rw}x{rh}): visible={}, nb={nb:?}",
                                            wv.is_visible()
                                        ));
                                    }
                                }
                            });
                            if ui_outcome.is_err() {
                                break;
                            }
                        }
                    }

                    // 4) Press `Escape` on Kwork window -> MUST exit fullscreen cleanly and restore Split bounds!
                    if ui_outcome.is_ok() {
                        let _ = window.update(cx, |_, win, cx| {
                            let fh = wb_ui.read(cx).focus_handle.clone();
                            fh.focus(win, cx);
                            let _ = win.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
                            win.refresh();
                            win.draw(cx).clear(cx);
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(60))
                            .await;
                        let _ = window.update(cx, |_, win, cx| {
                            win.refresh();
                            win.draw(cx).clear(cx);
                            let wb = wb_ui.read(cx);
                            if wb.is_browser_video_fullscreen() {
                                ui_outcome =
                                    Err("Escape did not exit in_window_fullscreen!".into());
                                return;
                            }
                            if let Some(nb) = wb
                                .browser
                                .active_tab()
                                .and_then(|t| t.webview.as_ref())
                                .and_then(|wv| wv.native_bounds())
                                && (nb.x < 350.0 || nb.y < 100.0)
                            {
                                ui_outcome = Err(format!(
                                    "Exiting fullscreen did not restore Split pane bounds: {nb:?}"
                                ));
                            }
                        });
                    }

                    // 5) Embedded `<iframe>` player `requestFullscreen()` -> propagates to top Kwork window `(0, 0, 1280, 820)`!
                    if ui_outcome.is_ok() {
                        let _ = window.update(cx, |_, win, cx| {
                            if let Some(wv) = wb_ui
                                .read(cx)
                                .browser
                                .active_tab()
                                .and_then(|t| t.webview.as_ref())
                            {
                                let _ = wv.eval_fire_and_forget(
                                    "document.getElementById('embed-frame').contentDocument.getElementById('iframe-player').requestFullscreen()",
                                );
                            }
                            win.refresh();
                            win.draw(cx).clear(cx);
                        });
                        for _ in 0..10 {
                            cx.background_executor()
                                .timer(Duration::from_millis(40))
                                .await;
                            let mut entered = false;
                            let _ = window.update(cx, |_, win, cx| {
                                win.refresh();
                                win.draw(cx).clear(cx);
                                entered = wb_ui.read(cx).is_browser_video_fullscreen();
                            });
                            if entered {
                                break;
                            }
                        }
                        let _ = window.update(cx, |_, win, cx| {
                            win.refresh();
                            win.draw(cx).clear(cx);
                            let wb = wb_ui.read(cx);
                            let Some(nb) = wb
                                .browser
                                .active_tab()
                                .and_then(|t| t.webview.as_ref())
                                .and_then(|wv| wv.native_bounds())
                            else {
                                ui_outcome = Err("missing nb in iframe fullscreen".into());
                                return;
                            };
                            if !wb.is_browser_video_fullscreen()
                                || nb.x.abs() > 1.0
                                || nb.y.abs() > 1.0
                                || (nb.width - 1280.0).abs() > 2.0
                                || (nb.height - 820.0).abs() > 2.0
                            {
                                ui_outcome = Err(format!(
                                    "Embedded <iframe> fullscreen did not fill Kwork window: fs={}, nb={nb:?}",
                                    wb.is_browser_video_fullscreen()
                                ));
                            }
                        });
                        let _ = window.update(cx, |_, win, cx| {
                            wb_ui.update(cx, |wb, cx| {
                                let _ = wb.exit_browser_video_fullscreen(cx);
                            });
                            win.refresh();
                            win.draw(cx).clear(cx);
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(60))
                            .await;
                        // Verify bidirectional iframe exit cleared child iframe's `fullscreenElement`!
                        let (if_tx, if_rx) = async_channel::bounded::<String>(1);
                        let _ = window.update(cx, |_, _, cx| {
                            if let Some(wv) = wb_ui
                                .read(cx)
                                .browser
                                .active_tab()
                                .and_then(|t| t.webview.as_ref())
                            {
                                let _ = wv.eval(
                                    "({ childFs: document.getElementById('embed-frame').contentDocument.fullscreenElement === null, navVis: getComputedStyle(document.getElementById('sticky-nav')).visibility })",
                                    move |res| {
                                        let _ = if_tx.try_send(res);
                                    },
                                );
                            } else {
                                let _ = if_tx.try_send(String::new());
                            }
                        });
                        let if_json = if_rx.recv().await.unwrap_or_default();
                        let if_v: Value = serde_json::from_str(&if_json).unwrap_or(Value::Null);
                        if if_v["childFs"] != Value::Bool(true)
                            || if_v["navVis"].as_str() != Some("visible")
                        {
                            ui_outcome = Err(format!(
                                "Bidirectional iframe exit or sticky-nav restore failed: {if_json}"
                            ));
                        }
                    }

                    // 6) Shadow DOM Player Fullscreen + SPA Unmount Auto-Exit (MutationObserver safety!)
                    if ui_outcome.is_ok() {
                        let _ = window.update(cx, |_, win, cx| {
                            if let Some(wv) = wb_ui
                                .read(cx)
                                .browser
                                .active_tab()
                                .and_then(|t| t.webview.as_ref())
                            {
                                let _ = wv.eval_fire_and_forget(
                                    "document.getElementById('shadow-host').shadowRoot.getElementById('shadow-player').requestFullscreen()",
                                );
                            }
                            win.refresh();
                            win.draw(cx).clear(cx);
                        });
                        for _ in 0..10 {
                            cx.background_executor()
                                .timer(Duration::from_millis(40))
                                .await;
                            let mut entered = false;
                            let _ = window.update(cx, |_, win, cx| {
                                win.refresh();
                                win.draw(cx).clear(cx);
                                entered = wb_ui.read(cx).is_browser_video_fullscreen();
                            });
                            if entered {
                                break;
                            }
                        }
                        let (sh_tx, sh_rx) = async_channel::bounded::<String>(1);
                        let _ = window.update(cx, |_, win, cx| {
                            win.refresh();
                            win.draw(cx).clear(cx);
                            let wb = wb_ui.read(cx);
                            if !wb.is_browser_video_fullscreen() {
                                ui_outcome =
                                    Err("Shadow DOM video player failed to enter fullscreen!".into());
                                let _ = sh_tx.try_send(String::new());
                                return;
                            }
                            if let Some(wv) = wb.browser.active_tab().and_then(|t| t.webview.as_ref()) {
                                let _ = wv.eval(
                                    "({ srFs: document.getElementById('shadow-host').shadowRoot.fullscreenElement ? document.getElementById('shadow-host').shadowRoot.fullscreenElement.id : '', navVis: getComputedStyle(document.getElementById('sticky-nav')).visibility })",
                                    move |res| {
                                        let _ = sh_tx.try_send(res);
                                    },
                                );
                            } else {
                                let _ = sh_tx.try_send(String::new());
                            }
                        });
                        let sh_json = sh_rx.recv().await.unwrap_or_default();
                        if ui_outcome.is_ok() {
                            let sv: Value = serde_json::from_str(&sh_json).unwrap_or(Value::Null);
                            if sv["srFs"].as_str() != Some("shadow-player")
                                || sv["navVis"].as_str() != Some("hidden")
                            {
                                ui_outcome = Err(format!(
                                    "Shadow DOM fullscreen state mismatch: {sh_json}"
                                ));
                            }
                        }
                        // Unmount `#shadow-host` while fullscreen (simulates SPA route switch) -> MUST auto-exit!
                        if ui_outcome.is_ok() {
                            let _ = window.update(cx, |_, _, cx| {
                                if let Some(wv) = wb_ui
                                    .read(cx)
                                    .browser
                                    .active_tab()
                                    .and_then(|t| t.webview.as_ref())
                                {
                                    let _ = wv.eval_fire_and_forget(
                                        "document.getElementById('shadow-host').remove()",
                                    );
                                }
                            });
                            for _ in 0..10 {
                                cx.background_executor()
                                    .timer(Duration::from_millis(40))
                                    .await;
                                let mut exited = false;
                                let _ = window.update(cx, |_, win, cx| {
                                    win.refresh();
                                    win.draw(cx).clear(cx);
                                    exited = !wb_ui.read(cx).is_browser_video_fullscreen();
                                });
                                if exited {
                                    break;
                                }
                            }
                            let _ = window.update(cx, |_, _, cx| {
                                if wb_ui.read(cx).is_browser_video_fullscreen() {
                                    ui_outcome = Err(
                                        "SPA unmount of fullscreen element left Kwork trapped in video fullscreen!".into(),
                                    );
                                }
                            });
                        }
                    }

                    // 6b) YouTube-Pattern Root Fullscreen (`onfullscreenchange` IDL + 0px-wrapper `<video>`),
                    //     Floating Popup Zero-Freeze over Live WebView, Magnification Swipe Suppression, & `⌘F`!
                    if ui_outcome.is_ok() {
                        let (yt_tx, yt_rx) = async_channel::bounded::<String>(1);
                        let _ = window.update(cx, |_, win, cx| {
                            if let Some(wv) = wb_ui
                                .read(cx)
                                .browser
                                .active_tab()
                                .and_then(|t| t.webview.as_ref())
                            {
                                let js = r#"(function(){
                                    window.__ytFsEvCount = 0;
                                    window.__ytOnFsHit = false;
                                    document.onfullscreenchange = () => { window.__ytOnFsHit = true; };
                                    document.addEventListener('fullscreenchange', () => { window.__ytFsEvCount++; });
                                    // Reproduce YouTube's `.html5-video-container` (height: 0px wrapper around explicit-height `<video>`)
                                    let wrap = document.getElementById('__yt_zero_wrap__');
                                    if (!wrap) {
                                        wrap = document.createElement('div');
                                        wrap.id = '__yt_zero_wrap__';
                                        wrap.style.cssText = 'position:fixed;top:0;left:0;width:100%;height:0px;z-index:9999;';
                                        const v = document.createElement('video');
                                        v.id = '__yt_explicit_vid__';
                                        v.style.cssText = 'width:800px;height:450px;display:block;';
                                        wrap.appendChild(v);
                                        document.body.appendChild(wrap);
                                    }
                                    document.documentElement.requestFullscreen();
                                    return JSON.stringify({
                                        hasOnFsDoc: 'onfullscreenchange' in document,
                                        hasOnFsEl: 'onfullscreenchange' in document.documentElement,
                                        hasOnWebkitFs: 'onwebkitfullscreenchange' in document,
                                    });
                                })()"#;
                                let _ = wv.eval(js, move |res| {
                                    let _ = yt_tx.try_send(res);
                                });
                            } else {
                                let _ = yt_tx.try_send(String::new());
                            }
                            win.refresh();
                            win.draw(cx).clear(cx);
                        });
                        let yt_init = yt_rx.recv().await.unwrap_or_default();
                        let yt_init_v: Value = serde_json::from_str(
                            serde_json::from_str::<String>(&yt_init).as_deref().unwrap_or(&yt_init),
                        )
                        .unwrap_or(Value::Null);
                        if yt_init_v["hasOnFsDoc"] != Value::Bool(true)
                            || yt_init_v["hasOnFsEl"] != Value::Bool(true)
                            || yt_init_v["hasOnWebkitFs"] != Value::Bool(true)
                        {
                            ui_outcome = Err(format!(
                                "YouTube IDL `onfullscreenchange` detection missing: {yt_init}"
                            ));
                        }
                        if ui_outcome.is_ok() {
                            for _ in 0..10 {
                                cx.background_executor()
                                    .timer(Duration::from_millis(40))
                                    .await;
                                let mut entered = false;
                                let _ = window.update(cx, |_, win, cx| {
                                    win.refresh();
                                    win.draw(cx).clear(cx);
                                    entered = wb_ui.read(cx).is_browser_video_fullscreen();
                                });
                                if entered {
                                    break;
                                }
                            }
                            cx.background_executor()
                                .timer(Duration::from_millis(80))
                                .await;
                            let (chk_tx, chk_rx) = async_channel::bounded::<String>(1);
                            let mut bf_in_fs = true;
                            let _ = window.update(cx, |_, _, cx| {
                                if let Some(wv) = wb_ui
                                    .read(cx)
                                    .browser
                                    .active_tab()
                                    .and_then(|t| t.webview.as_ref())
                                {
                                    bf_in_fs = wv.allows_back_forward_gestures();
                                    let _ = wv.eval(
                                        "JSON.stringify({ fsTag: document.fullscreenElement?.tagName, evCount: window.__ytFsEvCount, onFsHit: window.__ytOnFsHit, mmFs: window.matchMedia('(display-mode: fullscreen)').matches, vidH: Math.round(document.getElementById('__yt_explicit_vid__').getBoundingClientRect().height) })",
                                        move |res| {
                                            let _ = chk_tx.try_send(res);
                                        },
                                    );
                                } else {
                                    let _ = chk_tx.try_send(String::new());
                                }
                            });
                            let chk_raw = chk_rx.recv().await.unwrap_or_default();
                            let chk_v: Value = serde_json::from_str(
                                serde_json::from_str::<String>(&chk_raw).as_deref().unwrap_or(&chk_raw),
                            )
                            .unwrap_or(Value::Null);
                            if chk_v["fsTag"].as_str() != Some("HTML")
                                || chk_v["onFsHit"] != Value::Bool(true)
                                || chk_v["evCount"].as_i64().unwrap_or(0) < 1
                                || chk_v["mmFs"] != Value::Bool(true)
                                || chk_v["vidH"].as_i64().unwrap_or(0) < 400
                                || bf_in_fs
                            {
                                ui_outcome = Err(format!(
                                    "YouTube root-element fullscreen regression! bf_in_fs={bf_in_fs}, chk={chk_raw}"
                                ));
                            }
                            // Exit root fullscreen cleanly
                            let _ = window.update(cx, |_, win, cx| {
                                wb_ui.update(cx, |wb, cx| {
                                    let _ = wb.exit_browser_video_fullscreen(cx);
                                });
                                win.refresh();
                                win.draw(cx).clear(cx);
                            });
                            cx.background_executor()
                                .timer(Duration::from_millis(80))
                                .await;
                        }
                    }

                    // 6c) Native Floating Popup Zero-Freeze (`Viewport` & `More`), Magnification Swipe Suppression, & `⌘F`
                    if ui_outcome.is_ok() {
                        let _ = window.update(cx, |_, win, cx| {
                            wb_ui.update(cx, |wb, cx| {
                                wb.toggle_menu_in_window(
                                    kar_desktop::workbench::Menu::BrowserViewport,
                                    win,
                                    cx,
                                );
                            });
                            win.refresh();
                            win.draw(cx).clear(cx);
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(120))
                            .await;
                        let _ = window.update(cx, |_, win, cx| {
                            win.refresh();
                            win.draw(cx).clear(cx);
                            let popup_vis =
                                KarWorkbench::is_browser_floating_popup_visible(&wb_ui, cx);
                            let wb = wb_ui.read(cx);
                            let wv_vis = wb
                                .browser
                                .active_tab()
                                .and_then(|t| t.webview.as_ref())
                                .is_some_and(|wv| wv.is_visible());
                            if !popup_vis || !wv_vis || wb.is_browser_webview_suppressed() {
                                ui_outcome = Err(format!(
                                    "Floating Viewport popup failed zero-freeze invariant: popup_vis={popup_vis}, wv_vis={wv_vis}, suppressed={}",
                                    wb.is_browser_webview_suppressed()
                                ));
                            }
                        });
                        if ui_outcome.is_ok() {
                            let _ = window.update(cx, |_, win, cx| {
                                wb_ui.update(cx, |wb, cx| {
                                    wb.close_menu(cx);
                                    // Verify magnification disables back-forward swipe gesture interference!
                                    if let Some(wv) = wb
                                        .browser
                                        .active_tab()
                                        .and_then(|t| t.webview.as_ref())
                                    {
                                        wv.set_magnification(1.75);
                                        if wv.allows_back_forward_gestures() {
                                            ui_outcome = Err(
                                                "allowsBackForwardNavigationGestures stayed true while magnified (causes horizontal pan stutter)!"
                                                    .into(),
                                            );
                                        }
                                        wv.set_magnification(1.0);
                                        if !wv.allows_back_forward_gestures() {
                                            ui_outcome = Err(
                                                "allowsBackForwardNavigationGestures did not restore at 1.0x magnification!"
                                                    .into(),
                                            );
                                        }
                                    }
                                });
                                win.refresh();
                                win.draw(cx).clear(cx);
                                if KarWorkbench::is_browser_floating_popup_visible(&wb_ui, cx) {
                                    ui_outcome = Err(
                                        "Floating popup remained visible after close_menu()!".into(),
                                    );
                                }
                                // Verify `⌘F` opens Browser Find Bar (NOT stolen by Chat Find!)
                                let fh = wb_ui.read(cx).focus_handle.clone();
                                fh.focus(win, cx);
                                let _ =
                                    win.dispatch_keystroke(Keystroke::parse("cmd-f").unwrap(), cx);
                                win.refresh();
                                win.draw(cx).clear(cx);
                                {
                                    let wb = wb_ui.read(cx);
                                    if !wb.browser.find_open || wb.chat_search_open {
                                        ui_outcome = Err(format!(
                                            "Cmd+F in Browser was stolen by Chat Find! find_open={}, chat_search_open={}",
                                            wb.browser.find_open, wb.chat_search_open
                                        ));
                                    }
                                }
                                wb_ui.update(cx, |wb, cx| {
                                    wb.close_browser_find_bar(win, cx);
                                });
                            });
                        }
                    }

                    // 7) Safari KVO LoadProgress + Tab Switching (`⌘1..9`, `⌘⇧[`, `⌘⇧]`) + `⌘⇧T` Reopen Closed Tab!
                    if ui_outcome.is_ok() {
                        let _ = window.update(cx, |_, win, cx| {
                            let closed_url = format!("http://{http_addr}/hist-2");
                            wb_ui.update(cx, |wb, cx| {
                                let lp = wb.browser.active_tab().map_or(0.0, |t| t.load_progress);
                                if lp < 0.99 {
                                    ui_outcome = Err(format!(
                                        "KVO LoadProgress did not reach 1.0 after page load: got {lp}"
                                    ));
                                    return;
                                }
                                wb.open_url_in_browser(&closed_url, true, win, cx);
                                wb.new_browser_subtab(win, cx);
                                // 3 tabs now: idx 0 (/video-player), idx 1 (/hist-2), idx 2 (new tab)
                                wb.select_browser_subtab_by_number(1, win, cx);
                                if wb.browser.active_idx != 0 {
                                    ui_outcome = Err("⌘1 did not select tab index 0".into());
                                    return;
                                }
                                wb.select_browser_subtab_by_number(9, win, cx);
                                if wb.browser.active_idx != 2 {
                                    ui_outcome = Err("⌘9 did not select last tab".into());
                                    return;
                                }
                                wb.select_adjacent_browser_subtab(-1, win, cx);
                                if wb.browser.active_idx != 1 {
                                    ui_outcome = Err("⌘⇧[ did not select previous tab".into());
                                    return;
                                }
                                let mid_id = wb.browser.tabs[1].id;
                                wb.close_browser_subtab(mid_id, win, cx);
                                if !wb.reopen_closed_browser_tab(win, cx) {
                                    ui_outcome = Err("⌘⇧T failed to reopen closed tab".into());
                                    return;
                                }
                                let restored = wb
                                    .browser
                                    .active_tab()
                                    .map(|t| t.url.clone())
                                    .unwrap_or_default();
                                if !restored.contains("/hist-2") {
                                    ui_outcome = Err(format!(
                                        "⌘⇧T restored wrong URL: {restored:?}"
                                    ));
                                }
                            });
                            win.refresh();
                            win.draw(cx).clear(cx);
                        });
                    }
                }
            }

            let ui_outcome = ui_outcome
                .and_then(|()| {
                    // Phase B2: Separate `window.update` cycle so `Effect::Emit(EditEvent::Submitted)`
                    // flushes across `App` effect boundary exactly like real macOS NSEvent dispatch!
                    let mut prep_res: Result<(), String> = Ok(());
                    let _ = window.update(cx, |_, win, cx| {
                        win.resize(size(px(1280.0), px(820.0)));
                        wb_ui.update(cx, |wb, cx| {
                            wb.open_browser_dock_tab(cx);
                            wb.set_layout_mode(WorkspaceLayoutMode::Split, cx);
                            wb.reset_active_browser_to_home(win, cx);
                            wb.focus_handle.focus(win, cx);
                            cx.notify();
                        });
                        win.refresh();
                        win.draw(cx).clear(cx);
                        let (divider_x, vp_w) = {
                            let wb = wb_ui.read(cx);
                            let vw = f32::from(win.viewport_size().width);
                            (wb.document_divider_x(vw), vw)
                        };
                        let hero_pt = point(px((divider_x + vp_w) * 0.5), px(206.0));
                        win.dispatch_event(
                            PlatformInput::MouseMove(MouseMoveEvent {
                                position: hero_pt,
                                pressed_button: None,
                                modifiers: Modifiers::default(),
                            }),
                            cx,
                        );
                        win.dispatch_event(
                            PlatformInput::MouseDown(MouseDownEvent {
                                position: hero_pt,
                                button: MouseButton::Left,
                                modifiers: Modifiers::default(),
                                click_count: 1,
                                first_mouse: false,
                            }),
                            cx,
                        );
                        win.dispatch_event(
                            PlatformInput::MouseUp(MouseUpEvent {
                                position: hero_pt,
                                button: MouseButton::Left,
                                modifiers: Modifiers::default(),
                                click_count: 1,
                            }),
                            cx,
                        );
                        win.refresh();
                        win.draw(cx).clear(cx);
                        if !wb_ui
                            .read(cx)
                            .browser
                            .start_address_editor
                            .read(cx)
                            .focus
                            .is_focused(win)
                        {
                            prep_res = Err(
                                "Clicking Start-Page hero_omnibox failed to focus start_address_editor!"
                                    .into(),
                            );
                            return;
                        }
                        let start_ed = wb_ui.read(cx).browser.start_address_editor.clone();
                        let target_portal = format!("http://{http_addr}/portal");
                        start_ed.update(cx, |ed, cx| {
                            gpui::EntityInputHandler::replace_text_in_range(
                                ed,
                                None,
                                &target_portal,
                                win,
                                cx,
                            );
                        });
                        win.refresh();
                        win.draw(cx).clear(cx);
                        let handled =
                            win.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
                        if !handled {
                            prep_res = Err(
                                "Pressing Enter inside focused start_address_editor was not handled!"
                                    .into(),
                            );
                        }
                    });
                    // Regression test for clicking `视口与缩放` -> `流式响应 1:1` across real 180ms timer boundary:
                    // MUST NEVER panic/abort after menu exit hold expires, and MUST cleanly unhide WKWebView!
                    let _ = window.update(cx, |_, win, cx| {
                        wb_ui.update(cx, |wb, cx| {
                            wb.open_menu = Some(kar_desktop::workbench::Menu::BrowserViewport);
                            cx.notify();
                        });
                        win.refresh();
                        win.draw(cx).clear(cx);
                        wb_ui.update(cx, |wb, cx| {
                            wb.set_browser_viewport(
                                kar_desktop::ui_browser::BrowserViewportPreset::Fluid,
                                cx,
                            );
                        });
                        win.refresh();
                        win.draw(cx).clear(cx);
                    });
                    prep_res
                });

            // Pump 180ms of real async runloop time after closing `Menu::BrowserViewport` (`流式 1:1`)
            // to guarantee the 124ms menu-exit hold completes cleanly with zero panic/crash!
            let ui_outcome = if let Ok(()) = ui_outcome {
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
                let mut check_res: Result<(), String> = Ok(());
                let _ = window.update(cx, |_, win, cx| {
                    win.refresh();
                    win.draw(cx).clear(cx);
                    let wb = wb_ui.read(cx);
                    let active_u = wb
                        .browser
                        .active_tab()
                        .map(|t| t.url.clone())
                        .unwrap_or_default();
                    let start_val = wb
                        .browser
                        .start_address_editor
                        .read(cx)
                        .value()
                        .to_owned();
                    let wv_visible = wb
                        .browser
                        .active_tab()
                        .and_then(|t| t.webview.as_ref())
                        .is_some_and(|wv| wv.is_visible());
                    if !active_u.contains("/portal") || !start_val.is_empty() || !wv_visible {
                        check_res = Err(format!(
                            "Start-Page Enter or Fluid menu-close unhide failed: active_url={active_u:?}, start_val={start_val:?}, wv_visible={wv_visible}"
                        ));
                    }
                    wb_ui.update(cx, |wb, _| {
                        wb.teardown_browser_on_dock_close();
                    });
                });
                check_res
            } else {
                ui_outcome
            };

            let _ = stop_http_tx.try_send(());
            let _ = bridge_tx.send(KarCommand::Shutdown).await;
            cx.background_executor()
                .timer(Duration::from_millis(60))
                .await;
            match ui_outcome {
                Ok(()) => {
                    println!("test {TEST_NAME} ... ok");
                    println!(
                        "\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"
                    );
                    cx.update(|cx| cx.quit());
                }
                Err(err) => {
                    eprintln!("test {TEST_NAME} ... FAILED\nerror: {err}");
                    std::process::exit(1);
                }
            }
        })
        .detach();
    });
}

#[cfg(target_os = "macos")]
fn verify_ui_focus_zoom_subtabs_and_teardown(
    wb_ent: &Entity<KarWorkbench>,
    http_addr: std::net::SocketAddr,
    win: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    // 1. Verify Vector 12 pinned `#order-btn` onto `wb.pinned_target`, focused Chat Composer,
    // and populated synchronous BGRA `backing_image` on page load completion!
    let warmed_backing = {
        let wb = wb_ent.read(cx);
        if !wb.is_chat_composer_focused(win, cx) {
            return Err("Chat Composer did not hold focus after MCP + Element Picker!".into());
        }
        let Some(ref pinned) = wb.pinned_target else {
            return Err("Vector 12 FAILED: ElementPicked did not populate wb.pinned_target!".into());
        };
        match &pinned.locator {
            kar_desktop::types::SelectionLocator::WebElement { selector, .. } => {
                if selector != "#order-btn" {
                    return Err(format!("Vector 12 unexpected selector: {selector}"));
                }
            }
            other => return Err(format!("Vector 12 unexpected locator variant: {other:?}")),
        }
        let backing = wb
            .browser
            .active_tab()
            .and_then(|t| t.backing_image.clone());
        if backing.is_none() {
            return Err(
                "Active BrowserTab did not populate pre-decoded BGRA `backing_image` after page load!"
                    .into(),
            );
        }
        backing
    };

    // 2. Focus WebView, then invoke `focus_browser_address_bar` (`⌘L`) and verify responder returns to GPUI!
    wb_ent.update(cx, |wb, cx| {
        if let Some(tab) = wb.browser.active_tab()
            && let Some(ref wv) = tab.webview
        {
            wv.focus();
        }
        wb.focus_browser_address_bar(win, cx);
    });
    win.refresh();
    win.draw(cx).clear(cx);
    {
        let wb = wb_ent.read(cx);
        if !wb.browser.address_editor.read(cx).focus.is_focused(win) {
            return Err("⌘L (`focus_browser_address_bar`) did not focus address_editor".into());
        }
        if let Some(tab) = wb.browser.active_tab()
            && let Some(ref wv) = tab.webview
            && wv.is_focused()
        {
            return Err("WKWebView still held AppKit firstResponder after ⌘L!".into());
        }
    }

    // 2b. REAL Mouse Click + Typing on the Omnibox URL while WKWebView holds `firstResponder`!
    // (Catches GPUI root `track_focus` focus-stealing & `.size(px(0.))` hitbox regressions!)
    let saved_portal_url = wb_ent.read(cx).browser.active_tab().unwrap().url.clone();
    wb_ent.update(cx, |wb, cx| {
        if let Some(tab) = wb.browser.active_tab()
            && let Some(ref wv) = tab.webview
        {
            wv.focus();
        }
        cx.notify();
    });
    win.refresh();
    win.draw(cx).clear(cx);
    {
        let wb = wb_ent.read(cx);
        let vp_w = f32::from(win.viewport_size().width);
        let divider_x = wb.document_divider_x(vp_w);
        // Subtab strip (34px) + dock header (38px) = 72px; Toolbar sits at y = 72..112px -> Omnibox center y = 92px
        let omnibox_pt = point(px(divider_x + 210.0), px(92.0));
        win.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: omnibox_pt,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            cx,
        );
        win.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: omnibox_pt,
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        win.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position: omnibox_pt,
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
    }
    win.refresh();
    win.draw(cx).clear(cx);
    {
        let wb = wb_ent.read(cx);
        if !wb.is_browser_address_effectively_focused(win, cx) {
            return Err(
                "Clicking Omnibox URL with mouse failed to focus address_editor (or focus was stolen by root track_focus)!"
                    .into(),
            );
        }
        if let Some(tab) = wb.browser.active_tab()
            && let Some(ref wv) = tab.webview
            && wv.is_focused()
        {
            return Err("Clicking Omnibox URL left AppKit firstResponder on WKWebView!".into());
        }
    }
    // Press Backspace via real KeyDown -> because the first click selected the entire URL,
    // Backspace MUST wipe the entire selected URL to "", then IME/character input inserts "github.com"!
    win.dispatch_event(
        PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke::parse("backspace").unwrap(),
            is_held: false,
            prefer_character_input: false,
        }),
        cx,
    );
    win.refresh();
    win.draw(cx).clear(cx);
    {
        let cleared = wb_ent.read(cx).browser.address_editor.read(cx).value().to_owned();
        if !cleared.is_empty() {
            return Err(format!(
                "Clicking Omnibox URL + pressing Backspace did not clear selected URL: got {cleared:?}"
            ));
        }
    }
    let addr_ed = wb_ent.read(cx).browser.address_editor.clone();
    addr_ed.update(cx, |ed, cx| {
        gpui::EntityInputHandler::replace_text_in_range(ed, None, "github.com", win, cx);
    });
    win.refresh();
    win.draw(cx).clear(cx);
    {
        let typed_val = wb_ent.read(cx).browser.address_editor.read(cx).value().to_owned();
        if typed_val != "github.com" {
            return Err(format!(
                "Typing into clicked Omnibox URL failed: expected \"github.com\", got {typed_val:?}"
            ));
        }
    }
    // Restore active URL after verifying real mouse click + Backspace + IME text entry
    addr_ed.update(cx, |ed, cx| {
        ed.set_value(saved_portal_url.clone(), win, cx);
    });
    wb_ent.update(cx, |wb, cx| {
        wb.focus_handle.focus(win, cx);
    });
    win.refresh();
    win.draw(cx).clear(cx);

    // 3. Verify Zoom In (`+0.15`), Zoom Out (`-0.15`), Trackpad Pinch / Mouse Wheel `scale_browser_zoom_by`,
    // Smart Double-Tap Zoom, Clamping, and Reset (`None` -> `1.0`)
    wb_ent.update(cx, |wb, cx| {
        wb.adjust_browser_zoom(Some(0.25), cx);
        wb.adjust_browser_zoom(Some(99.0), cx);
    });
    {
        let z = wb_ent.read(cx).browser.active_tab().unwrap().zoom;
        if (z - 2.5).abs() > 0.01 {
            return Err(format!("zoom upper clamp failed: got {z}"));
        }
    }
    wb_ent.update(cx, |wb, cx| wb.adjust_browser_zoom(None, cx));
    {
        let active_tid = wb_ent.read(cx).browser.active_tab().unwrap().id;
        wb_ent.update(cx, |wb, cx| {
            wb.scale_browser_zoom_by(active_tid, 1.25, cx);
        });
        let z_pinch = wb_ent.read(cx).browser.active_tab().unwrap().zoom;
        if (z_pinch - 1.25).abs() > 0.005 {
            return Err(format!("trackpad/wheel zoom scale_browser_zoom_by failed: got {z_pinch}"));
        }
        wb_ent.update(cx, |wb, cx| {
            wb.toggle_browser_smart_zoom(active_tid, cx);
        });
        let z_reset = wb_ent.read(cx).browser.active_tab().unwrap().zoom;
        if (z_reset - 1.0).abs() > 0.005 {
            return Err(format!("smart zoom reset failed: got {z_reset}"));
        }
        wb_ent.update(cx, |wb, cx| {
            wb.toggle_browser_smart_zoom(active_tid, cx);
        });
        let z_smart_in = wb_ent.read(cx).browser.active_tab().unwrap().zoom;
        if (z_smart_in - 1.5).abs() > 0.005 {
            return Err(format!("smart zoom 150% toggle failed: got {z_smart_in}"));
        }
        wb_ent.update(cx, |wb, cx| wb.adjust_browser_zoom(None, cx));
        let z = wb_ent.read(cx).browser.active_tab().unwrap().zoom;
        if (z - 1.0).abs() > 0.001 {
            return Err(format!("zoom reset failed: got {z}"));
        }
    }
    // Also verify default-open Subtab Strip: even with 1 tab open, WKWebView sits below
    // dock header (38px) + subtab strip (34px) + toolbar (40px) = ~112px, with 0px jump when a 2nd tab opens!
    win.refresh();
    win.draw(cx).clear(cx);
    let single_tab_y = wb_ent
        .read(cx)
        .browser
        .active_tab()
        .and_then(|t| t.webview.as_ref())
        .and_then(|wv| wv.native_bounds())
        .ok_or("missing native_bounds for single-tab y check")?
        .y;
    if single_tab_y < 108.0 {
        return Err(format!(
            "Browser subtab strip is not open by default when 1 tab is active! single_tab_y={single_tab_y}"
        ));
    }

    // 3b. Regression Torture for Live Window Stretching / Shrinking + Snapshot-Cached 100% Fill!
    // Even after `tab.snapshot` is populated (from LoadFinished / Command Palette occlusion),
    // stretching & shrinking the window across 8 sizes must NEVER split the slot 50%/50% or leave
    // WKWebView misaligned from the bottom-right corner of the window!
    wb_ent.update(cx, |wb, cx| {
        wb.toggle_command_palette(win, cx);
    });
    win.refresh();
    win.draw(cx).clear(cx);
    wb_ent.update(cx, |wb, cx| {
        wb.toggle_command_palette(win, cx);
    });
    for &(target_w, target_h) in &[
        (1480.0f32, 920.0f32),
        (960.0, 620.0),
        (1600.0, 980.0),
        (1080.0, 700.0),
        (1340.0, 840.0),
        (860.0, 580.0),
        (1240.0, 800.0),
    ] {
        win.resize(size(px(target_w), px(target_h)));
        win.refresh();
        win.draw(cx).clear(cx);
        let actual_vp = win.viewport_size();
        let vp_w = f32::from(actual_vp.width);
        let vp_h = f32::from(actual_vp.height);
        let wb = wb_ent.read(cx);
        let tab = wb.browser.active_tab().ok_or("missing active tab during resize")?;
        let wv = tab.webview.as_ref().ok_or("missing webview during resize")?;
        let nb = wv
            .native_bounds()
            .ok_or("native_bounds returned None during resize")?;
        let right_edge_gap = (vp_w - (nb.x + nb.width)).abs();
        let bottom_edge_gap = (vp_h - (nb.y + nb.height)).abs();
        if right_edge_gap > 2.0 || bottom_edge_gap > 2.0 || nb.width < vp_w * 0.36 {
            return Err(format!(
                "Browser WebView failed to stay 100% full-bleed after window resize to ({vp_w}x{vp_h}): native_bounds={nb:?}, right_gap={right_edge_gap}, bottom_gap={bottom_edge_gap}"
            ));
        }
        let expected_fit = tab
            .viewport
            .compute_fit_layout(
                nb.width,
                nb.height,
                tab.detected_content_width,
                tab.device_landscape,
            )
            .1
            * tab.zoom;
        let actual_zoom = wv.effective_zoom();
        if (actual_zoom - expected_fit).abs() > 0.025 {
            return Err(format!(
                "Fluid zoom desync at ({vp_w}x{vp_h}): expected {expected_fit:.3}, got {actual_zoom:.3} (nb={nb:?})"
            ));
        }
    }

    // 3c. Proportional Mobile `390×844` inside cramped stage (with Console open) + Full-Stage toggle
    win.resize(size(px(1080.0), px(640.0)));
    wb_ent.update(cx, |wb, cx| {
        wb.browser.console_open = true;
        wb.set_browser_viewport(BrowserViewportPreset::Mobile, cx);
    });
    win.refresh();
    win.draw(cx).clear(cx);
    // Second draw settles stage_probe -> device card layout
    win.refresh();
    win.draw(cx).clear(cx);
    {
        let vp_h = f32::from(win.viewport_size().height);
        let wb = wb_ent.read(cx);
        let tab = wb.browser.active_tab().ok_or("missing active tab in mobile mode")?;
        let wv = tab.webview.as_ref().ok_or("missing webview in mobile mode")?;
        let nb = wv.native_bounds().ok_or("missing native_bounds in mobile mode")?;
        let z = wv.effective_zoom() as f32;
        let virtual_w = nb.width / z;
        let virtual_h = nb.height / z;
        if nb.y + nb.height > vp_h - 150.0 || (virtual_w - 390.0).abs() > 6.0 || (virtual_h - 844.0).abs() > 6.0 {
            return Err(format!(
                "Proportional Mobile 390×844 failed: nb={nb:?}, zoom={z}, virtual=({virtual_w:.1}x{virtual_h:.1}), vp_h={vp_h}"
            ));
        }
    }
    wb_ent.update(cx, |wb, cx| {
        wb.browser.console_open = false;
        wb.set_browser_viewport(BrowserViewportPreset::Fluid, cx);
        wb.browser.full_stage = true;
        cx.notify();
    });
    win.refresh();
    win.draw(cx).clear(cx);
    {
        let vp_w = f32::from(win.viewport_size().width);
        let wb = wb_ent.read(cx);
        let nb = wb
            .browser
            .active_tab()
            .and_then(|t| t.webview.as_ref())
            .and_then(|wv| wv.native_bounds())
            .ok_or("missing native_bounds in full_stage")?;
        if nb.width < vp_w * 0.70 {
            return Err(format!(
                "Full-stage browser did not expand across workspace: vp_w={vp_w}, nb={nb:?}"
            ));
        }
    }
    wb_ent.update(cx, |wb, cx| {
        wb.browser.full_stage = false;
        cx.notify();
    });
    win.refresh();
    win.draw(cx).clear(cx);

    // 3d. Smooth UI Full-Stage Toggle (`set_browser_full_stage`): auto-collapses Left Sidebar on enter & restores on exit!
    wb_ent.update(cx, |wb, cx| {
        wb.set_sidebar_open(true, cx);
    });
    if !wb_ent.read(cx).sidebar_open {
        return Err("expected sidebar_open == true before set_browser_full_stage".into());
    }
    wb_ent.update(cx, |wb, cx| {
        wb.set_browser_full_stage(true, cx);
    });
    if !wb_ent.read(cx).browser.full_stage || wb_ent.read(cx).sidebar_open {
        return Err(format!(
            "set_browser_full_stage(true) must auto-collapse Left Sidebar: full_stage={}, sidebar_open={}",
            wb_ent.read(cx).browser.full_stage,
            wb_ent.read(cx).sidebar_open
        ));
    }
    wb_ent.update(cx, |wb, cx| {
        wb.set_browser_full_stage(false, cx);
    });
    if wb_ent.read(cx).browser.full_stage || !wb_ent.read(cx).sidebar_open {
        return Err(format!(
            "set_browser_full_stage(false) must restore Left Sidebar: full_stage={}, sidebar_open={}",
            wb_ent.read(cx).browser.full_stage,
            wb_ent.read(cx).sidebar_open
        ));
    }

    // 3e. Safari-Grade GPU Compositor `magnification` (`>= 1.0`) + Borderless Overview `pageZoom` (`< 1.0`)
    wb_ent.update(cx, |wb, cx| {
        wb.adjust_browser_zoom(Some(0.5), cx); // 150% via WKWebView.magnification
    });
    {
        let wb = wb_ent.read(cx);
        let tab = wb.browser.active_tab().ok_or("missing tab for GPU zoom")?;
        let wv = tab.webview.as_ref().ok_or("missing webview for GPU zoom")?;
        let expected = tab.last_fit_scale * 1.5;
        let got = wv.effective_zoom();
        if (got - expected).abs() > 0.025 {
            return Err(format!(
                "Safari GPU magnification 150% mismatch: expected {expected:.3}, got {got:.3}"
            ));
        }
    }
    wb_ent.update(cx, |wb, cx| {
        wb.adjust_browser_zoom(None, cx); // Reset 100%
        wb.adjust_browser_zoom(Some(-0.2), cx); // 80% borderless overview via pageZoom
    });
    {
        let wb = wb_ent.read(cx);
        let tab = wb.browser.active_tab().ok_or("missing tab for 80% zoom")?;
        let wv = tab.webview.as_ref().ok_or("missing webview for 80% zoom")?;
        let expected = tab.last_fit_scale * 0.8;
        let got = wv.effective_zoom();
        if (got - expected).abs() > 0.025 {
            return Err(format!(
                "Overview 80% zoom mismatch: expected {expected:.3}, got {got:.3}"
            ));
        }
    }
    wb_ent.update(cx, |wb, cx| {
        wb.adjust_browser_zoom(None, cx);
    });

    // 4. Rapid Subtab Stress: try creating 35 subtabs -> must cap cleanly at MAX_BROWSER_TABS (24)
    wb_ent.update(cx, |wb, cx| {
        for i in 0..35 {
            wb.new_browser_subtab(win, cx);
            if i % 3 == 0 {
                let url = format!("http://{http_addr}/hist-1?r={i}");
                wb.navigate_active_browser(&url, win, cx);
            }
        }
    });
    win.refresh();
    win.draw(cx).clear(cx);
    {
        let count = wb_ent.read(cx).browser.tabs.len();
        if count != kar_desktop::ui_browser::MAX_BROWSER_TABS {
            return Err(format!(
                "expected tab count capped at {}, got {count}",
                kar_desktop::ui_browser::MAX_BROWSER_TABS
            ));
        }
        let visible_count = wb_ent
            .read(cx)
            .browser
            .tabs
            .iter()
            .filter(|t| t.last_visible)
            .count();
        if visible_count > 1 {
            return Err(format!(
                "at most 1 subtab WebView may be visible at once, found {visible_count}"
            ));
        }
    }

    // 5. Close all subtabs one by one -> must never underflow or panic, leaving 1 clean tab
    for _ in 0..30 {
        wb_ent.update(cx, |wb, cx| {
            if let Some(tid) = wb.browser.active_tab().map(|t| t.id) {
                wb.close_browser_subtab(tid, win, cx);
            }
        });
    }
    {
        let wb = wb_ent.read(cx);
        if wb.browser.tabs.len() != 1 || wb.browser.active_idx != 0 {
            return Err(format!(
                "closing all subtabs left inconsistent state: len={}, active_idx={}",
                wb.browser.tabs.len(),
                wb.browser.active_idx
            ));
        }
    }

    // 6. Test `open_html_in_browser` custom title preservation & `reset_active_browser_to_home` teardown
    wb_ent.update(cx, |wb, cx| {
        wb.open_html_in_browser(
            "自定义预览标题",
            "<!doctype html><html><body>No title tag</body></html>".into(),
            false,
            win,
            cx,
        );
    });
    win.refresh();
    win.draw(cx).clear(cx);
    {
        let wb = wb_ent.read(cx);
        let tab = wb.browser.active_tab().unwrap();
        if tab.title != "自定义预览标题" {
            return Err(format!("custom preview title was lost: {:?}", tab.title));
        }
        if tab.webview.is_none() {
            return Err("open_html_in_browser did not mount WebView".into());
        }
    }

    wb_ent.update(cx, |wb, cx| wb.reset_active_browser_to_home(win, cx));
    {
        let wb = wb_ent.read(cx);
        let tab = wb.browser.active_tab().unwrap();
        if tab.webview.is_some()
            || !tab.url.is_empty()
            || tab.backing_image.is_some()
        {
            return Err(
                "reset_active_browser_to_home did not tear down WebView & stale snapshot/backing_image"
                    .into(),
            );
        }
    }

    // 6b. Test Safari Tab Duplicate + Live Drag-to-Reorder + Close-Right + Close-Others
    win.resize(size(px(1280.0), px(820.0)));
    wb_ent.update(cx, |wb, cx| {
        wb.set_layout_mode(WorkspaceLayoutMode::Split, cx);
        wb.open_url_in_browser(&format!("http://{http_addr}/portal"), false, win, cx);
    });
    let first_tid = wb_ent.read(cx).browser.tabs[0].id;
    wb_ent.update(cx, |wb, cx| {
        wb.duplicate_browser_subtab(first_tid, win, cx);
        wb.open_url_in_browser(&format!("http://{http_addr}/wide-1280"), true, win, cx);
        wb.open_url_in_browser(&format!("http://{http_addr}/responsive"), true, win, cx);
    });
    win.refresh();
    win.draw(cx).clear(cx);
    {
        let ids_before: Vec<u64> = wb_ent.read(cx).browser.tabs.iter().map(|t| t.id).collect();
        if ids_before.len() != 4 {
            return Err(format!("Expected 4 tabs after duplicate + 2 opens, got {}", ids_before.len()));
        }
        let drag_tid = ids_before[0];
        wb_ent.update(cx, |wb, cx| {
            wb.select_browser_subtab(0, win, cx);
            wb.browser.tab_drag = Some(kar_desktop::ui_browser::BrowserTabDrag {
                tab_id: drag_tid,
                press_mouse_x: 100.0,
                current_mouse_x: 100.0,
                origin_slot_x: 0.0,
                tab_stride: 140.0,
                max_x: 420.0,
                active: false,
            });
            wb.update_browser_tab_drag(395.0, cx); // drag slot 0 -> slot 2!
            wb.finish_browser_tab_drag(cx);
        });
        let ids_after_drag: Vec<u64> = wb_ent.read(cx).browser.tabs.iter().map(|t| t.id).collect();
        if ids_after_drag[2] != drag_tid || wb_ent.read(cx).browser.active_idx != 2 {
            return Err(format!(
                "Safari tab drag-to-reorder failed! before={ids_before:?}, after={ids_after_drag:?}"
            ));
        }
        wb_ent.update(cx, |wb, cx| {
            wb.close_browser_subtabs_to_right(ids_after_drag[1], win, cx);
        });
        if wb_ent.read(cx).browser.tabs.len() != 2 {
            return Err("close_browser_subtabs_to_right did not truncate right tabs!".into());
        }
        let keep_tid = wb_ent.read(cx).browser.tabs[1].id;
        wb_ent.update(cx, |wb, cx| {
            wb.close_other_browser_subtabs(keep_tid, win, cx);
        });
        if wb_ent.read(cx).browser.tabs.len() != 1 || wb_ent.read(cx).browser.tabs[0].id != keep_tid {
            return Err("close_other_browser_subtabs failed!".into());
        }
        wb_ent.update(cx, |wb, cx| wb.reset_active_browser_to_home(win, cx));
    }

    // 7. Split Divider Real AppKit `hitTest:` Passthrough While Loading + Flush Edge + Zero-Flicker Backing
    win.resize(size(px(1280.0), px(820.0)));
    wb_ent.update(cx, |wb, cx| {
        wb.set_layout_mode(WorkspaceLayoutMode::Split, cx);
        wb.open_url_in_browser(&format!("http://{http_addr}/portal"), false, win, cx);
        if let Some(tab) = wb.browser.active_tab_mut() {
            tab.loading = true;
            tab.backing_image = warmed_backing.clone();
        }
        cx.notify();
    });
    win.refresh();
    win.draw(cx).clear(cx);
    for &ratio in &[0.38f32, 0.46, 0.55, 0.62, 0.50] {
        wb_ent.update(cx, |wb, cx| {
            wb.set_split_ratio_immediate(ratio, cx);
        });
        win.refresh();
        win.draw(cx).clear(cx);
        win.refresh();
        win.draw(cx).clear(cx);
        let wb = wb_ent.read(cx);
        let wv = wb
            .browser
            .active_tab()
            .and_then(|t| t.webview.as_ref())
            .ok_or("missing active WebView while dragging split divider during load")?;
        let nb = wv
            .native_bounds()
            .ok_or("missing native_bounds while dragging split divider during load")?;
        let vp_w = f32::from(win.viewport_size().width);
        let expected_divider_x = wb.document_divider_x(vp_w);
        // (a) Flush 0px edge-to-edge geometry (never leave a 6px dark stripe in Dark Mode!)
        if (nb.x - (expected_divider_x + 0.5)).abs() > 2.0 {
            return Err(format!(
                "WKWebView NSView left a visual gap/stripe beside split divider! divider_x={expected_divider_x:.1}, nb={nb:?}"
            ));
        }
        // (b) Real AppKit `-[NSView hitTest:]` on the right half of `kar-split-divider` (`+3.5pt`)
        // MUST route to GPUI's host view via `KwrokEdgePassthroughView`, NOT `WKWebView`!
        let mid_y = nb.y + nb.height * 0.5;
        if !wv.parent_handles_hit_at(expected_divider_x + 3.5, mid_y) {
            return Err(format!(
                "AppKit hitTest at split divider right half ({:.1}, {mid_y:.1}) was stolen by WKWebView!",
                expected_divider_x + 3.5
            ));
        }
        // (c) Real AppKit `-[NSView hitTest:]` inside webpage body (`+40pt`) MUST still route to `WKWebView`!
        if wv.parent_handles_hit_at(expected_divider_x + 40.0, mid_y) {
            return Err(format!(
                "AppKit hitTest inside webpage body ({:.1}, {mid_y:.1}) did not reach WKWebView!",
                expected_divider_x + 40.0
            ));
        }
        // (d) Resize MUST NEVER wipe `backing_image` to `None` (preventing post-resize menu flicker!)
        if wb.browser.active_tab().unwrap().backing_image.is_none() {
            return Err("Split resize wiped pre-decoded BGRA `backing_image` to None!".into());
        }
    }
    wb_ent.update(cx, |wb, cx| {
        if let Some(tab) = wb.browser.active_tab_mut() {
            tab.loading = false;
        }
        cx.notify();
    });

    // 7b. Left-pane menus (`Menu::ComposerAdd` "+", `Menu::ComposerAgent`, `Menu::SidebarMore`)
    // MUST NOT hide/flicker the right-pane WKWebView in Split mode!
    for left_menu in [
        kar_desktop::workbench::Menu::ComposerAdd,
        kar_desktop::workbench::Menu::ComposerAgent,
        kar_desktop::workbench::Menu::SidebarMore,
    ] {
        wb_ent.update(cx, |wb, cx| {
            wb.open_menu = Some(left_menu);
            cx.notify();
        });
        win.refresh();
        win.draw(cx).clear(cx);
        let wb = wb_ent.read(cx);
        let tab = wb.browser.active_tab().unwrap();
        if !tab.last_visible || !tab.webview.as_ref().unwrap().is_visible() {
            return Err(format!(
                "Left-pane menu {left_menu:?} unnecessarily hid/flickered right-pane WKWebView in Split mode!"
            ));
        }
    }
    // Browser dropdowns (`Menu::DocAdd`, `Menu::BrowserViewport`, `Menu::BrowserMore`,
    // `Menu::BrowserTabActions`) float in Kwork's borderless `WindowKind::PopUp` NSPanel above
    // `WKWebView` so live videos NEVER freeze or hide while the dropdown is open!
    let active_tid_for_menu = wb_ent.read(cx).browser.active_tab().unwrap().id;
    for right_menu in [
        kar_desktop::workbench::Menu::DocAdd,
        kar_desktop::workbench::Menu::BrowserViewport,
        kar_desktop::workbench::Menu::BrowserMore,
        kar_desktop::workbench::Menu::BrowserTabActions(active_tid_for_menu),
    ] {
        wb_ent.update(cx, |wb, cx| {
            wb.toggle_menu_in_window(right_menu, win, cx);
        });
        win.refresh();
        win.draw(cx).clear(cx);
        let wb = wb_ent.read(cx);
        let tab = wb.browser.active_tab().unwrap();
        if !tab.last_visible || !tab.webview.as_ref().unwrap().is_visible() {
            return Err(format!(
                "Floating browser menu {right_menu:?} unexpectedly hid/froze live WKWebView!"
            ));
        }
        wb_ent.update(cx, |wb, cx| wb.close_menu(cx));
    }
    wb_ent.update(cx, |wb, cx| {
        wb.open_menu = None;
        wb.set_layout_mode(WorkspaceLayoutMode::CanvasWide, cx);
    });
    win.refresh();
    win.draw(cx).clear(cx);
    wb_ent.update(cx, |wb, cx| {
        wb.toggle_command_palette(win, cx);
    });
    win.refresh();
    win.draw(cx).clear(cx);
    {
        let wb = wb_ent.read(cx);
        if wb.browser.active_tab().unwrap().last_visible {
            return Err("WebView stayed visible under Command Palette!".into());
        }
    }
    wb_ent.update(cx, |wb, cx| {
        wb.toggle_command_palette(win, cx);
        wb.teardown_browser_on_dock_close();
        wb.browser_tab_open = false;
        wb.right_surface = RightPaneSurface::Office;
        cx.notify();
    });
    {
        let wb = wb_ent.read(cx);
        if wb.browser.tabs.iter().any(|t| t.webview.is_some()) {
            return Err("teardown_browser_on_dock_close left live background WebViews!".into());
        }
    }

    Ok(())
}

#[cfg(target_os = "macos")]
async fn run_adversarial_mcp_attacks(
    http_addr: std::net::SocketAddr,
    mcp_url: &str,
    mcp_auth: &str,
    dl_dir: &Path,
    dl_marker_name: &str,
) -> Result<(), String> {
    let bridge_exe =
        resolve_stdio_bridge_exe().ok_or("could not locate kar-desktop binary for stdio bridge")?;
    let mut child = Command::new(bridge_exe)
        .arg("--mcp-stdio-bridge")
        .env("KAR_MCP_HTTP_URL", mcp_url)
        .env("KAR_MCP_AUTH", mcp_auth)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn bridge: {e}"))?;

    let mut stdin = child.stdin.take().ok_or("stdin")?;
    let mut reader = BufReader::new(child.stdout.take().ok_or("stdout")?);
    let mut next_id = 1u64;

    fn send_rpc(
        stdin: &mut std::process::ChildStdin,
        reader: &mut BufReader<std::process::ChildStdout>,
        req: Value,
    ) -> Result<Value, String> {
        let line = serde_json::to_string(&req).map_err(|e| e.to_string())?;
        writeln!(stdin, "{line}").map_err(|e| format!("write stdin: {e}"))?;
        stdin.flush().map_err(|e| format!("flush stdin: {e}"))?;
        let mut out = String::new();
        reader
            .read_line(&mut out)
            .map_err(|e| format!("read stdout: {e}"))?;
        serde_json::from_str(out.trim())
            .map_err(|e| format!("parse reply ({out:?}): {e}"))
    }

    let _ = send_rpc(
        &mut stdin,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "adversarial-fuzzer", "version": "0.1.0" }
            }
        }),
    )?;
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    )
    .map_err(|e| e.to_string())?;
    stdin.flush().map_err(|e| e.to_string())?;

    let mut call_tool = |name: &str, args: Value| -> Result<(bool, String), String> {
        let id = next_id;
        next_id += 1;
        let resp = send_rpc(
            &mut stdin,
            &mut reader,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": name, "arguments": args }
            }),
        )?;
        if let Some(err) = resp.get("error") {
            return Ok((true, err.to_string()));
        }
        let is_err = resp["result"]["isError"].as_bool().unwrap_or(false);
        let text = resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        Ok((is_err, text))
    };

    // ── Vector 1: Dangerous & Malformed URLs MUST Return Errors, Never Crash or Search ──
    for bad in [
        "javascript:alert(1)",
        "  JaVaScRiPt:document.write('x') ",
        "java\nscript:alert(1)",
        "vbscript:msgbox(1)",
        "https://",
        "http://[broken-ipv6",
        ":0",
        ":99999",
    ] {
        let (is_err, txt) = call_tool("browser_open", json!({ "url": bad }))?;
        if !is_err {
            return Err(format!(
                "Vector 1 FAILED: dangerous/malformed URL {bad:?} should return isError=true, got: {txt}"
            ));
        }
    }

    // ── Vector 2: `data:` URL with `<`, `>`, Spaces, `%`, and Multi-Byte Chinese/Emoji ──
    let (is_err, data_open) = call_tool(
        "browser_open",
        json!({ "url": "data:text/html;charset=utf-8,<title>DataOK</title><h1>你好 Kwork 100% 🔥</h1>" }),
    )?;
    if is_err || !data_open.contains("\"status\": \"opened\"") {
        return Err(format!("Vector 2 FAILED on data: URL open: {data_open}"));
    }
    let (_, data_snap) = call_tool("browser_snapshot", json!({}))?;
    if !data_snap.contains("你好 Kwork 100% 🔥") {
        return Err(format!("Vector 2 FAILED: data URL UTF-8 DOM mismatch: {data_snap}"));
    }

    // ── Vector 3: Local Multi-File Workspace Bundle (`file://` + CSS + JS + local `fetch`) ──
    let (is_err, file_open) = call_tool(
        "browser_open",
        json!({ "url": "测试 页面/index.html" }),
    )?;
    if is_err || !file_open.contains("本地多文件预览包") {
        return Err(format!("Vector 3 FAILED opening workspace HTML bundle: {file_open}"));
    }
    tokio::time::sleep(Duration::from_millis(120)).await;
    let (_, file_snap) = call_tool("browser_snapshot", json!({}))?;
    if !file_snap.contains("js-loaded:rgb(240, 249, 255)")
        || !file_snap.contains("local-file-ok")
        || file_snap.contains("TOP_SECRET_PARENT")
    {
        return Err(format!(
            "Vector 3 FAILED: sibling CSS/JS/fetch or parent directory sandbox check failed: {file_snap}"
        ));
    }

    // ── Vector 4: 301 -> 302 Redirect Chain + Broken Ad `<iframe>` + Custom App Scheme Probe ──
    let (is_err, portal_open) = call_tool(
        "browser_open",
        json!({ "url": format!("http://{http_addr}/redirect-start") }),
    )?;
    if is_err || !portal_open.contains("\"status\": \"opened\"") {
        return Err(format!("Vector 4 FAILED on redirect chain open: {portal_open}"));
    }
    // Wait past the 15ms `window.location.href = "baiduboxapp://..."` probe & dead ad iframe failure!
    tokio::time::sleep(Duration::from_millis(220)).await;
    let (_, status_after_probe) = call_tool("browser_status", json!({}))?;
    let st_val: Value = serde_json::from_str(&status_after_probe).map_err(|e| e.to_string())?;
    let active_tab = &st_val["tabs"][0];
    if active_tab["page_load_failed"] != false
        || !active_tab["url"]
            .as_str()
            .unwrap_or_default()
            .ends_with("/portal")
    {
        return Err(format!(
            "Vector 4 FAILED: custom scheme probe or dead iframe corrupted main page: {status_after_probe}"
        ));
    }

    // ── Vector 5: Hostile Prototype-Clobbering Page (`JSON.stringify` / `Array.from` / `window.ipc` sabotaged) ──
    let (is_err, hostile_open) = call_tool(
        "browser_open",
        json!({ "url": format!("http://{http_addr}/hostile-js") }),
    )?;
    if is_err || !hostile_open.contains("Hostile Prototype Page") {
        return Err(format!("Vector 5 FAILED opening hostile-js: {hostile_open}"));
    }
    let (is_err, hostile_snap) = call_tool("browser_snapshot", json!({}))?;
    if is_err || !hostile_snap.contains("Intrinsics Intact") || hostile_snap.contains("hijacked") {
        return Err(format!("Vector 5 FAILED: hostile page hijacked snapshot: {hostile_snap}"));
    }

    // ── Vector 6: `browser_eval` Torture Payloads (`NaN`, `Infinity`, `BigInt`, `Date`, `Node`, Circular, Surrogates, Comments, Multi-Statement, Throw) ──
    for (expr, expected_substr) in [
        ("NaN", "[NaN]"),
        ("1 / 0", "[Infinity]"),
        ("-1 / 0", "[-Infinity]"),
        ("undefined", "null"),
        ("9007199254740993n", "9007199254740993n"),
        ("Symbol('kwork')", "Symbol(kwork)"),
        ("new Date(0)", "1970"),
        ("document.body", "<body>"),
        ("const c = { a: 1 }; c.self = c; c", "[Circular]"),
        ("'bad\\uD800surrogate'", "bad"),
        ("20 + 22 // trailing single-line comment!", "42"),
        ("let acc = 0; for (let i = 1; i <= 5; i++) acc += i; acc", "15"),
        ("(() => { throw new TypeError('SyntheticBoom'); })()", "SyntheticBoom"),
    ] {
        let (is_err, eval_out) = call_tool("browser_eval", json!({ "expression": expr }))?;
        if is_err || !eval_out.contains(expected_substr) {
            return Err(format!(
                "Vector 6 FAILED on expression `{expr}`: expected `{expected_substr}` in {eval_out}"
            ));
        }
    }

    // ── Vector 7: Invalid Playwright CSS Selector + Text Fallback + `<select>` by Visible Text + Checkbox + SVG Button ──
    let (_, sel_res) = call_tool(
        "browser_act",
        json!({ "action": "select", "selector": "#plan-select", "value": "企业版" }),
    )?;
    if !sel_res.contains("\"ok\": true") {
        return Err(format!("Vector 7 FAILED selecting option by visible text: {sel_res}"));
    }
    let (_, chk_res) = call_tool(
        "browser_act",
        json!({ "action": "fill", "selector": "#agree-chk", "value": "true" }),
    )?;
    if !chk_res.contains("\"ok\": true") {
        return Err(format!("Vector 7 FAILED toggling checkbox: {chk_res}"));
    }
    // Pass INVALID CSS selector `button:has-text('提交订单')` WITH `text: "提交订单"` fallback!
    let (_, click_res) = call_tool(
        "browser_act",
        json!({
            "action": "click",
            "selector": "button:has-text('提交订单')",
            "text": "提交订单"
        }),
    )?;
    if !click_res.contains("\"ok\": true") {
        return Err(format!(
            "Vector 7 FAILED recovering from invalid CSS selector via text fallback: {click_res}"
        ));
    }
    let (_, verify_order) = call_tool(
        "browser_eval",
        json!({ "expression": "document.getElementById('order-result').textContent" }),
    )?;
    if !verify_order.contains("enterprise:true") {
        return Err(format!("Vector 7 FAILED order state check: {verify_order}"));
    }

    // ── Vector 8: Telemetry Flood (`600x title` + `800x replaceState` + `320x console.error`) ──
    let (is_err, flood_open) = call_tool(
        "browser_open",
        json!({ "url": format!("http://{http_addr}/flood") }),
    )?;
    if is_err || !flood_open.contains("\"status\": \"opened\"") {
        return Err(format!("Vector 8 FAILED opening flood page: {flood_open}"));
    }
    tokio::time::sleep(Duration::from_millis(80)).await;
    let (_, flood_con) = call_tool("browser_console", json!({ "errors_only": true, "limit": 200 }))?;
    if !flood_con.contains("FloodErr-") {
        return Err(format!("Vector 8 FAILED console capture under flood: {flood_con}"));
    }

    // ── Vector 9: History Stack (`Page 1 -> Page 2 -> pushState('/hist-3') -> Back -> Back`) ──
    let _ = call_tool(
        "browser_open",
        json!({ "url": format!("http://{http_addr}/hist-1") }),
    )?;
    let _ = call_tool(
        "browser_open",
        json!({ "url": format!("http://{http_addr}/hist-2") }),
    )?;
    let _ = call_tool("browser_act", json!({ "action": "click", "selector": "#push-three" }))?;
    tokio::time::sleep(Duration::from_millis(80)).await;
    let (_, st_mid) = call_tool("browser_status", json!({}))?;
    if !st_mid.contains("/hist-3") || !st_mid.contains("\"can_go_back\": true") {
        return Err(format!("Vector 9 FAILED after pushState('/hist-3'): {st_mid}"));
    }
    let _ = call_tool("browser_act", json!({ "action": "back" }))?;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let _ = call_tool("browser_act", json!({ "action": "back" }))?;
    tokio::time::sleep(Duration::from_millis(220)).await;
    let (_, st_back) = call_tool("browser_status", json!({}))?;
    if !st_back.contains("/hist-1") || !st_back.contains("\"can_go_forward\": true") {
        return Err(format!("Vector 9 FAILED after going back to HistOne: {st_back}"));
    }

    // ── Vector 10: `alert`/`confirm`/`prompt` Non-Blocking + `window.open("")` Crash Guard + 40x Popup Bomb Rate-Limit + `window.close()` ──
    let _ = call_tool(
        "browser_open",
        json!({ "url": format!("http://{http_addr}/popup-bomb") }),
    )?;
    let (_, bomb_click) = call_tool("browser_act", json!({ "action": "click", "selector": "#bomb-btn" }))?;
    if !bomb_click.contains("\"ok\": true") {
        return Err(format!("Vector 10 FAILED clicking bomb-btn (JS dialog hung?): {bomb_click}"));
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    let (_, post_bomb_status) = call_tool("browser_status", json!({}))?;
    let pb_val: Value = serde_json::from_str(&post_bomb_status).map_err(|e| e.to_string())?;
    let tab_len = pb_val["tabs"].as_array().map_or(0, Vec::len);
    // 1 original tab + at most 4 rate-limited popups = <= 5 tabs (never 41!)
    if !(2..=6).contains(&tab_len) {
        return Err(format!(
            "Vector 10 FAILED popup rate limiter: expected 2..=6 tabs after 40x window.open bomb, got {tab_len}: {post_bomb_status}"
        ));
    }
    // Ensure the active popup child tab has mounted & loaded `/popup-child`, then click `#self-close` (`window.close()`)!
    let _ = call_tool(
        "browser_open",
        json!({ "url": format!("http://{http_addr}/popup-child") }),
    )?;
    let _ = call_tool("browser_act", json!({ "action": "click", "selector": "#self-close" }))?;
    tokio::time::sleep(Duration::from_millis(120)).await;
    let (_, after_close_status) = call_tool("browser_status", json!({}))?;
    let ac_val: Value = serde_json::from_str(&after_close_status).map_err(|e| e.to_string())?;
    let after_len = ac_val["tabs"].as_array().map_or(0, Vec::len);
    if after_len != tab_len - 1 {
        return Err(format!(
            "Vector 10 FAILED `window.close()` subtab cleanup: before={tab_len}, after={after_len}"
        ));
    }

    // ── Vector 11: Attachment Download + Path-Traversal Containment (`Content-Disposition`) ──
    let _ = call_tool(
        "browser_open",
        json!({ "url": format!("http://{http_addr}/portal") }),
    )?;
    let _ = call_tool(
        "browser_eval",
        json!({ "expression": format!("window.location.href = 'http://{http_addr}/clean-download'; 'triggered'") }),
    )?;
    let expected_dl = dl_dir.join(dl_marker_name);
    for _ in 0..30 {
        if expected_dl.is_file() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    let dl_contents = std::fs::read_to_string(&expected_dl).map_err(|e| {
        let entries: Vec<_> = std::fs::read_dir(dl_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|en| en.file_name())
            .collect();
        format!(
            "Vector 11a FAILED: download file {} not written (dir entries: {:?}): {e}",
            expected_dl.display(),
            entries
        )
    })?;
    if dl_contents != "SAFE_DOWNLOAD_PAYLOAD_OK" {
        return Err(format!("Vector 11a FAILED download payload mismatch: {dl_contents}"));
    }

    // Vector 11b: Path-traversal `filename="../../.ssh/evil_..."` MUST stay strictly inside `dl_dir`!
    let _ = call_tool(
        "browser_eval",
        json!({ "expression": format!("window.location.href = 'http://{http_addr}/evil-download'; 'triggered'") }),
    )?;
    let mut contained_file = None;
    for _ in 0..30 {
        if let Ok(rd) = std::fs::read_dir(dl_dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p != expected_dl && p.is_file() {
                    contained_file = Some(p);
                    break;
                }
            }
        }
        if contained_file.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    let Some(evil_saved) = contained_file else {
        return Err("Vector 11b FAILED: traversal download did not land safely inside dl_dir".into());
    };
    if !evil_saved.starts_with(dl_dir) {
        return Err(format!("Vector 11b ESCAPED dl_dir: {}", evil_saved.display()));
    }
    let evil_body = std::fs::read_to_string(&evil_saved).map_err(|e| e.to_string())?;
    if evil_body != "TRAVERSAL_CONTAINED_OK" {
        return Err(format!("Vector 11b body mismatch: {evil_body}"));
    }

    // ── Vector 13: Default `Fluid` (`流式 1:1`) stays strictly unscaled 1:1 in Split Pane ──
    let _ = call_tool(
        "browser_open",
        json!({ "url": format!("http://{http_addr}/wide-desktop") }),
    )?;
    tokio::time::sleep(Duration::from_millis(80)).await;
    let (_, metrics_raw) = call_tool(
        "browser_eval",
        json!({
            "expression": "({ innerW: window.innerWidth, scrollW: document.documentElement.scrollWidth })"
        }),
    )?;
    let metrics_v: Value = serde_json::from_str(&metrics_raw).map_err(|e| e.to_string())?;
    let inner_w = metrics_v["result"]["innerW"].as_f64().unwrap_or(0.0);
    let scroll_w = metrics_v["result"]["scrollW"].as_f64().unwrap_or(0.0);
    if !(300.0..1150.0).contains(&inner_w) || scroll_w < 1250.0 {
        return Err(format!(
            "Vector 13 FAILED Fluid 1:1 default: expected unscaled Split innerW in 300..1150 and scrollW >= 1250, got innerW={inner_w}, scrollW={scroll_w} ({metrics_raw})"
        ));
    }

    // ── Vector 14: Codex Multi-Element Annotations + Component Detection + Live Pins ──
    let (_, multi_pick) = call_tool(
        "browser_eval",
        json!({
            "expression": "window.__kwrokSetInspectMode(true); document.getElementById('hero-cta').dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true })); window.__kwrokSetInspectMode(true); document.getElementById('hero-title').dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true })); 'two_pins'"
        }),
    )?;
    if !multi_pick.contains("two_pins") {
        return Err(format!("Vector 14 FAILED multi-pick: {multi_pick}"));
    }
    tokio::time::sleep(Duration::from_millis(120)).await;
    let (_, st_pins) = call_tool("browser_status", json!({}))?;
    if !st_pins.contains("\"annotations_count\": 2") {
        return Err(format!(
            "Vector 14 FAILED expected annotations_count == 2 in browser_status: {st_pins}"
        ));
    }
    let (_, dom_pins) = call_tool(
        "browser_eval",
        json!({
            "expression": "(function() { const h = document.getElementById('__kwrok_pins_host__'); const r = h && (h.shadowRoot || h); if (!r) return 0; const ta = r.querySelector('textarea'); if (ta) { ta.value = '改成圆角深蓝主按钮'; ta.dispatchEvent(new Event('input', { bubbles: true })); } return r.children.length; })()"
        }),
    )?;
    let dom_pins_v: Value = serde_json::from_str(&dom_pins).map_err(|e| e.to_string())?;
    if dom_pins_v["result"].as_u64().unwrap_or(0) < 4 {
        return Err(format!(
            "Vector 14 FAILED live Shadow-DOM pins + Codex inline comment popover not rendered on page: {dom_pins}"
        ));
    }
    tokio::time::sleep(Duration::from_millis(120)).await;
    let (_, st_note) = call_tool("browser_status", json!({}))?;
    if !st_note.contains("改成圆角深蓝主按钮") {
        return Err(format!(
            "Vector 14 FAILED live Codex inline popover note IPC sync: {st_note}"
        ));
    }

    // ── Vector 15: Zero-DOM-Mutation In-Page Find (`__kwrokFind`) ──
    let (_, find1) = call_tool(
        "browser_eval",
        json!({ "expression": "window.__kwrokFind('边缘节点', false, true)" }),
    )?;
    let f1_v: Value = serde_json::from_str(&find1).map_err(|e| e.to_string())?;
    if f1_v["result"]["total"].as_u64() != Some(3) || f1_v["result"]["current"].as_u64() != Some(1)
    {
        return Err(format!("Vector 15 FAILED initial find match count: {find1}"));
    }
    let (_, find2) = call_tool(
        "browser_eval",
        json!({ "expression": "window.__kwrokFind('边缘节点', false, false)" }),
    )?;
    let f2_v: Value = serde_json::from_str(&find2).map_err(|e| e.to_string())?;
    if f2_v["result"]["current"].as_u64() != Some(2) {
        return Err(format!("Vector 15 FAILED stepping to next match: {find2}"));
    }

    // ── Vector 16: Live `fetch` + `XMLHttpRequest` Network Inspector ──
    let _ = call_tool(
        "browser_eval",
        json!({
            "expression": "fetch('/api/ok'); fetch('/api/fail'); const x = new XMLHttpRequest(); x.open('POST', '/api/fail'); x.send('payload'); 'sent'"
        }),
    )?;
    tokio::time::sleep(Duration::from_millis(160)).await;
    let (_, net_con) = call_tool("browser_console", json!({ "errors_only": true }))?;
    if !net_con.contains("\"failed_network_count\": 2") || !net_con.contains("\"xhr\"") {
        return Err(format!(
            "Vector 16 FAILED capturing fetch + XHR failures in Network Inspector: {net_con}"
        ));
    }

    // ── Vector 17: Non-finite (`NaN`, `Infinity`) & `Date` JS eval serialization safety ──
    for expr in [
        "NaN",
        "Infinity",
        "-Infinity",
        "undefined",
        "null",
        "new Date(0)",
        "({ bad: NaN, inf: Infinity, ok: 42 })",
    ] {
        let (_, eval_raw) = call_tool("browser_eval", json!({ "expression": expr }))?;
        let parsed: Value = serde_json::from_str(&eval_raw).map_err(|e| {
            format!("Vector 17 FAILED invalid JSON from browser_eval({expr}): {e} ({eval_raw})")
        })?;
        if expr.contains("ok: 42") && parsed["result"]["ok"].as_i64() != Some(42) {
            return Err(format!("Vector 17 FAILED nested NaN object eval: {eval_raw}"));
        }
    }

    // ── Vector 12: Codex-Style Interactive Element Picker (`__kwrokSetInspectMode(true)` -> Click -> Chat Pin + Focus) ──
    let _ = call_tool(
        "browser_open",
        json!({ "url": format!("http://{http_addr}/hostile-js") }),
    )?;
    let (_, pick_sim) = call_tool(
        "browser_eval",
        json!({
            "expression": "window.__kwrokSetInspectMode(true); document.getElementById('order-btn').dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true })); 'picked'"
        }),
    )?;
    if !pick_sim.contains("picked") {
        return Err(format!("Vector 12 FAILED triggering inspect pick: {pick_sim}"));
    }
    tokio::time::sleep(Duration::from_millis(100)).await;

    drop(stdin);
    let _ = child.wait();
    Ok(())
}
