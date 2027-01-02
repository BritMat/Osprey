//! Puts background tabs to sleep after a while: their web view is closed
//! and only the address is kept. Private tabs never sleep, and neither does
//! a tab that is in use without being looked at: one that plays sound, that
//! a script saves a file from, or that holds text somebody typed.

use std::time::Duration;

use tauri::{AppHandle, Manager as _, Webview};

use crate::{emit_tabs, tab_webview, AppState};

/// Text typed on the page that closing it would lose. A search box does not
/// count, or every tab with results would stay awake. Frames from other
/// sites cannot be looked into.
const HAS_DRAFT_JS: &str = r#"(function(){
function search(e){return /search/i.test([e.type,e.name,e.id,e.getAttribute('role'),e.placeholder].join(' '))||/^(q|s|query)$/i.test(e.name||'')||!!e.closest('[role=search]');}
var f=document.querySelectorAll('textarea,input');
for(var i=0;i<f.length&&i<2000;i++){var e=f[i];
if(e.tagName==='INPUT'&&!/^(text|email|tel|url|number|password)$/.test(e.type))continue;
if(e.value.trim()&&e.value!==e.defaultValue&&e.offsetParent&&!search(e))return 'yes';}
var c=document.querySelectorAll('[contenteditable=""],[contenteditable=true],[contenteditable=plaintext-only]');
for(var k=0;k<c.length&&k<200;k++){if(c[k].offsetParent&&(c[k].innerText||'').trim())return 'yes';}
return 'no';})()"#;

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            let after = {
                let st = app.state::<AppState>();
                let settings = st.settings.lock().expect("settings");
                Duration::from_secs(settings.sleep_after_minutes * 60)
            };
            if !after.is_zero() {
                put_to_sleep(&app, after).await;
            }
        }
    });
}

/// Puts every tab to sleep that was not looked at for this long.
pub async fn put_to_sleep(app: &AppHandle, after: Duration) {
    let mut changed = false;
    for id in sleepy(app, after) {
        let Some(wv) = tab_webview(app, id) else {
            continue;
        };
        let st = app.state::<AppState>();
        if st.scripts.is_saving(id).await || plays_sound(&wv).await || has_draft(&wv).await {
            continue;
        }
        // Asking took a moment, and somebody may have gone back to it.
        if !sleepy(app, after).contains(&id) {
            continue;
        }
        if let Some(t) = st.tabs.lock().expect("tabs").map.get_mut(&id) {
            t.sleeping = true;
        }
        let _ = wv.close();
        changed = true;
    }
    if changed {
        emit_tabs(app);
    }
}

fn sleepy(app: &AppHandle, after: Duration) -> Vec<u32> {
    let st = app.state::<AppState>();
    let tabs = st.tabs.lock().expect("tabs");
    tabs.map
        .values()
        .filter(|t| Some(t.id) != tabs.active && !t.private && !t.sleeping)
        .filter(|t| t.last_active.elapsed() > after)
        .map(|t| t.id)
        .collect()
}

/// The answer to a question the web view answers on the window thread. A
/// page that hangs does not answer, and may as well sleep.
async fn answer(ask: impl FnOnce(tokio::sync::oneshot::Sender<bool>)) -> bool {
    let (tell, told) = tokio::sync::oneshot::channel();
    ask(tell);
    let told = tokio::time::timeout(Duration::from_secs(3), told).await;
    matches!(told, Ok(Ok(true)))
}

async fn has_draft(wv: &Webview) -> bool {
    answer(|tell| {
        let tell = std::sync::Mutex::new(Some(tell));
        let _ = wv.eval_with_callback(HAS_DRAFT_JS, move |raw| {
            if let Some(tell) = tell.lock().expect("answer").take() {
                let _ = tell.send(raw.contains("yes"));
            }
        });
    })
    .await
}

async fn plays_sound(wv: &Webview) -> bool {
    answer(|tell| {
        let _ = wv.with_webview(move |platform| {
            let _ = tell.send(is_audible(&platform));
        });
    })
    .await
}

#[cfg(target_os = "linux")]
fn is_audible(platform: &tauri::webview::PlatformWebview) -> bool {
    use webkit2gtk::WebViewExt as _;
    platform.inner().is_playing_audio()
}

#[cfg(windows)]
fn is_audible(platform: &tauri::webview::PlatformWebview) -> bool {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_8;
    use windows_core::{Interface as _, BOOL};
    let mut playing = BOOL(0);
    // SAFETY: the controller belongs to this tab and this runs on the
    // window thread, where WebView2 objects must be used.
    let asked = unsafe {
        platform
            .controller()
            .CoreWebView2()
            .and_then(|core| core.cast::<ICoreWebView2_8>())
            .and_then(|core| core.IsDocumentPlayingAudio(&mut playing))
    };
    asked.is_ok() && playing.as_bool()
}

/// WKWebView has no way to ask.
#[cfg(not(any(windows, target_os = "linux")))]
fn is_audible(_: &tauri::webview::PlatformWebview) -> bool {
    false
}
