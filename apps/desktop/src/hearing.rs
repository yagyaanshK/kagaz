//! The phone's ears for music mode (`lights.rs`): its microphone, or what it
//! plays itself. Android's half is `KagazHear.kt`, which asks the person,
//! shows the notification Android wants meanwhile, and sends the sound here.
//! One listening at a time: a newer one, once the person has allowed it, takes
//! the place of the one before.

use jni::objects::{JClass, JShortArray, JString};
use jni::sys::{jboolean, jint};
use jni::JNIEnv;
use kagaz_core::lights::music::{Sound, Source};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tauri::plugin::PluginHandle;
use tauri::{AppHandle, Manager, Wry};

struct Ears(PluginHandle<Wry>);

/// The listening that is on, and one being asked for, each by the number both
/// halves know it by.
static EARS: Mutex<Vec<(i32, Arc<Sound>)>> = Mutex::new(Vec::new());
static LAST: AtomicI32 = AtomicI32::new(0);

pub fn init() -> tauri::plugin::TauriPlugin<Wry> {
    tauri::plugin::Builder::new("kagaz-hear")
        .setup(|app, api| {
            app.manage(Ears(api.register_android_plugin("app.kagaz", "KagazHearPlugin")?));
            Ok(())
        })
        .build()
}

/// Whether this Android lets an app hear what the phone plays (10 and later).
pub fn own() -> bool {
    super::mobile::hear_own()
}

/// Something is being listened to: Kagaz stays when its window is closed.
pub fn on() -> bool {
    !ears().is_empty()
}

fn ears() -> MutexGuard<'static, Vec<(i32, Arc<Sound>)>> {
    EARS.lock().unwrap_or_else(|e| e.into_inner())
}

fn heard(id: jint) -> Option<Arc<Sound>> {
    ears().iter().find(|e| e.0 == id).map(|e| e.1.clone())
}

/// Listens until this is dropped.
struct Listening(i32);

impl Drop for Listening {
    fn drop(&mut self) {
        ears().retain(|e| e.0 != self.0);
        super::mobile::hear_stop(self.0);
    }
}

#[derive(Serialize)]
struct Hear {
    id: i32,
    own: bool,
}
#[derive(Deserialize)]
struct Nothing {}

/// Asks the person what Android wants asked, then listens. Waits for their
/// answers; what was listened to before goes on until they have given them.
pub fn listen(app: &AppHandle, source: Source) -> Result<(Arc<Sound>, Box<dyn Send>), String> {
    let plugin = app.try_state::<Ears>().ok_or("the phone's listening is not ready yet")?;
    let id = LAST.fetch_add(1, Ordering::SeqCst) + 1;
    let sound = Arc::new(Sound::default());
    // The first sound may come before the answer does.
    ears().push((id, sound.clone()));
    let listening = Listening(id);
    plugin.0.run_mobile_plugin::<Nothing>("hear", Hear { id, own: source == Source::Computer }).map_err(|e| e.to_string())?;
    Ok((sound, Box::new(listening)))
}

/// 48000 a second, left and right in turn.
#[no_mangle]
pub extern "system" fn Java_app_kagaz_KagazNative_hearPcm(env: JNIEnv, _class: JClass, id: jint, data: JShortArray) {
    let Some(sound) = heard(id) else { return };
    let mut pcm = vec![0i16; env.get_array_length(&data).unwrap_or(0).max(0) as usize];
    if env.get_short_array_region(&data, 0, &mut pcm).is_ok() {
        sound.push(&pcm);
    }
}

/// Nothing but silence comes though something plays (or is switched on).
#[no_mangle]
pub extern "system" fn Java_app_kagaz_KagazNative_hearKept(_env: JNIEnv, _class: JClass, id: jint, kept: jboolean) {
    if let Some(sound) = heard(id) {
        sound.keep(kept != 0);
    }
}

/// Android or the person ended it, outside Kagaz's page.
#[no_mangle]
pub extern "system" fn Java_app_kagaz_KagazNative_hearEnded(mut env: JNIEnv, _class: JClass, id: jint, why: JString) {
    let Some(sound) = heard(id) else { return };
    sound.end(&env.get_string(&why).map(String::from).unwrap_or_else(|_| "the phone stopped listening".into()));
}

/// Stop, on the notification. The lights take a moment to go back, so not
/// on Android's own thread.
#[no_mangle]
pub extern "system" fn Java_app_kagaz_KagazNative_hearStopAsked(_env: JNIEnv, _class: JClass, id: jint) {
    if heard(id).is_some() {
        std::thread::spawn(|| super::lights::end_show(Duration::from_secs(6)));
    }
}
