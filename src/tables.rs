//! Keep validated per-file tables packed until the resolver needs them.
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned};
use std::{
    ops::{Deref, DerefMut},
    sync::{Arc, Mutex, OnceLock},
};

use crate::store::Page;
use crate::store::Tables;

#[derive(Debug)]
struct Disk<T> {
    page: Arc<Page>,
    select: fn(&Tables) -> &Table<T>,
}

#[derive(Debug)]
pub struct Table<T> {
    values: OnceLock<Vec<T>>,
    disk: Option<Box<Disk<T>>>,
    packed: Mutex<Option<Box<[u8]>>>,
}

impl<T> From<Vec<T>> for Table<T> {
    fn from(v: Vec<T>) -> Self {
        Self {
            disk: None,
            values: OnceLock::from(v),
            packed: Mutex::new(None),
        }
    }
}

impl<T: DeserializeOwned> Deref for Table<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Vec<T> {
        if let Some(disk) = &self.disk {
            let Some(loaded) = disk.page.get() else {
                return self.values.get_or_init(Vec::new);
            };
            return (disk.select)(loaded).deref();
        }
        self.values.get_or_init(|| {
            // Only bytes already decoded and validated by facts::decode reach here.
            let bytes = self.packed.lock().unwrap().take().unwrap();
            postcard::from_bytes(&bytes).expect("validated table")
        })
    }
}
impl<T: DeserializeOwned + Clone> DerefMut for Table<T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        if let Some(disk) = self.disk.take() {
            let values = disk
                .page
                .get()
                .map(|f| (disk.select)(f).deref().clone())
                .unwrap_or_default();
            self.values = OnceLock::from(values);
        }
        let _ = self.deref();
        *self.packed.get_mut().unwrap() = None;
        self.values.get_mut().unwrap()
    }
}
impl<T: DeserializeOwned + Clone> Table<T> {
    pub(crate) fn attach(&mut self, page: Arc<Page>, select: fn(&Tables) -> &Table<T>) {
        self.values.take();
        *self.packed.get_mut().unwrap() = None;
        self.disk = Some(Box::new(Disk { page, select }));
    }
    pub(crate) fn page(&self) -> Option<&Arc<Page>> {
        self.disk.as_ref().map(|d| &d.page)
    }

    pub fn push(&mut self, item: T) {
        self.deref_mut().push(item)
    }
    pub(crate) fn keep_decoded(&mut self) {
        debug_assert!(self.values.get().is_some());
        *self.packed.get_mut().unwrap() = None;
    }
    pub(crate) fn defer(&mut self) {
        let slot = self.packed.get_mut().unwrap();
        if slot.as_ref().is_some_and(|b| b.len() >= 128) {
            self.values.take();
        } else {
            *slot = None;
        }
    }
}
impl<T: Clone + DeserializeOwned> Clone for Table<T> {
    fn clone(&self) -> Self {
        self.deref().clone().into()
    }
}
impl<T: PartialEq + DeserializeOwned> PartialEq for Table<T> {
    fn eq(&self, other: &Self) -> bool {
        self.deref() == other.deref()
    }
}
impl<'a, T: DeserializeOwned> IntoIterator for &'a Table<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: Serialize + DeserializeOwned> Serialize for Table<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() {
            return self.deref().serialize(s);
        }
        if let Some(bytes) = self.packed.lock().unwrap().as_ref() {
            return s.serialize_bytes(bytes);
        }
        let bytes = postcard::to_stdvec(self.deref()).map_err(serde::ser::Error::custom)?;
        s.serialize_bytes(&bytes)
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Table<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use crate::facts::bounded;
        use serde::de::Error;
        if d.is_human_readable() {
            return bounded::vec(d).map(Self::from);
        }
        let bytes = <&[u8]>::deserialize(d)?;
        let mut reader = postcard::Deserializer::from_bytes(bytes);
        let values = bounded::vec(&mut reader).map_err(D::Error::custom)?;
        if !reader.finalize().map_err(D::Error::custom)?.is_empty() {
            return Err(D::Error::custom("trailing table bytes"));
        }
        Ok(Self {
            disk: None,
            values: OnceLock::from(values),
            packed: Mutex::new(Some(bytes.into())),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validated_tables_remain_packed_until_access() {
        let original: Table<u32> = (0..2000).collect::<Vec<_>>().into();
        let bytes = postcard::to_stdvec(&original).unwrap();
        let mut loaded: Table<u32> = postcard::from_bytes(&bytes).unwrap();
        loaded.defer();
        assert!(loaded.values.get().is_none());
        assert_eq!(postcard::to_stdvec(&loaded).unwrap(), bytes);
        assert!(loaded.values.get().is_none());
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| assert_eq!(loaded[1999], 1999));
            }
        });
        assert!(loaded.packed.lock().unwrap().is_none());
        assert_eq!(loaded, original);
        loaded.push(2000);
        assert_ne!(postcard::to_stdvec(&loaded).unwrap(), bytes);
    }
}
