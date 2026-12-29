// SPDX-License-Identifier: GPL-3.0-only

//! Space definitions outlive windows. Only the window snapshot owns tabs and folders.

use crate::spaces::{Space, SpaceId, Spaces};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProfileDefaults {
    pub space: Option<u64>,
    pub last: Option<u64>,
    pub container: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpaceCatalog {
    pub separate: bool,
    next: u64,
    entries: Vec<Space>,
    profiles: BTreeMap<u64, ProfileDefaults>,
}

impl SpaceCatalog {
    pub(crate) fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub(crate) fn valid(&self) -> bool {
        let mut keys = HashSet::new();
        self.entries.iter().all(|entry| {
            entry
                .catalog_id
                .is_some_and(|key| key > 0 && key <= self.next)
                && entry.profile != 0
                && entry.default_container != Some(0)
                && !(entry.follow_active && entry.default_container.is_some())
                && !entry.name.trim().is_empty()
                && entry.name.chars().count() <= crate::spaces::MAX_NAME_CHARS
                && keys.insert(entry.catalog_id)
        }) && self
            .profiles
            .iter()
            .all(|(&id, defaults)| id != 0 && defaults.container != Some(0))
    }

    pub fn defaults(&self, profile: u64) -> ProfileDefaults {
        self.profiles.get(&profile).copied().unwrap_or_default()
    }

    pub fn set_container(&mut self, profile: u64, id: Option<u64>) {
        self.profiles.entry(profile).or_default().container = id;
    }

    pub fn set_space(&mut self, profile: u64, key: Option<u64>) {
        if key.is_none()
            || self
                .entries
                .iter()
                .any(|e| e.profile == profile && e.catalog_id == key)
        {
            self.profiles.entry(profile).or_default().space = key;
        }
    }

    pub fn entries(&self) -> &[Space] {
        &self.entries
    }

    /// Refresh metadata in place. An open window keeps its own tabs and their original owner.
    pub fn refresh(&self, spaces: &mut Spaces) -> bool {
        let before = spaces.clone();
        // Windows opened before the first edit share the untouched initial Space too.
        let profile = spaces.list[0].profile;
        if spaces.list[0].catalog_id.is_none() && *spaces == Spaces::starting_in(profile) {
            spaces.list[0].catalog_id = self
                .entries
                .iter()
                .find(|entry| entry.profile == profile && entry.id == SpaceId::FIRST)
                .and_then(|entry| entry.catalog_id);
        }
        for space in &mut spaces.list {
            if let Some(entry) = self
                .entries
                .iter()
                .find(|e| e.catalog_id == space.catalog_id && e.profile == space.profile)
            {
                let id = space.id;
                space.clone_from(entry);
                space.id = id;
            }
        }
        spaces.list.sort_by_key(|s| {
            self.entries
                .iter()
                .position(|e| e.catalog_id == s.catalog_id)
                .unwrap_or(usize::MAX)
        });
        before != *spaces
    }

    pub fn uses_container(&self, profile: u64, container: u64) -> bool {
        self.defaults(profile).container == Some(container)
            || self
                .entries
                .iter()
                .any(|e| e.profile == profile && e.default_container == Some(container))
    }

    pub(crate) fn forget_profile(&mut self, profile: u64) {
        self.entries.retain(|entry| entry.profile != profile);
        self.profiles.remove(&profile);
    }

    /// Compare with this window's last publication, never with another window's whole list.
    /// A late tab save must not undo a rename or resurrect a deleted entry.
    pub fn publish(&mut self, spaces: &mut Spaces, previous: Option<&Spaces>, active: SpaceId) {
        let before = previous.map_or(&[][..], Spaces::all);
        for old in before {
            if !spaces.contains(old.id) && old.catalog_id.is_some() {
                self.entries
                    .retain(|e| e.catalog_id != old.catalog_id || e.profile != old.profile);
            }
        }
        for space in &mut spaces.list {
            let old = before.iter().find(|s| s.id == space.id);
            if space.catalog_id.is_none() {
                let Some(next) = self.next.checked_add(1) else {
                    continue;
                };
                self.next = next;
                space.catalog_id = Some(next);
                self.entries.push(space.clone());
            } else if let Some(old) = old
                && old != space
                && let Some(entry) = self
                    .entries
                    .iter_mut()
                    .find(|e| e.catalog_id == space.catalog_id && e.profile == old.profile)
            {
                if old.name != space.name {
                    entry.name.clone_from(&space.name);
                }
                if old.icon != space.icon {
                    entry.icon.clone_from(&space.icon);
                }
                if old.color != space.color {
                    entry.color.clone_from(&space.color);
                }
                if old.theme != space.theme {
                    entry.theme = space.theme;
                }
                if old.search_engine != space.search_engine {
                    entry.search_engine.clone_from(&space.search_engine);
                }
                if old.profile != space.profile
                    || old.default_container != space.default_container
                    || old.follow_active != space.follow_active
                {
                    entry.profile = space.profile;
                    entry.default_container = space.default_container;
                    entry.follow_active = space.follow_active;
                    entry.import_source.clone_from(&space.import_source);
                }
            }
        }
        if previous.is_some()
            && !before
                .iter()
                .map(|s| s.id)
                .eq(spaces.all().iter().map(|s| s.id))
        {
            let mut ordered = spaces
                .all()
                .iter()
                .filter_map(|space| {
                    self.entries
                        .iter()
                        .find(|e| e.catalog_id == space.catalog_id)
                        .cloned()
                })
                .collect::<Vec<_>>()
                .into_iter();
            for entry in &mut self.entries {
                if spaces
                    .all()
                    .iter()
                    .any(|s| s.catalog_id == entry.catalog_id)
                    && let Some(next) = ordered.next()
                {
                    *entry = next;
                }
            }
        }
        for (&profile, defaults) in &mut self.profiles {
            for key in [&mut defaults.space, &mut defaults.last] {
                if key.is_some()
                    && !self
                        .entries
                        .iter()
                        .any(|e| e.profile == profile && e.catalog_id == *key)
                {
                    *key = None;
                }
            }
        }
        if let Some(space) = spaces.get(active)
            && self
                .entries
                .iter()
                .any(|e| e.profile == space.profile && e.catalog_id == space.catalog_id)
        {
            self.profiles.entry(space.profile).or_default().last = space.catalog_id;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{WindowSessions, read};
    use std::sync::Arc;

    #[test]
    fn windows_can_reuse_local_ids_without_overwriting_another_layout() {
        let mut windows = WindowSessions::default();
        let catalog = Arc::make_mut(&mut windows.catalog);
        let mut first = Spaces::starting_in(1);
        let mut second = Spaces::starting_in(2);
        let id = first.first();
        first.rename(id, "Work");
        second.rename(id, "Home");
        catalog.publish(&mut first, None, id);
        catalog.publish(&mut second, None, id);
        let stale = first.clone();
        first.rename(id, "Projects");
        catalog.publish(&mut first, Some(&stale), id);
        catalog.publish(&mut stale.clone(), Some(&stale), id);
        catalog.set_space(1, first.get(id).unwrap().catalog_id);
        catalog.set_container(2, Some(3));
        let saved = read(&windows.encode().unwrap()).unwrap();
        assert!(saved.windows.is_empty());
        assert_eq!(saved.catalog, windows.catalog);
        assert_eq!(saved.catalog.entries()[0].name, "Projects");
        assert_ne!(
            saved.catalog.defaults(1).space,
            saved.catalog.defaults(2).last
        );
        assert!(saved.catalog.uses_container(2, 3));
        assert!(!saved.catalog.uses_container(1, 3));
    }
}
