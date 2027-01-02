//! Smart lights in the window (kagaz-core `lights`): the ones the person
//! added, the ones on the network, and their controls. A light's
//! connection is kept while it is in use, so a slider feels at hand, and
//! closed after half a minute; nothing runs when the page is not in use.
//! The lights' keys stay on this side: the page only hears whether Kagaz
//! has one.
//!
//! A light that does not answer here is reached through the account it is
//! in, when that is signed in (kagaz-core `lights::afar`): for what the
//! person does or looks at on the page, for schedules and for Daylight.
//! Shows go that way too, more slowly.

/// Looks with a name.
pub mod modes;

use super::blocking;
use super::attempt::Attempt;
use kagaz_core::accounts::{Account, Accounts};
use kagaz_core::lights::afar::{Afar, Door};
use kagaz_core::lights::daylight::{Day, Daylight, Do, Follow, Tone};
use kagaz_core::lights::connect::{self, Haul, QrSignIn, Refused};
use kagaz_core::lights::looks::Looks;
use kagaz_core::lights::music::{self, Look, Music, Source};
use kagaz_core::lights::pair;
use kagaz_core::lights::schedule::{self, Schedule, Schedules, Target, When};
use kagaz_core::lights::store::{Keys, StoreError};
use kagaz_core::lights::theatre::{self, Side, Theatre};
use kagaz_core::lights::wipro::{self, AppIdentity, Session};
use kagaz_core::lights::wire::{Points, Trouble};
use kagaz_core::lights::{self, Command, Found, Lights, Standing, State, Talk};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

/// Every change to the list or the keys is load, change, save in one go.
static LIST: Mutex<()> = Mutex::new(());
type Slot = Arc<Mutex<Option<Talk>>>;
/// The kept connections, one light each, so lights do not wait on each other.
static TALKS: Mutex<Option<HashMap<String, Slot>>> = Mutex::new(None);
/// The sign-in whose code is on the page.
static SIGN_IN: Mutex<Attempt<QrSignIn>> = Mutex::new(Attempt::new());
const IDLE: Duration = Duration::from_secs(30);
/// The show the lights are in, while the person has one on: one at a time.
static SHOW: Mutex<Option<Arc<Show>>> = Mutex::new(None);
/// While the desktop asks the person which screen to share.
static ASKING: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
pub struct View {
    #[serde(flatten)]
    list: Lights,
    /// The listed lights Kagaz can talk to (it has their keys).
    connected: Vec<String>,
    /// The accounts lights came from, signed in or folded away.
    accounts: Vec<AccountView>,
}

#[derive(Serialize)]
pub struct Around {
    #[serde(flatten)]
    view: View,
    /// Listed lights heard on the network now.
    here: Vec<String>,
    /// Those not on the list.
    found: Vec<Found>,
}

/// What went wrong with a light: "away" (not on this network), "offline"
/// (its account cannot reach it either), "key" (set up again since) or
/// "other", and the words for it.
#[derive(Debug, Serialize)]
pub struct Failed {
    why: &'static str,
    text: String,
}

impl Failed {
    fn other(e: impl ToString) -> Failed {
        Failed { why: "other", text: e.to_string() }
    }
}

/// How a light is, and whose server said so when it is not on this network.
#[derive(Debug, Serialize)]
pub struct Told {
    #[serde(flatten)]
    state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    through: Option<&'static str>,
}

/// Held by places.rs too, while it changes the rooms all devices share.
pub(crate) fn list_lock() -> &'static Mutex<()> {
    &LIST
}

fn view(list: Lights) -> Result<View, String> {
    let keys = Keys::load(&Keys::default_path()).map_err(|e| e.to_string())?;
    let accounts = Accounts::load(&Lights::accounts_path()).map_err(|e| e.to_string())?.accounts;
    let connected = list.lights.iter().filter(|l| keys.get(&l.id).is_some() || accounts.iter().any(|a| a.id() == l.account && a.brand == super::alexa::BRAND && !a.folded)).map(|l| l.id.clone()).collect();
    let accounts = accounts.into_iter().map(|a| AccountView { id: a.id(), marketplace: (a.brand == super::alexa::BRAND).then_some(a.country), brand: a.brand, login: a.login, label: a.label, room: a.room, folded: a.folded }).collect();
    Ok(View { list, connected, accounts })
}

fn update(change: impl FnOnce(&mut Lights) -> Result<(), StoreError>) -> Result<View, String> {
    let _list = LIST.lock().map_err(|e| e.to_string())?;
    view(Lights::update(&Lights::default_path(), change).map_err(|e| e.to_string())?)
}

#[tauri::command]
pub fn lights_saved() -> Result<View, String> {
    update(|_| Ok(()))
}

/// Listens for lights on the network; the listed ones' addresses are
/// brought up to date.
#[tauri::command]
pub async fn lights_scan(seconds: f32) -> Result<Around, String> {
    blocking(move || {
        let heard = lights::scan(Duration::from_secs_f32(seconds.clamp(1.0, 20.0))).map_err(|e| e.to_string())?;
        // One that is heard is here, whatever it was before.
        not_here(|n| n.retain(|id, _| !heard.iter().any(|f| &f.id == id)));
        let view = update(|l| {
            l.note_found(&heard);
            Ok(())
        })?;
        let (known, found): (Vec<Found>, Vec<Found>) = heard.into_iter().partition(|f| view.list.find(&f.id).is_some());
        let here: Vec<String> = known.into_iter().map(|f| f.id).collect();
        // Lights are heard only on their own network: which place this is.
        super::places::answered(&here.iter().map(|id| format!("lights:{id}")).collect::<Vec<_>>());
        Ok(Around { view, here, found })
    })
    .await
}

// ---------- connecting ----------

/// What connecting brought.
#[derive(Serialize)]
pub struct Connected {
    #[serde(flatten)]
    view: View,
    /// How many lights now have their keys.
    lights_now: usize,
    /// Devices of other kinds in the same account.
    others: usize,
    /// Recognized lights for which the account did not supply a usable key.
    keys_missing: usize,
}

fn available(mut haul: Haul) -> Result<(Haul, usize), String> {
    let listed = haul.lights.len();
    haul.lights.retain(|light| Keys::valid_key(&light.key));
    let keys_missing = listed - haul.lights.len();
    if listed > 0 && haul.lights.is_empty() {
        return Err(format!("This account lists {listed} Wi-Fi light(s), but does not provide usable keys for local control. No lights were imported. Use a project that is already authorized for these devices, or a supplied device key."));
    }
    Ok((haul, keys_missing))
}

/// Keeps the keys, and lists the lights not listed yet by the names and
/// rooms they have in their app. The person's own names here stay.
/// `account` is the account's id, empty for lights brought in without one.
/// An account's lights the person removed stay off the list; one brought in
/// by itself (a code, a key) is asked for, so it comes back.
fn take(mut haul: Haul, account: &str) -> Result<Connected, String> {
    if !account.is_empty() {
        let _list = LIST.lock().map_err(|e| e.to_string())?;
        let list = Lights::load(&Lights::default_path()).map_err(|e| e.to_string())?;
        haul.lights.retain(|l| !list.is_removed(&l.id));
    }
    let (haul, keys_missing) = available(haul)?;
    let good: Vec<_> = {
        let _list = LIST.lock().map_err(|e| e.to_string())?;
        let at = Keys::default_path();
        let mut keys = Keys::load(&at).map_err(|e| e.to_string())?;
        let good = haul.lights.into_iter().filter(|l| keys.set(&l.id, &l.key)).collect();
        keys.save(&at).map_err(|e| e.to_string())?;
        good
    };
    // A connection made with an old key is of no use.
    if let Some(talks) = TALKS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        talks.retain(|id, _| !good.iter().any(|l| &l.id == id));
    }
    let view = update(|list| {
        for l in &good {
            if list.find(&l.id).is_none() {
                list.add(&l.id, &l.name, &l.room);
            }
            // The account also says what each light is over Bluetooth.
            list.set_uuid(&l.id, &l.uuid);
            list.set_account(&l.id, account);
        }
        Ok(())
    })?;
    Ok(Connected { view, lights_now: good.len(), others: haul.others, keys_missing })
}

/// Starts a sign-in for the account with this user code: the picture for
/// that account's app to scan. "code" when Tuya does not know the code.
#[tauri::command]
pub async fn lights_qr_start(user_code: String) -> Result<String, String> {
    let turn=SIGN_IN.lock().map_err(|e| e.to_string())?.begin();
    blocking(move || {
        let s = QrSignIn::begin(&user_code, &connect::fetch).map_err(|e| match e {
            Refused::Code => "code".to_string(),
            Refused::Other(t) => t,
        })?;
        let picture = picture(&s.says())?;
        if !SIGN_IN.lock().map_err(|e| e.to_string())?.install(turn,s) {
            return Err("This sign-in was cancelled or replaced. Use the code currently shown.".into());
        }
        Ok(picture)
    })
    .await
}

/// A code as a drawing, dark on white with the white edge it needs.
fn picture(says: &str) -> Result<String, String> {
    use base64::Engine;
    let code = qrcode::QrCode::with_error_correction_level(says, qrcode::EcLevel::M).map_err(|e| e.to_string())?;
    let n = code.width();
    let mut path = String::new();
    for y in 0..n {
        for x in 0..n {
            if code[(x, y)] == qrcode::Color::Dark {
                path.push_str(&format!("M{} {}h1v1h-1z", x + 4, y + 4));
            }
        }
    }
    let w = n + 8;
    let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {w}" shape-rendering="crispEdges"><rect width="{w}" height="{w}" fill="#fff"/><path d="{path}"/></svg>"##);
    Ok(format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg)))
}

/// Whether the code has been scanned: None until then, after that the
/// lights, with Kagaz signed out of the account again.
#[tauri::command]
pub async fn lights_qr_check() -> Result<Option<Connected>, String> {
    blocking(|| finish_qr(&SIGN_IN, &connect::fetch, |haul| take(haul, ""))).await
}

fn finish_qr<T>(
    pending: &Mutex<Attempt<QrSignIn>>,
    fetch: connect::Fetch<'_>,
    save: impl FnOnce(Haul) -> Result<T, String>,
) -> Result<Option<T>, String> {
    // Moving the request out also prevents overlapping polls from
    // signing out the account while another poll fetches its lights.
    let Some((turn, s)) = pending.lock().map_err(|e| e.to_string())?.take() else {
        return Ok(None);
    };
    let account = match s.done(fetch) {
        Ok(Some(account)) => account,
        other => {
            pending.lock().map_err(|e| e.to_string())?.install(turn, s);
            return other.map(|_| None);
        }
    };
    let haul = account.lights(fetch);
    account.leave(fetch);
    // Cancellation remains possible throughout both network calls.
    // Hold this lock until saving finishes, so a stale account can
    // neither clear a newer code nor import lights after Cancel.
    let mut pending = pending.lock().map_err(|e| e.to_string())?;
    if !pending.current(turn) {
        return Ok(None);
    }
    pending.begin();
    save(haul?).map(Some)
}

#[tauri::command]
pub fn lights_qr_stop() {
    if let Ok(mut s) = SIGN_IN.lock() {
        s.begin();
    }
}

/// The lights of the person's own Tuya developer project.
#[tauri::command]
pub async fn lights_project(id: String, secret: String) -> Result<Connected, String> {
    blocking(move || take(connect::project(&id, &secret, &connect::fetch)?, "")).await
}

/// One light by a key the person has.
#[tauri::command]
pub fn light_key(id: String, key: String) -> Result<Connected, String> {
    if id.starts_with("alexa:") { return Err("Alexa lights do not use a local bulb key. Connect with Alexa instead.".into()); }
    let l = connect::Known { id, name: String::new(), room: String::new(), key: key.trim().into(), uuid: String::new() };
    let c = take(Haul { lights: vec![l], others: 0 }, "")?;
    if c.lights_now == 0 {
        return Err("a light's key is 16 characters long".into());
    }
    Ok(c)
}

// ---------- Wipro / Smart Life account: signed-in, kept in sync ----------

// ---------- Alexa: existing cloud-linked lights, without local keys ----------

#[derive(Serialize)]
pub struct AlexaStart {
    attempt: String,
    url: String,
}

#[tauri::command]
pub async fn lights_alexa_start(email: String, marketplace: String, room: String) -> Result<AlexaStart, String> {
    blocking(move || {
        let mut accounts = Accounts::default();
        accounts.sign_in(super::alexa::BRAND, &email, &marketplace, &room);
        let (attempt, url) = super::alexa::begin(accounts.accounts.remove(0))?;
        Ok(AlexaStart { attempt, url })
    }).await
}

/// A browser-authorized account is imported only after its session has
/// been saved in the OS vault. Provider IDs never enter the browser flow.
fn take_alexa(account: &Account, rows: Vec<super::alexa::Light>) -> Result<Connected, String> {
    let mut count = 0;
    change_accounts(|a| a.sign_in(super::alexa::BRAND, &account.login, &account.country, &account.room))?;
    let view = update(|list| {
        count = merge_alexa(list, account, rows);
        Ok(())
    })?;
    Ok(Connected { view, lights_now: count, others: 0, keys_missing: 0 })
}

fn merge_alexa(list: &mut Lights, account: &Account, rows: Vec<super::alexa::Light>) -> usize {
    let mut count = 0;
    for row in rows {
        let id = super::alexa::light_id(&account.id(), &row.entity);
        if list.is_removed(&id) { continue; }
        if list.find(&id).is_none() { list.add(&id, &row.name, &account.room); }
        list.set_account(&id, &account.id());
        if let Ok(state) = row.state.state() { list.note_state(&id, &state); }
        count += 1;
    }
    count
}

#[cfg(test)]
mod alexa_import_tests {
    use super::*;
    fn account() -> Account {
        Account { brand: "alexa".into(), login: "synthetic@example.test".into(), country: "amazon.in".into(), room: "Study".into(), ..Account::default() }
    }
    fn rows() -> Vec<super::super::alexa::Light> {
        serde_json::from_value(serde_json::json!([
            {"entity":"synthetic-light", "name":"Provider name", "state":{"power":"ON","brightness":35}}
        ])).unwrap()
    }
    #[test]
    fn cloud_import_keeps_local_lights_and_persons_names_and_rooms() {
        let a = account();
        let id = super::super::alexa::light_id(&a.id(), "synthetic-light");
        let mut list = Lights::default();
        list.add("lan-light", "Local light", "Hall");
        assert_eq!(merge_alexa(&mut list, &a, rows()), 1);
        assert_eq!(list.lights.len(), 2);
        let imported = list.find(&id).unwrap();
        assert!(imported.address.is_empty());
        assert_eq!(imported.last_state.as_ref().unwrap().brightness, Some(35));
        list.rename(&id, "My name").unwrap();
        list.set_room(&id, "Bedroom").unwrap();
        merge_alexa(&mut list, &a, rows());
        let imported = list.find(&id).unwrap();
        assert_eq!((imported.name.as_str(), imported.room.as_str()), ("My name", "Bedroom"));
        assert_eq!(list.find("lan-light").unwrap().name, "Local light");
    }
    #[test]
    fn removed_cloud_light_does_not_return_during_sync() {
        let a = account();
        let id = super::super::alexa::light_id(&a.id(), "synthetic-light");
        let mut list = Lights::default();
        merge_alexa(&mut list, &a, rows());
        list.forget(&id).unwrap();
        assert_eq!(merge_alexa(&mut list, &a, rows()), 0);
        assert!(list.find(&id).is_none());
        assert!(list.is_removed(&id));
    }
}

#[tauri::command]
pub async fn lights_alexa_check(attempt: String) -> Result<Option<Connected>, String> {
    blocking(move || super::alexa::check(&attempt)?.map(|(account, rows)| take_alexa(&account, rows)).transpose()).await
}

/// The routines of a signed-in Alexa account, only read.
#[tauri::command]
pub async fn lights_alexa_routines(id: String) -> Result<Vec<super::alexa::Routine>, String> {
    blocking(move || {
        let all = Accounts::load(&Lights::accounts_path()).map_err(|e| e.to_string())?;
        let account = all.find(&id).filter(|a| a.brand == super::alexa::BRAND && !a.folded).ok_or("Connect with Alexa again to see its routines.")?;
        super::alexa::routines(account)
    })
    .await
}

#[tauri::command]
pub async fn lights_alexa_cancel(attempt: String) {
    let _ = tauri::async_runtime::spawn_blocking(move || super::alexa::cancel(&attempt)).await;
}

// ---------- accounts that stay signed in ----------

const WIPRO: &str = "wipro";

/// An account as the page shows it. Never a password.
#[derive(Serialize)]
struct AccountView {
    id: String,
    brand: String,
    login: String,
    label: String,
    /// Where its new lights go.
    room: String,
    folded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    marketplace: Option<String>,
}

/// A signed-in account that could not be brought up to date, and why.
#[derive(Serialize)]
pub struct Behind {
    id: String,
    text: String,
}

/// What syncing every signed-in account brought.
#[derive(Serialize)]
pub struct Synced {
    #[serde(flatten)]
    connected: Connected,
    trouble: Vec<Behind>,
}

fn change_accounts(change: impl FnOnce(&mut Accounts)) -> Result<Accounts, String> {
    let _list = LIST.lock().map_err(|e| e.to_string())?;
    Accounts::update(&Lights::accounts_path(), change).map_err(|e| e.to_string())
}

/// Wipro's request signer while it is in use, and when it last was: it
/// takes seconds to start, so it stays for a minute.
#[cfg(not(target_os = "android"))]
static SIGNER: Mutex<Option<(Arc<kagaz_core::lights::wipro_sidecar::SidecarSigner>, std::time::Instant)>> = Mutex::new(None);

/// Runs with Wipro's request signer, one for all accounts and lights.
#[cfg(not(target_os = "android"))]
fn with_signer<T>(run: impl FnOnce(&dyn wipro::Signer) -> T) -> Result<T, String> {
    use kagaz_core::lights::wipro_sidecar::SidecarSigner;
    use std::time::Instant;
    let hold = || SIGNER.lock().unwrap_or_else(|e| e.into_inner());
    let signer = {
        let mut kept = hold();
        let fresh = kept.is_none();
        if !kept.as_ref().is_some_and(|(s, _)| s.alive()) {
            *kept = None;
            *kept = Some((Arc::new(SidecarSigner::spawn()?), Instant::now()));
        }
        if fresh {
            // Ends it when nothing has needed it for a minute.
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(5));
                let mut kept = hold();
                if kept.take_if(|(s, used)| Arc::strong_count(s) == 1 && used.elapsed() > Duration::from_secs(60)).is_some() || kept.is_none() {
                    return;
                }
            });
        }
        kept.as_ref().map(|(s, _)| s.clone()).ok_or("the Wipro signer did not start up")?
    };
    let done = run(&*signer);
    if let Some((_, used)) = hold().as_mut() {
        *used = Instant::now();
    }
    Ok(done)
}
#[cfg(target_os = "android")]
fn with_signer<T>(run: impl FnOnce(&dyn wipro::Signer) -> T) -> Result<T, String> {
    Ok(run(kagaz_core::lights::wipro_android::signer()?))
}

/// The accounts lights were reached through, each with its sign-in, for as
/// long as Kagaz is open.
static AFAR: Mutex<Option<HashMap<String, Arc<Afar>>>> = Mutex::new(None);

fn afar(account: &str) -> Arc<Afar> {
    AFAR.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).entry(account.into()).or_insert_with(|| Arc::new(Afar::kept_in(kagaz_core::paths::config_dir().join("light-told.toml")))).clone()
}

/// Its sign-in is not to be used any more.
fn forget_afar(account: &str) {
    if let Some(all) = AFAR.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        all.remove(account);
    }
}

fn kept_password(account: &Account) -> Result<String, String> {
    super::wipro_credentials::read(&account.login)?.ok_or_else(|| "Sign in again to keep this account up to date.".into())
}

/// Signs in to one account and folds its lights into Kagaz's lists: new ones
/// go in the account's room, every light's key is refreshed. Shared by the
/// first sign-in and the sync, so both reconcile the same way.
fn import_account(signer: &dyn wipro::Signer, account: &Account, password: &str) -> Result<Connected, String> {
    let mut session = Session::start(signer, &wipro::send, AppIdentity::load()?)?;
    session.login_email(&account.country, &account.login, password)?;
    let mut haul = session.lights()?;
    // take() only uses a light's room when it first adds it.
    if !account.room.is_empty() {
        for l in haul.lights.iter_mut() {
            l.room = account.room.clone();
        }
    }
    take(haul, &account.id())
}

/// Lights with their keys, other devices, and lights without a key.
type Counts = (usize, usize, usize);

/// Every signed-in account in turn. One that fails (offline, its password
/// changed) is told of and does not hold up the others.
fn sync_each(accounts: &[Account], mut import: impl FnMut(&Account) -> Result<Counts, String>) -> (Counts, Vec<Behind>) {
    let (mut all, mut trouble) = ((0, 0, 0), Vec::new());
    for a in accounts {
        match import(a) {
            Ok(c) => all = (all.0 + c.0, all.1 + c.1, all.2 + c.2),
            Err(text) => trouble.push(Behind { id: a.id(), text }),
        }
    }
    (all, trouble)
}

/// The sign-in remembered before Kagaz kept several becomes the first
/// account. The old record goes only once the new one is safely kept.
fn adopt_old_sign_in() {
    let Ok(Some(old)) = super::wipro_credentials::read_old() else { return };
    if super::wipro_credentials::save(&old.email, &old.password).is_err() {
        return;
    }
    if change_accounts(|a| a.sign_in(WIPRO, &old.email, &old.country, &old.room)).is_ok() {
        let _ = super::wipro_credentials::forget_old();
    }
}

/// Signs in with a password the person just typed, brings in the account's
/// lights, and keeps it signed in (where the device can) beside any others.
/// Also how a folded account comes back.
#[tauri::command]
pub async fn lights_wipro_signin(email: String, password: String, country: String, room: String) -> Result<Connected, String> {
    if email.trim().is_empty() || password.is_empty() {
        return Err("Enter your Wipro email and password.".into());
    }
    blocking(move || {
        let country = if country.trim().is_empty() { "91" } else { country.trim() };
        let mut one = Accounts::default();
        one.sign_in(WIPRO, &email, country, &room);
        let account = &one.accounts[0];
        let mut connected = with_signer(|s| import_account(s, account, &password))??;
        forget_afar(&account.id());
        // Best effort: a locked password store must not undo a good import.
        // The next sync then says this account needs signing in again.
        let _ = super::wipro_credentials::save(&account.login, &password);
        change_accounts(|a| a.sign_in(WIPRO, &account.login, &account.country, &account.room))?;
        connected.view = update(|_| Ok(()))?;
        Ok(connected)
    })
    .await
}

/// Brings every signed-in account's lights up to date, with no password
/// prompt. "not-signed-in" when there is none.
#[tauri::command]
pub async fn lights_accounts_sync() -> Result<Synced, String> {
    blocking(|| {
        adopt_old_sign_in();
        let all = Accounts::load(&Lights::accounts_path()).map_err(|e| e.to_string())?;
        let here: Vec<Account> = all.signed_in().cloned().collect();
        if here.is_empty() {
            return Err("not-signed-in".into());
        }
        let ((lights_now, others, keys_missing), trouble) = sync_each(&here, |a| {
            let c = if a.brand == super::alexa::BRAND {
                take_alexa(a, super::alexa::discover(a)?)?
            } else if a.brand == WIPRO {
                let c = with_signer(|signer| import_account(signer, a, &kept_password(a)?))??;
                afar(&a.id()).welcome();
                c
            } else { return Err("This light account provider is not supported.".into()); };
            Ok((c.lights_now, c.others, c.keys_missing))
        });
        Ok(Synced { connected: Connected { view: update(|_| Ok(()))?, lights_now, others, keys_missing }, trouble })
    })
    .await
}

/// Signs out of one account: its password is forgotten, its lights and their
/// keys stay, folded away and still working.
#[tauri::command]
pub async fn lights_account_fold(id: String) -> Result<View, String> {
    blocking(move || {
        let all = Accounts::load(&Lights::accounts_path()).map_err(|e| e.to_string())?;
        let account = all.find(&id).ok_or("That account is not on the list.")?;
        if account.brand == super::alexa::BRAND {
            super::alexa::forget(&account.id())?;
        } else {
            super::wipro_credentials::forget(&account.login)?;
        }
        forget_afar(&id);
        change_accounts(|a| a.fold(&id))?;
        update(|_| Ok(()))
    })
    .await
}

/// Names an account; an empty name shows its email again.
#[tauri::command]
pub fn lights_account_rename(id: String, label: String) -> Result<View, String> {
    change_accounts(|a| a.rename(&id, &label))?;
    update(|_| Ok(()))
}

// ---------- a new light ----------

/// The setup under way, if any. A newer one takes its place; the older one
/// sees that and ends.
static SETUP: Mutex<Option<Setup>> = Mutex::new(None);
/// The sign-in that brought the account's homes, for the setup after it.
static SETUP_LOGIN: Mutex<Option<(String, wipro::Login)>> = Mutex::new(None);

struct Setup {
    stop: Arc<AtomicBool>,
    now: SetupNow,
}

/// How far a setup is.
#[derive(Clone, Serialize)]
#[serde(tag = "stage", rename_all = "lowercase")]
pub enum SetupNow {
    /// Signing in and getting the light's setup code.
    Asking,
    /// Calling the light until it comes.
    Calling,
    /// It came: the lights now in Kagaz, by id.
    Added { ids: Vec<String> },
    /// `why` is "nobody" when no light came in time, else words to show.
    Failed { why: String },
}

fn signed_in_account(id: &str) -> Result<Account, String> {
    let all = Accounts::load(&Lights::accounts_path()).map_err(|e| e.to_string())?;
    let found = all.signed_in().find(|a| a.id() == id && a.brand == WIPRO).cloned();
    found.ok_or_else(|| "Sign in to that account first.".into())
}

/// The homes of an account, for a new light to go in one.
#[tauri::command]
pub async fn lights_setup_homes(account: String) -> Result<Vec<wipro::Home>, String> {
    blocking(move || {
        let a = signed_in_account(&account)?;
        let password = kept_password(&a)?;
        with_signer(|signer| {
            let mut session = Session::start(signer, &wipro::send, AppIdentity::load()?)?;
            session.login_email(&a.country, &a.login, &password)?;
            let homes = session.homes()?;
            *SETUP_LOGIN.lock().map_err(|e| e.to_string())? = session.login().map(|l| (account.clone(), l));
            Ok(homes)
        })?
    })
    .await
}

/// Starts setting up the light that is blinking: it joins this Wi-Fi and
/// this home of the account. The password goes to the light and is not kept.
#[tauri::command]
pub async fn lights_setup_start(account: String, home: String, wifi: String, password: String) -> Result<(), String> {
    let wifi = pair::Wifi { name: wifi, password };
    wifi.check()?;
    let a = signed_in_account(&account)?;
    let stop = Arc::new(AtomicBool::new(false));
    if let Some(old) = SETUP.lock().map_err(|e| e.to_string())?.replace(Setup { stop: stop.clone(), now: SetupNow::Asking }) {
        old.stop.store(true, Ordering::Relaxed);
    }
    std::thread::spawn(move || {
        let end = match with_signer(|signer| set_up(signer, &a, &home, &wifi, &stop)).and_then(|r| r) {
            Ok(Some(ids)) => SetupNow::Added { ids },
            Ok(None) => return, // stopped: nobody looks any more
            Err(why) => SetupNow::Failed { why },
        };
        setup_is(&stop, end);
    });
    Ok(())
}

/// Notes how far this setup is, unless another has taken its place.
fn setup_is(mine: &Arc<AtomicBool>, now: SetupNow) {
    if let Some(s) = SETUP.lock().unwrap_or_else(|e| e.into_inner()).as_mut().filter(|s| Arc::ptr_eq(&s.stop, mine)) {
        s.now = now;
    }
}

fn set_up(signer: &dyn wipro::Signer, a: &Account, home: &str, wifi: &pair::Wifi, stop: &Arc<AtomicBool>) -> Result<Option<Vec<String>>, String> {
    let kept = SETUP_LOGIN.lock().map_err(|e| e.to_string())?.clone().filter(|(id, _)| *id == a.id());
    let identity = AppIdentity::load()?;
    let ahead = kagaz_core::localtime::utc_offset_secs();
    let resumed = match kept {
        Some((_, login)) => {
            let s = Session::resume(signer, &wipro::send, identity.clone(), &login)?;
            s.setup_code(home, ahead).ok().map(|code| (s, code))
        }
        None => None,
    };
    let (session, code) = match resumed {
        Some(both) => both,
        None => {
            let mut s = Session::start(signer, &wipro::send, identity)?;
            s.login_email(&a.country, &a.login, &kept_password(a)?)?;
            let code = s.setup_code(home, ahead)?;
            (s, code)
        }
    };
    setup_is(stop, SetupNow::Calling);
    let came = match pair::run(wifi, &code, &pair::air::send, &|| session.arrived(&code), stop, &std::thread::sleep)? {
        pair::Outcome::Joined(ids) => ids,
        pair::Outcome::Refused(why) => return Err(why),
        pair::Outcome::Nobody => return Err("nobody".into()),
        pair::Outcome::Stopped => return Ok(None),
    };
    // The account's list can be a moment behind.
    for wait in [0, 2, 3, 5] {
        std::thread::sleep(Duration::from_secs(wait));
        let mut haul = session.lights()?;
        haul.lights.retain(|l| came.contains(&l.id));
        if haul.lights.is_empty() {
            continue;
        }
        haul.others = 0;
        haul.lights.iter_mut().for_each(|l| l.room = a.room.clone());
        let ids: Vec<String> = haul.lights.iter().map(|l| l.id.clone()).collect();
        // Setting it up asks for it, also when it was removed once.
        update(|list| {
            ids.iter().filter(|id| list.is_removed(id)).cloned().collect::<Vec<_>>().iter().try_for_each(|id| list.bring_back(id))
        })?;
        take(haul, &a.id())?;
        return Ok(Some(ids));
    }
    Err("The light is in your Wipro account now, but Wipro did not give its key yet. Press Refresh now in a minute.".into())
}

/// How far the setup is; None when there is none.
#[tauri::command]
pub fn lights_setup_check() -> Option<SetupNow> {
    SETUP.lock().ok()?.as_ref().map(|s| s.now.clone())
}

#[tauri::command]
pub fn lights_setup_stop() {
    if let Some(s) = SETUP.lock().unwrap_or_else(|e| e.into_inner()).take() {
        s.stop.store(true, Ordering::Relaxed);
    }
}

/// The Wi-Fi this computer is on.
#[derive(Debug, PartialEq, Serialize)]
pub struct WifiNow {
    name: String,
    /// On the 5 or 6 GHz band, which lights do not hear.
    fast: bool,
}

/// Which Wi-Fi this computer is on, where the system tells.
#[tauri::command]
pub async fn lights_wifi_now() -> Option<WifiNow> {
    tauri::async_runtime::spawn_blocking(wifi_now).await.ok()?
}

#[cfg(target_os = "linux")]
fn wifi_now() -> Option<WifiNow> {
    let out = std::process::Command::new("nmcli").args(["-t", "-f", "ACTIVE,FREQ,SSID", "device", "wifi", "list", "--rescan", "no"]).env("LC_ALL", "C").output().ok()?;
    wifi_in_nmcli(&String::from_utf8_lossy(&out.stdout))
}
#[cfg(windows)]
fn wifi_now() -> Option<WifiNow> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("netsh").args(["wlan", "show", "interfaces"]).creation_flags(0x0800_0000).output().ok()?;
    wifi_in_netsh(&String::from_utf8_lossy(&out.stdout))
}
#[cfg(not(any(target_os = "linux", windows)))]
fn wifi_now() -> Option<WifiNow> {
    None
}

/// `yes:5180 MHz:Name`, with `\:` for a colon in the name.
#[cfg(any(target_os = "linux", test))]
fn wifi_in_nmcli(text: &str) -> Option<WifiNow> {
    let (mhz, name) = text.lines().find_map(|l| l.strip_prefix("yes:"))?.split_once(':')?;
    let (mut plain, mut letters) = (String::new(), name.chars());
    while let Some(c) = letters.next() {
        plain.extend(if c == '\\' { letters.next() } else { Some(c) });
    }
    let mhz: u32 = mhz.split(' ').next()?.parse().ok()?;
    (!plain.is_empty()).then_some(WifiNow { name: plain, fast: mhz >= 5000 })
}

/// `SSID : Name` and `Channel : 36`. Windows translates most of the words,
/// not SSID; without a channel it is taken for one lights hear.
#[cfg(any(windows, test))]
fn wifi_in_netsh(text: &str) -> Option<WifiNow> {
    let value = |k: &str| text.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.trim() == k).map(|(_, v)| v.trim().to_string());
    let name = value("SSID").filter(|n| !n.is_empty())?;
    Some(WifiNow { name, fast: value("Channel").and_then(|c| c.parse::<u32>().ok()).is_some_and(|c| c > 14) })
}

fn slot(id: &str) -> Slot {
    let mut talks = TALKS.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = talks.is_none();
    let s = talks.get_or_insert_with(HashMap::new).entry(id.to_string()).or_default().clone();
    if fresh {
        // Closes what is not in use, and ends with the last of them.
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(5));
            let mut talks = TALKS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(map) = talks.as_mut() {
                map.retain(|_, s| s.try_lock().map_or(true, |t| t.as_ref().is_some_and(|t| t.idle() < IDLE)));
                if map.is_empty() {
                    *talks = None;
                    return;
                }
            }
        });
    }
    s
}

/// Lights that did not answer on this network, and since when: a while of
/// not waiting for them again.
static NOT_HERE: Mutex<Option<HashMap<String, std::time::Instant>>> = Mutex::new(None);

fn not_here<T>(run: impl FnOnce(&mut HashMap<String, std::time::Instant>) -> T) -> T {
    run(NOT_HERE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

/// Whether to pass over this network for now. The page looks at a light
/// again and again: those looks find out that it is back, so a change does
/// not have to wait for that.
fn pass_over(since: Duration, command: &Command) -> bool {
    since < Duration::from_secs(if *command == Command::Read { 60 } else { 90 })
}

/// The signed-in account a light can be reached through, if there is one;
/// else what to say of it.
fn way_afar(id: &str) -> Result<Account, &'static str> {
    const NOT_HERE: &str = "This light is not on this network, or it is switched off at the wall.";
    let list = Lights::load(&Lights::default_path()).map_err(|_| NOT_HERE)?;
    let light = list.find(id).filter(|l| !l.account.is_empty()).ok_or(NOT_HERE)?;
    let all = Accounts::load(&Lights::accounts_path()).map_err(|_| NOT_HERE)?;
    match all.find(&light.account) {
        Some(a) if a.folded => Err("This light is not on this network, or it is switched off at the wall. Sign in to its Wipro account again to control it from anywhere."),
        Some(a) if a.brand == WIPRO => Ok(a.clone()),
        _ => Err(NOT_HERE),
    }
}

/// Tells a light something on this network, or else through its account.
fn reach(id: &str, command: &Command) -> Result<Told, Failed> {
    // Alexa endpoints have no LAN key. Never try Tuya or the Wipro signer
    // for these IDs, even when both accounts are connected.
    if id.starts_with("alexa:") {
        let list = Lights::load(&Lights::default_path()).map_err(Failed::other)?;
        let light = list.find(id).ok_or_else(|| Failed::other("That light is not on the list."))?;
        let all = Accounts::load(&Lights::accounts_path()).map_err(Failed::other)?;
        let account = all.find(&light.account).filter(|a| a.brand == super::alexa::BRAND && !a.folded)
            .ok_or_else(|| Failed::other("Connect with Alexa again to use this light."))?;
        return super::alexa::send(account, id, command).map(|state| Told { state, through: Some("Alexa") }).map_err(Failed::other);
    }
    let way = way_afar(id);
    // A light in a show is here.
    let skip = way.is_ok() && !show_now().is_some_and(|m| m.has(id)) && not_here(|n| n.get(id).is_some_and(|t| pass_over(t.elapsed(), command)));
    let trouble = if skip {
        Trouble::Away
    } else {
        match tell(id, command) {
            Ok(state) => {
                not_here(|n| n.remove(id));
                return Ok(Told { state, through: None });
            }
            // At another place its address can be another light's.
            Err(e @ (Trouble::Away | Trouble::WrongKey)) => e,
            Err(e) => return Err(Failed::other(e)),
        }
    };
    let account = match (way, &trouble) {
        (Ok(a), _) => a,
        (Err(_), Trouble::WrongKey) => return Err(Failed { why: "key", text: trouble.to_string() }),
        (Err(text), _) => return Err(Failed { why: "away", text: text.into() }),
    };
    if !skip {
        not_here(|n| n.insert(id.into(), std::time::Instant::now()));
    }
    let state = tell_afar(&account, id, command)?;
    Ok(Told { state, through: Some("Wipro") })
}

/// Does something at an account's server; an error of its own says why it
/// did not come to that.
fn at_door<T>(account: &Account, send: wipro::Send<'_>, run: impl FnOnce(&Afar, &Door<'_>) -> T) -> Result<T, String> {
    let sign_in = |s: &mut Session<'_>| s.login_email(&account.country, &account.login, &kept_password(account)?);
    let identity = AppIdentity::load()?;
    with_signer(|signer| run(&afar(&account.id()), &Door { signer, send, identity, sign_in: &sign_in }))
}

/// A light of a show that is not on this network.
struct FarLight {
    account: Account,
    id: String,
}

impl lights::Far for FarLight {
    fn elsewhere(&self) -> bool {
        not_here(|n| n.contains_key(&self.id))
    }
    fn read(&self) -> Result<Points, Trouble> {
        at_door(&self.account, &wipro::send, |afar, door| afar.points(door, &self.id)).unwrap_or_else(|e| Err(Trouble::Other(e)))
    }
    fn news(&self, since: Duration) -> Points {
        afar(&self.account.id()).news(&self.id, since)
    }
    fn tell(&self, points: &Points) -> Result<(), Trouble> {
        at_door(&self.account, &wipro::send_on, |afar, door| afar.show(door, &self.id, points)).unwrap_or_else(|e| Err(Trouble::Other(e)))
    }
    fn pace(&self) -> Duration {
        afar(&self.account.id()).pace()
    }
}

/// Tells a light something through its account.
fn tell_afar(account: &Account, id: &str, command: &Command) -> Result<State, Failed> {
    match at_door(account, &wipro::send, |afar, door| afar.send(door, id, command)) {
        Ok(Ok(state)) => {
            chosen(id, command);
            Ok(state)
        }
        Ok(Err(Trouble::Away)) => Err(Failed { why: "offline", text: "This light is not on this network, and Wipro cannot reach it either. Is it switched on at the wall, and is its Wi-Fi working?".into() }),
        Ok(Err(e)) => Err(not_through(&e.to_string())),
        Err(e) => Err(not_through(&e)),
    }
}

fn not_through(e: &str) -> Failed {
    Failed { why: "away", text: format!("This light is not on this network, and could not be reached through your Wipro account: {e}") }
}

/// A light was told something: from now on it is to be so, and not as it was
/// before a show that was cut off.
fn chosen(id: &str, command: &Command) {
    if matches!(command, Command::Read | Command::Keep(_)) {
        return;
    }
    Looks::default_place().forget(id);
    // Nor is it in its mode any more, unless that is who told it.
    if !matches!(command, Command::Look(_) | Command::Daylight { .. }) {
        modes::left(id);
    }
}

/// Tells a light something, on this network only.
fn tell(id: &str, command: &Command) -> Result<State, Trouble> {
    let other = |e: String| Trouble::Other(e);
    let (light, key) = {
        let _list = LIST.lock().map_err(|e| other(e.to_string()))?;
        let list = Lights::load(&Lights::default_path()).map_err(|e| other(e.to_string()))?;
        let keys = Keys::load(&Keys::default_path()).map_err(|e| other(e.to_string()))?;
        let light = list.find(id).cloned().ok_or_else(|| other(StoreError::Unknown.to_string()))?;
        (light, keys.get(id).ok_or(Trouble::WrongKey)?)
    };
    // A light in a show has its one connection taken. Looking at it waits;
    // changing it takes it out of the show first.
    if let Some(m) = show_now().filter(|m| m.has(id)) {
        if let (Command::Read, Some(s)) = (command, &light.last_state) {
            return Ok(s.clone());
        }
        // The next colour of a mode's light does not take it out.
        if matches!(command, Command::Look(s) if s.on.is_none()) || matches!(command, Command::Keep(_)) {
            return Err(other("this light is in a show".into()));
        }
        m.release(id);
    }
    let slot = slot(id);
    let mut talk = slot.lock().unwrap_or_else(|e| e.into_inner());
    // Someone changed it while its mode waited here: that is what counts.
    if matches!(command, Command::Look(_)) && !modes::has(id) {
        return Err(other("this light was changed meanwhile".into()));
    }
    // A kept connection may have been closed by the light meanwhile: then
    // once more on a new one.
    if let Some(t) = talk.as_mut() {
        match t.send(command) {
            Err(Trouble::Away | Trouble::WrongKey) => *talk = None,
            done => {
                if done.is_ok() {
                    chosen(id, command);
                    met(&light, t);
                }
                return done;
            }
        }
    }
    let mut t = Talk::open(&light, &key)?;
    let state = t.send(command)?;
    chosen(id, command);
    met(&light, &t);
    *talk = Some(t);
    Ok(state)
}

/// What it said here is what counts later on another network, where its
/// account may list it as it was long before.
fn met(light: &lights::Light, talk: &Talk) {
    if let (false, Some(points)) = (light.account.is_empty(), talk.points()) {
        afar(&light.account).met(&light.id, points);
    }
}

// ---------- shows: music and theatre ----------

/// Lights that move with the sound, or with a film.
enum Show {
    Music(Music),
    Theatre(Theatre),
}

impl Show {
    fn has(&self, id: &str) -> bool {
        match self {
            Show::Music(m) => m.has(id),
            Show::Theatre(t) => t.has(id),
        }
    }
    fn over(&self) -> bool {
        match self {
            Show::Music(m) => m.over(),
            Show::Theatre(t) => t.over(),
        }
    }
    fn ended(&self) -> bool {
        match self {
            Show::Music(m) => m.ended(),
            Show::Theatre(t) => t.ended(),
        }
    }
    fn release(&self, id: &str) {
        match self {
            Show::Music(m) => m.release(id),
            Show::Theatre(t) => t.release(id),
        }
    }
    fn stop(&self, wait: Duration) -> Vec<(String, State)> {
        match self {
            Show::Music(m) => m.stop(wait),
            Show::Theatre(t) => t.stop(wait),
        }
    }
    fn lights(&self) -> Vec<(String, Standing)> {
        match self {
            Show::Music(m) => m.doing().lights,
            Show::Theatre(t) => t.doing().lights,
        }
    }
}

fn show_now() -> Option<Arc<Show>> {
    SHOW.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Which shows this device can do, and what the one that is on does.
#[derive(Default, Serialize)]
pub struct Shows {
    music_can: bool,
    /// What it can listen to here, the one to offer first at the front.
    music_from: Vec<Source>,
    music: Option<music::Doing>,
    theatre_can: bool,
    theatre: Option<theatre::Doing>,
    /// It has ended, but these lights are not back as they were yet.
    returning: Vec<String>,
    /// Why it ended by itself, told until it is over.
    why: Option<String>,
}

/// A phone hears any music with its microphone, and its own sound only after
/// Android's question each time; a computer hears itself without one.
fn music_from() -> Vec<Source> {
    #[cfg(target_os = "android")]
    return if super::hearing::own() { vec![Source::Microphone, Source::Computer] } else { vec![Source::Microphone] };
    #[cfg(not(target_os = "android"))]
    if music::available() {
        vec![Source::Computer, Source::Microphone]
    } else {
        Vec::new()
    }
}

#[tauri::command]
pub fn lights_shows() -> Shows {
    let from = music_from();
    let mut out = Shows { music_can: !from.is_empty(), music_from: from, theatre_can: theatre::available(), ..Shows::default() };
    let mut show = SHOW.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = show.clone() {
        out.why = match &*s {
            Show::Music(m) => m.why(),
            Show::Theatre(t) => t.why(),
        };
        if s.over() {
            *show = None;
        } else if s.ended() {
            out.returning = s.lights().into_iter().map(|l| l.0).filter(|id| s.has(id)).collect();
        } else {
            match &*s {
                Show::Music(m) => out.music = Some(m.doing()),
                Show::Theatre(t) => out.theatre = Some(t.doing()),
            }
        }
    }
    drop(show);
    out.returning.extend(RETURNING.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned());
    out
}

/// The lights being put back that a show cut off left behind.
static RETURNING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// How many more times those out of reach are tried, one a minute: after
/// Kagaz starts, and after a show. Then not until the next of these.
static TRIES: AtomicU32 = AtomicU32::new(10);

/// Puts those back, if it is time for a try.
fn bring_back() {
    if TRIES.fetch_sub(1, Ordering::Relaxed) == 0 {
        TRIES.store(0, Ordering::Relaxed);
        return;
    }
    // A light of the show that is on now has one kept too.
    let ids: Vec<String> = Looks::default_place().waiting().into_iter().filter(|id| !show_now().is_some_and(|m| m.has(id))).collect();
    if ids.is_empty() {
        return;
    }
    let each: Vec<_> = places(&ids.iter().collect::<Vec<_>>()).unwrap_or_default().into_values().collect();
    RETURNING.lock().unwrap_or_else(|e| e.into_inner()).extend(each.iter().map(|p| p.id.clone()));
    for p in each {
        std::thread::spawn(move || {
            // Whoever wants the light meanwhile waits here.
            let slot = slot(&p.id);
            let mut talk = slot.lock().unwrap_or_else(|e| e.into_inner());
            if !show_now().is_some_and(|m| m.has(&p.id)) {
                *talk = None; // many lights take one connection only
                if let Ok(Some(state)) = Looks::default_place().put_back(&p) {
                    let _list = LIST.lock();
                    let _ = Lights::update(&Lights::default_path(), |l| {
                        l.note_state(&p.id, &state);
                        Ok(())
                    });
                }
            }
            RETURNING.lock().unwrap_or_else(|e| e.into_inner()).retain(|id| *id != p.id);
        });
    }
}

/// The listed lights Kagaz has the keys of, by where they are.
fn places(ids: &[&String]) -> Result<HashMap<String, lights::Place>, String> {
    let list = Lights::load(&Lights::default_path()).map_err(|e| e.to_string())?;
    let keys = Keys::load(&Keys::default_path()).map_err(|e| e.to_string())?;
    let far = |id: &str| -> Option<Arc<dyn lights::Far>> { Some(Arc::new(FarLight { account: way_afar(id).ok()?, id: id.into() })) };
    let of = |id: &&String| {
        let (l, key) = list.find(id).zip(keys.get(id))?;
        Some((l.id.clone(), lights::Place { id: l.id.clone(), address: l.address.clone(), version: l.version.clone(), key, far: far(&l.id) }))
    };
    Ok(ids.iter().filter_map(of).collect())
}

/// Many lights take one connection only: the kept ones make way, and one
/// that is just being put back is let finish.
fn make_way(places: &HashMap<String, lights::Place>) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && RETURNING.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|id| places.contains_key(id)) {
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Some(talks) = TALKS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        talks.retain(|id, _| !places.contains_key(id));
    }
}

/// Takes the place of the show that is on, if one is.
fn put_on(start: impl FnOnce() -> Result<Show, String>) -> Result<Shows, String> {
    end_show(Duration::from_secs(8));
    let show = start()?;
    *SHOW.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(show));
    Ok(lights_shows())
}

/// The hues and the brightness a look shows.
#[tauri::command]
pub fn lights_music_scale(look: Look) -> music::Scale {
    look.scale()
}

/// The lights of one room to take part, and how they look.
#[derive(Deserialize)]
pub struct MusicRoom {
    room: String,
    ids: Vec<String>,
    look: Look,
}

/// Starts it, or changes who takes part and how while it goes on: the
/// rooms that stay do so without a break. A phone may ask the person first;
/// what is on goes on until they have answered.
#[tauri::command]
pub async fn lights_music_set(app: tauri::AppHandle, source: Source, rooms: Vec<MusicRoom>) -> Result<Shows, String> {
    blocking(move || {
        let places = places(&rooms.iter().flat_map(|r| &r.ids).collect::<Vec<_>>())?;
        let parts = || -> Vec<music::Part> {
            let of = |r: &MusicRoom, id: &String| Some(music::Part { room: r.room.clone(), look: r.look, light: places.get(id)?.clone() });
            rooms.iter().flat_map(|r| r.ids.iter().filter_map(move |id| of(r, id))).collect()
        };
        if let Some(Show::Music(m)) = show_now().as_deref() {
            if !m.ended() && m.source() == source {
                make_way(&places);
                if m.set(parts())? {
                    return Ok(lights_shows());
                }
            }
        }
        if places.is_empty() {
            return Err("choose at least one light".into());
        }
        #[cfg(target_os = "android")]
        {
            let _asking = ASKING.try_lock().map_err(|_| "your phone is still asking; answer it first")?;
            let (sound, listening) = super::hearing::listen(&app, source)?;
            make_way(&places);
            put_on(|| Ok(Show::Music(Music::start_with(parts(), source, sound, listening, Some(Looks::default_place()))?)))
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = app;
            make_way(&places);
            put_on(|| Ok(Show::Music(Music::start(parts(), source, Some(Looks::default_place()))?)))
        }
    })
    .await
}

/// The least and most brightness of a look, in percent.
#[tauri::command]
pub fn lights_theatre_range(look: theatre::Look) -> (u8, u8) {
    look.range()
}

/// The lights of one room to take part, which side of the picture each
/// shows, and how they look.
#[derive(Deserialize)]
pub struct TheatreRoom {
    room: String,
    lights: Vec<(String, Side)>,
    look: theatre::Look,
}

/// As `lights_music_set`. To start it the desktop asks the person which
/// screen or window to share; what is on goes on until they have chosen.
#[tauri::command]
pub async fn lights_theatre_set(rooms: Vec<TheatreRoom>) -> Result<Shows, String> {
    blocking(move || {
        let places = places(&rooms.iter().flat_map(|r| r.lights.iter().map(|l| &l.0)).collect::<Vec<_>>())?;
        let parts = || -> Vec<theatre::Part> {
            let of = |r: &TheatreRoom, (id, side): &(String, Side)| Some(theatre::Part { room: r.room.clone(), look: r.look, side: *side, light: places.get(id)?.clone() });
            rooms.iter().flat_map(|r| r.lights.iter().filter_map(move |l| of(r, l))).collect()
        };
        if let Some(Show::Theatre(t)) = show_now().as_deref() {
            if !t.ended() {
                make_way(&places);
                if t.set(parts())? {
                    return Ok(lights_shows());
                }
            }
        }
        if places.is_empty() {
            return Err("choose at least one light".into());
        }
        let _asking = ASKING.try_lock().map_err(|_| "your desktop is still asking which screen to share")?;
        let pictures = theatre::screen()?;
        make_way(&places);
        put_on(|| Ok(Show::Theatre(Theatre::start(parts(), pictures, Some(Looks::default_place()))?)))
    })
    .await
}

/// The list as it then is, and the lights still on their way back.
#[derive(Serialize)]
pub struct Stopped {
    #[serde(flatten)]
    view: View,
    returning: Vec<String>,
}

#[tauri::command]
pub async fn lights_show_stop() -> Result<Stopped, String> {
    blocking(|| {
        end_show(Duration::from_secs(6));
        Ok(Stopped { view: lights_saved()?, returning: lights_shows().returning })
    })
    .await
}

/// Every light is put back as it was. One that does not answer within
/// `wait` goes on being tried for a while, unless Kagaz closes.
pub fn end_show(wait: Duration) {
    let Some(m) = show_now() else { return };
    let after = m.stop(wait);
    TRIES.store(10, Ordering::Relaxed);
    if m.over() {
        SHOW.lock().unwrap_or_else(|e| e.into_inner()).take_if(|now| Arc::ptr_eq(now, &m));
    }
    let _list = LIST.lock();
    let _ = Lights::update(&Lights::default_path(), |l| {
        for (id, s) in &after {
            l.note_state(id, s);
        }
        Ok(())
    });
}

/// Tells a listed light something (or asks, with `read`); how it is then.
#[tauri::command]
pub async fn light_send(id: String, command: Command) -> Result<Told, Failed> {
    blocking(move || {
        let r = tell_by_hand(&id, &command);
        if let Ok(t) = &r {
            let _list = LIST.lock().map_err(|e| e.to_string())?;
            let _ = Lights::update(&Lights::default_path(), |l| {
                l.note_state(&id, &t.state);
                Ok(())
            });
        }
        Ok(r)
    })
    .await
    .unwrap_or_else(|e| Err(Failed::other(e)))
}

#[tauri::command]
pub fn light_rename(id: String, name: String) -> Result<View, String> {
    update(|l| l.rename(&id, &name))
}

#[tauri::command]
pub fn light_set_room(id: String, room: String) -> Result<View, String> {
    update(|l| l.set_room(&id, &room))
}

/// Takes the light off the list, and its key with it.
#[tauri::command]
pub fn light_forget(id: String) -> Result<View, String> {
    if let Some(m) = show_now() {
        m.release(&id);
    }
    daylight_change(|d| d.lights.retain(|l| l != &id))?;
    modes::forget(&id)?;
    {
        let _list = LIST.lock().map_err(|e| e.to_string())?;
        let at = Keys::default_path();
        let mut keys = Keys::load(&at).map_err(|e| e.to_string())?;
        keys.forget(&id);
        Looks::default_place().forget(&id);
        keys.save(&at).map_err(|e| e.to_string())?;
    }
    update(|l| l.forget(&id))
}

/// Puts a light the person removed back on the list; the sync the page asks
/// for next brings its key.
#[tauri::command]
pub fn light_bring_back(id: String) -> Result<View, String> {
    update(|l| l.bring_back(&id))
}

// ---------- schedules ----------

/// The fire second each schedule last ran, so a schedule runs once even
/// though the engine ticks more than once inside its window.
static FIRED: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);

/// The home's latitude and longitude, for sunrise and sunset, if set.
fn location() -> Option<(f64, f64)> {
    let lat = kagaz_core::paths::setting("lights_lat")?.parse().ok()?;
    let lon = kagaz_core::paths::setting("lights_lon")?.parse().ok()?;
    Some((lat, lon))
}

#[derive(Serialize)]
pub struct Place {
    lat: f64,
    lon: f64,
}

#[tauri::command]
pub fn lights_location() -> Option<Place> {
    location().map(|(lat, lon)| Place { lat, lon })
}

#[tauri::command]
pub fn lights_location_set(lat: f64, lon: f64) -> Result<(), String> {
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return Err("that is not a place on Earth".into());
    }
    let put = |k: &str, v: f64| kagaz_core::paths::set_setting(k, Some(&format!("{v:.5}"))).map_err(|e| e.to_string());
    put("lights_lat", lat)?;
    put("lights_lon", lon)
}

#[tauri::command]
pub fn light_schedules() -> Result<Vec<Schedule>, String> {
    Ok(Schedules::load(&Schedules::default_path()).map_err(|e| e.to_string())?.list)
}

/// Keeps a schedule tidy and within range before it is saved.
fn tidy(mut s: Schedule) -> Result<Schedule, String> {
    if s.id.trim().is_empty() {
        s.id = uuid::Uuid::new_v4().to_string();
    }
    s.name = s.name.trim().into();
    s.days &= 0x7f;
    if let When::Clock { minute } = &mut s.when {
        if *minute >= 1440 {
            return Err("that is not a time of day".into());
        }
    }
    if let Some(b) = &mut s.scene.brightness {
        *b = (*b).clamp(1, 100);
    }
    if let Some(w) = &mut s.scene.white {
        *w = (*w).min(100);
    }
    if let Some(c) = &mut s.scene.colour {
        c.hue %= 360;
        c.strength = c.strength.min(100);
    }
    // A sun schedule needs the home's place.
    if !matches!(s.when, When::Clock { .. }) && location().is_none() {
        return Err("set where you are first, so Kagaz knows your sunrise and sunset".into());
    }
    Ok(s)
}

#[tauri::command]
pub fn light_schedule_set(schedule: Schedule) -> Result<Vec<Schedule>, String> {
    let s = tidy(schedule)?;
    let _list = LIST.lock().map_err(|e| e.to_string())?;
    let path = Schedules::default_path();
    let mut all = Schedules::load(&path).map_err(|e| e.to_string())?;
    all.put(s);
    all.save(&path).map_err(|e| e.to_string())?;
    Ok(all.list)
}

#[tauri::command]
pub fn light_schedule_remove(id: String) -> Result<Vec<Schedule>, String> {
    let _list = LIST.lock().map_err(|e| e.to_string())?;
    let path = Schedules::default_path();
    let mut all = Schedules::load(&path).map_err(|e| e.to_string())?;
    all.remove(&id);
    all.save(&path).map_err(|e| e.to_string())?;
    Ok(all.list)
}

/// The light ids a schedule acts on, by its target.
fn targets(list: &Lights, schedule: &Schedule) -> Vec<String> {
    match &schedule.target {
        Target::Light(id) => list.find(id).map(|l| l.id.clone()).into_iter().collect(),
        Target::Room(room) => super::places::at_place(list, &schedule.place, room),
    }
}

/// Puts a schedule's scene on its lights, all at the same time, so one out
/// of reach does not hold up the others; it is passed over.
fn apply(schedule: &Schedule) {
    let Ok(list) = Lights::load(&Lights::default_path()) else { return };
    let commands = schedule.scene.commands();
    std::thread::scope(|s| {
        for id in targets(&list, schedule) {
            let commands = &commands;
            s.spawn(move || apply_one(&id, commands));
        }
    });
}

/// One light's part of it, one order at a time: here, or through its account.
fn apply_one(id: &str, commands: &[Command]) {
    let say = |c: &Command| reach(id, c).ok().map(|t| t.state);
    let follow = followed(id);
    let mut follow = follow.as_ref().map(|f| f.lock().unwrap_or_else(|e| e.into_inner()));
    let mut last = None;
    for c in commands {
        last = say(c);
        if last.is_none() {
            return;
        }
    }
    // A schedule's own shade counts as someone's change.
    if let Some(f) = follow.as_deref_mut() {
        last = by_hand(id, commands.last().unwrap_or(&Command::Read), f, say).or(last);
    }
    if let Some(s) = last {
        let _list = LIST.lock();
        let _ = Lights::update(&Lights::default_path(), |l| {
            l.note_state(id, &s);
            Ok(())
        });
    }
}

/// One pass: the schedules due now are applied. The engine calls this on a
/// timer; nothing is sent unless a schedule the person set has come due.
fn run_due(app: &AppHandle) {
    let all = Schedules::load(&Schedules::default_path()).unwrap_or_default();
    if all.list.is_empty() {
        return;
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let offset = kagaz_core::localtime::utc_offset_secs();
    // Without a place, sunrise and sunset cannot be found, so only clock
    // schedules are considered.
    let place = location();
    let list: Vec<Schedule> = match place {
        Some(_) => all.list,
        None => all.list.into_iter().filter(|s| matches!(s.when, When::Clock { .. })).collect(),
    };
    let (lat, lon) = place.unwrap_or((0.0, 0.0));
    let due = {
        let mut fired = FIRED.lock().unwrap_or_else(|e| e.into_inner());
        schedule::due(&list, now, offset, lat, lon, fired.get_or_insert_with(HashMap::new))
    };
    if due.is_empty() {
        return;
    }
    for d in &due {
        apply(&d.schedule);
    }
    // The page refreshes its lights and "last run" from this.
    let _ = app.emit("lights-schedule-ran", due.len());
}

/// Starts the schedule engine: a quiet timer that fires due schedules, and
/// moves the lights that follow the sun, while Kagaz is open. It does
/// nothing until the person has set one of them.
pub fn start_schedules(app: AppHandle) {
    std::thread::spawn(move || loop {
        bring_back();
        modes::tend();
        run_due(&app);
        follow_all(&app);
        std::thread::sleep(Duration::from_secs(60));
    });
}

// ---------- daylight ----------

/// What is known of each light that follows the sun. Whoever tells such a
/// light something holds its lock, so a change by hand and the timer's do
/// not cross.
static FOLLOWS: Mutex<Option<HashMap<String, Arc<Mutex<Follow>>>>> = Mutex::new(None);

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn day_at(now: i64, bedtime: u16) -> Option<Day> {
    let (lat, lon) = location()?;
    Some(Day::around(now, kagaz_core::localtime::utc_offset_secs(), lat, lon, bedtime))
}

/// What was chosen, if it is on: with the day it is, and the moment.
fn daylight_on() -> Option<(Daylight, Day, i64)> {
    let d = Daylight::load(&Daylight::default_path()).ok().filter(|d| d.on && !d.lights.is_empty())?;
    let now = unix_now();
    let day = day_at(now, d.bedtime)?;
    Some((d, day, now))
}

/// Load, change, save in one go.
fn daylight_change(change: impl FnOnce(&mut Daylight)) -> Result<Daylight, String> {
    let _list = LIST.lock().map_err(|e| e.to_string())?;
    let at = Daylight::default_path();
    let old = Daylight::load(&at).map_err(|e| e.to_string())?;
    let mut new = old.clone();
    change(&mut new);
    let new = new.tidy();
    if new != old {
        new.save(&at).map_err(|e| e.to_string())?;
    }
    Ok(new)
}

fn followed(id: &str) -> Option<Arc<Mutex<Follow>>> {
    daylight_on().filter(|(d, ..)| d.follows(id))?;
    Some(FOLLOWS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).entry(id.into()).or_default().clone())
}

/// A light was told `command` by someone, not by the timer. Its own change
/// is kept as long as was chosen; switched on, it takes the tone of now.
/// `say` tells it, the way it was told `command`.
fn by_hand<T>(id: &str, command: &Command, f: &mut Follow, say: impl FnOnce(&Command) -> Option<T>) -> Option<T> {
    let (d, day, now) = daylight_on()?;
    f.lost();
    let paused = |until: Option<i64>| {
        let _ = daylight_change(|d| {
            match until {
                Some(t) => d.paused.insert(id.into(), t),
                None => d.paused.remove(id),
            };
        });
    };
    match command {
        Command::Read | Command::Daylight { .. } | Command::Look(_) | Command::Keep(_) => None,
        Command::Power(false) => {
            paused(None);
            None
        }
        Command::Power(true) => {
            paused(None);
            let tone = day.tone(now, d.most, d.least);
            let s = say(&Command::Daylight { tone, wake: false })?;
            f.told(tone);
            Some(s)
        }
        _ => {
            paused(Some(d.until(now, &day)));
            None
        }
    }
}

fn tell_by_hand(id: &str, command: &Command) -> Result<Told, Failed> {
    let follow = if *command == Command::Read { None } else { followed(id) };
    let Some(follow) = follow else { return reach(id, command) };
    let mut f = follow.lock().unwrap_or_else(|e| e.into_inner());
    let t = reach(id, command)?;
    Ok(by_hand(id, command, &mut f, |c| reach(id, c).ok()).unwrap_or(t))
}

/// When each light that follows was last looked at through its account.
static LOOKED_AFAR: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);

/// Whether it is time for that again, and notes it. Every five minutes will
/// do for lights nobody here sees, and all at once: Wipro's signer takes
/// seconds to start. Short enough for a sunrise (`daylight::DAWN`).
fn look_afar(looked: &mut HashMap<String, i64>, id: &str, now: i64) -> bool {
    let turn = now.div_euclid(300);
    looked.insert(id.into(), turn) != Some(turn)
}

/// One look at one light that follows. Whether it is another now.
fn follow_one(id: &str, d: &Daylight, day: &Day, now: i64) -> bool {
    let Some(follow) = followed(id) else { return false };
    let mut f = follow.lock().unwrap_or_else(|e| e.into_inner());
    // In a mode it keeps that. A show puts it back as it was before, which
    // may be hours ago.
    if modes::has(id) || show_now().is_some_and(|m| m.has(id)) || RETURNING.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|r| r == id) {
        f.lost();
        return false;
    }
    // Here is tried each time, so a light that is back is soon noticed.
    let (s, account) = match (tell(id, &Command::Read), way_afar(id)) {
        (Ok(s), _) => (s, None),
        (Err(Trouble::Away | Trouble::WrongKey), Ok(account)) => {
            if !look_afar(LOOKED_AFAR.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new), id, now) {
                return false;
            }
            match tell_afar(&account, id, &Command::Read) {
                Ok(s) => (s, Some(account)),
                Err(e) => {
                    // Without internet for a moment, nothing is forgotten.
                    if e.why == "offline" {
                        f.lost();
                    }
                    return false;
                }
            }
        }
        _ => {
            f.lost();
            return false;
        }
    };
    let say = |c: &Command| match &account {
        Some(a) => tell_afar(a, id, c).ok(),
        None => tell(id, c).ok(),
    };
    let paused = d.paused.contains_key(id);
    let (what, over) = f.next(&s, now, day, d, paused);
    if over && paused {
        let _ = daylight_change(|d| {
            d.paused.remove(id);
        });
    }
    let (tone, wake) = match what {
        Do::Nothing => return over && paused,
        Do::Pause => {
            let until = d.until(now, day);
            let _ = daylight_change(|d| {
                d.paused.insert(id.into(), until);
            });
            return true;
        }
        Do::Set(t) => (t, false),
        Do::Wake(t) => (t, true),
    };
    // Far from where it is, it goes there over some seconds; through the
    // account in one go.
    for i in 1..12 {
        let Some(t) = tone.from(&s, i as f64 / 12.0).filter(|_| !wake && account.is_none()) else { break };
        if say(&Command::Daylight { tone: t, wake }).is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let Some(s) = say(&Command::Daylight { tone, wake }) else {
        f.lost();
        return false;
    };
    f.told(tone);
    let _list = LIST.lock();
    let _ = Lights::update(&Lights::default_path(), |l| {
        l.note_state(id, &s);
        Ok(())
    });
    true
}

/// One pass over the lights that follow the sun, each on its own, so one
/// out of reach does not keep the others waiting.
fn follow_all(app: &AppHandle) {
    let Some((mut d, day, now)) = daylight_on() else { return };
    let ended = d.paused.values().any(|t| *t <= now);
    if ended {
        d = match daylight_change(|d| d.paused.retain(|_, t| *t > now)) {
            Ok(d) => d,
            Err(_) => return,
        };
    }
    let known = match (Lights::load(&Lights::default_path()), Keys::load(&Keys::default_path())) {
        (Ok(l), Ok(k)) => d.lights.iter().filter(|id| l.find(id).is_some() && k.get(id).is_some()).cloned().collect::<Vec<_>>(),
        _ => return,
    };
    let changed = std::thread::scope(|s| {
        let each: Vec<_> = known.iter().map(|id| s.spawn(|| follow_one(id, &d, &day, now))).collect();
        each.into_iter().map(|t| t.join().unwrap_or(false)).fold(ended, |a, b| a | b)
    });
    if changed {
        let _ = app.emit("lights-daylight", ());
    }
}

/// The same at once, as something was just chosen: lights reached through
/// their account do not wait for their turn either.
fn follow_now(app: AppHandle) {
    *LOOKED_AFAR.lock().unwrap_or_else(|e| e.into_inner()) = None;
    std::thread::spawn(move || follow_all(&app));
}

/// What was chosen and how the day looks with it.
#[derive(Serialize)]
pub struct DaylightView {
    /// Whether this device can: it has to stay open for it.
    can: bool,
    set: Daylight,
    now: Option<Tone>,
    /// Today's, in minutes since local midnight.
    sunrise: Option<i64>,
    sunset: Option<i64>,
    /// Today from midnight to midnight, a tone each quarter of an hour.
    curve: Vec<Tone>,
}

fn daylight_view(set: Daylight) -> DaylightView {
    let now = unix_now();
    let offset = kagaz_core::localtime::utc_offset_secs();
    let midnight = (now + offset).div_euclid(86400) * 86400 - offset;
    let at = |t: i64| Some((day_at(t, set.bedtime)?, t));
    let tone = |t: i64| at(t).map(|(d, t)| d.tone(t, set.most, set.least));
    let noon = at(midnight + 12 * 3600).map(|(d, _)| d);
    let minutes = |t: i64| (t - midnight) / 60;
    DaylightView {
        can: cfg!(not(mobile)),
        now: tone(now),
        sunrise: noon.map(|d| minutes(d.sunrise)),
        sunset: noon.map(|d| minutes(d.sunset)),
        curve: (0..96).filter_map(|q| tone(midnight + q * 900)).collect(),
        set,
    }
}

#[tauri::command]
pub fn lights_daylight() -> Result<DaylightView, String> {
    Ok(daylight_view(Daylight::load(&Daylight::default_path()).map_err(|e| e.to_string())?))
}

/// How the day would look with it; nothing is kept.
#[tauri::command]
pub fn lights_daylight_look(daylight: Daylight) -> DaylightView {
    daylight_view(daylight.tidy())
}

#[tauri::command]
pub async fn lights_daylight_set(app: AppHandle, daylight: Daylight) -> Result<DaylightView, String> {
    blocking(move || {
        if daylight.on && location().is_none() {
            return Err("set where you are first, so Kagaz knows your sunrise and sunset".into());
        }
        // Who is paused is not the page's to say.
        let d = daylight_change(|d| *d = Daylight { paused: std::mem::take(&mut d.paused), ..daylight })?;
        follow_now(app);
        Ok(daylight_view(d))
    })
    .await
}

/// Ends a light's pause: it goes on with the sun now.
#[tauri::command]
pub async fn light_daylight_resume(app: AppHandle, id: String) -> Result<DaylightView, String> {
    blocking(move || {
        let d = daylight_change(|d| {
            d.paused.remove(&id);
        })?;
        follow_now(app);
        Ok(daylight_view(d))
    })
    .await
}

#[cfg(test)]
mod tests {
    use base64::Engine;

    /// Only in a build that carries the helper: it unpacks (into
    /// `XDG_CACHE_HOME`), starts with its own Java, and signs.
    #[cfg(wipro_helper)]
    #[test]
    #[ignore = "unpacks and runs the Wipro helper"]
    fn the_helper_this_build_carries_signs() {
        use kagaz_core::lights::{wipro::{AppIdentity, Signer}, wipro_sidecar::{carry, SidecarSigner}};
        carry(env!("KAGAZ_WIPRO_HELPER_NAME"), include_bytes!(env!("KAGAZ_WIPRO_HELPER_FILE")));
        let s = SidecarSigner::spawn().unwrap();
        assert_eq!(s.ch_key().unwrap().len(), 8);
        assert_eq!(s.sign("a=example||time=1700000000||v=1.0").unwrap().len(), 64);
        assert!(AppIdentity::load().is_ok());
    }

    #[test]
    fn lights_elsewhere_are_looked_at_together_every_five_minutes() {
        let mut looked = Default::default();
        // A pass a minute, a little late each time, over two lights.
        let turns: Vec<(i64, bool, bool)> = (0..20).map(|m| 1_798_588_890 + m * 63).map(|t| (t, super::look_afar(&mut looked, "a", t), super::look_afar(&mut looked, "b", t))).collect();
        assert!(turns.iter().all(|(_, a, b)| a == b), "all in the same pass, so one look at the account serves them");
        let at: Vec<i64> = turns.iter().filter(|t| t.1).map(|t| t.0).collect();
        assert_eq!(at.len(), 5);
        assert!(at.windows(2).skip(1).all(|w| (240..=364).contains(&(w[1] - w[0]))), "{at:?}");
        // So one falls within ten minutes of any sunrise.
    }

    #[test]
    fn the_wifi_this_computer_is_on_is_read() {
        let now = |name: &str, fast| Some(super::WifiNow { name: name.into(), fast });
        assert_eq!(super::wifi_in_nmcli("no:2412 MHz:Next Door\nyes:5180 MHz:Example\\: Net\n"), now("Example: Net", true));
        assert_eq!(super::wifi_in_nmcli("yes:2437 MHz:Example Net\n"), now("Example Net", false));
        assert_eq!(super::wifi_in_nmcli("no:2412 MHz:Next Door\n"), None);
        assert_eq!(super::wifi_in_nmcli("yes:2437 MHz:\n"), None, "a hidden one has no name to fill in");
        let windows = "    Name                   : Wi-Fi\r\n    SSID                   : Example: Net\r\n    BSSID                  : 00:00:5e:00:53:01\r\n    Channel                : 36\r\n";
        assert_eq!(super::wifi_in_netsh(windows), now("Example: Net", true));
        assert_eq!(super::wifi_in_netsh("    State : disconnected\r\n"), None);
    }

    fn known(key: &str) -> super::connect::Known {
        super::connect::Known {
            id: "example-light".into(), name: "Test light".into(), room: String::new(),
            key: key.into(), uuid: String::new(),
        }
    }

    #[test]
    fn looking_finds_out_that_a_light_is_back_before_a_change_waits_for_it() {
        use super::{pass_over, Command};
        let after = |s| std::time::Duration::from_secs(s);
        assert!(pass_over(after(30), &Command::Read) && pass_over(after(70), &Command::Power(true)));
        assert!(!pass_over(after(61), &Command::Read) && !pass_over(after(91), &Command::Power(true)));
    }

    #[test]
    fn how_a_light_was_reached_is_beside_how_it_is() {
        let state = super::State { on: true, mode: super::lights::Mode::White, brightness: Some(80), cool: None, colour: None, scene: None };
        let said = |through| serde_json::to_value(super::Told { state: state.clone(), through }).unwrap();
        assert_eq!(said(Some("Wipro")), serde_json::json!({ "on": true, "mode": "white", "brightness": 80, "through": "Wipro" }));
        assert_eq!(said(None), serde_json::json!({ "on": true, "mode": "white", "brightness": 80 }));
    }

    #[test]
    fn an_account_without_local_keys_is_not_reported_as_having_no_lights() {
        let haul = super::Haul { lights: vec![known(""), known("invalid-key")], others: 0 };
        let error = match super::available(haul) { Err(e) => e, Ok(_) => panic!("missing keys were accepted") };
        assert!(error.contains("lists 2 Wi-Fi light(s)"));
        assert!(error.contains("No lights were imported"));
        assert!(!error.contains("example-light") && !error.contains("invalid-key"));
    }

    #[test]
    fn missing_keys_are_counted_when_other_lights_can_be_imported() {
        let haul = super::Haul { lights: vec![known("0123456789abcdef"), known(""), known("too-short")], others: 4 };
        let (good, missing) = super::available(haul).unwrap();
        assert_eq!(good.lights.len(), 1);
        assert_eq!(missing, 2);
        assert_eq!(good.others, 4);
    }

    #[test]
    fn an_empty_light_account_is_distinct_from_missing_key_access() {
        let (good, missing) = super::available(super::Haul { lights: vec![], others: 2 }).unwrap();
        assert!(good.lights.is_empty());
        assert_eq!((good.others, missing), (2, 0));
    }

    #[test]
    fn an_account_that_fails_does_not_hold_up_the_others() {
        let mut list = super::Accounts::default();
        for login in ["home@example.test", "office@example.test", "shop@example.test"] {
            list.sign_in(super::WIPRO, login, "91", "");
        }
        let (all, trouble) = super::sync_each(&list.accounts, |a| match a.login.as_str() {
            "office@example.test" => Err("offline".into()),
            _ => Ok((3, 1, 0)),
        });
        assert_eq!(all, (6, 2, 0));
        assert_eq!(trouble.iter().map(|t| (t.id.as_str(), t.text.as_str())).collect::<Vec<_>>(), [("wipro:office@example.test", "offline")]);
    }

    fn request() -> super::QrSignIn {
        super::QrSignIn::begin("ExampleUser", &|_| Ok(serde_json::json!({"success":true,"result":{"qrcode":"example-token"}}))).unwrap()
    }
    fn account() -> serde_json::Value {
        serde_json::json!({"success":true,"result":{"endpoint":"https://openapi.tuyaeu.com","access_token":"synthetic-access","refresh_token":"synthetic-refresh","terminal_id":"example-terminal"}})
    }

    #[test]
    fn replacing_the_code_while_fetching_does_not_import_the_old_accounts_lights() {
        use std::sync::{Mutex,atomic::{AtomicUsize,Ordering}};
        let pending=Mutex::new(super::Attempt::new());
        {let mut s=pending.lock().unwrap();let turn=s.begin();s.install(turn,request());}
        let left=AtomicUsize::new(0);
        let fetch=|ask:&super::connect::Ask| {
            if ask.url.contains("qrcode/tokens/") {return Ok(account());}
            if ask.url.ends_with("/users/homes") {
                let mut s=pending.lock().unwrap();let next=s.begin();s.install(next,request());
            }
            if ask.url.ends_with("/terminal/expire") {left.fetch_add(1,Ordering::SeqCst);}
            Ok(serde_json::json!({"success":true,"result":[]}))
        };
        let done=super::finish_qr(&pending,&fetch,|_|->Result<(),String>{panic!("a cancelled account must not be saved")}).unwrap();
        assert_eq!(done,None);assert!(pending.lock().unwrap().get().is_some(),"the newer code stays active");
        assert_eq!(left.load(Ordering::SeqCst),1,"the old account still signs out");
    }

    #[test]
    fn overlapping_polls_cannot_fetch_and_sign_out_the_same_account_twice() {
        use std::sync::{Mutex,atomic::{AtomicUsize,Ordering}};
        let pending=Mutex::new(super::Attempt::new());
        {let mut s=pending.lock().unwrap();let turn=s.begin();s.install(turn,request());}
        let polls=AtomicUsize::new(0);
        let fetch=|ask:&super::connect::Ask| {
            if ask.url.contains("qrcode/tokens/") {
                polls.fetch_add(1,Ordering::SeqCst);
                assert!(super::finish_qr(&pending,&|_|panic!("a second poll must not touch the account"),|_|Ok(())).unwrap().is_none());
                return Ok(account());
            }
            Ok(serde_json::json!({"success":true,"result":[]}))
        };
        assert_eq!(super::finish_qr(&pending,&fetch,|_|Ok(7)).unwrap(),Some(7));
        assert_eq!(polls.load(Ordering::SeqCst),1);
    }

    /// The drawing, read back by a reader of such codes.
    #[test]
    fn the_code_shown_can_be_scanned() {
        let says = "tuyaSmart--qrLogin?token=AbCdEf0123456789-x";
        let url = super::picture(says).unwrap();
        let svg = base64::engine::general_purpose::STANDARD.decode(url.strip_prefix("data:image/svg+xml;base64,").unwrap()).unwrap();
        let svg = String::from_utf8(svg).unwrap();
        let between = |a: &str, b: &str| svg.split_once(a).unwrap().1.split_once(b).unwrap().0.to_string();
        let w: usize = between("viewBox=\"0 0 ", " ").parse().unwrap();
        const BIG: usize = 6;
        let mut grey = vec![255u8; w * BIG * w * BIG];
        for m in between("<path d=\"M", "\"").split('M') {
            let (x, y) = m.strip_suffix("h1v1h-1z").unwrap().split_once(' ').unwrap();
            let (x, y): (usize, usize) = (x.parse().unwrap(), y.parse().unwrap());
            for dy in 0..BIG {
                let at = (y * BIG + dy) * w * BIG + x * BIG;
                grey[at..at + BIG].fill(0);
            }
        }
        let mut reader = quircs::Quirc::new();
        let read = reader.identify(w * BIG, w * BIG, &grey).next().unwrap().unwrap().decode().unwrap();
        assert_eq!(read.payload, says.as_bytes());
    }
}
