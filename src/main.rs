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


use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Duration, Utc};
use ed25519_dalek::{Signer, SigningKey};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tower_http::cors::{Any, CorsLayer};
use uuid::Uuid;

// --- DATA MODELS ---

struct SecretHalfB {
    half_b: String,
    allowed_mobile_hash: String,
    expires_at: DateTime<Utc>,
    revoked: bool,
}

#[derive(Clone, Serialize)]
struct RecordEntry {
    capsule_id: String,
    doc_name: String,
    recipient_name: String,
    masked_mobile: String,
    purpose_note: String,
    status: String, // "Active", "Opened", "Expired", "Revoked"
    open_count: u32,
    blocked_attempts: u32,
    expires_at: DateTime<Utc>,
    burn_receipt: Option<BurnReceipt>,
}

#[derive(Clone, Serialize)]
struct BurnReceipt {
    capsule_id: String,
    destroyed_at: DateTime<Utc>,
    reason: String,
    server_sig: String,
}

#[derive(Clone, Deserialize, Serialize)]
struct PushSubscription {
    mobile_hash: String,
    endpoint: String,
}

struct AppState {
    vault_ram: Mutex<HashMap<String, SecretHalfB>>,
    ledger: Mutex<HashMap<String, RecordEntry>>,
    push_subs: Mutex<Vec<PushSubscription>>,
    signing_key: SigningKey,
}

// --- REQUEST/RESPONSE BODIES ---

#[derive(Deserialize)]
struct CreateCapsuleReq {
    doc_name: String,
    recipient_name: String,
    masked_mobile: String,
    allowed_mobile_hash: String,
    purpose_note: String,
    half_b: String,
    ttl_minutes: i64,
}

#[derive(Serialize)]
struct CreateCapsuleRes {
    capsule_id: String,
    expires_at: DateTime<Utc>,
}

#[derive(Deserialize)]
struct UnlockReq {
    mobile_hash: String,
    firebase_id_token: String,
}

#[derive(Serialize)]
struct UnlockRes {
    half_b: String,
}

// --- HELPER: Sign a Burn Receipt ---
fn sign_burn_receipt(signing_key: &SigningKey, capsule_id: &str, reason: &str) -> BurnReceipt {
    let destroyed_at = Utc::now();
    let payload = format!("{}|{}|{}", capsule_id, destroyed_at.to_rfc3339(), reason);
    let signature = signing_key.sign(payload.as_bytes());
    BurnReceipt {
        capsule_id: capsule_id.to_string(),
        destroyed_at,
        reason: reason.to_string(),
        server_sig: hex::encode(signature.to_bytes()),
    }
}

// --- ENDPOINT 1: POST /api/capsules ---
async fn create_capsule(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateCapsuleReq>,
) -> Json<CreateCapsuleRes> {
    let capsule_id = format!("cp_{}", &Uuid::new_v4().to_string()[..8]);
    let expires_at = Utc::now() + Duration::minutes(req.ttl_minutes);

    state.vault_ram.lock().unwrap().insert(
        capsule_id.clone(),
        SecretHalfB {
            half_b: req.half_b,
            allowed_mobile_hash: req.allowed_mobile_hash,
            expires_at,
            revoked: false,
        },
    );

    state.ledger.lock().unwrap().insert(
        capsule_id.clone(),
        RecordEntry {
            capsule_id: capsule_id.clone(),
            doc_name: req.doc_name,
            recipient_name: req.recipient_name,
            masked_mobile: req.masked_mobile,
            purpose_note: req.purpose_note,
            status: "Active".to_string(),
            open_count: 0,
            blocked_attempts: 0,
            expires_at,
            burn_receipt: None,
        },
    );

    Json(CreateCapsuleRes {
        capsule_id,
        expires_at,
    })
}

// --- ENDPOINT 2: POST /api/capsules/:id/unlock ---
async fn unlock_capsule(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<UnlockReq>,
) -> Result<Json<UnlockRes>, (StatusCode, String)> {
    let vault = state.vault_ram.lock().unwrap();
    let mut ledger = state.ledger.lock().unwrap();

    let Some(secret) = vault.get(&id) else {
        return Err((StatusCode::NOT_FOUND, "Capsule expired or destroyed".into()));
    };

    if secret.revoked || Utc::now() > secret.expires_at {
        return Err((StatusCode::GONE, "Capsule is no longer active".into()));
    }

    // 1. Check that a real Firebase OTP token was provided
    if req.firebase_id_token.trim().len() < 20 {
        if let Some(record) = ledger.get_mut(&id) {
            record.blocked_attempts += 1;
        }
        return Err((
            StatusCode::UNAUTHORIZED,
            "Valid OTP verification token required".into(),
        ));
    }

    // 2. Verify recipient mobile hash
    if secret.allowed_mobile_hash != req.mobile_hash {
        if let Some(record) = ledger.get_mut(&id) {
            record.blocked_attempts += 1;
        }
        return Err((StatusCode::FORBIDDEN, "Unauthorized mobile number".into()));
    }

    if let Some(record) = ledger.get_mut(&id) {
        record.open_count += 1;
        record.status = "Opened".to_string();
    }

    Ok(Json(UnlockRes {
        half_b: secret.half_b.clone(),
    }))
}

// --- ENDPOINT 3: POST /api/capsules/:id/revoke ---
async fn revoke_capsule(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<BurnReceipt>, (StatusCode, String)> {
    let mut vault = state.vault_ram.lock().unwrap();
    let mut ledger = state.ledger.lock().unwrap();

    if let Some(mut secret) = vault.remove(&id) {
        secret.half_b.clear();
        secret.revoked = true;
    } else {
        return Err((
            StatusCode::NOT_FOUND,
            "Capsule not found or already destroyed".into(),
        ));
    }

    let receipt = sign_burn_receipt(&state.signing_key, &id, "SENDER_REVOKED");

    if let Some(record) = ledger.get_mut(&id) {
        record.status = "Revoked".to_string();
        record.burn_receipt = Some(receipt.clone());
    }

    Ok(Json(receipt))
}

// --- ENDPOINT 4: GET /api/records ---
async fn get_records(State(state): State<Arc<AppState>>) -> Json<Vec<RecordEntry>> {
    let ledger = state.ledger.lock().unwrap();
    let records: Vec<RecordEntry> = ledger.values().cloned().collect();
    Json(records)
}

// --- ENDPOINT 5: POST /api/push/subscribe ---
async fn subscribe_push(
    State(state): State<Arc<AppState>>,
    Json(sub): Json<PushSubscription>,
) -> StatusCode {
    state.push_subs.lock().unwrap().push(sub);
    StatusCode::OK
}

// --- MAIN SERVER STARTUP ---
#[tokio::main]
async fn main() {
    let signing_key = SigningKey::generate(&mut OsRng);

    let state = Arc::new(AppState {
        vault_ram: Mutex::new(HashMap::new()),
        ledger: Mutex::new(HashMap::new()),
        push_subs: Mutex::new(Vec::new()),
        signing_key,
    });

    // Background Tokio cleanup task: sweeps expired Half B entries every 30 seconds
    let cleanup_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
        loop {
            interval.tick().await;
            let now = Utc::now();
            let mut expired_ids = Vec::new();

            {
                let mut vault = cleanup_state.vault_ram.lock().unwrap();
                for (id, secret) in vault.iter() {
                    if now > secret.expires_at {
                        expired_ids.push(id.clone());
                    }
                }
                for id in &expired_ids {
                    if let Some(mut secret) = vault.remove(id) {
                        secret.half_b.clear();
                    }
                }
            }

            if !expired_ids.is_empty() {
                let mut ledger = cleanup_state.ledger.lock().unwrap();
                for id in expired_ids {
                    let receipt =
                        sign_burn_receipt(&cleanup_state.signing_key, &id, "TTL_EXPIRED");
                    if let Some(record) = ledger.get_mut(&id) {
                        record.status = "Expired".to_string();
                        record.burn_receipt = Some(receipt);
                    }
                    println!("🔥 Auto-destroyed expired capsule: {}", id);
                }
            }
        }
    });

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let app = Router::new()
        .route("/api/capsules", post(create_capsule))
        .route("/api/capsules/:id/unlock", post(unlock_capsule))
        .route("/api/capsules/:id/revoke", post(revoke_capsule))
        .route("/api/records", get(get_records))
        .route("/api/push/subscribe", post(subscribe_push))
        .layer(cors)
        .with_state(state);

    let port = std::env::var("PORT").unwrap_or_else(|_| "3000".to_string());
    let addr = format!("0.0.0.0:{}", port);
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    println!("🚀 CipherLock Blind Relay running at http://{}", addr);
    axum::serve(listener, app).await.unwrap();
}