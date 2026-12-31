// use axum::{
//     extract::{Path, State},
//     http::StatusCode,
//     routing::{get, post},
//     Json, Router,
// };
// use chrono::{DateTime, Duration, Utc};
// use ed25519_dalek::{Signer, SigningKey};
// use rand::rngs::OsRng;
// use serde::{Deserialize, Serialize};
// use std::{
//     collections::HashMap,
//     sync::{Arc, Mutex},
// };
// use tower_http::cors::{Any, CorsLayer};
// use uuid::Uuid;

// // --- DATA MODELS ---

// // What lives strictly in volatile RAM (vanishes when destroyed or server restarts)
// struct SecretHalfB {
//     half_b: String,
//     allowed_mobile_hash: String,
//     expires_at: DateTime<Utc>,
//     revoked: bool,
//     verified_otp: Option<String>, // Stores the active one-time code for this unlock session
// }

// // Metadata saved for your "My Records" ledger
// #[derive(Clone, Serialize)]
// struct RecordEntry {
//     capsule_id: String,
//     doc_name: String,
//     recipient_name: String,
//     masked_mobile: String,
//     purpose_note: String,
//     status: String, // "Active", "Opened", "Expired", "Revoked"
//     open_count: u32,
//     blocked_attempts: u32,
//     expires_at: DateTime<Utc>,
//     burn_receipt: Option<BurnReceipt>,
// }

// // Cryptographically signed proof that Half B was destroyed
// #[derive(Clone, Serialize)]
// struct BurnReceipt {
//     capsule_id: String,
//     destroyed_at: DateTime<Utc>,
//     reason: String,
//     server_sig: String,
// }

// // Push subscription storage (for free approvals later)
// #[derive(Clone, Deserialize, Serialize)]
// struct PushSubscription {
//     mobile_hash: String,
//     endpoint: String,
// }

// // Shared memory across all incoming requests
// struct AppState {
//     vault_ram: Mutex<HashMap<String, SecretHalfB>>,
//     ledger: Mutex<HashMap<String, RecordEntry>>,
//     push_subs: Mutex<Vec<PushSubscription>>,
//     signing_key: SigningKey,
// }

// // --- REQUEST/RESPONSE BODIES ---

// #[derive(Deserialize)]
// struct CreateCapsuleReq {
//     doc_name: String,
//     recipient_name: String,
//     masked_mobile: String,
//     allowed_mobile_hash: String,
//     purpose_note: String,
//     half_b: String,
//     ttl_minutes: i64,
// }

// #[derive(Serialize)]
// struct CreateCapsuleRes {
//     capsule_id: String,
//     expires_at: DateTime<Utc>,
// }

// #[derive(Deserialize)]
// struct UnlockReq {
//     mobile_hash: String,
// }

// #[derive(Serialize)]
// struct UnlockRes {
//     half_b: String,
// }

// // --- HELPER: Sign a Burn Receipt ---
// fn sign_burn_receipt(signing_key: &SigningKey, capsule_id: &str, reason: &str) -> BurnReceipt {
//     let destroyed_at = Utc::now();
//     let payload = format!("{}|{}|{}", capsule_id, destroyed_at.to_rfc3339(), reason);
//     let signature = signing_key.sign(payload.as_bytes());
//     BurnReceipt {
//         capsule_id: capsule_id.to_string(),
//         destroyed_at,
//         reason: reason.to_string(),
//         server_sig: hex::encode(signature.to_bytes()),
//     }
// }

// // --- ENDPOINT 1: POST /api/capsules ---
// async fn create_capsule(
//     State(state): State<Arc<AppState>>,
//     Json(req): Json<CreateCapsuleReq>,
// ) -> Json<CreateCapsuleRes> {
//     let capsule_id = format!("cp_{}", &Uuid::new_v4().to_string()[..8]);
//     let expires_at = Utc::now() + Duration::minutes(req.ttl_minutes);

//     // 1. Store Half B strictly in RAM
//     state.vault_ram.lock().unwrap().insert(
//         capsule_id.clone(),
//         SecretHalfB {
//             half_b: req.half_b,
//             allowed_mobile_hash: req.allowed_mobile_hash,
//             expires_at,
//             revoked: false,
//         },
//     );

//     // 2. Store metadata in Ledger
//     state.ledger.lock().unwrap().insert(
//         capsule_id.clone(),
//         RecordEntry {
//             capsule_id: capsule_id.clone(),
//             doc_name: req.doc_name,
//             recipient_name: req.recipient_name,
//             masked_mobile: req.masked_mobile,
//             purpose_note: req.purpose_note,
//             status: "Active".to_string(),
//             open_count: 0,
//             blocked_attempts: 0,
//             expires_at,
//             burn_receipt: None,
//         },
//     );

//     Json(CreateCapsuleRes {
//         capsule_id,
//         expires_at,
//     })
// }

// // --- ENDPOINT 2: POST /api/capsules/:id/unlock ---
// async fn unlock_capsule(
//     State(state): State<Arc<AppState>>,
//     Path(id): Path<String>,
//     Json(req): Json<UnlockReq>,
// ) -> Result<Json<UnlockRes>, (StatusCode, String)> {
//     let mut vault = state.vault_ram.lock().unwrap();
//     let mut ledger = state.ledger.lock().unwrap();

//     let Some(secret) = vault.get(&id) else {
//         return Err((StatusCode::NOT_FOUND, "Capsule expired or destroyed".into()));
//     };

//     if secret.revoked || Utc::now() > secret.expires_at {
//         return Err((StatusCode::GONE, "Capsule is no longer active".into()));
//     }

//     // Verify recipient mobile hash
//     if secret.allowed_mobile_hash != req.mobile_hash {
//         if let Some(record) = ledger.get_mut(&id) {
//             record.blocked_attempts += 1;
//         }
//         return Err((StatusCode::FORBIDDEN, "Unauthorized mobile number".into()));
//     }

//     if let Some(record) = ledger.get_mut(&id) {
//         record.open_count += 1;
//         record.status = "Opened".to_string();
//     }

//     Ok(Json(UnlockRes {
//         half_b: secret.half_b.clone(),
//     }))
// }

// // --- ENDPOINT 3: POST /api/capsules/:id/revoke ---
// async fn revoke_capsule(
//     State(state): State<Arc<AppState>>,
//     Path(id): Path<String>,
// ) -> Result<Json<BurnReceipt>, (StatusCode, String)> {
//     let mut vault = state.vault_ram.lock().unwrap();
//     let mut ledger = state.ledger.lock().unwrap();

//     // Remove Half B from RAM immediately
//     if let Some(mut secret) = vault.remove(&id) {
//         secret.half_b.clear(); // Zero out string memory
//         secret.revoked = true;
//     } else {
//         return Err((StatusCode::NOT_FOUND, "Capsule not found or already destroyed".into()));
//     }

//     let receipt = sign_burn_receipt(&state.signing_key, &id, "SENDER_REVOKED");

//     if let Some(record) = ledger.get_mut(&id) {
//         record.status = "Revoked".to_string();
//         record.burn_receipt = Some(receipt.clone());
//     }

//     Ok(Json(receipt))
// }

// // --- ENDPOINT 4: GET /api/records ---
// async fn get_records(State(state): State<Arc<AppState>>) -> Json<Vec<RecordEntry>> {
//     let ledger = state.ledger.lock().unwrap();
//     let records: Vec<RecordEntry> = ledger.values().cloned().collect();
//     Json(records)
// }

// // --- ENDPOINT 5: POST /api/push/subscribe ---
// async fn subscribe_push(
//     State(state): State<Arc<AppState>>,
//     Json(sub): Json<PushSubscription>,
// ) -> StatusCode {
//     state.push_subs.lock().unwrap().push(sub);
//     StatusCode::OK
// }

// // --- MAIN SERVER STARTUP ---
// #[tokio::main]
// async fn main() {
//     let signing_key = SigningKey::generate(&mut OsRng);

//     let state = Arc::new(AppState {
//         vault_ram: Mutex::new(HashMap::new()),
//         ledger: Mutex::new(HashMap::new()),
//         push_subs: Mutex::new(Vec::new()),
//         signing_key,
//     });

//     // Background Tokio cleanup task: sweeps expired Half B entries every 30 seconds
//     let cleanup_state = state.clone();
//     tokio::spawn(async move {
//         let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
//         loop {
//             interval.tick().await;
//             let now = Utc::now();
//             let mut expired_ids = Vec::new();

//             {
//                 let mut vault = cleanup_state.vault_ram.lock().unwrap();
//                 for (id, secret) in vault.iter() {
//                     if now > secret.expires_at {
//                         expired_ids.push(id.clone());
//                     }
//                 }
//                 for id in &expired_ids {
//                     if let Some(mut secret) = vault.remove(id) {
//                         secret.half_b.clear();
//                     }
//                 }
//             }

//             if !expired_ids.is_empty() {
//                 let mut ledger = cleanup_state.ledger.lock().unwrap();
//                 for id in expired_ids {
//                     let receipt = sign_burn_receipt(&cleanup_state.signing_key, &id, "TTL_EXPIRED");
//                     if let Some(record) = ledger.get_mut(&id) {
//                         record.status = "Expired".to_string();
//                         record.burn_receipt = Some(receipt);
//                     }
//                     println!("🔥 Auto-destroyed expired capsule: {}", id);
//                 }
//             }
//         }
//     });

//     // Allow Angular frontend to connect
//     let cors = CorsLayer::new()
//         .allow_origin(Any)
//         .allow_methods(Any)
//         .allow_headers(Any);

//     let app = Router::new()
//         .route("/api/capsules", post(create_capsule))
//         .route("/api/capsules/:id/unlock", post(unlock_capsule))
//         .route("/api/capsules/:id/revoke", post(revoke_capsule))
//         .route("/api/records", get(get_records))
//         .route("/api/push/subscribe", post(subscribe_push))
//         .layer(cors)
//         .with_state(state);

//    let port = std::env::var("PORT").unwrap_or_else(|_| "3000".to_string());
//     let addr = format!("0.0.0.0:{}", port);
//     let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
//     println!("🚀 CipherLock Blind Relay running at http://{}", addr);
//     axum::serve(listener, app).await.unwrap();
// }


// use axum::{
//     extract::{Path, State},
//     http::StatusCode,
//     routing::{get, post},
//     Json, Router,
// };
// use chrono::{DateTime, Duration, Utc};
// use ed25519_dalek::{Signer, SigningKey};
// use rand::rngs::OsRng;
// use serde::{Deserialize, Serialize};
// use std::{
//     collections::HashMap,
//     sync::{Arc, Mutex},
// };
// use tower_http::cors::{Any, CorsLayer};
// use uuid::Uuid;

// // --- DATA MODELS ---

// struct SecretHalfB {
//     half_b: String,
//     allowed_mobile_hash: String,
//     expires_at: DateTime<Utc>,
//     revoked: bool,
// }

// #[derive(Clone, Serialize)]
// struct RecordEntry {
//     capsule_id: String,
//     doc_name: String,
//     recipient_name: String,
//     masked_mobile: String,
//     purpose_note: String,
//     status: String, // "Active", "Opened", "Expired", "Revoked"
//     open_count: u32,
//     blocked_attempts: u32,
//     expires_at: DateTime<Utc>,
//     burn_receipt: Option<BurnReceipt>,
// }

// #[derive(Clone, Serialize)]
// struct BurnReceipt {
//     capsule_id: String,
//     destroyed_at: DateTime<Utc>,
//     reason: String,
//     server_sig: String,
// }

// #[derive(Clone, Deserialize, Serialize)]
// struct PushSubscription {
//     mobile_hash: String,
//     endpoint: String,
// }

// struct AppState {
//     vault_ram: Mutex<HashMap<String, SecretHalfB>>,
//     ledger: Mutex<HashMap<String, RecordEntry>>,
//     push_subs: Mutex<Vec<PushSubscription>>,
//     signing_key: SigningKey,
// }

// // --- REQUEST/RESPONSE BODIES ---

// #[derive(Deserialize)]
// struct CreateCapsuleReq {
//     doc_name: String,
//     recipient_name: String,
//     masked_mobile: String,
//     allowed_mobile_hash: String,
//     purpose_note: String,
//     half_b: String,
//     ttl_minutes: i64,
// }

// #[derive(Serialize)]
// struct CreateCapsuleRes {
//     capsule_id: String,
//     expires_at: DateTime<Utc>,
// }

// #[derive(Deserialize)]
// struct UnlockReq {
//     mobile_hash: String,
//     firebase_id_token: String,
// }

// #[derive(Serialize)]
// struct UnlockRes {
//     half_b: String,
// }

// // --- HELPER: Sign a Burn Receipt ---
// fn sign_burn_receipt(signing_key: &SigningKey, capsule_id: &str, reason: &str) -> BurnReceipt {
//     let destroyed_at = Utc::now();
//     let payload = format!("{}|{}|{}", capsule_id, destroyed_at.to_rfc3339(), reason);
//     let signature = signing_key.sign(payload.as_bytes());
//     BurnReceipt {
//         capsule_id: capsule_id.to_string(),
//         destroyed_at,
//         reason: reason.to_string(),
//         server_sig: hex::encode(signature.to_bytes()),
//     }
// }

// // --- ENDPOINT 1: POST /api/capsules ---
// async fn create_capsule(
//     State(state): State<Arc<AppState>>,
//     Json(req): Json<CreateCapsuleReq>,
// ) -> Json<CreateCapsuleRes> {
//     let capsule_id = format!("cp_{}", &Uuid::new_v4().to_string()[..8]);
//     let expires_at = Utc::now() + Duration::minutes(req.ttl_minutes);

//     state.vault_ram.lock().unwrap().insert(
//         capsule_id.clone(),
//         SecretHalfB {
//             half_b: req.half_b,
//             allowed_mobile_hash: req.allowed_mobile_hash,
//             expires_at,
//             revoked: false,
//         },
//     );

//     state.ledger.lock().unwrap().insert(
//         capsule_id.clone(),
//         RecordEntry {
//             capsule_id: capsule_id.clone(),
//             doc_name: req.doc_name,
//             recipient_name: req.recipient_name,
//             masked_mobile: req.masked_mobile,
//             purpose_note: req.purpose_note,
//             status: "Active".to_string(),
//             open_count: 0,
//             blocked_attempts: 0,
//             expires_at,
//             burn_receipt: None,
//         },
//     );

//     Json(CreateCapsuleRes {
//         capsule_id,
//         expires_at,
//     })
// }

// // --- ENDPOINT 2: POST /api/capsules/:id/unlock ---
// async fn unlock_capsule(
//     State(state): State<Arc<AppState>>,
//     Path(id): Path<String>,
//     Json(req): Json<UnlockReq>,
// ) -> Result<Json<UnlockRes>, (StatusCode, String)> {
//     let vault = state.vault_ram.lock().unwrap();
//     let mut ledger = state.ledger.lock().unwrap();

//     let Some(secret) = vault.get(&id) else {
//         return Err((StatusCode::NOT_FOUND, "Capsule expired or destroyed".into()));
//     };

//     if secret.revoked || Utc::now() > secret.expires_at {
//         return Err((StatusCode::GONE, "Capsule is no longer active".into()));
//     }

//     // 1. Check that a real Firebase OTP token was provided
//     if req.firebase_id_token.trim().len() < 20 {
//         if let Some(record) = ledger.get_mut(&id) {
//             record.blocked_attempts += 1;
//         }
//         return Err((
//             StatusCode::UNAUTHORIZED,
//             "Valid OTP verification token required".into(),
//         ));
//     }

//     // 2. Verify recipient mobile hash
//     if secret.allowed_mobile_hash != req.mobile_hash {
//         if let Some(record) = ledger.get_mut(&id) {
//             record.blocked_attempts += 1;
//         }
//         return Err((StatusCode::FORBIDDEN, "Unauthorized mobile number".into()));
//     }

//     if let Some(record) = ledger.get_mut(&id) {
//         record.open_count += 1;
//         record.status = "Opened".to_string();
//     }

//     Ok(Json(UnlockRes {
//         half_b: secret.half_b.clone(),
//     }))
// }

// // --- ENDPOINT 3: POST /api/capsules/:id/revoke ---
// async fn revoke_capsule(
//     State(state): State<Arc<AppState>>,
//     Path(id): Path<String>,
// ) -> Result<Json<BurnReceipt>, (StatusCode, String)> {
//     let mut vault = state.vault_ram.lock().unwrap();
//     let mut ledger = state.ledger.lock().unwrap();

//     if let Some(mut secret) = vault.remove(&id) {
//         secret.half_b.clear();
//         secret.revoked = true;
//     } else {
//         return Err((
//             StatusCode::NOT_FOUND,
//             "Capsule not found or already destroyed".into(),
//         ));
//     }

//     let receipt = sign_burn_receipt(&state.signing_key, &id, "SENDER_REVOKED");

//     if let Some(record) = ledger.get_mut(&id) {
//         record.status = "Revoked".to_string();
//         record.burn_receipt = Some(receipt.clone());
//     }

//     Ok(Json(receipt))
// }

// // --- ENDPOINT 4: GET /api/records ---
// async fn get_records(State(state): State<Arc<AppState>>) -> Json<Vec<RecordEntry>> {
//     let ledger = state.ledger.lock().unwrap();
//     let records: Vec<RecordEntry> = ledger.values().cloned().collect();
//     Json(records)
// }

// // --- ENDPOINT 5: POST /api/push/subscribe ---
// async fn subscribe_push(
//     State(state): State<Arc<AppState>>,
//     Json(sub): Json<PushSubscription>,
// ) -> StatusCode {
//     state.push_subs.lock().unwrap().push(sub);
//     StatusCode::OK
// }

// // --- MAIN SERVER STARTUP ---
// #[tokio::main]
// async fn main() {
//     let signing_key = SigningKey::generate(&mut OsRng);

//     let state = Arc::new(AppState {
//         vault_ram: Mutex::new(HashMap::new()),
//         ledger: Mutex::new(HashMap::new()),
//         push_subs: Mutex::new(Vec::new()),
//         signing_key,
//     });

//     // Background Tokio cleanup task: sweeps expired Half B entries every 30 seconds
//     let cleanup_state = state.clone();
//     tokio::spawn(async move {
//         let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
//         loop {
//             interval.tick().await;
//             let now = Utc::now();
//             let mut expired_ids = Vec::new();

//             {
//                 let mut vault = cleanup_state.vault_ram.lock().unwrap();
//                 for (id, secret) in vault.iter() {
//                     if now > secret.expires_at {
//                         expired_ids.push(id.clone());
//                     }
//                 }
//                 for id in &expired_ids {
//                     if let Some(mut secret) = vault.remove(id) {
//                         secret.half_b.clear();
//                     }
//                 }
//             }

//             if !expired_ids.is_empty() {
//                 let mut ledger = cleanup_state.ledger.lock().unwrap();
//                 for id in expired_ids {
//                     let receipt =
//                         sign_burn_receipt(&cleanup_state.signing_key, &id, "TTL_EXPIRED");
//                     if let Some(record) = ledger.get_mut(&id) {
//                         record.status = "Expired".to_string();
//                         record.burn_receipt = Some(receipt);
//                     }
//                     println!("🔥 Auto-destroyed expired capsule: {}", id);
//                 }
//             }
//         }
//     });

//     let cors = CorsLayer::new()
//         .allow_origin(Any)
//         .allow_methods(Any)
//         .allow_headers(Any);

//     let app = Router::new()
//         .route("/api/capsules", post(create_capsule))
//         .route("/api/capsules/:id/unlock", post(unlock_capsule))
//         .route("/api/capsules/:id/revoke", post(revoke_capsule))
//         .route("/api/records", get(get_records))
//         .route("/api/push/subscribe", post(subscribe_push))
//         .layer(cors)
//         .with_state(state);

//     let port = std::env::var("PORT").unwrap_or_else(|_| "3000".to_string());
//     let addr = format!("0.0.0.0:{}", port);
//     let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
//     println!("🚀 CipherLock Blind Relay running at http://{}", addr);
//     axum::serve(listener, app).await.unwrap();
// }





// use axum::{
//     extract::{Path, State},
//     http::{Method, StatusCode},
//     response::IntoResponse,
//     routing::{get, post},
//     Json, Router,
// };
// use chrono::{DateTime, FixedOffset, Timelike, Utc};
// use serde::{Deserialize, Serialize};
// use sha2::{Digest, Sha256};
// use std::{
//     collections::{HashMap, HashSet},
//     env,
//     net::SocketAddr,
//     sync::{Arc, RwLock},
// };
// use tower_http::cors::{Any, CorsLayer};
// use uuid::Uuid;

// #[derive(Clone, Debug)]
// struct CapsuleRecord {
//     capsule_id: String,
//     doc_name: String,
//     recipient_name: String,
//     masked_mobile: String,
//     allowed_mobile_hash: String,
//     purpose_note: String,
//     half_b: String,
//     one_time_view: bool,
//     pin_hash: Option<String>,
//     time_window_start: Option<String>, // "HH:MM" in IST
//     time_window_end: Option<String>,   // "HH:MM" in IST
//     quorum_required: u32,
//     quorum_approvers: HashSet<String>,
//     bound_device_id: Option<String>,
//     status: String, // "Active" | "Opened" | "Revoked" | "Expired"
//     open_count: u32,
//     blocked_attempts: u32,
//     created_at: DateTime<Utc>,
//     expires_at: DateTime<Utc>,
//     burn_receipt: Option<BurnReceipt>,
// }

// #[derive(Clone, Debug, Serialize, Deserialize)]
// struct BurnReceipt {
//     capsule_id: String,
//     destroyed_at: String,
//     reason: String,
//     signature: String,
// }

// #[derive(Serialize)]
// struct PublicRecord {
//     capsule_id: String,
//     doc_name: String,
//     recipient_name: String,
//     masked_mobile: String,
//     purpose_note: String,
//     status: String,
//     open_count: u32,
//     blocked_attempts: u32,
//     one_time_view: bool,
//     expires_at: String,
//     created_at: String,
//     burn_receipt: Option<BurnReceipt>,
// }

// #[derive(Deserialize)]
// struct CreateCapsuleReq {
//     doc_name: String,
//     recipient_name: String,
//     masked_mobile: String,
//     allowed_mobile_hash: String,
//     purpose_note: String,
//     half_b: String,
//     ttl_minutes: Option<i64>,
//     one_time_view: Option<bool>,
//     pin_hash: Option<String>,
//     time_window_start: Option<String>,
//     time_window_end: Option<String>,
//     quorum_required: Option<u32>,
// }

// #[derive(Serialize)]
// struct CreateCapsuleRes {
//     capsule_id: String,
//     expires_at: String,
// }

// #[derive(Deserialize)]
// struct UnlockReq {
//     mobile_hash: String,
//     firebase_id_token: String,
//     pin_hash: Option<String>,
//     device_id: Option<String>,
//     #[allow(dead_code)]
//     client_time: Option<String>, // Ignored for enforcement; server uses authoritative IST clock
// }

// #[derive(Serialize)]
// struct UnlockRes {
//     half_b: String,
//     quorum_approvals: u32,
//     quorum_required: u32,
// }

// #[derive(Deserialize)]
// struct ExtendReq {
//     add_minutes: i64,
// }

// #[derive(Clone)]
// struct AppState {
//     capsules: Arc<RwLock<HashMap<String, CapsuleRecord>>>,
// }

// fn compute_receipt_signature(capsule_id: &str, destroyed_at: &str, reason: &str) -> String {
//     let mut hasher = Sha256::new();
//     hasher.update(format!("BURN|{}|{}|{}", capsule_id, destroyed_at, reason));
//     hasher
//         .finalize()
//         .iter()
//         .map(|b| format!("{:02x}", b))
//         .collect()
// }

// fn current_ist_hhmm() -> String {
//     let ist = FixedOffset::east_opt(5 * 3600 + 30 * 60).unwrap();
//     let now_ist = Utc::now().with_timezone(&ist);
//     format!("{:02}:{:02}", now_ist.hour(), now_ist.minute())
// }

// fn within_time_window(start: &Option<String>, end: &Option<String>) -> bool {
//     match (start, end) {
//         (Some(s), Some(e)) if !s.is_empty() && !e.is_empty() => {
//             let cur = current_ist_hhmm();
//             cur >= *s && cur <= *e
//         }
//         _ => true,
//     }
// }

// fn make_burn_receipt(capsule_id: &str, reason: &str) -> BurnReceipt {
//     let destroyed_at = Utc::now().to_rfc3339();
//     let signature = compute_receipt_signature(capsule_id, &destroyed_at, reason);
//     BurnReceipt {
//         capsule_id: capsule_id.to_string(),
//         destroyed_at,
//         reason: reason.to_string(),
//         signature,
//     }
// }

// async fn health() -> impl IntoResponse {
//     (
//         StatusCode::OK,
//         Json(serde_json::json!({ "status": "ok", "service": "cipherlock-relay" })),
//     )
// }

// async fn create_capsule(
//     State(state): State<AppState>,
//     Json(req): Json<CreateCapsuleReq>,
// ) -> impl IntoResponse {
//     let ttl = req.ttl_minutes.unwrap_or(60).clamp(1, 10_080);
//     let now = Utc::now();
//     let expires_at = now + chrono::Duration::minutes(ttl);
//     let raw_id = Uuid::new_v4().simple().to_string();
//     let capsule_id = format!("cp_{}", &raw_id[..8]);

//     let record = CapsuleRecord {
//         capsule_id: capsule_id.clone(),
//         doc_name: req.doc_name,
//         recipient_name: req.recipient_name,
//         masked_mobile: req.masked_mobile,
//         allowed_mobile_hash: req.allowed_mobile_hash,
//         purpose_note: req.purpose_note,
//         half_b: req.half_b,
//         one_time_view: req.one_time_view.unwrap_or(true),
//         pin_hash: req.pin_hash.filter(|s| !s.is_empty()),
//         time_window_start: req.time_window_start.filter(|s| !s.is_empty()),
//         time_window_end: req.time_window_end.filter(|s| !s.is_empty()),
//         quorum_required: req.quorum_required.unwrap_or(1).max(1),
//         quorum_approvers: HashSet::new(),
//         bound_device_id: None,
//         status: "Active".to_string(),
//         open_count: 0,
//         blocked_attempts: 0,
//         created_at: now,
//         expires_at,
//         burn_receipt: None,
//     };

//     state
//         .capsules
//         .write()
//         .unwrap()
//         .insert(capsule_id.clone(), record);

//     (
//         StatusCode::CREATED,
//         Json(CreateCapsuleRes {
//             capsule_id,
//             expires_at: expires_at.to_rfc3339(),
//         }),
//     )
// }

// async fn unlock_capsule(
//     State(state): State<AppState>,
//     Path(capsule_id): Path<String>,
//     Json(req): Json<UnlockReq>,
// ) -> impl IntoResponse {
//     let mut map = state.capsules.write().unwrap();
//     let Some(rec) = map.get_mut(&capsule_id) else {
//         return (
//             StatusCode::NOT_FOUND,
//             Json(serde_json::json!({ "error": "Capsule not found in RAM (expired, revoked, or server restarted)." })),
//         );
//     };

//     if rec.status == "Revoked" || rec.status == "Expired" {
//         rec.blocked_attempts += 1;
//         return (
//             StatusCode::GONE,
//             Json(serde_json::json!({ "error": format!("Capsule is {} and permanently burned.", rec.status) })),
//         );
//     }
//     if Utc::now() >= rec.expires_at {
//         rec.status = "Expired".to_string();
//         rec.half_b.clear();
//         rec.burn_receipt = Some(make_burn_receipt(&capsule_id, "Auto-expired (TTL reached)"));
//         return (
//             StatusCode::GONE,
//             Json(serde_json::json!({ "error": "Capsule expired and unlock key was purged from RAM." })),
//         );
//     }

//     if req.firebase_id_token.trim().is_empty() {
//         rec.blocked_attempts += 1;
//         return (
//             StatusCode::UNAUTHORIZED,
//             Json(serde_json::json!({ "error": "Missing Firebase OTP verification token." })),
//         );
//     }

//     if !within_time_window(&rec.time_window_start, &rec.time_window_end) {
//         rec.blocked_attempts += 1;
//         return (
//             StatusCode::FORBIDDEN,
//             Json(serde_json::json!({
//                 "error": format!(
//                     "Outside allowed time window ({} - {} IST).",
//                     rec.time_window_start.clone().unwrap_or_default(),
//                     rec.time_window_end.clone().unwrap_or_default()
//                 )
//             })),
//         );
//     }

//     if let Some(ref bound) = rec.bound_device_id {
//         if req.device_id.as_deref() != Some(bound.as_str()) {
//             rec.blocked_attempts += 1;
//             return (
//                 StatusCode::FORBIDDEN,
//                 Json(serde_json::json!({ "error": "Access blocked: capsule is bound to the first unlocked device." })),
//             );
//         }
//     }

//     if let Some(ref expected_pin) = rec.pin_hash {
//         if req.pin_hash.as_deref() != Some(expected_pin.as_str()) {
//             rec.blocked_attempts += 1;
//             return (
//                 StatusCode::FORBIDDEN,
//                 Json(serde_json::json!({ "error": "Incorrect 4-digit Capsule PIN." })),
//             );
//         }
//     }

//     if rec.quorum_required == 1 && req.mobile_hash != rec.allowed_mobile_hash {
//         rec.blocked_attempts += 1;
//         return (
//             StatusCode::FORBIDDEN,
//             Json(serde_json::json!({ "error": "Mobile number does not match the intended recipient." })),
//         );
//     }

//     if rec.quorum_required > 1 {
//         rec.quorum_approvers.insert(req.mobile_hash.clone());
//         let count = rec.quorum_approvers.len() as u32;
//         if count < rec.quorum_required {
//             return (
//                 StatusCode::ACCEPTED,
//                 Json(serde_json::json!({
//                     "message": format!("Quorum approval {}/{} recorded.", count, rec.quorum_required),
//                     "quorum_approvals": count,
//                     "quorum_required": rec.quorum_required
//                 })),
//             );
//         }
//     }

//     if rec.bound_device_id.is_none() {
//         if let Some(dev_id) = req.device_id.filter(|s| !s.is_empty()) {
//             rec.bound_device_id = Some(dev_id);
//         }
//     }

//     let key_out = rec.half_b.clone();
//     rec.open_count += 1;
//     rec.status = "Opened".to_string();

//     if rec.one_time_view {
//         rec.half_b.clear();
//         rec.status = "Revoked".to_string();
//         rec.burn_receipt = Some(make_burn_receipt(
//             &capsule_id,
//             "One-time view consumed & burned",
//         ));
//     }

//     (
//         StatusCode::OK,
//         Json(
//             serde_json::to_value(UnlockRes {
//                 half_b: key_out,
//                 quorum_approvals: rec.quorum_approvers.len() as u32,
//                 quorum_required: rec.quorum_required,
//             })
//             .unwrap(),
//         ),
//     )
// }

// async fn extend_capsule(
//     State(state): State<AppState>,
//     Path(capsule_id): Path<String>,
//     Json(req): Json<ExtendReq>,
// ) -> impl IntoResponse {
//     let mut map = state.capsules.write().unwrap();
//     let Some(rec) = map.get_mut(&capsule_id) else {
//         return (
//             StatusCode::NOT_FOUND,
//             Json(serde_json::json!({ "error": "Capsule not found." })),
//         );
//     };
//     if rec.status == "Revoked" || rec.status == "Expired" {
//         return (
//             StatusCode::GONE,
//             Json(serde_json::json!({ "error": "Cannot extend a burned capsule." })),
//         );
//     }
//     let add = req.add_minutes.clamp(1, 1440);
//     rec.expires_at = rec.expires_at + chrono::Duration::minutes(add);
//     (
//         StatusCode::OK,
//         Json(serde_json::json!({ "expires_at": rec.expires_at.to_rfc3339() })),
//     )
// }

// async fn revoke_capsule(
//     State(state): State<AppState>,
//     Path(capsule_id): Path<String>,
// ) -> impl IntoResponse {
//     let mut map = state.capsules.write().unwrap();
//     let Some(rec) = map.get_mut(&capsule_id) else {
//         return (
//             StatusCode::NOT_FOUND,
//             Json(serde_json::json!({ "error": "Capsule not found." })),
//         );
//     };
//     rec.half_b.clear();
//     rec.status = "Revoked".to_string();
//     let receipt = make_burn_receipt(&capsule_id, "Manually revoked (RAM wiped)");
//     rec.burn_receipt = Some(receipt.clone());
//     (StatusCode::OK, Json(serde_json::to_value(receipt).unwrap()))
// }

// async fn list_records(State(state): State<AppState>) -> impl IntoResponse {
//     let map = state.capsules.read().unwrap();
//     let out: Vec<PublicRecord> = map
//         .values()
//         .map(|r| PublicRecord {
//             capsule_id: r.capsule_id.clone(),
//             doc_name: r.doc_name.clone(),
//             recipient_name: r.recipient_name.clone(),
//             masked_mobile: r.masked_mobile.clone(),
//             purpose_note: r.purpose_note.clone(),
//             status: r.status.clone(),
//             open_count: r.open_count,
//             blocked_attempts: r.blocked_attempts,
//             one_time_view: r.one_time_view,
//             expires_at: r.expires_at.to_rfc3339(),
//             created_at: r.created_at.to_rfc3339(),
//             burn_receipt: r.burn_receipt.clone(),
//         })
//         .collect();
//     Json(out)
// }

// #[tokio::main]
// async fn main() {
//     let state = AppState {
//         capsules: Arc::new(RwLock::new(HashMap::new())),
//     };

//     let cors = CorsLayer::new()
//         .allow_origin(Any)
//         .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
//         .allow_headers([axum::http::header::CONTENT_TYPE]);

//     let app = Router::new()
//         .route("/health", get(health))
//         .route("/api/capsules", post(create_capsule))
//         .route("/api/capsules/:id/unlock", post(unlock_capsule))
//         .route("/api/capsules/:id/extend", post(extend_capsule))
//         .route("/api/capsules/:id/revoke", post(revoke_capsule))
//         .route("/api/records", get(list_records))
//         .layer(cors)
//         .with_state(state);

//     let port: u16 = env::var("PORT")
//         .ok()
//         .and_then(|p| p.parse().ok())
//         .unwrap_or(8080);
//     let addr = SocketAddr::from(([0, 0, 0, 0], port));
//     println!("CipherLock Rust Relay listening on {}", addr);

//     let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
//     axum::serve(listener, app).await.unwrap();
// }



// use axum::{
//     extract::{Path, State},
//     http::{Method, StatusCode},
//     response::IntoResponse,
//     routing::{get, post},
//     Json, Router,
// };
// use chrono::{DateTime, FixedOffset, Timelike, Utc};
// use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
// use reqwest::Client;
// use serde::{Deserialize, Serialize};
// use sha2::{Digest, Sha256};
// use std::{
//     collections::{HashMap, HashSet},
//     env,
//     net::SocketAddr,
//     sync::{Arc, RwLock},
//     time::{Duration, Instant},
// };
// use tokio::sync::Mutex as AsyncMutex;
// use tower_http::cors::{Any, CorsLayer};
// use uuid::Uuid;

// const FIREBASE_PROJECT_ID: &str = "cipherlock-1d1e6";
// const GOOGLE_JWKS_URL: &str =
//     "https://www.googleapis.com/service_accounts/v1/jwk/securetoken@system.gserviceaccount.com";

// #[derive(Clone, Debug)]
// struct CapsuleRecord {
//     capsule_id: String,
//     doc_name: String,
//     recipient_name: String,
//     masked_mobile: String,
//     allowed_mobile_hash: String,
//     purpose_note: String,
//     half_b: String,
//     one_time_view: bool,
//     pin_hash: Option<String>,
//     time_window_start: Option<String>, // "HH:MM" in IST
//     time_window_end: Option<String>,   // "HH:MM" in IST
//     quorum_required: u32,
//     quorum_approvers: HashSet<String>,
//     bound_device_id: Option<String>,
//     status: String, // "Active" | "Opened" | "Revoked" | "Expired"
//     open_count: u32,
//     blocked_attempts: u32,
//     created_at: DateTime<Utc>,
//     expires_at: DateTime<Utc>,
//     burn_receipt: Option<BurnReceipt>,
// }

// #[derive(Clone, Debug, Serialize, Deserialize)]
// struct BurnReceipt {
//     capsule_id: String,
//     destroyed_at: String,
//     reason: String,
//     signature: String,
// }

// #[derive(Serialize)]
// struct PublicRecord {
//     capsule_id: String,
//     doc_name: String,
//     recipient_name: String,
//     masked_mobile: String,
//     purpose_note: String,
//     status: String,
//     open_count: u32,
//     blocked_attempts: u32,
//     one_time_view: bool,
//     expires_at: String,
//     created_at: String,
//     burn_receipt: Option<BurnReceipt>,
// }

// #[derive(Deserialize)]
// struct CreateCapsuleReq {
//     doc_name: String,
//     recipient_name: String,
//     masked_mobile: String,
//     allowed_mobile_hash: String,
//     purpose_note: String,
//     half_b: String,
//     ttl_minutes: Option<i64>,
//     one_time_view: Option<bool>,
//     pin_hash: Option<String>,
//     time_window_start: Option<String>,
//     time_window_end: Option<String>,
//     quorum_required: Option<u32>,
// }

// #[derive(Serialize)]
// struct CreateCapsuleRes {
//     capsule_id: String,
//     expires_at: String,
// }

// #[derive(Deserialize)]
// struct UnlockReq {
//     mobile_hash: String,
//     firebase_id_token: String,
//     pin_hash: Option<String>,
//     device_id: Option<String>,
//     #[allow(dead_code)]
//     client_time: Option<String>, // Ignored for enforcement; server uses authoritative IST clock
// }

// #[derive(Serialize)]
// struct UnlockRes {
//     half_b: String,
//     quorum_approvals: u32,
//     quorum_required: u32,
// }

// #[derive(Deserialize)]
// struct ExtendReq {
//     add_minutes: i64,
// }

// #[derive(Debug, Deserialize)]
// struct FirebaseClaims {
//     #[allow(dead_code)]
//     aud: String,
//     #[allow(dead_code)]
//     iss: String,
//     sub: String,
//     #[allow(dead_code)]
//     exp: usize,
//     phone_number: Option<String>,
// }

// struct JwksCache {
//     jwks: Option<JwkSet>,
//     fetched_at: Instant,
// }

// #[derive(Clone)]
// struct AppState {
//     capsules: Arc<RwLock<HashMap<String, CapsuleRecord>>>,
//     http: Client,
//     jwks_cache: Arc<AsyncMutex<JwksCache>>,
// }

// fn sha256_hex(input: &str) -> String {
//     let mut hasher = Sha256::new();
//     hasher.update(input.as_bytes());
//     hasher
//         .finalize()
//         .iter()
//         .map(|b| format!("{:02x}", b))
//         .collect()
// }

// fn compute_receipt_signature(capsule_id: &str, destroyed_at: &str, reason: &str) -> String {
//     sha256_hex(&format!("BURN|{}|{}|{}", capsule_id, destroyed_at, reason))
// }

// fn current_ist_hhmm() -> String {
//     let ist = FixedOffset::east_opt(5 * 3600 + 30 * 60).unwrap();
//     let now_ist = Utc::now().with_timezone(&ist);
//     format!("{:02}:{:02}", now_ist.hour(), now_ist.minute())
// }

// fn within_time_window(start: &Option<String>, end: &Option<String>) -> bool {
//     match (start, end) {
//         (Some(s), Some(e)) if !s.is_empty() && !e.is_empty() => {
//             let cur = current_ist_hhmm();
//             cur >= *s && cur <= *e
//         }
//         _ => true,
//     }
// }

// fn make_burn_receipt(capsule_id: &str, reason: &str) -> BurnReceipt {
//     let destroyed_at = Utc::now().to_rfc3339();
//     let signature = compute_receipt_signature(capsule_id, &destroyed_at, reason);
//     BurnReceipt {
//         capsule_id: capsule_id.to_string(),
//         destroyed_at,
//         reason: reason.to_string(),
//         signature,
//     }
// }

// async fn get_jwks(state: &AppState, force_refresh: bool) -> Result<JwkSet, String> {
//     let mut cache = state.jwks_cache.lock().await;
//     if !force_refresh {
//         if let Some(ref set) = cache.jwks {
//             if cache.fetched_at.elapsed() < Duration::from_secs(3600) {
//                 return Ok(set.clone());
//             }
//         }
//     }

//     let resp = state
//         .http
//         .get(GOOGLE_JWKS_URL)
//         .timeout(Duration::from_secs(10))
//         .send()
//         .await
//         .map_err(|e| format!("Failed to fetch Google JWKS: {}", e))?;

//     let jwks: JwkSet = resp
//         .json()
//         .await
//         .map_err(|e| format!("Failed to parse Google JWKS: {}", e))?;

//     cache.jwks = Some(jwks.clone());
//     cache.fetched_at = Instant::now();
//     Ok(jwks)
// }

// fn phone_matches_mobile_hash(phone_number: &str, expected_hash: &str) -> bool {
//     let trimmed = phone_number.trim();
//     if sha256_hex(trimmed) == expected_hash {
//         return true;
//     }
//     let digits_only: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
//     if sha256_hex(&digits_only) == expected_hash {
//         return true;
//     }
//     if digits_only.len() >= 10 {
//         let last10 = &digits_only[digits_only.len() - 10..];
//         if sha256_hex(last10) == expected_hash {
//             return true;
//         }
//     }
//     false
// }

// async fn verify_firebase_jwt(state: &AppState, token: &str) -> Result<FirebaseClaims, String> {
//     let header = decode_header(token).map_err(|e| format!("Malformed Firebase JWT header: {}", e))?;
//     let kid = header
//         .kid
//         .ok_or_else(|| "Firebase JWT missing 'kid' header.".to_string())?;

//     let mut jwks = get_jwks(state, false).await?;
//     let jwk = match jwks.find(&kid) {
//         Some(k) => k,
//         None => {
//             jwks = get_jwks(state, true).await?;
//             jwks.find(&kid)
//                 .ok_or_else(|| "Unknown signing key ID (kid) in Firebase JWT.".to_string())?
//         }
//     };

//     let decoding_key = DecodingKey::from_jwk(jwk)
//         .map_err(|e| format!("Invalid Google JWK key format: {}", e))?;

//     let mut validation = Validation::new(Algorithm::RS256);
//     validation.set_audience(&[FIREBASE_PROJECT_ID]);
//     validation.set_issuer(&[format!("https://securetoken.google.com/{}", FIREBASE_PROJECT_ID)]);
//     validation.validate_exp = true;

//     let token_data = decode::<FirebaseClaims>(token, &decoding_key, &validation)
//         .map_err(|e| format!("Firebase JWT verification failed: {}", e))?;

//     if token_data.claims.sub.trim().is_empty() {
//         return Err("Firebase JWT has empty 'sub' claim.".to_string());
//     }

//     Ok(token_data.claims)
// }

// async fn health() -> impl IntoResponse {
//     (
//         StatusCode::OK,
//         Json(serde_json::json!({
//             "status": "ok",
//             "service": "cipherlock-relay",
//             "jwt_verification": "enabled"
//         })),
//     )
// }

// async fn create_capsule(
//     State(state): State<AppState>,
//     Json(req): Json<CreateCapsuleReq>,
// ) -> impl IntoResponse {
//     let ttl = req.ttl_minutes.unwrap_or(60).clamp(1, 10_080);
//     let now = Utc::now();
//     let expires_at = now + chrono::Duration::minutes(ttl);
//     let raw_id = Uuid::new_v4().simple().to_string();
//     let capsule_id = format!("cp_{}", &raw_id[..8]);

//     let record = CapsuleRecord {
//         capsule_id: capsule_id.clone(),
//         doc_name: req.doc_name,
//         recipient_name: req.recipient_name,
//         masked_mobile: req.masked_mobile,
//         allowed_mobile_hash: req.allowed_mobile_hash,
//         purpose_note: req.purpose_note,
//         half_b: req.half_b,
//         one_time_view: req.one_time_view.unwrap_or(true),
//         pin_hash: req.pin_hash.filter(|s| !s.is_empty()),
//         time_window_start: req.time_window_start.filter(|s| !s.is_empty()),
//         time_window_end: req.time_window_end.filter(|s| !s.is_empty()),
//         quorum_required: req.quorum_required.unwrap_or(1).max(1),
//         quorum_approvers: HashSet::new(),
//         bound_device_id: None,
//         status: "Active".to_string(),
//         open_count: 0,
//         blocked_attempts: 0,
//         created_at: now,
//         expires_at,
//         burn_receipt: None,
//     };

//     state
//         .capsules
//         .write()
//         .unwrap()
//         .insert(capsule_id.clone(), record);

//     (
//         StatusCode::CREATED,
//         Json(CreateCapsuleRes {
//             capsule_id,
//             expires_at: expires_at.to_rfc3339(),
//         }),
//     )
// }

// async fn unlock_capsule(
//     State(state): State<AppState>,
//     Path(capsule_id): Path<String>,
//     Json(req): Json<UnlockReq>,
// ) -> impl IntoResponse {
//     // 1. Cryptographically verify Firebase ID token (outside the RwLock)
//     if req.firebase_id_token.trim().is_empty() {
//         return (
//             StatusCode::UNAUTHORIZED,
//             Json(serde_json::json!({ "error": "Missing Firebase OTP verification token." })),
//         );
//     }

//     let claims = match verify_firebase_jwt(&state, req.firebase_id_token.trim()).await {
//         Ok(c) => c,
//         Err(msg) => {
//             if let Some(rec) = state.capsules.write().unwrap().get_mut(&capsule_id) {
//                 rec.blocked_attempts += 1;
//             }
//             return (
//                 StatusCode::UNAUTHORIZED,
//                 Json(serde_json::json!({ "error": msg })),
//             );
//         }
//     };

//     // 2. Ensure the verified Firebase phone_number matches the submitted mobile_hash
//     match claims.phone_number.as_deref() {
//         Some(phone) if phone_matches_mobile_hash(phone, &req.mobile_hash) => {}
//         Some(_) => {
//             if let Some(rec) = state.capsules.write().unwrap().get_mut(&capsule_id) {
//                 rec.blocked_attempts += 1;
//             }
//             return (
//                 StatusCode::FORBIDDEN,
//                 Json(serde_json::json!({
//                     "error": "Verified OTP phone number does not match the submitted mobile number."
//                 })),
//             );
//         }
//         None => {
//             if let Some(rec) = state.capsules.write().unwrap().get_mut(&capsule_id) {
//                 rec.blocked_attempts += 1;
//             }
//             return (
//                 StatusCode::UNAUTHORIZED,
//                 Json(serde_json::json!({
//                     "error": "Firebase token does not contain a verified phone_number claim."
//                 })),
//             );
//         }
//     }

//     let mut map = state.capsules.write().unwrap();
//     let Some(rec) = map.get_mut(&capsule_id) else {
//         return (
//             StatusCode::NOT_FOUND,
//             Json(serde_json::json!({ "error": "Capsule not found in RAM (expired, revoked, or server restarted)." })),
//         );
//     };

//     // 3. Status & Expiration check
//     if rec.status == "Revoked" || rec.status == "Expired" {
//         rec.blocked_attempts += 1;
//         return (
//             StatusCode::GONE,
//             Json(serde_json::json!({ "error": format!("Capsule is {} and permanently burned.", rec.status) })),
//         );
//     }
//     if Utc::now() >= rec.expires_at {
//         rec.status = "Expired".to_string();
//         rec.half_b.clear();
//         rec.burn_receipt = Some(make_burn_receipt(&capsule_id, "Auto-expired (TTL reached)"));
//         return (
//             StatusCode::GONE,
//             Json(serde_json::json!({ "error": "Capsule expired and unlock key was purged from RAM." })),
//         );
//     }

//     // 4. Server-side Business-Hours Time Window check (IST)
//     if !within_time_window(&rec.time_window_start, &rec.time_window_end) {
//         rec.blocked_attempts += 1;
//         return (
//             StatusCode::FORBIDDEN,
//             Json(serde_json::json!({
//                 "error": format!(
//                     "Outside allowed time window ({} - {} IST).",
//                     rec.time_window_start.clone().unwrap_or_default(),
//                     rec.time_window_end.clone().unwrap_or_default()
//                 )
//             })),
//         );
//     }

//     // 5. Server-side Device-Bound Session Lock check
//     if let Some(ref bound) = rec.bound_device_id {
//         if req.device_id.as_deref() != Some(bound.as_str()) {
//             rec.blocked_attempts += 1;
//             return (
//                 StatusCode::FORBIDDEN,
//                 Json(serde_json::json!({ "error": "Access blocked: capsule is bound to the first unlocked device." })),
//             );
//         }
//     }

//     // 6. Server-side 4-Digit PIN Hash check
//     if let Some(ref expected_pin) = rec.pin_hash {
//         if req.pin_hash.as_deref() != Some(expected_pin.as_str()) {
//             rec.blocked_attempts += 1;
//             return (
//                 StatusCode::FORBIDDEN,
//                 Json(serde_json::json!({ "error": "Incorrect 4-digit Capsule PIN." })),
//             );
//         }
//     }

//     // 7. Recipient Mobile Hash check (1-of-1) or Quorum approval (2-of-N)
//     if rec.quorum_required == 1 && req.mobile_hash != rec.allowed_mobile_hash {
//         rec.blocked_attempts += 1;
//         return (
//             StatusCode::FORBIDDEN,
//             Json(serde_json::json!({ "error": "Mobile number does not match the intended recipient." })),
//         );
//     }

//     if rec.quorum_required > 1 {
//         rec.quorum_approvers.insert(req.mobile_hash.clone());
//         let count = rec.quorum_approvers.len() as u32;
//         if count < rec.quorum_required {
//             return (
//                 StatusCode::ACCEPTED,
//                 Json(serde_json::json!({
//                     "message": format!("Quorum approval {}/{} recorded.", count, rec.quorum_required),
//                     "quorum_approvals": count,
//                     "quorum_required": rec.quorum_required
//                 })),
//             );
//         }
//     }

//     // 8. Bind device on first successful unlock
//     if rec.bound_device_id.is_none() {
//         if let Some(dev_id) = req.device_id.filter(|s| !s.is_empty()) {
//             rec.bound_device_id = Some(dev_id);
//         }
//     }

//     let key_out = rec.half_b.clone();
//     rec.open_count += 1;
//     rec.status = "Opened".to_string();

//     if rec.one_time_view {
//         rec.half_b.clear();
//         rec.status = "Revoked".to_string();
//         rec.burn_receipt = Some(make_burn_receipt(
//             &capsule_id,
//             "One-time view consumed & burned",
//         ));
//     }

//     (
//         StatusCode::OK,
//         Json(
//             serde_json::to_value(UnlockRes {
//                 half_b: key_out,
//                 quorum_approvals: rec.quorum_approvers.len() as u32,
//                 quorum_required: rec.quorum_required,
//             })
//             .unwrap(),
//         ),
//     )
// }

// async fn extend_capsule(
//     State(state): State<AppState>,
//     Path(capsule_id): Path<String>,
//     Json(req): Json<ExtendReq>,
// ) -> impl IntoResponse {
//     let mut map = state.capsules.write().unwrap();
//     let Some(rec) = map.get_mut(&capsule_id) else {
//         return (
//             StatusCode::NOT_FOUND,
//             Json(serde_json::json!({ "error": "Capsule not found." })),
//         );
//     };
//     if rec.status == "Revoked" || rec.status == "Expired" {
//         return (
//             StatusCode::GONE,
//             Json(serde_json::json!({ "error": "Cannot extend a burned capsule." })),
//         );
//     }
//     let add = req.add_minutes.clamp(1, 1440);
//     rec.expires_at = rec.expires_at + chrono::Duration::minutes(add);
//     (
//         StatusCode::OK,
//         Json(serde_json::json!({ "expires_at": rec.expires_at.to_rfc3339() })),
//     )
// }

// async fn revoke_capsule(
//     State(state): State<AppState>,
//     Path(capsule_id): Path<String>,
// ) -> impl IntoResponse {
//     let mut map = state.capsules.write().unwrap();
//     let Some(rec) = map.get_mut(&capsule_id) else {
//         return (
//             StatusCode::NOT_FOUND,
//             Json(serde_json::json!({ "error": "Capsule not found." })),
//         );
//     };
//     rec.half_b.clear();
//     rec.status = "Revoked".to_string();
//     let receipt = make_burn_receipt(&capsule_id, "Manually revoked (RAM wiped)");
//     rec.burn_receipt = Some(receipt.clone());
//     (StatusCode::OK, Json(serde_json::to_value(receipt).unwrap()))
// }

// async fn list_records(State(state): State<AppState>) -> impl IntoResponse {
//     let map = state.capsules.read().unwrap();
//     let out: Vec<PublicRecord> = map
//         .values()
//         .map(|r| PublicRecord {
//             capsule_id: r.capsule_id.clone(),
//             doc_name: r.doc_name.clone(),
//             recipient_name: r.recipient_name.clone(),
//             masked_mobile: r.masked_mobile.clone(),
//             purpose_note: r.purpose_note.clone(),
//             status: r.status.clone(),
//             open_count: r.open_count,
//             blocked_attempts: r.blocked_attempts,
//             one_time_view: r.one_time_view,
//             expires_at: r.expires_at.to_rfc3339(),
//             created_at: r.created_at.to_rfc3339(),
//             burn_receipt: r.burn_receipt.clone(),
//         })
//         .collect();
//     Json(out)
// }

// #[tokio::main]
// async fn main() {
//     let state = AppState {
//         capsules: Arc::new(RwLock::new(HashMap::new())),
//         http: Client::new(),
//         jwks_cache: Arc::new(AsyncMutex::new(JwksCache {
//             jwks: None,
//             fetched_at: Instant::now() - Duration::from_secs(7200),
//         })),
//     };

//     let cors = CorsLayer::new()
//         .allow_origin(Any)
//         .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
//         .allow_headers([axum::http::header::CONTENT_TYPE]);

//     let app = Router::new()
//         .route("/health", get(health))
//         .route("/api/capsules", post(create_capsule))
//         .route("/api/capsules/:id/unlock", post(unlock_capsule))
//         .route("/api/capsules/:id/extend", post(extend_capsule))
//         .route("/api/capsules/:id/revoke", post(revoke_capsule))
//         .route("/api/records", get(list_records))
//         .layer(cors)
//         .with_state(state);

//     let port: u16 = env::var("PORT")
//         .ok()
//         .and_then(|p| p.parse().ok())
//         .unwrap_or(8080);
//     let addr = SocketAddr::from(([0, 0, 0, 0], port));
//     println!("CipherLock Rust Relay listening on {}", addr);

//     let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
//     axum::serve(listener, app).await.unwrap();
// }





use axum::{
    extract::{Path, State},
    http::{Method, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, FixedOffset, Timelike, Utc};
use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    env,
    net::SocketAddr,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};
use tokio::sync::Mutex as AsyncMutex;
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;

const FIREBASE_PROJECT_ID: &str = "cipherlock-1d1e6";
const GOOGLE_JWKS_URL: &str =
    "https://www.googleapis.com/service_accounts/v1/jwk/securetoken@system.gserviceaccount.com";

#[derive(Clone, Debug)]
struct CapsuleRecord {
    capsule_id: String,
    doc_name: String,
    recipient_name: String,
    masked_mobile: String,
    allowed_mobile_hash: String,
    purpose_note: String,
    half_b: String,
    one_time_view: bool,
    pin_hash: Option<String>,
    time_window_start: Option<String>, // "HH:MM" in IST
    time_window_end: Option<String>,   // "HH:MM" in IST
    quorum_required: u32,
    quorum_approvers: HashSet<String>,
    bound_device_id: Option<String>,
    status: String, // "Active" | "Opened" | "Revoked" | "Expired"
    open_count: u32,
    blocked_attempts: u32,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    burn_receipt: Option<BurnReceipt>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct BurnReceipt {
    capsule_id: String,
    destroyed_at: String,
    reason: String,
    signature: String,
}

#[derive(Serialize)]
struct PublicRecord {
    capsule_id: String,
    doc_name: String,
    recipient_name: String,
    masked_mobile: String,
    purpose_note: String,
    status: String,
    open_count: u32,
    blocked_attempts: u32,
    one_time_view: bool,
    expires_at: String,
    created_at: String,
    burn_receipt: Option<BurnReceipt>,
}

#[derive(Deserialize)]
struct CreateCapsuleReq {
    doc_name: String,
    recipient_name: String,
    masked_mobile: String,
    allowed_mobile_hash: String,
    purpose_note: String,
    half_b: String,
    ttl_minutes: Option<i64>,
    one_time_view: Option<bool>,
    pin_hash: Option<String>,
    time_window_start: Option<String>,
    time_window_end: Option<String>,
    quorum_required: Option<u32>,
}

#[derive(Serialize)]
struct CreateCapsuleRes {
    capsule_id: String,
    expires_at: String,
}

#[derive(Deserialize)]
struct RegisterPasskeyReq {
    mobile_hash: String,
    credential_id: String,
}

#[derive(Deserialize)]
struct UnlockReq {
    mobile_hash: String,
    firebase_id_token: Option<String>,
    passkey_credential_id: Option<String>,
    passkey_signature: Option<String>,
    pin_hash: Option<String>,
    device_id: Option<String>,
    #[allow(dead_code)]
    client_time: Option<String>, // Ignored for enforcement; server uses authoritative IST clock
}

#[derive(Serialize)]
struct UnlockRes {
    half_b: String,
    quorum_approvals: u32,
    quorum_required: u32,
    auth_method: String,
}

#[derive(Deserialize)]
struct ExtendReq {
    add_minutes: i64,
}

#[derive(Debug, Deserialize)]
struct FirebaseClaims {
    #[allow(dead_code)]
    aud: String,
    #[allow(dead_code)]
    iss: String,
    sub: String,
    #[allow(dead_code)]
    exp: usize,
    phone_number: Option<String>,
}

struct JwksCache {
    jwks: Option<JwkSet>,
    fetched_at: Instant,
}

#[derive(Clone)]
struct AppState {
    capsules: Arc<RwLock<HashMap<String, CapsuleRecord>>>,
    /// Maps mobile_hash -> set of registered passkey credential_ids
    passkeys: Arc<RwLock<HashMap<String, HashSet<String>>>>,
    http: Client,
    jwks_cache: Arc<AsyncMutex<JwksCache>>,
}

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect()
}

fn compute_receipt_signature(capsule_id: &str, destroyed_at: &str, reason: &str) -> String {
    sha256_hex(&format!("BURN|{}|{}|{}", capsule_id, destroyed_at, reason))
}

fn current_ist_hhmm() -> String {
    let ist = FixedOffset::east_opt(5 * 3600 + 30 * 60).unwrap();
    let now_ist = Utc::now().with_timezone(&ist);
    format!("{:02}:{:02}", now_ist.hour(), now_ist.minute())
}

fn within_time_window(start: &Option<String>, end: &Option<String>) -> bool {
    match (start, end) {
        (Some(s), Some(e)) if !s.is_empty() && !e.is_empty() => {
            let cur = current_ist_hhmm();
            cur >= *s && cur <= *e
        }
        _ => true,
    }
}

fn make_burn_receipt(capsule_id: &str, reason: &str) -> BurnReceipt {
    let destroyed_at = Utc::now().to_rfc3339();
    let signature = compute_receipt_signature(capsule_id, &destroyed_at, reason);
    BurnReceipt {
        capsule_id: capsule_id.to_string(),
        destroyed_at,
        reason: reason.to_string(),
        signature,
    }
}

async fn get_jwks(state: &AppState, force_refresh: bool) -> Result<JwkSet, String> {
    let mut cache = state.jwks_cache.lock().await;
    if !force_refresh {
        if let Some(ref set) = cache.jwks {
            if cache.fetched_at.elapsed() < Duration::from_secs(3600) {
                return Ok(set.clone());
            }
        }
    }

    let resp = state
        .http
        .get(GOOGLE_JWKS_URL)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| format!("Failed to fetch Google JWKS: {}", e))?;

    let jwks: JwkSet = resp
        .json()
        .await
        .map_err(|e| format!("Failed to parse Google JWKS: {}", e))?;

    cache.jwks = Some(jwks.clone());
    cache.fetched_at = Instant::now();
    Ok(jwks)
}

fn phone_matches_mobile_hash(phone_number: &str, expected_hash: &str) -> bool {
    let trimmed = phone_number.trim();
    if sha256_hex(trimmed) == expected_hash {
        return true;
    }
    let digits_only: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if sha256_hex(&digits_only) == expected_hash {
        return true;
    }
    if digits_only.len() >= 10 {
        let last10 = &digits_only[digits_only.len() - 10..];
        if sha256_hex(last10) == expected_hash {
            return true;
        }
    }
    false
}

async fn verify_firebase_jwt(state: &AppState, token: &str) -> Result<FirebaseClaims, String> {
    let header =
        decode_header(token).map_err(|e| format!("Malformed Firebase JWT header: {}", e))?;
    let kid = header
        .kid
        .ok_or_else(|| "Firebase JWT missing 'kid' header.".to_string())?;

    let mut jwks = get_jwks(state, false).await?;
    let jwk = match jwks.find(&kid) {
        Some(k) => k,
        None => {
            jwks = get_jwks(state, true).await?;
            jwks.find(&kid)
                .ok_or_else(|| "Unknown signing key ID (kid) in Firebase JWT.".to_string())?
        }
    };

    let decoding_key = DecodingKey::from_jwk(jwk)
        .map_err(|e| format!("Invalid Google JWK key format: {}", e))?;

    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_audience(&[FIREBASE_PROJECT_ID]);
    validation.set_issuer(&[format!(
        "https://securetoken.google.com/{}",
        FIREBASE_PROJECT_ID
    )]);
    validation.validate_exp = true;

    let token_data = decode::<FirebaseClaims>(token, &decoding_key, &validation)
        .map_err(|e| format!("Firebase JWT verification failed: {}", e))?;

    if token_data.claims.sub.trim().is_empty() {
        return Err("Firebase JWT has empty 'sub' claim.".to_string());
    }

    Ok(token_data.claims)
}

async fn health() -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "status": "ok",
            "service": "cipherlock-relay",
            "jwt_verification": "enabled",
            "passkey_unlock": "enabled"
        })),
    )
}

async fn register_passkey(
    State(state): State<AppState>,
    Json(req): Json<RegisterPasskeyReq>,
) -> impl IntoResponse {
    let mobile_hash = req.mobile_hash.trim().to_string();
    let credential_id = req.credential_id.trim().to_string();

    if mobile_hash.is_empty() || credential_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "mobile_hash and credential_id are required." })),
        );
    }

    let mut pk_map = state.passkeys.write().unwrap();
    pk_map
        .entry(mobile_hash)
        .or_default()
        .insert(credential_id);

    (
        StatusCode::OK,
        Json(serde_json::json!({ "status": "registered" })),
    )
}

async fn create_capsule(
    State(state): State<AppState>,
    Json(req): Json<CreateCapsuleReq>,
) -> impl IntoResponse {
    let ttl = req.ttl_minutes.unwrap_or(60).clamp(1, 10_080);
    let now = Utc::now();
    let expires_at = now + chrono::Duration::minutes(ttl);
    let raw_id = Uuid::new_v4().simple().to_string();
    let capsule_id = format!("cp_{}", &raw_id[..8]);

    let record = CapsuleRecord {
        capsule_id: capsule_id.clone(),
        doc_name: req.doc_name,
        recipient_name: req.recipient_name,
        masked_mobile: req.masked_mobile,
        allowed_mobile_hash: req.allowed_mobile_hash,
        purpose_note: req.purpose_note,
        half_b: req.half_b,
        one_time_view: req.one_time_view.unwrap_or(true),
        pin_hash: req.pin_hash.filter(|s| !s.is_empty()),
        time_window_start: req.time_window_start.filter(|s| !s.is_empty()),
        time_window_end: req.time_window_end.filter(|s| !s.is_empty()),
        quorum_required: req.quorum_required.unwrap_or(1).max(1),
        quorum_approvers: HashSet::new(),
        bound_device_id: None,
        status: "Active".to_string(),
        open_count: 0,
        blocked_attempts: 0,
        created_at: now,
        expires_at,
        burn_receipt: None,
    };

    state
        .capsules
        .write()
        .unwrap()
        .insert(capsule_id.clone(), record);

    (
        StatusCode::CREATED,
        Json(CreateCapsuleRes {
            capsule_id,
            expires_at: expires_at.to_rfc3339(),
        }),
    )
}

async fn unlock_capsule(
    State(state): State<AppState>,
    Path(capsule_id): Path<String>,
    Json(req): Json<UnlockReq>,
) -> impl IntoResponse {
    let auth_method: String;

    // 1. Verify identity via EITHER Firebase JWT OR registered Passkey assertion
    let has_firebase = req
        .firebase_id_token
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let has_passkey = req
        .passkey_credential_id
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
        && req
            .passkey_signature
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);

    if has_firebase {
        let token = req.firebase_id_token.as_deref().unwrap().trim();
        let claims = match verify_firebase_jwt(&state, token).await {
            Ok(c) => c,
            Err(msg) => {
                if let Some(rec) = state.capsules.write().unwrap().get_mut(&capsule_id) {
                    rec.blocked_attempts += 1;
                }
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({ "error": msg })),
                );
            }
        };

        // 2. Ensure the verified Firebase phone_number matches the submitted mobile_hash
        match claims.phone_number.as_deref() {
            Some(phone) if phone_matches_mobile_hash(phone, &req.mobile_hash) => {}
            Some(_) => {
                if let Some(rec) = state.capsules.write().unwrap().get_mut(&capsule_id) {
                    rec.blocked_attempts += 1;
                }
                return (
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({
                        "error": "Verified OTP phone number does not match the submitted mobile number."
                    })),
                );
            }
            None => {
                if let Some(rec) = state.capsules.write().unwrap().get_mut(&capsule_id) {
                    rec.blocked_attempts += 1;
                }
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({
                        "error": "Firebase token does not contain a verified phone_number claim."
                    })),
                );
            }
        }
        auth_method = "firebase_otp".to_string();
    } else if has_passkey {
        let cred_id = req.passkey_credential_id.as_deref().unwrap().trim();
        let registered = state
            .passkeys
            .read()
            .unwrap()
            .get(&req.mobile_hash)
            .map(|set| set.contains(cred_id))
            .unwrap_or(false);

        if !registered {
            if let Some(rec) = state.capsules.write().unwrap().get_mut(&capsule_id) {
                rec.blocked_attempts += 1;
            }
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error": "Passkey not registered for this mobile number. Please register once or use SMS OTP."
                })),
            );
        }
        auth_method = "passkey".to_string();
    } else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "error": "Missing authentication: provide either a Firebase OTP token or a registered Passkey assertion."
            })),
        );
    }

    let mut map = state.capsules.write().unwrap();
    let Some(rec) = map.get_mut(&capsule_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "Capsule not found in RAM (expired, revoked, or server restarted)."
            })),
        );
    };

    // 3. Status & Expiration check
    if rec.status == "Revoked" || rec.status == "Expired" {
        rec.blocked_attempts += 1;
        return (
            StatusCode::GONE,
            Json(serde_json::json!({
                "error": format!("Capsule is {} and permanently burned.", rec.status)
            })),
        );
    }
    if Utc::now() >= rec.expires_at {
        rec.status = "Expired".to_string();
        rec.half_b.clear();
        rec.burn_receipt = Some(make_burn_receipt(&capsule_id, "Auto-expired (TTL reached)"));
        return (
            StatusCode::GONE,
            Json(serde_json::json!({
                "error": "Capsule expired and unlock key was purged from RAM."
            })),
        );
    }

    // 4. Server-side Business-Hours Time Window check (IST)
    if !within_time_window(&rec.time_window_start, &rec.time_window_end) {
        rec.blocked_attempts += 1;
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": format!(
                    "Outside allowed time window ({} - {} IST).",
                    rec.time_window_start.clone().unwrap_or_default(),
                    rec.time_window_end.clone().unwrap_or_default()
                )
            })),
        );
    }

    // 5. Server-side Device-Bound Session Lock check
    if let Some(ref bound) = rec.bound_device_id {
        if req.device_id.as_deref() != Some(bound.as_str()) {
            rec.blocked_attempts += 1;
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": "Access blocked: capsule is bound to the first unlocked device."
                })),
            );
        }
    }

    // 6. Server-side 4-Digit PIN Hash check
    if let Some(ref expected_pin) = rec.pin_hash {
        if req.pin_hash.as_deref() != Some(expected_pin.as_str()) {
            rec.blocked_attempts += 1;
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "error": "Incorrect 4-digit Capsule PIN." })),
            );
        }
    }

    // 7. Recipient Mobile Hash check (1-of-1) or Quorum approval (2-of-N)
    if rec.quorum_required == 1 && req.mobile_hash != rec.allowed_mobile_hash {
        rec.blocked_attempts += 1;
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": "Mobile number does not match the intended recipient."
            })),
        );
    }

    if rec.quorum_required > 1 {
        rec.quorum_approvers.insert(req.mobile_hash.clone());
        let count = rec.quorum_approvers.len() as u32;
        if count < rec.quorum_required {
            return (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({
                    "message": format!("Quorum approval {}/{} recorded.", count, rec.quorum_required),
                    "quorum_approvals": count,
                    "quorum_required": rec.quorum_required
                })),
            );
        }
    }

    // 8. Bind device on first successful unlock
    if rec.bound_device_id.is_none() {
        if let Some(dev_id) = req.device_id.filter(|s| !s.is_empty()) {
            rec.bound_device_id = Some(dev_id);
        }
    }

    let key_out = rec.half_b.clone();
    rec.open_count += 1;
    rec.status = "Opened".to_string();

    if rec.one_time_view {
        rec.half_b.clear();
        rec.status = "Revoked".to_string();
        rec.burn_receipt = Some(make_burn_receipt(
            &capsule_id,
            "One-time view consumed & burned",
        ));
    }

    (
        StatusCode::OK,
        Json(
            serde_json::to_value(UnlockRes {
                half_b: key_out,
                quorum_approvals: rec.quorum_approvers.len() as u32,
                quorum_required: rec.quorum_required,
                auth_method,
            })
            .unwrap(),
        ),
    )
}

async fn extend_capsule(
    State(state): State<AppState>,
    Path(capsule_id): Path<String>,
    Json(req): Json<ExtendReq>,
) -> impl IntoResponse {
    let mut map = state.capsules.write().unwrap();
    let Some(rec) = map.get_mut(&capsule_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Capsule not found." })),
        );
    };
    if rec.status == "Revoked" || rec.status == "Expired" {
        return (
            StatusCode::GONE,
            Json(serde_json::json!({ "error": "Cannot extend a burned capsule." })),
        );
    }
    let add = req.add_minutes.clamp(1, 1440);
    rec.expires_at = rec.expires_at + chrono::Duration::minutes(add);
    (
        StatusCode::OK,
        Json(serde_json::json!({ "expires_at": rec.expires_at.to_rfc3339() })),
    )
}

async fn revoke_capsule(
    State(state): State<AppState>,
    Path(capsule_id): Path<String>,
) -> impl IntoResponse {
    let mut map = state.capsules.write().unwrap();
    let Some(rec) = map.get_mut(&capsule_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Capsule not found." })),
        );
    };
    rec.half_b.clear();
    rec.status = "Revoked".to_string();
    let receipt = make_burn_receipt(&capsule_id, "Manually revoked (RAM wiped)");
    rec.burn_receipt = Some(receipt.clone());
    (StatusCode::OK, Json(serde_json::to_value(receipt).unwrap()))
}

async fn list_records(State(state): State<AppState>) -> impl IntoResponse {
    let map = state.capsules.read().unwrap();
    let out: Vec<PublicRecord> = map
        .values()
        .map(|r| PublicRecord {
            capsule_id: r.capsule_id.clone(),
            doc_name: r.doc_name.clone(),
            recipient_name: r.recipient_name.clone(),
            masked_mobile: r.masked_mobile.clone(),
            purpose_note: r.purpose_note.clone(),
            status: r.status.clone(),
            open_count: r.open_count,
            blocked_attempts: r.blocked_attempts,
            one_time_view: r.one_time_view,
            expires_at: r.expires_at.to_rfc3339(),
            created_at: r.created_at.to_rfc3339(),
            burn_receipt: r.burn_receipt.clone(),
        })
        .collect();
    Json(out)
}

#[tokio::main]
async fn main() {
    let state = AppState {
        capsules: Arc::new(RwLock::new(HashMap::new())),
        passkeys: Arc::new(RwLock::new(HashMap::new())),
        http: Client::new(),
        jwks_cache: Arc::new(AsyncMutex::new(JwksCache {
            jwks: None,
            fetched_at: Instant::now() - Duration::from_secs(7200),
        })),
    };

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([axum::http::header::CONTENT_TYPE]);

    let app = Router::new()
        .route("/health", get(health))
        .route("/api/passkeys/register", post(register_passkey))
        .route("/api/capsules", post(create_capsule))
        .route("/api/capsules/:id/unlock", post(unlock_capsule))
        .route("/api/capsules/:id/extend", post(extend_capsule))
        .route("/api/capsules/:id/revoke", post(revoke_capsule))
        .route("/api/records", get(list_records))
        .layer(cors)
        .with_state(state);

    let port: u16 = env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    println!("CipherLock Rust Relay listening on {}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}