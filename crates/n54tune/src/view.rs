//! The viewer: a small web server on 127.0.0.1 with the pages in `web/` built in. This is where a person approves.
//!
//! What keeps others out: a random port; a one-time start code in the address, swapped for a random HttpOnly
//! SameSite=Strict cookie; the Host (and Origin, when sent) must be this server; every change is a POST with an Origin
//! and a CSRF token. The start code goes to the browser only. Nothing here hands it, or the address with it, to a caller:
//! [`Viewer::open`] says whether it worked and no more. What this cannot stop is a program running as the same user
//! that reads this process or drives the person's browser.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Request, State as Ax};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{from_fn_with_state, Next as Then};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use tune_rules::CarProfile;

use crate::error::{Error, Result};
use crate::logs::{cant_count, left_out, undecided};
use crate::service::{next_step, revision_json, Loaded, Person, Service, Told};
use crate::store::{random, Project};
use crate::system;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; \
                   base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
/// How long a start code works.
const CODE_LIFE: Duration = Duration::from_secs(120);

/// A running viewer.
pub struct Viewer {
    port: u16,
    cookie: String,
    csrf: String,
    codes: Mutex<HashMap<String, (Instant, String)>>,
    service: Arc<Service>,
}

/// What became of opening the browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// The browser was started.
    Yes,
    /// `N54TUNE_NO_BROWSER` is set.
    NotWanted,
    /// There is no browser that could be started.
    Failed,
}

fn token() -> Result<String> {
    let mut raw = [0u8; 32];
    random(&mut raw)?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

impl Viewer {
    /// Starts the server on a free port of 127.0.0.1.
    pub async fn start(service: Arc<Service>) -> Result<Arc<Viewer>> {
        let io = |e| Error::Io("can't start the viewer".into(), e);
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.map_err(io)?;
        let viewer = Arc::new(Viewer {
            port: listener.local_addr().map_err(io)?.port(),
            cookie: token()?,
            csrf: token()?,
            codes: Mutex::default(),
            service,
        });
        let app = router(viewer.clone());
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app).await {
                eprintln!("the viewer stopped: {e}");
            }
        });
        Ok(viewer)
    }

    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    /// An address that works once, for two minutes. Only for the person's own terminal or browser. The page is not in it
    /// (the answer to it leads there), so no `#` or `?` has to survive a system's way of opening it.
    pub(crate) fn start_address(&self, page: &str) -> Result<String> {
        let code = token()?;
        let mut codes = self.codes.lock().unwrap_or_else(PoisonError::into_inner);
        codes.retain(|_, (t, _)| t.elapsed() < CODE_LIFE);
        codes.insert(code.clone(), (Instant::now(), page.to_string()));
        Ok(format!("http://{}/open/{code}", self.host()))
    }

    /// Opens a page (`#/p/<id>/r/<n>`) in the person's browser. Blocks for up to two seconds.
    pub fn open(&self, page: &str) -> Result<Opened> {
        if std::env::var_os("N54TUNE_NO_BROWSER").is_some_and(|v| !v.is_empty() && v != "0") {
            return Ok(Opened::NotWanted);
        }
        let address = self.start_address(page)?;
        let child = system::browser()
            .arg(address)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else { return Ok(Opened::Failed) };
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            match child.try_wait() {
                Ok(Some(s)) if s.success() => return Ok(Opened::Yes),
                Ok(Some(_)) | Err(_) => return Ok(Opened::Failed),
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        // some browsers stay in the foreground of xdg-open
        std::thread::spawn(move || child.wait());
        Ok(Opened::Yes)
    }

    fn take_code(&self, code: &str) -> Option<String> {
        let mut codes = self.codes.lock().unwrap_or_else(PoisonError::into_inner);
        let (made, page) = codes.remove(code)?;
        (made.elapsed() < CODE_LIFE).then_some(page)
    }

    fn cookie_name(&self) -> String {
        // cookies are shared by all ports of a host, so the port is in the name
        format!("n54tune_{}", self.port)
    }

    fn known(&self, headers: &HeaderMap) -> bool {
        let name = self.cookie_name();
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|c| c.trim().split_once('='))
            .any(|(n, v)| n == name && same(v, &self.cookie))
    }
}

fn answer(status: StatusCode, kind: &'static str, body: impl Into<Body>) -> Response {
    let mut r = Response::new(body.into());
    *r.status_mut() = status;
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    r
}

fn no(status: StatusCode, why: &str) -> Response {
    answer(status, "application/json", json!({ "error": why }).to_string())
}

/// Every request passes here first.
async fn guard(Ax(v): Ax<Arc<Viewer>>, req: Request, then: Then) -> Response {
    let headers = req.headers();
    let one = |name: header::HeaderName| {
        let mut all = headers.get_all(name).iter();
        (all.next().and_then(|h| h.to_str().ok()), all.next().is_some())
    };
    let origin_ok = |o: &str| o == format!("http://{}", v.host());
    let start = req.uri().path().starts_with("/open/");
    let refused = if one(header::HOST) != (Some(v.host().as_str()), false) {
        Some((StatusCode::FORBIDDEN, "wrong host"))
    } else if headers.contains_key(header::ORIGIN) && !matches!(one(header::ORIGIN), (Some(o), false) if origin_ok(o)) {
        Some((StatusCode::FORBIDDEN, "wrong origin"))
    } else if !start && !v.known(headers) {
        Some((
            StatusCode::UNAUTHORIZED,
            "This page belongs to a viewer session that is over. Open it again: run `n54tune view`, or ask Claude to open the viewer.",
        ))
    } else if req.method() == Method::POST {
        let token = headers.get("x-csrf-token").and_then(|h| h.to_str().ok());
        if !headers.contains_key(header::ORIGIN) || !token.is_some_and(|t| same(t, &v.csrf)) {
            Some((StatusCode::FORBIDDEN, "missing or wrong token"))
        } else {
            None
        }
    } else if req.method() != Method::GET {
        Some((StatusCode::METHOD_NOT_ALLOWED, "only GET and POST"))
    } else {
        None
    };
    let mut r = match refused {
        Some((status, why)) => no(status, why),
        None => then.run(req).await,
    };
    let h = r.headers_mut();
    for (k, val) in [
        ("content-security-policy", CSP),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("cache-control", "no-store"),
        ("cross-origin-resource-policy", "same-origin"),
        ("cross-origin-opener-policy", "same-origin"),
    ] {
        h.insert(k, HeaderValue::from_static(val));
    }
    r
}

/// Runs blocking work off the server's threads and turns its result into an answer.
async fn job(v: Arc<Viewer>, f: impl FnOnce(&Service) -> Result<Value> + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(move || f(&v.service)).await {
        Ok(Ok(value)) => answer(StatusCode::OK, "application/json", value.to_string()),
        Ok(Err(e)) => {
            let status = match e {
                Error::NotFound(_) => StatusCode::NOT_FOUND,
                Error::Busy(_) => StatusCode::CONFLICT,
                Error::Refused(_) | Error::Core(_) | Error::Rule(_) => StatusCode::UNPROCESSABLE_ENTITY,
                Error::Damaged(_) | Error::Io(..) | Error::Log(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            no(status, &e.to_string())
        }
        Err(_) => no(StatusCode::INTERNAL_SERVER_ERROR, "the program failed at this; nothing was changed"),
    }
}

fn body<T: DeserializeOwned>(b: &Bytes) -> Result<T> {
    serde_json::from_slice(b).map_err(|e| Error::Refused(format!("the page sent something unexpected: {e}")))
}

fn router(v: Arc<Viewer>) -> Router {
    type V = Ax<Arc<Viewer>>;
    Router::new()
        .route(
            "/open/{code}",
            get(|Ax(v): V, Path(code): Path<String>| async move {
                let Some(page) = v.take_code(&code) else {
                    return answer(
                        StatusCode::UNAUTHORIZED,
                        "text/plain; charset=utf-8",
                        "This address worked once and is used up. Run `n54tune view` again, or ask Claude to open the viewer.",
                    );
                };
                let mut r = answer(StatusCode::SEE_OTHER, "text/plain; charset=utf-8", "");
                let cookie = format!("{}={}; Path=/; HttpOnly; SameSite=Strict", v.cookie_name(), v.cookie);
                if let (Ok(c), Ok(l)) = (HeaderValue::from_str(&cookie), HeaderValue::from_str(&format!("/{page}"))) {
                    r.headers_mut().insert(header::SET_COOKIE, c);
                    r.headers_mut().insert(header::LOCATION, l);
                }
                r
            }),
        )
        .route("/", get(|| async { answer(StatusCode::OK, "text/html; charset=utf-8", include_str!("../web/index.html")) }))
        .route("/app.js", get(|| async { answer(StatusCode::OK, "text/javascript; charset=utf-8", include_str!("../web/app.js")) }))
        .route("/graph.js", get(|| async { answer(StatusCode::OK, "text/javascript; charset=utf-8", include_str!("../web/graph.js")) }))
        .route("/style.css", get(|| async { answer(StatusCode::OK, "text/css; charset=utf-8", include_str!("../web/style.css")) }))
        .route("/icon.svg", get(|| async { answer(StatusCode::OK, "image/svg+xml", include_str!("../web/icon.svg")) }))
        .route(
            "/api/session",
            get(|Ax(v): V| async move { answer(StatusCode::OK, "application/json", json!({ "csrf": v.csrf }).to_string()) }),
        )
        .route("/api/projects", get(|Ax(v): V| job(v, projects)))
        .route("/api/p/{id}", get(|Ax(v): V, Path(id): Path<String>| job(v, move |s| Ok(project_json(&s.store.find(Some(&id))?)))))
        .route("/api/p/{id}/review", get(|Ax(v): V, Path(id): Path<String>| job(v, move |s| review_json(&s.load(Some(&id))?))))
        .route(
            "/api/p/{id}/r/{rev}",
            get(|Ax(v): V, Path((id, rev)): Path<(String, u32)>| job(v, move |s| revision_page(&s.load(Some(&id))?, rev))),
        )
        .route(
            "/api/p/{id}/pull/{log}/{n}",
            get(|Ax(v): V, Path((id, log, n)): Path<(String, String, usize)>| job(v, move |s| pull_json(&s.load(Some(&id))?, &log, n))),
        )
        .route(
            "/api/p/{id}/profile",
            post(|Ax(v): V, Path(id): Path<String>, b: Bytes| {
                job(v, move |s| {
                    let profile: CarProfile = body(&b)?;
                    Ok(project_json(&s.confirm_profile(Person::in_viewer(), &id, profile)?))
                })
            }),
        )
        .route(
            "/api/p/{id}/logs",
            post(|Ax(v): V, Path(id): Path<String>, b: Bytes| {
                job(v, move |s| {
                    #[derive(Deserialize)]
                    struct Logs {
                        logs: Vec<(String, Option<u32>)>,
                        #[serde(default)]
                        seen: Vec<String>,
                    }
                    let a: Logs = body(&b)?;
                    Ok(match s.confirm_logs(Person::in_viewer(), &id, &a.logs, &a.seen)? {
                        Told::Ask(ask) => json!({ "ask": ask }),
                        Told::Done(p) => project_json(&p),
                    })
                })
            }),
        )
        .route(
            "/api/p/{id}/r/{rev}/{what}",
            post(|Ax(v): V, Path((id, rev, what)): Path<(String, u32, String)>, b: Bytes| job(v, move |s| decide(s, &id, rev, &what, &b))),
        )
        .fallback(|| async { no(StatusCode::NOT_FOUND, "no such page") })
        .layer(DefaultBodyLimit::max(256 * 1024))
        .layer(from_fn_with_state(v.clone(), guard))
        .with_state(v)
}

fn decide(s: &Service, id: &str, rev: u32, what: &str, b: &Bytes) -> Result<Value> {
    let who = Person::in_viewer();
    match what {
        "approve" => {
            #[derive(Deserialize)]
            struct Approve {
                bin: String,
            }
            let a: Approve = body(b)?;
            Ok(project_json(&s.approve(who, id, rev, &a.bin, None)?))
        }
        "reject" => {
            #[derive(Deserialize)]
            struct Reject {
                note: String,
            }
            let r: Reject = body(b)?;
            Ok(project_json(&s.reject(who, id, rev, &r.note)?))
        }
        "not_driven" => Ok(project_json(&s.not_driven(who, id, rev)?)),
        "export" => {
            #[derive(Deserialize)]
            struct Export {
                folder: String,
                name: String,
            }
            let e: Export = body(b)?;
            let (path, checksums) = s.export(who, id, rev, &e.folder, Some(&e.name), None)?;
            Ok(json!({ "path": path.display().to_string(), "checksums": checksums }))
        }
        _ => Err(Error::NotFound("no such action".into())),
    }
}

fn projects(s: &Service) -> Result<Value> {
    let mut all = Vec::new();
    for id in s.store.ids()? {
        all.push(match s.store.load(&id) {
            Ok(p) => json!({
                "id": p.id, "name": p.name, "created": p.created, "ecu": p.ecu, "head": p.head,
                "revisions": p.revisions.len(), "logs": p.logs.len(), "next": next_step(&p),
            }),
            Err(e) => json!({ "id": id, "name": id, "error": e.to_string() }),
        });
    }
    Ok(json!(all))
}

fn project_json(p: &Project) -> Value {
    let revisions: Vec<Value> = p.revisions.iter().filter_map(|r| revision_json(p, r.proposal.rev).ok()).collect();
    let logs: Vec<Value> = p
        .logs
        .iter()
        .map(|l| {
            json!({
                "id": l.log.id, "name": l.log.name, "ecu": l.log.ecu, "stamp": l.log.stamp, "seconds": l.log.seconds,
                "suggested": l.suggested.map(|(r, by)| json!({"rev": r, "by": by})),
                "decided": l.confirmed.is_some(), "rev": l.confirmed.flatten(), "showed": l.showed,
                "cant_count": cant_count(p, l.log.ecu.as_deref()),
            })
        })
        .collect();
    json!({
        "id": p.id, "name": p.name, "created": p.created, "ecu": p.ecu, "head": p.head, "xdf": p.xdf.name, "base": p.base.name,
        "profile": p.profile, "profile_suggested": p.profile_suggested.as_ref().map(|(q, by)| json!({"profile": q, "by": by})),
        "logs": logs, "undecided": undecided(p), "left_out": left_out(p), "revisions": revisions, "next": next_step(p),
        "can_run": (0..=p.revisions.len() as u32).filter(|r| p.was_approved(*r)).collect::<Vec<_>>(),
    })
}

fn review_json(l: &Loaded) -> Result<Value> {
    // without every log there is no verdict; `log_problems` says why
    let verdict = if l.unread.is_empty() { l.verdict()? } else { None };
    Ok(json!({ "review": l.review()?, "log_problems": l.log_problems, "unsettled": l.unsettled(), "verdict": verdict }))
}

fn revision_page(l: &Loaded, rev: u32) -> Result<Value> {
    let r = l.p.revision(rev)?;
    let (diff, tables) = l.changed_tables(r.proposal.parent, rev)?;
    let pulls: Vec<Value> = {
        let mut n: HashMap<&str, usize> = HashMap::new();
        l.pulls()
            .into_iter()
            .map(|(log, pull)| {
                let i = n.entry(&log.id).or_default();
                *i += 1;
                (log, pull, *i - 1)
            })
            .filter(|(log, ..)| r.proposal.logs.contains(&log.id))
            .map(|(log, pull, i)| json!({ "log": log.id, "name": log.log.label(), "n": i, "rev": log.rev, "pull": pull }))
            .collect()
    };
    Ok(json!({
        "project": { "id": l.p.id, "name": l.p.name, "head": l.p.head },
        "revision": revision_json(&l.p, rev)?,
        "reasons": r.proposal.reasons, "findings": r.proposal.findings,
        "problems": l.check(rev)?, "left": l.left(rev)?, "logs_first": l.logs_first(rev)?, "left_out": left_out(&l.p),
        "tables": tables, "bytes": diff.bytes_differing, "outside": diff.outside.len(), "pulls": pulls,
        "export_name": Service::export_name(&l.p, rev), "checksums": l.for_export(rev)?.1,
    }))
}

fn pull_json(l: &Loaded, log: &str, n: usize) -> Result<Value> {
    let (used, pull) = l
        .pulls()
        .into_iter()
        .filter(|(u, _)| u.id == log)
        .nth(n)
        .ok_or_else(|| Error::NotFound("no such pull".into()))?;
    let data = &used.log;
    let near = |t: &f64| (pull.t_start - 1.0..=pull.t_end + 1.0).contains(t);
    // the rows around the pull, in one piece
    let from = (0..pull.start).rev().take_while(|i| data.time.get(*i).is_some_and(near)).last().unwrap_or(pull.start);
    let to = (pull.end..data.time.len()).take_while(|i| data.time.get(*i).is_some_and(near)).last().map_or(pull.end, |i| i + 1);
    let cut = |v: &[f64]| v.get(from..to).unwrap_or(&[]).to_vec();
    let mut channels = serde_json::Map::new();
    for name in CHART_CHANNELS {
        if let Some(c) = data.channel(name) {
            channels.insert(name.to_string(), json!({ "unit": c.unit, "values": cut(&c.values) }));
        }
    }
    Ok(json!({ "log": used.id, "time": cut(&data.time), "t_start": pull.t_start, "t_end": pull.t_end, "channels": channels }))
}

const CHART_CHANNELS: [&str; 24] = [
    "rpm", "load_actual", "load_req", "boost", "boost_target", "wgdc_base", "wgdc_after_pid", "rail_pressure", "fuel_low_pressure",
    "stft_b1", "stft_b2", "lambda_b1", "lambda_b2", "accel_ped_pos", "throttle", "torque_actual", "iat", "gear",
    "cyl1_timing_cor", "cyl2_timing_cor", "cyl3_timing_cor", "cyl4_timing_cor", "cyl5_timing_cor", "cyl6_timing_cor",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    /// Each system hands the address on in its own way; it must hold nothing that any of them could cut or change.
    #[test]
    fn the_address_is_plain() {
        let service = Arc::new(Service::new(Store::at("nowhere".into())));
        let run = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        run.block_on(async {
            let v = Viewer::start(service).await.unwrap();
            let address = v.start_address("#/p/car/r/1").unwrap();
            let rest = address.strip_prefix("http://127.0.0.1:").unwrap();
            assert!(rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'/'));
            let code = address.rsplit('/').next().unwrap();
            assert_eq!(v.take_code(code).as_deref(), Some("#/p/car/r/1"));
            assert_eq!(v.take_code(code), None, "once only");
        });
    }
}
