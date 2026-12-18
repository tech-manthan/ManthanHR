//! Where resume files are kept. Phase 1 stores them on the server's disk
//! under `data_dir/files/<org>/<id>`; S3 or MinIO plugs in here later.

use anyhow::{bail, Result};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Clone)]
pub struct Storage {
    root: PathBuf,
}

impl Storage {
    pub fn new(data_dir: &Path) -> Result<Storage> {
        let root = data_dir.join("files");
        std::fs::create_dir_all(&root)?;
        Ok(Storage { root })
    }

    pub async fn put(&self, org_id: Uuid, bytes: &[u8]) -> Result<String> {
        let key = format!("{org_id}/{}", Uuid::new_v4());
        let path = self.root.join(&key);
        tokio::fs::create_dir_all(path.parent().unwrap()).await?;
        tokio::fs::write(&path, bytes).await?;
        Ok(key)
    }

    fn path_for(&self, org_id: Uuid, key: &str) -> Result<PathBuf> {
        // A key always starts with the owning org, so one company can never
        // read another's file even with a guessed key.
        let prefix = format!("{org_id}/");
        if !key.starts_with(&prefix) || key.contains("..") {
            bail!("file key does not belong to this company");
        }
        Ok(self.root.join(key))
    }

    pub async fn get(&self, org_id: Uuid, key: &str) -> Result<Vec<u8>> {
        Ok(tokio::fs::read(self.path_for(org_id, key)?).await?)
    }

    pub async fn delete(&self, org_id: Uuid, key: &str) -> Result<()> {
        let p = self.path_for(org_id, key)?;
        match tokio::fs::remove_file(p).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}
