//! Bounded, alternating request/response frames over an authorized rendezvous.
use super::adapter::Rendezvous;
use crate::{Error, Host, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wobble_core::sync::{capture::*, crypto::*};
use zeroize::Zeroizing;
const SYNC: u8 = 1;
const SUBMIT: u8 = 2;

async fn send<S: Rendezvous + ?Sized>(stream: &mut S, bytes: &[u8]) -> Result<()> {
    let len = u32::try_from(bytes.len()).map_err(|_| Error::TooLarge)?;
    stream.write_u32(len).await.map_err(|_| Error::Network)?;
    stream.write_all(bytes).await.map_err(|_| Error::Network)?;
    stream.flush().await.map_err(|_| Error::Network)
}
async fn read<S: Rendezvous + ?Sized>(stream: &mut S, cap: usize) -> Result<Zeroizing<Vec<u8>>> {
    let len = stream.read_u32().await.map_err(|_| Error::Network)? as usize;
    if len > cap {
        return Err(Error::TooLarge);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(len.min(64 * 1024)));
    AsyncReadExt::take(&mut *stream, len as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| Error::Network)?;
    if bytes.len() != len {
        return Err(Error::Network);
    }
    Ok(bytes)
}

pub async fn accept<H: Host, S: Rendezvous + ?Sized>(
    host: &H,
    ws: &str,
    s: &mut S,
) -> Result<Option<String>> {
    match s.read_u8().await.map_err(|_| Error::Network)? {
        SYNC => Ok(Some(exchange(host, ws, s, None).await?)),
        SUBMIT => {
            let id: [u8; 16] = read(s, 16)
                .await?
                .as_slice()
                .try_into()
                .map_err(|_| Error::Protocol)?;
            let request = read(s, MAX_JOIN_REQUEST_BYTES).await?;
            let approval = host.with_db(|db| direct_submission(db.conn(), ws, &id, &request))?;
            host.sync_updated(ws);
            send(s, approval.as_deref().unwrap_or_default()).await?;
            if let Some(bytes) = approval {
                if read(s, 32).await?.as_slice() != blake3::hash(&bytes).as_bytes() {
                    return Err(Error::Protocol);
                }
                host.with_db(|db| mark_approval_delivered(db.conn(), ws, &id))?;
            }
            Ok(None)
        }
        _ => Err(Error::Protocol),
    }
}
pub async fn join<H: Host, S: Rendezvous + ?Sized>(
    host: &H,
    s: &mut S,
    ticket: &Invite,
    request: &JoinRequest,
    keys: &EnrolledArtiKeys,
    relink: bool,
) -> Result<bool> {
    s.write_u8(SUBMIT).await.map_err(|_| Error::Network)?;
    send(s, &ticket.invite_id).await?;
    send(s, &request.encode()?).await?;
    let bytes = read(
        s,
        DataEnvelopeKind::Snapshot.max_serialized_bytes() + MAX_ROTATION_BYTES,
    )
    .await?;
    if bytes.is_empty() {
        return Ok(false);
    }
    let approval = JoinApproval::decode(&bytes)?;
    host.with_db(|db| {
        if relink {
            relink_restored_worksite_on_db(db, ticket, request, &approval, Some(keys))
        } else {
            join_from_approval_on_db(db, ticket, request, &approval, Some(keys))
        }
    })?;
    send(s, blake3::hash(&bytes).as_bytes()).await?;
    Ok(true)
}
pub async fn sync<H: Host, S: Rendezvous + ?Sized>(
    host: &H,
    ws: &str,
    s: &mut S,
    peer: &str,
) -> Result<()> {
    s.write_u8(SYNC).await.map_err(|_| Error::Network)?;
    exchange(host, ws, s, Some(peer)).await?;
    Ok(())
}

async fn exchange<H: Host, S: Rendezvous + ?Sized>(
    host: &H,
    ws: &str,
    s: &mut S,
    expected: Option<&str>,
) -> Result<String> {
    let mut nonce = [0; 32];
    getrandom::fill(&mut nonce).map_err(|_| Error::Protocol)?;
    let (me, epoch, head) = host.with_db(|db| {
        let (epoch, head, _, _) = load_current_epoch_material(db.conn(), ws)?;
        Ok((direct_state(db.conn(), ws)?.local, epoch, head))
    })?;
    send(s, me.as_bytes()).await?;
    send(s, &nonce).await?;
    send(s, &epoch.to_be_bytes()).await?;
    send(s, &head).await?;
    let id = read(s, 128).await?;
    let peer = std::str::from_utf8(&id).map_err(|_| Error::Protocol)?;
    if expected.is_some_and(|known| known != peer) {
        return Err(Error::Protocol);
    }
    let other = read(s, 32).await?;
    let theirs = u64::from_be_bytes(
        read(s, 8)
            .await?
            .as_slice()
            .try_into()
            .map_err(|_| Error::Protocol)?,
    );
    let peer_head = read(s, 32).await?;
    let challenge = other.as_slice().try_into().map_err(|_| Error::Protocol)?;
    send(
        s,
        &host.with_db(|db| direct_proof(db.conn(), ws, challenge))?,
    )
    .await?;
    let proof = read(s, 64).await?;
    let signature = proof.as_slice().try_into().map_err(|_| Error::Protocol)?;
    host.with_db(|db| verify_direct_peer(db.conn(), ws, peer, &nonce, signature))?;
    host.peer_reachable(ws, peer, true);
    if peer_head.as_slice() != head {
        // Alternate directions to bound buffering even for full snapshots.
        for outbound in [expected.is_some(), expected.is_none()] {
            if outbound {
                for bytes in host.with_db(|db| direct_rotations(db.conn(), ws, theirs))? {
                    send(s, &bytes).await?
                }
                send(s, &[]).await?;
            } else {
                for _ in 0..=64 {
                    let rotation = read(s, MAX_ROTATION_BYTES).await?;
                    if rotation.is_empty() {
                        break;
                    }
                    host.with_db(|db| {
                        let (_, head, _, _) = load_current_epoch_material(db.conn(), ws)?;
                        if blake3::hash(&rotation).as_bytes() != &head {
                            apply_remote_key_rotation_on_db(db, ws, &rotation)?;
                        }
                        Ok(())
                    })?;
                    host.sync_updated(ws);
                }
            }
        }
    }
    host.with_db(|db| verify_direct_peer(db.conn(), ws, peer, &nonce, signature))?;
    for outbound in [expected.is_some(), expected.is_none()] {
        if outbound {
            let vv = read(s, 1024 * 1024).await?;
            let (batch, epoch, bytes, sent) = host.with_db(|db| {
                Ok((
                    direct_pending_for(db.conn(), ws, peer)?,
                    load_current_epoch_material(db.conn(), ws)?.0,
                    missing_envelope(db.conn(), ws, &vv)?,
                    direct_version(db.conn(), ws)?,
                ))
            })?;
            send(s, bytes.as_deref().unwrap_or_default()).await?;
            let ack = read(s, DataEnvelopeKind::Ack.max_serialized_bytes()).await?;
            let changed = host.with_db(|db| {
                let changed = accept_direct_ack(db.conn(), ws, peer, &sent, &ack)?;
                confirm_direct(db.conn(), ws, peer, epoch, &batch)?;
                Ok(changed)
            })?;
            if changed || !batch.is_empty() {
                host.delivery_updated(ws);
            }
        } else {
            send(s, &host.with_db(|db| direct_version(db.conn(), ws))?).await?;
            let bytes = read(s, DataEnvelopeKind::Snapshot.max_serialized_bytes()).await?;
            if !bytes.is_empty() {
                let kind = DataEnvelope::decode(&bytes)?.header.kind;
                let result = host.with_db(|db| match kind {
                    DataEnvelopeKind::Snapshot => apply_remote_snapshot_on_db(db, ws, &bytes),
                    _ => apply_remote_data_envelope_on_db(db, ws, &bytes),
                })?;
                match result {
                    ApplyDataOutcome::Duplicate => {}
                    // Nothing changed, and an older Wobble is sent the same thing every round.
                    ApplyDataOutcome::Deferred { .. } => host.delivery_updated(ws),
                    _ => host.sync_updated(ws),
                }
            }
            send(s, &host.with_db(|db| seal_peer_ack(db.conn(), ws))?).await?;
        }
    }
    let peer_id = peer.to_owned();
    host.with_db(|db| record_last_synced(db.conn(), ws))?;
    Ok(peer_id)
}
