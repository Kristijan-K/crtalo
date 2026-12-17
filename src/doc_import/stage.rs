//! Private staging of validated asset bytes (F07/F12 helper). A reader hands image bytes to a
//! [`StageSink`]; the stage sniffs and decodes them through [`crate::assets`] before keeping them,
//! charges the job's private stage budget, and exposes them either as host bytes or installed into
//! the existing content-addressed [`crate::assets::Assets`] store.

use super::api::{AssetLookup, StageSink};
use super::budget::{Budget, Resource};
use super::types::{AssetKey, Fault};
use crate::assets::{self, Added, Assets};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// A checked asset kept in a job's private stage. Bytes are only accepted after image sniffing.
#[derive(Clone, Debug, PartialEq)]
pub struct StagedAsset {
    pub key: AssetKey,
    /// `sha256-<hex>.<ext>`, the same name [`Assets::add_bytes`] will use.
    pub name: String,
    pub natural: [f64; 2],
    pub bytes: Vec<u8>,
}

/// The result of installing one staged asset into the host asset store.
#[derive(Clone, Debug, PartialEq)]
pub struct InstalledAsset {
    pub key: AssetKey,
    pub name: String,
    pub natural: [f64; 2],
}

/// Where a job's checked asset bytes live while they are private to the job.
pub struct AssetStage {
    budget: Arc<Budget>,
    assets: Mutex<BTreeMap<AssetKey, StagedAsset>>,
}

impl Default for AssetStage {
    fn default() -> Self {
        AssetStage::new(Arc::new(Budget::default()))
    }
}

impl AssetStage {
    pub fn new(budget: Arc<Budget>) -> AssetStage {
        AssetStage {
            budget,
            assets: Mutex::new(BTreeMap::new()),
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, BTreeMap<AssetKey, StagedAsset>>, Fault> {
        self.assets
            .lock()
            .map_err(|_| Fault::Internal("asset stage is poisoned".into()))
    }

    /// Validates and stages an image, returning its content key. Identical bytes are charged once.
    pub fn put_image(&self, bytes: &[u8]) -> Result<AssetKey, Fault> {
        let (extension, natural) = assets::sniff(bytes)
            .map_err(|reason| Fault::Malformed(format!("unusable image: {reason}")))?;
        let key = AssetKey::of(bytes);
        let name = assets::name_for(bytes, extension);
        let mut map = self.lock()?;
        if let Some(existing) = map.get(&key) {
            if existing.bytes != bytes {
                return Err(Fault::Internal(
                    "two staged assets share a content key".into(),
                ));
            }
            return Ok(key);
        }
        self.budget.charge(Resource::Stage, bytes.len() as u64)?;
        map.insert(
            key,
            StagedAsset {
                key,
                name,
                natural: [f64::from(natural[0]), f64::from(natural[1])],
                bytes: bytes.to_vec(),
            },
        );
        Ok(key)
    }

    /// A copy of one staged asset, including its bytes, for a host that moves them itself.
    pub fn get(&self, key: &AssetKey) -> Option<StagedAsset> {
        self.lock().ok()?.get(key).cloned()
    }

    /// A copy of one staged asset's bytes.
    pub fn bytes(&self, key: &AssetKey) -> Option<Vec<u8>> {
        self.get(key).map(|asset| asset.bytes)
    }

    pub fn contains(&self, key: &AssetKey) -> bool {
        self.lock().is_ok_and(|map| map.contains_key(key))
    }

    pub fn len(&self) -> usize {
        self.lock().map(|map| map.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every staged key, in stable content-key order.
    pub fn keys(&self) -> Vec<AssetKey> {
        self.lock()
            .map(|map| map.keys().copied().collect())
            .unwrap_or_default()
    }

    /// The requested assets in stable key order, including bytes, for a host-owned promotion path.
    pub fn host_bundle(&self, keys: &[AssetKey]) -> Result<Vec<StagedAsset>, Fault> {
        let map = self.lock()?;
        let unique: BTreeSet<AssetKey> = keys.iter().copied().collect();
        unique
            .into_iter()
            .map(|key| {
                map.get(&key).cloned().ok_or_else(|| {
                    Fault::Internal(format!("staged asset {} is missing", key.hex()))
                })
            })
            .collect()
    }

    /// Installs the requested staged assets into the existing content-addressed asset store.
    /// Identical bytes are a no-op there; mismatched names are never overwritten.
    pub fn install(
        &self,
        target: &Assets,
        keys: &[AssetKey],
    ) -> Result<Vec<InstalledAsset>, Fault> {
        let map = self.lock()?;
        let unique: BTreeSet<AssetKey> = keys.iter().copied().collect();
        let mut installed = Vec::with_capacity(unique.len());
        for key in unique {
            let asset = map
                .get(&key)
                .ok_or_else(|| Fault::Internal(format!("staged asset {} is missing", key.hex())))?;
            let added: Added = target
                .add_bytes(&asset.bytes)
                .map_err(|reason| Fault::Io(format!("cannot install an asset: {reason}")))?;
            if !assets::matches_name(&added.name, &asset.bytes)
                || !crate::scene::valid_asset(&added.name)
            {
                return Err(Fault::Internal(
                    "the asset store returned an unexpected name".into(),
                ));
            }
            installed.push(InstalledAsset {
                key,
                name: added.name,
                natural: [f64::from(added.natural[0]), f64::from(added.natural[1])],
            });
        }
        Ok(installed)
    }

    /// Installs every staged asset into the host asset store.
    pub fn install_all(&self, target: &Assets) -> Result<Vec<InstalledAsset>, Fault> {
        let keys = self.keys();
        self.install(target, &keys)
    }
}

impl Drop for AssetStage {
    fn drop(&mut self) {
        let map = match self.assets.get_mut() {
            Ok(map) => map,
            Err(poisoned) => poisoned.into_inner(),
        };
        let total: u64 = map.values().map(|asset| asset.bytes.len() as u64).sum();
        self.budget.release(Resource::Stage, total);
    }
}

impl StageSink for AssetStage {
    fn put(&self, bytes: &[u8]) -> Result<AssetKey, Fault> {
        self.put_image(bytes)
    }
}

impl AssetLookup for AssetStage {
    fn natural(&self, key: &AssetKey) -> Option<[f64; 2]> {
        self.get(key).map(|asset| asset.natural)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc_import::budget::Limits;

    const SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"/>"##;

    fn temp_folder(name: &str) -> std::path::PathBuf {
        let root = crate::test_folders::visible_root(&format!("doc-import-stage-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn staged_images_are_checked_deduplicated_and_charge_the_stage_budget() {
        let budget = Arc::new(Budget::default());
        let stage = AssetStage::new(Arc::clone(&budget));
        let key = stage.put(SVG).unwrap();
        assert_eq!(key, AssetKey::of(SVG));
        assert_eq!(stage.natural(&key), Some([40.0, 20.0]));
        assert_eq!(stage.put(SVG).unwrap(), key);
        assert_eq!(
            budget.used(Resource::Stage),
            SVG.len() as u64,
            "identical bytes are charged once"
        );
        assert!(stage.put(b"not an image").is_err());
        assert_eq!(stage.len(), 1);
        assert_eq!(stage.bytes(&key).unwrap(), SVG);
        drop(stage);
        assert_eq!(budget.used(Resource::Stage), 0);
    }

    #[test]
    fn a_full_stage_budget_refuses_before_keeping_bytes() {
        let budget = Arc::new(Budget::new(Limits {
            stage_per_job: 8,
            ..Limits::default()
        }));
        let stage = AssetStage::new(budget);
        let Err(Fault::Budget(text)) = stage.put(SVG) else {
            panic!("the oversized image must be refused by the stage budget");
        };
        assert!(text.contains("limit of 8"), "{text}");
        assert!(stage.is_empty());
    }

    #[test]
    fn host_bundle_exposes_bytes_and_missing_keys_are_reported() {
        let stage = AssetStage::default();
        let key = stage.put(SVG).unwrap();
        let bundle = stage.host_bundle(&[key]).unwrap();
        assert_eq!(bundle.len(), 1);
        assert_eq!(bundle[0].bytes, SVG);
        assert!(bundle[0].name.starts_with("sha256-"));
        assert!(bundle[0].name.ends_with(".svg"));
        let missing = AssetKey::of(b"missing");
        assert!(stage.host_bundle(&[missing]).is_err());
    }

    #[test]
    fn install_stores_bytes_in_the_existing_asset_folder() {
        let stage = AssetStage::default();
        let key = stage.put(SVG).unwrap();
        let target = Assets::at(temp_folder("install"));
        let installed = stage.install(&target, &[key]).unwrap();
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].key, key);
        assert_eq!(target.load(&installed[0].name).unwrap(), SVG);
        assert_eq!(installed[0].natural, [40.0, 20.0]);
        // A second install is idempotent.
        let again = stage.install_all(&target).unwrap();
        assert_eq!(again, installed);
    }
}
