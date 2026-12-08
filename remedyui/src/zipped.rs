//! Reading files out of zip packages (EPUB, DOCX, XPS), with a limit against bombs.

use crate::pdf::Error;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::Arc;

/// A package that unpacks to more than this is refused.
pub(crate) const MAX_UNPACKED: u64 = 4 << 30;

pub struct Package {
    zip: zip::ZipArchive<Cursor<Vec<u8>>>,
    unpacked: u64,
    /// Files read as shared, by name: a picture used on many pages is unpacked once.
    shared: HashMap<String, Option<Arc<[u8]>>>,
}

impl Package {
    pub fn new(bytes: Vec<u8>) -> Result<Package, Error> {
        let zip =
            zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::Other(e.to_string()))?;
        Ok(Package {
            zip,
            unpacked: 0,
            shared: HashMap::new(),
        })
    }

    pub fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        let left = MAX_UNPACKED.saturating_sub(self.unpacked);
        let entry = self.zip.by_name(name).ok()?;
        let mut data = Vec::new();
        entry.take(left + 1).read_to_end(&mut data).ok()?;
        self.unpacked += data.len() as u64;
        (self.unpacked <= MAX_UNPACKED).then_some(data)
    }

    /// A file to keep while the package is read (pictures): every read of the same name
    /// gets the same bytes.
    pub fn read_shared(&mut self, name: &str) -> Option<Arc<[u8]>> {
        if let Some(found) = self.shared.get(name) {
            return found.clone();
        }
        let data = self.read(name).map(Arc::from);
        self.shared.insert(name.to_owned(), data.clone());
        data
    }

    /// Set once the package has gone over the limit.
    pub fn failure(&self) -> Option<Error> {
        (self.unpacked > MAX_UNPACKED)
            .then(|| Error::Other("the file unpacks to more than 4 GB".into()))
    }
}
