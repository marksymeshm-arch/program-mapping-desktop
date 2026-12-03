//! Product keys and the free trial.
//!
//! A product key is a signed licence. The tool owner signs it with a private Ed25519 key in
//! `owner-tools/Product_key_builder.html`. The app holds only the matching public key (in
//! `license-config.json`), so it can check a key offline but can't make one.
//!
//! Key layout, before encoding (18 bytes of licence data, then a 64-byte signature):
//!
//! | Bytes | Field |
//! |---|---|
//! | 0 | Format version, 1 |
//! | 1 | Edition, 1 = full |
//! | 2..4 | Issue day (days since 2024-01-01, big-endian) |
//! | 4..6 | Expiry day, 0 = never expires |
//! | 6..10 | Serial number |
//! | 10..18 | First 8 bytes of SHA-256 of the licensee's email (trimmed, lower case) |
//!
//! The signature covers `PMLIC1` followed by those 18 bytes. The 82 bytes are written in
//! Crockford base32 after the prefix `PM1`, in groups of six, for example `PM1-ABC123-...`.
//!
//! The trial starts on first launch and lasts `trialDays` (30). Its start date is kept in
//! three places: the app's config folder, its local data folder and, on Windows, the
//! current user's registry. The earliest copy wins, so deleting one copy doesn't restart
//! the trial. Each copy carries a check value, and a clock set more than two days back
//! from the last launch locks the app until the clock is right again.

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const PREFIX: &str = "PM1";
const SIGN_CONTEXT: &[u8] = b"PMLIC1";
const PAYLOAD_LEN: usize = 18;
const KEY_BYTES: usize = PAYLOAD_LEN + 64;
/// 2024-01-01T00:00:00Z
const DAY_ZERO: i64 = 1_704_067_200;
const DAY: i64 = 86_400;
const CLOCK_SLACK: i64 = 2 * DAY;
const STAMP_SALT: &[u8] = b"program-mapping-trial-v1:7f3c19d2";
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

// ---------------------------------------------------------------------------
// Settings from license-config.json
// ---------------------------------------------------------------------------

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub public_key: String,
    #[serde(default = "default_trial_days")]
    pub trial_days: i64,
    #[serde(default)]
    pub purchase_url: String,
    #[serde(default)]
    pub contact_email: String,
}
fn default_trial_days() -> i64 {
    30
}

pub fn config() -> Config {
    serde_json::from_str(include_str!("../license-config.json")).expect("license-config.json is not valid JSON")
}

pub fn public_key(b64: &str) -> Result<VerifyingKey, String> {
    let raw = B64.decode(b64.trim()).map_err(|_| "The public key in license-config.json is not valid base64.".to_string())?;
    let arr: [u8; 32] = raw.try_into().map_err(|_| "The public key in license-config.json must be 32 bytes.".to_string())?;
    VerifyingKey::from_bytes(&arr).map_err(|_| "The public key in license-config.json is not a valid Ed25519 key.".to_string())
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyInfo {
    pub edition: u8,
    pub issued_day: u16,
    pub expiry_day: u16,
    pub serial: u32,
}

pub fn email_tag(email: &str) -> [u8; 8] {
    let h = Sha256::digest(email.trim().to_lowercase().as_bytes());
    let mut t = [0u8; 8];
    t.copy_from_slice(&h[..8]);
    t
}

/// Crockford base32, most significant bit first, padded with zero bits.
pub fn b32_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(CROCKFORD[((acc >> bits) & 31) as usize] as char);
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(CROCKFORD[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

pub fn b32_decode(text: &str, want: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(want);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.chars() {
        let c = match c {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        let v = CROCKFORD.iter().position(|&x| x as char == c)? as u32;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
        acc &= (1 << bits) - 1;
    }
    if out.len() != want || acc != 0 {
        return None;
    }
    Some(out)
}

/// Uppercase, drop spaces, line breaks and dashes, then strip the `PM1` prefix.
fn clean(key: &str) -> Option<String> {
    let s: String = key
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect::<String>()
        .to_uppercase()
        .replace('O', "0")
        .replace(['I', 'L'], "1");
    s.strip_prefix(PREFIX).map(|r| r.to_string())
}

pub fn format_key(bytes: &[u8]) -> String {
    let body = b32_encode(bytes);
    let groups: Vec<String> = body.as_bytes().chunks(6).map(|c| String::from_utf8_lossy(c).into_owned()).collect();
    format!("{PREFIX}-{}", groups.join("-"))
}

/// Checks a key's signature and that it was issued for this email.
pub fn verify_key(key: &str, email: &str, pk: &VerifyingKey) -> Result<KeyInfo, String> {
    let body = clean(key).ok_or("That isn't a Program Mapping product key. Keys start with PM1.")?;
    let raw = b32_decode(&body, KEY_BYTES).ok_or("The product key is incomplete or has a typing error. Copy and paste the whole key.")?;
    let (payload, sig) = raw.split_at(PAYLOAD_LEN);
    let sig = Signature::from_slice(sig).map_err(|_| "The product key is not valid.")?;
    let mut msg = SIGN_CONTEXT.to_vec();
    msg.extend_from_slice(payload);
    pk.verify(&msg, &sig).map_err(|_| "The product key is not valid. Check that you copied all of it.")?;
    if payload[0] != 1 {
        return Err("This product key is for a newer version of Program Mapping.".into());
    }
    if payload[10..18] != email_tag(email) {
        return Err("This product key was issued for a different email address. Enter the email the key was sent to.".into());
    }
    Ok(KeyInfo {
        edition: payload[1],
        issued_day: u16::from_be_bytes([payload[2], payload[3]]),
        expiry_day: u16::from_be_bytes([payload[4], payload[5]]),
        serial: u32::from_be_bytes([payload[6], payload[7], payload[8], payload[9]]),
    })
}

pub fn day_to_date(day: u16) -> String {
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = (DAY_ZERO / DAY) + day as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

fn secs_to_date(secs: i64) -> String {
    day_to_date(((secs - DAY_ZERO).max(0) / DAY) as u16)
}

// ---------------------------------------------------------------------------
// Trial record
// ---------------------------------------------------------------------------

fn stamp_check(first: i64, last: i64) -> String {
    let mut h = Sha256::new();
    h.update(STAMP_SALT);
    h.update(format!("{first}:{last}").as_bytes());
    h.finalize()[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn make_stamp(first: i64, last: i64) -> String {
    format!("{first}:{last}:{}", stamp_check(first, last))
}

/// Some((first, last)) for a sound record, None for a damaged or edited one.
fn parse_stamp(s: &str) -> Option<(i64, i64)> {
    let mut it = s.trim().split(':');
    let first: i64 = it.next()?.parse().ok()?;
    let last: i64 = it.next()?.parse().ok()?;
    let check = it.next()?;
    (it.next().is_none() && check == stamp_check(first, last)).then_some((first, last))
}

/// Where the trial record is kept. Files on every system; the registry on Windows.
pub struct TrialStore {
    pub files: Vec<PathBuf>,
    pub registry: bool,
}

#[cfg(windows)]
const REG_PATH: &str = "Software\\ProgramMapping\\Desktop";

impl TrialStore {
    fn read_all(&self) -> Vec<String> {
        #[allow(unused_mut)] // only changed on Windows
        let mut out: Vec<String> = self.files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
        #[cfg(windows)]
        if self.registry {
            use winreg::{enums::HKEY_CURRENT_USER, RegKey};
            if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(REG_PATH) {
                if let Ok(v) = k.get_value::<String, _>("t") {
                    out.push(v);
                }
            }
        }
        out
    }

    fn write_all(&self, stamp: &str) {
        for f in &self.files {
            if let Some(d) = f.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(f, stamp);
        }
        #[cfg(windows)]
        if self.registry {
            use winreg::{enums::HKEY_CURRENT_USER, RegKey};
            if let Ok((k, _)) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(REG_PATH) {
                let _ = k.set_value("t", &stamp.to_string());
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrialCheck {
    Running { first: i64 },
    Damaged,
    ClockBack,
}

/// Reads the trial record, starts it on first launch and records this launch.
pub fn check_trial(store: &TrialStore, now: i64) -> TrialCheck {
    let raw = store.read_all();
    let sound: Vec<(i64, i64)> = raw.iter().filter_map(|s| parse_stamp(s)).collect();
    if sound.is_empty() && !raw.is_empty() {
        return TrialCheck::Damaged;
    }
    let first = sound.iter().map(|s| s.0).min().unwrap_or(now);
    let last = sound.iter().map(|s| s.1).max().unwrap_or(now);
    if now + CLOCK_SLACK < last {
        // Keep the record as it is, so setting the clock right unlocks the app.
        return TrialCheck::ClockBack;
    }
    store.write_all(&make_stamp(first, last.max(now)));
    TrialCheck::Running { first }
}

// ---------------------------------------------------------------------------
// Status
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SavedLicence {
    pub name: String,
    pub email: String,
    pub key: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// licensed, trial, trialEnded, licenceExpired, clock, damaged
    pub state: String,
    pub locked: bool,
    pub days_left: i64,
    pub trial_days: i64,
    pub trial_ends: String,
    pub name: String,
    pub email: String,
    pub serial: Option<u32>,
    pub issued: Option<String>,
    pub expires: Option<String>,
    pub purchase_url: String,
    pub contact_email: String,
    pub message: String,
}

pub fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Works out the app's state from the saved licence and the trial record.
pub fn evaluate(cfg: &Config, pk: &VerifyingKey, saved: Option<&SavedLicence>, trial: TrialCheck, now: i64) -> Status {
    let mut st = Status {
        state: String::new(),
        locked: false,
        days_left: 0,
        trial_days: cfg.trial_days,
        trial_ends: String::new(),
        name: String::new(),
        email: String::new(),
        serial: None,
        issued: None,
        expires: None,
        purchase_url: cfg.purchase_url.clone(),
        contact_email: cfg.contact_email.clone(),
        message: String::new(),
    };
    if let Some(s) = saved {
        match verify_key(&s.key, &s.email, pk) {
            Ok(info) => {
                let today = ((now - DAY_ZERO) / DAY) as i64;
                st.name = s.name.clone();
                st.email = s.email.clone();
                st.serial = Some(info.serial);
                st.issued = Some(day_to_date(info.issued_day));
                if info.expiry_day != 0 {
                    st.expires = Some(day_to_date(info.expiry_day));
                    st.days_left = info.expiry_day as i64 - today;
                }
                if info.expiry_day != 0 && today >= info.expiry_day as i64 {
                    st.state = "licenceExpired".into();
                    st.locked = true;
                    st.message = format!("Your licence ended on {}. Enter a new product key to keep using Program Mapping.", day_to_date(info.expiry_day));
                } else {
                    st.state = "licensed".into();
                }
                return st;
            }
            Err(e) => st.message = format!("The saved product key could not be used. {e}"),
        }
    }
    match trial {
        TrialCheck::Damaged => {
            st.state = "damaged".into();
            st.locked = true;
            st.message = "The trial record on this computer has been changed. Enter a product key to use Program Mapping.".into();
        }
        TrialCheck::ClockBack => {
            st.state = "clock".into();
            st.locked = true;
            st.message = "Your computer's date is earlier than the last time Program Mapping ran. Set the correct date and time, then open the app again, or enter a product key.".into();
        }
        TrialCheck::Running { first } => {
            let end = first + cfg.trial_days * DAY;
            st.trial_ends = secs_to_date(end);
            st.days_left = ((end - now) + DAY - 1).div_euclid(DAY).max(0);
            if now >= end {
                st.state = "trialEnded".into();
                st.locked = true;
                st.message = format!("Your {}-day free trial has ended. Enter a product key to keep using Program Mapping.", cfg.trial_days);
            } else {
                st.state = "trial".into();
            }
        }
    }
    st
}

/// Managed state. The status is worked out once at start-up and again after a key is entered
/// or removed, so a trial that ends while the app is open never locks unsaved work.
pub struct Licensing {
    pub cfg: Config,
    pub pk: VerifyingKey,
    pub licence_file: PathBuf,
    pub trial: TrialCheck,
    pub status: Mutex<Status>,
}

impl Licensing {
    pub fn start(cfg: Config, licence_file: PathBuf, store: TrialStore) -> Result<Self, String> {
        let pk = public_key(&cfg.public_key)?;
        let now = now_secs();
        let trial = check_trial(&store, now);
        let saved = load_saved(&licence_file);
        let status = evaluate(&cfg, &pk, saved.as_ref(), trial, now);
        Ok(Licensing { cfg, pk, licence_file, trial, status: Mutex::new(status) })
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    pub fn ensure_open(&self) -> Result<(), String> {
        if self.status.lock().unwrap().locked {
            Err("Program Mapping is locked. Enter a product key to continue.".into())
        } else {
            Ok(())
        }
    }

    pub fn activate(&self, name: &str, email: &str, key: &str) -> Result<Status, String> {
        let email = email.trim();
        if email.is_empty() {
            return Err("Enter the email address the product key was sent to.".into());
        }
        verify_key(key, email, &self.pk)?;
        let saved = SavedLicence { name: name.trim().to_string(), email: email.to_string(), key: key.trim().to_string() };
        let st = evaluate(&self.cfg, &self.pk, Some(&saved), self.trial, now_secs());
        if st.state != "licensed" {
            return Err(st.message);
        }
        if let Some(d) = self.licence_file.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(&self.licence_file, serde_json::to_string_pretty(&saved).unwrap()).map_err(|e| format!("The licence could not be saved. {e}"))?;
        *self.status.lock().unwrap() = st.clone();
        Ok(st)
    }

    pub fn remove(&self) -> Status {
        let _ = std::fs::remove_file(&self.licence_file);
        let st = evaluate(&self.cfg, &self.pk, None, self.trial, now_secs());
        *self.status.lock().unwrap() = st.clone();
        st
    }
}

fn load_saved(p: &Path) -> Option<SavedLicence> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
pub mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    pub fn test_signer() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    pub fn make_key(sk: &SigningKey, email: &str, serial: u32, issued: u16, expiry: u16) -> String {
        let mut p = vec![1u8, 1];
        p.extend_from_slice(&issued.to_be_bytes());
        p.extend_from_slice(&expiry.to_be_bytes());
        p.extend_from_slice(&serial.to_be_bytes());
        p.extend_from_slice(&email_tag(email));
        let mut msg = SIGN_CONTEXT.to_vec();
        msg.extend_from_slice(&p);
        let sig = sk.sign(&msg);
        p.extend_from_slice(&sig.to_bytes());
        format_key(&p)
    }

    fn cfg() -> Config {
        Config { public_key: B64.encode(test_signer().verifying_key().to_bytes()), trial_days: 30, purchase_url: String::new(), contact_email: String::new() }
    }

    #[test]
    fn base32_round_trip() {
        for n in [0usize, 1, 5, 18, 82] {
            let b: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(b32_decode(&b32_encode(&b), n).unwrap(), b);
        }
    }

    #[test]
    fn a_good_key_is_accepted_however_it_is_typed() {
        let sk = test_signer();
        let k = make_key(&sk, "Jo.Smith@utas.edu.au", 42, 1000, 0);
        let info = verify_key(&k, "  jo.smith@UTAS.edu.au ", &sk.verifying_key()).unwrap();
        assert_eq!(info.serial, 42);
        assert_eq!(info.expiry_day, 0);
        // Lower case, no dashes, a line break, O for 0 and l for 1 are all forgiven.
        let messy = k.to_lowercase().replace('-', "").replace('0', "O").replace('1', "l");
        let messy = format!("{}\n{}", &messy[..40], &messy[40..]);
        assert!(verify_key(&messy, "jo.smith@utas.edu.au", &sk.verifying_key()).is_ok());
    }

    #[test]
    fn wrong_email_changed_key_and_other_signer_are_refused() {
        let sk = test_signer();
        let k = make_key(&sk, "a@b.com", 1, 1000, 0);
        assert!(verify_key(&k, "c@d.com", &sk.verifying_key()).unwrap_err().contains("different email"));
        let mut chars: Vec<char> = k.chars().collect();
        let i = 20;
        chars[i] = if chars[i] == 'A' { 'B' } else { 'A' };
        let changed: String = chars.into_iter().collect();
        assert!(verify_key(&changed, "a@b.com", &sk.verifying_key()).is_err());
        let other = SigningKey::from_bytes(&[9u8; 32]);
        let forged = make_key(&other, "a@b.com", 1, 1000, 0);
        assert!(verify_key(&forged, "a@b.com", &sk.verifying_key()).is_err());
        assert!(verify_key("hello", "a@b.com", &sk.verifying_key()).is_err());
        assert!(verify_key(&k[..k.len() - 6], "a@b.com", &sk.verifying_key()).is_err());
    }

    #[test]
    fn dates_are_right() {
        assert_eq!(day_to_date(0), "2024-01-01");
        assert_eq!(day_to_date(366), "2025-01-01");
        assert_eq!(day_to_date(1067), "2026-12-03");
    }

    fn store_in(dir: &Path) -> TrialStore {
        TrialStore { files: vec![dir.join("a").join("trial.dat"), dir.join("b").join("trial.dat")], registry: false }
    }

    #[test]
    fn trial_runs_30_days_then_locks() {
        let t = tempfile::tempdir().unwrap();
        let s = store_in(t.path());
        let c = cfg();
        let pk = test_signer().verifying_key();
        let start = 1_780_000_000;
        let tr = check_trial(&s, start);
        assert_eq!(tr, TrialCheck::Running { first: start });
        let st = evaluate(&c, &pk, None, tr, start);
        assert_eq!((st.state.as_str(), st.days_left, st.locked), ("trial", 30, false));
        let later = start + 29 * DAY + 100;
        let st = evaluate(&c, &pk, None, check_trial(&s, later), later);
        assert_eq!((st.state.as_str(), st.days_left, st.locked), ("trial", 1, false));
        let after = start + 30 * DAY;
        let st = evaluate(&c, &pk, None, check_trial(&s, after), after);
        assert_eq!((st.state.as_str(), st.locked), ("trialEnded", true));
    }

    #[test]
    fn deleting_one_record_keeps_the_trial_start() {
        let t = tempfile::tempdir().unwrap();
        let s = store_in(t.path());
        check_trial(&s, 1_780_000_000);
        std::fs::remove_file(&s.files[0]).unwrap();
        assert_eq!(check_trial(&s, 1_780_000_000 + 5 * DAY), TrialCheck::Running { first: 1_780_000_000 });
        // Both copies are rewritten.
        assert!(s.files[0].exists());
    }

    #[test]
    fn edited_records_and_clock_rollback_lock() {
        let t = tempfile::tempdir().unwrap();
        let s = store_in(t.path());
        check_trial(&s, 1_780_000_000 + 40 * DAY);
        for f in &s.files {
            std::fs::write(f, make_stamp(1_780_000_000 + 39 * DAY, 1_780_000_000 + 40 * DAY).replace(":", ":0")).unwrap();
        }
        assert_eq!(check_trial(&s, 1_780_000_000 + 40 * DAY), TrialCheck::Damaged);
        let t2 = tempfile::tempdir().unwrap();
        let s2 = store_in(t2.path());
        check_trial(&s2, 1_780_000_000 + 10 * DAY);
        assert_eq!(check_trial(&s2, 1_780_000_000 + 7 * DAY), TrialCheck::ClockBack);
        // A day back (time zones, a small correction) is fine.
        assert!(matches!(check_trial(&s2, 1_780_000_000 + 9 * DAY), TrialCheck::Running { .. }));
    }

    #[test]
    fn licence_unlocks_and_expiring_licence_locks() {
        let sk = test_signer();
        let c = cfg();
        let pk = sk.verifying_key();
        let now = DAY_ZERO + 1067 * DAY; // 2026-12-03
        let ended = TrialCheck::Running { first: now - 60 * DAY };
        let saved = SavedLicence { name: "Jo".into(), email: "jo@x.com".into(), key: make_key(&sk, "jo@x.com", 7, 1060, 0) };
        let st = evaluate(&c, &pk, Some(&saved), ended, now);
        assert_eq!((st.state.as_str(), st.locked, st.serial), ("licensed", false, Some(7)));
        let yearly = SavedLicence { key: make_key(&sk, "jo@x.com", 8, 700, 1060), ..saved.clone() };
        let st = evaluate(&c, &pk, Some(&yearly), ended, now);
        assert_eq!((st.state.as_str(), st.locked), ("licenceExpired", true));
        let st = evaluate(&c, &pk, Some(&SavedLicence { key: "PM1-BAD".into(), ..saved }), ended, now);
        assert_eq!((st.state.as_str(), st.locked), ("trialEnded", true));
    }

    #[test]
    fn activate_saves_and_remove_returns_to_trial() {
        let t = tempfile::tempdir().unwrap();
        let sk = test_signer();
        let lic = Licensing::start(cfg(), t.path().join("licence.json"), store_in(t.path())).unwrap();
        assert_eq!(lic.status().state, "trial");
        assert!(lic.activate("Jo", "jo@x.com", "PM1-NOPE").is_err());
        let st = lic.activate("Jo", "jo@x.com", &make_key(&sk, "jo@x.com", 3, 1000, 0)).unwrap();
        assert_eq!(st.state, "licensed");
        let again = Licensing::start(cfg(), t.path().join("licence.json"), store_in(t.path())).unwrap();
        assert_eq!(again.status().state, "licensed");
        assert_eq!(again.remove().state, "trial");
    }
    /// A key made by owner-tools/Product_key_builder.html (browser Web Crypto), checked here.
    #[test]
    fn keys_from_the_builder_are_accepted() {
        let pk = public_key("p+FNjJy5gQks3RZ4mtdgoUrYjtaEJOePhSZ8GIjQ+F8=").unwrap();
        let key = "PM1-040G8A-R00000-00Z9MD-KVP9EA-CS3HK9-3QEBAF-TFTDH7-J8Z7RJ-225994-7EM2H4-PEXWXC-BKW19V-78QB8G-HWD9TV-521GAV-A8VG6B-WSA857-XG9XJA-SBGXMT-GTEM01-MR64D1-KZKR5G";
        let info = verify_key(key, "jo.smith@utas.edu.au", &pk).unwrap();
        assert_eq!((info.serial, info.expiry_day, info.edition), (1001, 0, 1));
        assert!(verify_key(key, "someone@else.com", &pk).is_err());
    }
}

