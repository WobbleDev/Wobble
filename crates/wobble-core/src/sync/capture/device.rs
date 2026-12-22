//! Local device identity persistence and renaming.
use super::*;

/// Loads the installation's `DeviceIdentity` from `sync_device_identity` if present.
pub fn load_device_identity(conn: &Connection) -> Result<Option<DeviceIdentity>> {
    type Secrets = (String, String, Zeroizing<Vec<u8>>, Zeroizing<Vec<u8>>);
    let row: Option<Secrets> = conn
        .query_row(
            "SELECT device_id, device_name, ed25519_secret_key, x25519_secret_key \
             FROM sync_device_identity WHERE id = 1",
            [],
            |r| {
                let ed = r.get::<_, Vec<u8>>(2).map(Zeroizing::new)?;
                let x = r.get::<_, Vec<u8>>(3).map(Zeroizing::new)?;
                Ok((r.get(0)?, r.get(1)?, ed, x))
            },
        )
        .optional()?;
    let Some((device_id, device_name, ed_vec, x_vec)) = row else {
        return Ok(None);
    };
    let ed: [u8; 32] = ed_vec
        .as_slice()
        .try_into()
        .map_err(|_| Error::Message("Invalid ed25519_secret_key length.".to_owned()))?;
    let x: [u8; 32] = x_vec
        .as_slice()
        .try_into()
        .map_err(|_| Error::Message("Invalid x25519_secret_key length.".to_owned()))?;
    Ok(Some(
        DeviceIdentity::from_raw(device_id, ed, x).with_device_name(&device_name),
    ))
}

/// Loads or creates the installation's `DeviceIdentity` inside `sync_device_identity`.
pub fn load_or_create_device_identity(conn: &Connection) -> Result<DeviceIdentity> {
    if let Some(existing) = load_device_identity(conn)? {
        return Ok(existing);
    }
    let device_id = format!("dev-{}", uuid::Uuid::new_v4());
    let identity = DeviceIdentity::generate_named(device_id, default_device_name())?;
    save_device_identity(conn, &identity)?;
    Ok(identity)
}

/// Persists a specific `DeviceIdentity` (replacing any prior row `id = 1`).
pub fn save_device_identity(conn: &Connection, identity: &DeviceIdentity) -> Result<()> {
    let name = sanitize_or_default_device_name(&identity.device_name);
    conn.execute(
        "INSERT INTO sync_device_identity (id, device_id, device_name, ed25519_secret_key, x25519_secret_key) \
         VALUES (1, ?1, ?2, ?3, ?4) \
         ON CONFLICT(id) DO UPDATE SET \
           device_id = excluded.device_id, \
           device_name = excluded.device_name, \
           ed25519_secret_key = excluded.ed25519_secret_key, \
           x25519_secret_key = excluded.x25519_secret_key",
        params![
            identity.device_id,
            name,
            identity.ed25519_secret_bytes().as_slice(),
            identity.x25519_secret_bytes().as_slice(),
        ],
    )?;
    Ok(())
}

/// Renames the local device identity and refreshes its name in every active synced registry.
pub fn rename_device_on_db(db: &Db, raw_name: &str) -> Result<()> {
    let name = sanitize_device_name(raw_name);
    if name.is_empty() {
        return Err(Error::coded(
            "sync_invalid_device_name",
            "Enter a device name.",
        ));
    }
    crate::sync::crypto::validate_device_name(&name)?;
    atomically(db.conn(), |conn| {
        let identity = load_or_create_device_identity(conn)?;
        conn.execute(
            "UPDATE sync_device_identity SET device_name = ?1 WHERE id = 1",
            params![name],
        )?;
        let worksites: Vec<String> = conn
            .prepare("SELECT worksite_id FROM sync_worksite_state WHERE sync_mode != 'off'")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for worksite_id in worksites {
            let Ok((epoch, _, _, mut registry)) = load_current_epoch_material(conn, &worksite_id)
            else {
                continue;
            };
            let Some(peer) = registry.active_peers.get_mut(&identity.device_id) else {
                continue;
            };
            if peer.device_name == name {
                continue;
            }
            peer.device_name = name.clone();
            let encoded_registry = encode_registry(&registry)?;
            let mut store = load_key_store(conn, &worksite_id)?;
            if let Some(entry) = store.epochs.get_mut(&epoch) {
                entry.registry = registry;
            }
            conn.execute(
                "UPDATE sync_worksite_state SET epoch_keys_blob = ?1, member_registry_blob = ?2 WHERE worksite_id = ?3",
                params![store.encode()?.as_slice(), encoded_registry, worksite_id],
            )?;
        }
        Ok(())
    })
}

pub(super) fn device(conn: &Connection) -> Result<DeviceIdentity> {
    load_device_identity(conn)?
        .ok_or_else(|| Error::coded("sync_missing_identity", "No device identity."))
}
