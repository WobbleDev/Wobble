//! Synchronous Direct Sync boundary. All keys and delivery records belong to the host database.
use super::*;
use crate::sync::crypto::verify_ed25519;
use crate::sync::lifecycle::worksite_sync_status;

pub fn onion_address(seed: &[u8; 32]) -> String {
    use sha3::{Digest, Sha3_256};
    let public = ed25519_dalek::SigningKey::from_bytes(seed)
        .verifying_key()
        .to_bytes();
    let checksum = Sha3_256::new()
        .chain_update(b".onion checksum")
        .chain_update(public)
        .chain_update([3])
        .finalize();
    let mut data = [0; 35];
    data[..32].copy_from_slice(&public);
    data[32..34].copy_from_slice(&checksum[..2]);
    data[34] = 3;
    format!(
        "{}.onion",
        data_encoding::BASE32_NOPAD
            .encode(&data)
            .to_ascii_lowercase()
    )
}
pub(super) fn auth_public(seed: &[u8; 32]) -> [u8; 32] {
    x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(*seed)).to_bytes()
}
pub fn ticket_access(secret: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(blake3::derive_key(
        "Wobble direct enrollment discovery v1",
        secret,
    ))
}
fn invalid() -> Error {
    Error::coded("sync_invalid_direct", "Invalid direct sync request.")
}
pub struct DirectState {
    pub nickname: String,
    pub onion: Zeroizing<[u8; 32]>,
    pub auth: Zeroizing<[u8; 32]>,
    pub allowed: Vec<[u8; 32]>,
    pub peers: BTreeMap<String, String>,
    pub local: String,
}
pub fn direct_state(conn: &Connection, ws: &str) -> Result<DirectState> {
    require_active(conn, ws)?;
    let local = device(conn)?.device_id;
    let (_, _, _, registry) = load_current_epoch_material(conn, ws)?;
    let (nickname,onion,auth)=conn.query_row("SELECT arti_hs_nickname,arti_onion_secret_key,arti_client_auth_secret_key FROM sync_worksite_state WHERE worksite_id=?1 AND sync_mode='direct_arti'",[ws],|r|Ok((r.get(0)?,Zeroizing::new(r.get::<_,[u8;32]>(1)?),Zeroizing::new(r.get::<_,[u8;32]>(2)?))))?;
    let mut allowed = vec![auth_public(&auth)];
    let mut peers = BTreeMap::new();
    for peer in registry
        .active_peers
        .values()
        .filter(|p| p.device_id != local)
    {
        allowed.push(peer.arti_client_auth_public_key.ok_or_else(invalid)?);
        peers.insert(
            peer.device_id.clone(),
            peer.arti_onion_address.clone().ok_or_else(invalid)?,
        );
    }
    let mut stmt=conn.prepare("SELECT bootstrap_secret FROM sync_pending_invites WHERE worksite_id=?1 AND (submitted=1 OR unixepoch(created_at)+1800>unixepoch())")?;
    for key in stmt.query_map([ws], |r| Ok(Zeroizing::new(r.get::<_, [u8; 32]>(0)?)))? {
        let secret = key?;
        allowed.push(auth_public(&ticket_access(&secret)));
    }
    let mut stmt=conn.prepare("SELECT direct_auth_public FROM sync_pending_approvals WHERE worksite_id=?1 AND direct_auth_public IS NOT NULL")?;
    for key in stmt.query_map([ws], |r| r.get(0))? {
        allowed.push(key?);
    }
    allowed.sort();
    allowed.dedup();
    Ok(DirectState {
        nickname,
        onion,
        auth,
        allowed,
        peers,
        local,
    })
}

pub fn create_direct_invite(conn: &Connection, ws: &str) -> Result<Invite> {
    direct_state(conn, ws)?;
    create_join_invite(conn, ws)
}
pub fn direct_request(
    conn: &Connection,
    ticket: &Invite,
) -> Result<(JoinRequest, EnrolledArtiKeys)> {
    if ticket.mode != SyncMode::DirectArti {
        return Err(invalid());
    }
    let onion = random_32()?;
    let auth = random_32()?;
    let request = JoinRequest::with_endpoint(
        ticket.worksite_tag,
        &load_or_create_device_identity(conn)?,
        &ticket.bootstrap_secret,
        Some(auth_public(&auth)),
        None,
        Some(onion_address(&onion)),
    )?;
    Ok((
        request,
        EnrolledArtiKeys {
            client_auth_secret_key: auth,
            onion_secret_key: Some(onion),
        },
    ))
}
/// An exact retransmission can retrieve the approval until the joiner confirms installation.
pub fn direct_submission(
    conn: &Connection,
    ws: &str,
    id: &[u8; 16],
    bytes: &[u8],
) -> Result<Option<Vec<u8>>> {
    require_active(conn, ws)?;
    let request = JoinRequest::decode(bytes)?;
    let hash = blake3::hash(bytes);
    if let Some(reply)=conn.query_row("SELECT approval_bytes FROM sync_pending_approvals WHERE worksite_id=?1 AND invite_id=?2 AND direct_request_hash=?3",params![ws,id,hash.as_bytes()],|r|r.get(0)).optional()?{return Ok(Some(reply))}
    let secret=conn.query_row("SELECT bootstrap_secret FROM sync_pending_invites WHERE worksite_id=?1 AND invite_id=?2 AND (request_bytes=?3 OR (request_bytes IS NULL AND unixepoch(created_at)+1800>unixepoch()))",params![ws,id,bytes],|r|Ok(Zeroizing::new(r.get::<_,[u8;32]>(0)?)))?;
    request.verify(
        &load_current_epoch_material(conn, ws)?.2.worksite_tag(),
        &BootstrapSecret::from_bytes(*secret),
    )?;
    if request.arti_client_auth_public_key.is_none() || request.arti_onion_address.is_none() {
        return Err(invalid());
    }
    conn.execute("UPDATE sync_pending_invites SET submitted=1,request_bytes=?3,ticket_text=NULL WHERE worksite_id=?1 AND invite_id=?2",params![ws,id,bytes])?;
    Ok(None)
}
pub fn direct_version(conn: &Connection, ws: &str) -> Result<Vec<u8>> {
    Ok(load_crdt(conn, ws)?.oplog_vv().encode())
}
pub fn missing_envelope(conn: &Connection, ws: &str, vv: &[u8]) -> Result<Option<Vec<u8>>> {
    require_active(conn, ws)?;
    let remote = VersionVector::decode(vv).map_err(|_| invalid())?;
    let doc = load_crdt(conn, ws)?;
    let delta = match doc.compute_missing_delta_for_vv(&remote) {
        Ok(None) => return Ok(None),
        Ok(Some(bytes)) if bytes.len() <= crate::sync::crypto::MAX_DELTA_DECOMPRESSED_BYTES => {
            bytes
        }
        Ok(_) => return seal_snapshot(conn, ws).map(Some),
        Err(e) if e.code() == Some("sync_needs_snapshot") => {
            return seal_snapshot(conn, ws).map(Some)
        }
        Err(e) => return Err(e),
    };
    let (epoch, id, key, _) = load_current_epoch_material(conn, ws)?;
    Ok(Some(
        DataEnvelope::seal(
            DataEnvelopeKind::Delta,
            epoch,
            id,
            &key,
            &device(conn)?,
            ws,
            vec![],
            delta,
        )?
        .1,
    ))
}

fn challenge(ws: &str, nonce: &[u8; 32]) -> Vec<u8> {
    [
        b"Wobble Direct challenge v1".as_slice(),
        nonce,
        ws.as_bytes(),
    ]
    .concat()
}
pub fn direct_proof(conn: &Connection, ws: &str, nonce: &[u8; 32]) -> Result<[u8; 64]> {
    Ok(device(conn)?.sign(&challenge(ws, nonce)))
}
pub fn verify_direct_peer(
    conn: &Connection,
    ws: &str,
    id: &str,
    nonce: &[u8; 32],
    signature: &[u8; 64],
) -> Result<()> {
    require_active(conn, ws)?;
    let registry = load_current_epoch_material(conn, ws)?.3;
    let peer = registry.active_peer(id).ok_or_else(invalid)?;
    if id == device(conn)?.device_id {
        return Err(invalid());
    }
    verify_ed25519(&peer.ed25519_public_key, &challenge(ws, nonce), signature)
}

pub fn direct_rotations(conn: &Connection, ws: &str, epoch: u64) -> Result<Vec<Vec<u8>>> {
    let mut stmt=conn.prepare("SELECT envelope_bytes FROM sync_key_rotations WHERE worksite_id=?1 AND epoch>=?2 ORDER BY epoch,rowid LIMIT 64")?;
    let rows = stmt.query_map(
        params![ws, i64::try_from(epoch).map_err(|_| invalid())?],
        |r| r.get(0),
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn has_pending_direct_join_attempts(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_join_attempts WHERE onion_key IS NOT NULL)",
        [],
        |r| r.get(0),
    )?)
}

pub fn direct_pending(conn: &Connection, ws: &str) -> Result<Vec<[u8; 32]>> {
    let mut stmt = conn.prepare(
        "SELECT envelope_id FROM sync_outbox WHERE worksite_id=?1 ORDER BY rowid LIMIT 256",
    )?;
    let rows = stmt.query_map([ws], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Skip rows waiting only on other devices. Otherwise an offline device
/// could keep the first batch at the head of every connected peer's queue.
pub fn direct_pending_for(conn: &Connection, ws: &str, peer: &str) -> Result<Vec<[u8; 32]>> {
    let mut stmt=conn.prepare("SELECT envelope_id FROM sync_outbox WHERE worksite_id=?1 AND EXISTS(SELECT 1 FROM json_each(pending_transports) WHERE value IN ('arti',?2)) ORDER BY rowid LIMIT 256")?;
    let rows = stmt.query_map(params![ws, format!("device:{peer}")], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Only retire the exact batch captured before generating the diff. New writes
/// during the network round and other offline recipients remain outstanding.
pub fn confirm_direct(
    conn: &Connection,
    ws: &str,
    remote: &str,
    epoch: u64,
    batch: &[[u8; 32]],
) -> Result<()> {
    atomically(conn, |conn| {
        let (current, _, _, registry) = load_current_epoch_material(conn, ws)?;
        if current != epoch
            || registry.active_peer(remote).is_none()
            || worksite_sync_status(conn, ws)?.0 != SyncMode::DirectArti
        {
            return Err(invalid());
        }
        let local = device(conn)?.device_id;
        for id in batch {
            let Some(raw)=conn.query_row("SELECT pending_transports FROM sync_outbox WHERE worksite_id=?1 AND envelope_id=?2",params![ws,id],|r|r.get::<_,String>(0)).optional()? else {continue};
            let mut pending: Vec<String> = serde_json::from_str(&raw).map_err(|_| invalid())?;
            if pending == ["arti"] {
                pending = registry
                    .active_peers
                    .keys()
                    .map(|id| format!("device:{id}"))
                    .collect();
            }
            pending.retain(|item| {
                item.strip_prefix("device:").is_some_and(|id| {
                    id != remote && id != local && registry.active_peer(id).is_some()
                })
            });
            if pending.is_empty() {
                conn.execute(
                    "DELETE FROM sync_outbox WHERE worksite_id=?1 AND envelope_id=?2",
                    params![ws, id],
                )?;
            } else {
                conn.execute("UPDATE sync_outbox SET pending_transports=?3 WHERE worksite_id=?1 AND envelope_id=?2",params![ws,id,serde_json::to_string(&pending)?])?;
            }
        }
        Ok(())
    })
}
