//! The native window. Pages are served straight from memory through a private `localhub://`
//! scheme, so no network port is ever opened.
use crate::{api::App, http::Req};
use std::sync::{Arc, Mutex};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::{Icon, Theme, WindowBuilder},
};
use wry::{http::Response, NewWindowResponse, WebContext, WebViewBuilder};

/// Dark unless chosen otherwise; `None` follows Windows.
fn theme(t: &str) -> Option<Theme> {
    match t {
        "light" => Some(Theme::Light),
        "system" => None,
        _ => Some(Theme::Dark),
    }
}

enum Msg {
    Theme(String),
    Open(String),
}

pub fn run(app: Arc<App>, page: &str) -> Result<(), Box<dyn std::error::Error>> {
    wry::webview_version()?;
    let event_loop = EventLoopBuilder::<Msg>::with_user_event().build();
    let (proxy, opener) = (Mutex::new(event_loop.create_proxy()), Mutex::new(event_loop.create_proxy()));
    let now = app.db.setting("theme");
    *app.on_theme.lock().unwrap() = Some(Box::new(move |t| {
        let _ = proxy.lock().unwrap().send_event(Msg::Theme(t.to_string()));
    }));
    *app.on_open.lock().unwrap() = Some(Box::new(move |p| {
        let _ = opener.lock().unwrap().send_event(Msg::Open(p));
    }));
    let icon = Icon::from_rgba(include_bytes!("../assets/icon-64.rgba").to_vec(), 64, 64)?;
    let window = WindowBuilder::new()
        .with_title("LocalHub")
        .with_window_icon(Some(icon))
        .with_theme(theme(&now))
        .with_inner_size(LogicalSize::new(1280.0, 860.0))
        .with_min_inner_size(LogicalSize::new(720.0, 520.0))
        .build(&event_loop)?;
    let mut ctx = WebContext::new(Some(app.data.join("webview")));
    let local = |u: &str| u.starts_with("http://localhub.localhost/") || u.starts_with("localhub://") || u.starts_with("about:");
    let view = WebViewBuilder::new_with_web_context(&mut ctx)
        .with_asynchronous_custom_protocol("localhub".into(), move |_, rq, done| {
            let app = app.clone();
            std::thread::spawn(move || {
                let url = rq.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or("/".into());
                let method = rq.method().as_str().to_string();
                let r = app.handle(Req::new(&method, &url, rq.into_body()));
                let mut b = Response::builder().status(r.status).header("Content-Type", r.ctype);
                for (k, v) in r.headers {
                    b = b.header(k, v);
                }
                done.respond(b.body(r.body).unwrap_or_else(|_| Response::new(vec![])));
            });
        })
        .with_navigation_handler(move |u| {
            if !local(&u) {
                let _ = crate::open_external(&u);
            }
            local(&u)
        })
        .with_new_window_req_handler(move |u, _| {
            let _ = crate::open_external(&u);
            NewWindowResponse::Deny
        })
        .with_background_color(if now == "light" { (245, 249, 246, 255) } else { (20, 25, 23, 255) })
        .with_hotkeys_zoom(true)
        .with_back_forward_navigation_gestures(true)
        .with_devtools(false)
        .with_url(format!("localhub://localhost/{page}"))
        .build(&window)?;
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Msg::Theme(t)) => window.set_theme(theme(&t)),
            Event::UserEvent(Msg::Open(p)) => {
                window.set_minimized(false);
                window.set_focus();
                if !p.is_empty() {
                    let _ = view.evaluate_script(&format!("location.hash = {}", serde_json::Value::from(p)));
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                window.set_visible(false);
                crate::actions::stop();
                crate::jobs::stop_all();
                crate::update::on_exit();
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}
