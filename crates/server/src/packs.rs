use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use tokio::time::Instant;
use xo_config::PacksConfig;
use xo_pack::{KEY_BYTES, MAX_PACK_BYTES, MAX_PACKS, Pack, PackDelivery, PackError, PackSet};
use xo_player::Setup;
use xo_protocol::{
    GamePacket, ID_RESOURCE_PACK_CHUNK_REQUEST, PackResponse, ResourcePackChunkRequest,
};

use crate::{BoxError, SPAWN_TIMEOUT, Wire};

pub const PACKS_FOLDER: &str = "packs";
pub const MAX_PACKS_FOLDER_FILES: usize = 256;

const EXTENSIONS: [&str; 2] = ["mcpack", "zip"];
const PACKS_TIMEOUT: Duration = Duration::from_secs(5 * 60);

pub fn read_packs(
    folder: &Path,
    config: &PacksConfig,
    setup: &mut Setup,
) -> Result<PackSet, io::Error> {
    let mut found = packs_in(folder)?;
    for (name, address) in &config.addresses {
        let Some(pack) = found.remove(name) else {
            return Err(missing("packs.urls", name));
        };
        if !pack.is_in_folder() {
            tracing::warn!(
                %name,
                "the game may not open a pack from an address unless its files are inside a folder of the zip"
            );
        }
        let pack = pack.with_address(address);
        found.insert(name.clone(), pack.map_err(|err| wrong(name, &err))?);
    }
    let mut packs = setup.take_packs();
    for name in &config.order {
        packs.push(
            found
                .remove(name)
                .ok_or_else(|| missing("packs.order", name))?,
        );
    }
    packs.extend(found.into_values());
    for pack in &packs {
        let offered = pack.offered();
        tracing::info!(
            name = pack.name(),
            version = %offered.version,
            bytes = offered.size,
            "resource pack ready"
        );
    }
    let is_required = config.is_required || setup.are_packs_required();
    PackSet::new(packs, is_required).map_err(io::Error::other)
}

fn packs_in(folder: &Path) -> Result<BTreeMap<String, Pack>, io::Error> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(err) => return Err(err),
    };
    let mut names = Vec::new();
    for (index, entry) in entries.enumerate() {
        if index == MAX_PACKS_FOLDER_FILES {
            let reason = format!("the folder {} has too many files", folder.display());
            return Err(io::Error::other(reason));
        }
        let entry = entry?;
        let path = entry.path();
        let extension = path.extension().and_then(|extension| extension.to_str());
        let is_pack = extension.is_some_and(|extension| {
            let mut known = EXTENSIONS.iter();
            known.any(|known| extension.eq_ignore_ascii_case(known))
        });
        if !is_pack {
            continue;
        }
        let name = entry.file_name().into_string();
        match name {
            Ok(name) if entry.file_type()?.is_file() => names.push(name),
            _ => {
                let reason = format!("{} is not a normal file", path.display());
                return Err(io::Error::other(reason));
            }
        }
    }
    if names.len() > MAX_PACKS {
        return Err(io::Error::other(PackError::TooManyPacks));
    }
    let read = |name: String| {
        let pack = read_pack(folder, &name)?;
        Ok((name, pack))
    };
    names.into_iter().map(read).collect()
}

fn read_pack(folder: &Path, name: &str) -> Result<Pack, io::Error> {
    let archive = read_at_most(&folder.join(name), MAX_PACK_BYTES + 1)?;
    let pack = Pack::read(Bytes::from(archive)).map_err(|err| wrong(name, &err))?;
    let key = match read_at_most(&folder.join(format!("{name}.key")), KEY_BYTES + 8) {
        Ok(key) => key,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(pack),
        Err(err) => return Err(err),
    };
    let key = String::from_utf8_lossy(&key);
    pack.with_key(key.trim()).map_err(|err| wrong(name, &err))
}

fn read_at_most(path: &Path, bytes: usize) -> Result<Vec<u8>, io::Error> {
    let mut content = Vec::new();
    File::open(path)?
        .take(bytes as u64)
        .read_to_end(&mut content)?;
    Ok(content)
}

fn wrong(name: &str, err: &PackError) -> io::Error {
    io::Error::other(format!("the pack {name} cannot be used: {err}"))
}

fn missing(option: &str, name: &str) -> io::Error {
    io::Error::other(format!(
        "`{option}` names {name:?}, which is not in the folder {PACKS_FOLDER}"
    ))
}

pub(crate) struct Download {
    delivery: PackDelivery,
    awaited: Option<u64>,
    is_loading: bool,
    has_advanced: bool,
}

impl Download {
    pub(crate) fn new(packs: Arc<PackSet>) -> Self {
        Self {
            delivery: PackDelivery::new(packs),
            awaited: None,
            is_loading: false,
            has_advanced: false,
        }
    }

    pub(crate) fn see(&mut self, sent: &[GamePacket]) {
        for packet in sent {
            match packet {
                GamePacket::ResourcePacksInfo(offer) if !offer.packs.is_empty() => {
                    self.delivery.open();
                    self.has_advanced = true;
                }
                GamePacket::StartGame(_) if self.is_loading => {
                    self.is_loading = false;
                    self.has_advanced = true;
                }
                _ => {}
            }
        }
    }

    pub(crate) fn take_new_deadline(&mut self) -> Option<Instant> {
        let is_choosing = self.delivery.is_open() && !self.delivery.is_unfinished();
        let patience = if is_choosing || self.is_loading {
            PACKS_TIMEOUT
        } else {
            SPAWN_TIMEOUT
        };
        std::mem::take(&mut self.has_advanced).then(|| Instant::now() + patience)
    }

    pub(crate) async fn hear(
        &mut self,
        wire: &mut Wire,
        packet: GamePacket,
    ) -> Result<Option<GamePacket>, BoxError> {
        if !self.delivery.is_open() {
            return Ok(Some(packet));
        }
        match &packet {
            GamePacket::ResourcePackClientResponse(answer) => match &answer.response {
                PackResponse::SendPacks(ids) => {
                    let info = self.delivery.begin(ids)?;
                    wire.send_game(info.as_slice()).await?;
                    self.has_advanced = true;
                    Ok(None)
                }
                _ => {
                    self.delivery.close();
                    self.is_loading = true;
                    self.has_advanced = true;
                    Ok(Some(packet))
                }
            },
            GamePacket::Raw(raw) if raw.id == ID_RESOURCE_PACK_CHUNK_REQUEST => {
                let request = ResourcePackChunkRequest::decode(&raw.payload)?;
                self.delivery.request(&request)?;
                self.has_advanced = true;
                Ok(None)
            }
            _ => Ok(Some(packet)),
        }
    }

    pub(crate) fn is_waiting(&self) -> bool {
        self.delivery.due_at_ms().is_some()
    }

    pub(crate) fn due_in(&self) -> Duration {
        Duration::from_millis(self.delivery.due_at_ms().unwrap_or(0))
    }

    pub(crate) async fn send_next(&mut self, wire: &mut Wire, now_ms: u64) -> Result<(), BoxError> {
        let packets = self.delivery.next(now_ms);
        if packets.is_empty() {
            return Ok(());
        }
        wire.send_game(&packets).await?;
        self.awaited = Some(wire.sent);
        Ok(())
    }

    pub(crate) fn deliver(&mut self, messages: u64) {
        if self.awaited.is_some_and(|awaited| messages >= awaited) {
            self.awaited = None;
            self.delivery.delivered();
            self.has_advanced = true;
        }
    }
}
