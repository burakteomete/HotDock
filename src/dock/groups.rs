//! Groups of pinned apps: making them, putting apps in and taking them out, naming them
//! and breaking them up. A group sits on the bar as one button; its apps stay pinned.

use super::*;

/// A name for a new group: "Grup 1", "Grup 2"… the first one not taken.
fn fresh_name(groups: &[apps::Group]) -> String {
    (1..).map(words::group_name).find(|name| !groups.iter().any(|group| group.name == *name)).unwrap_or_default()
}

/// An app in a group is always pinned.
fn pin(entry: &Entry) {
    if entry.pin.is_none() && entry.group.is_none() {
        PINS.with(|pins| pins.borrow_mut().push(entry.to_pin()));
    }
}

/// A group takes its place in the remembered order, so every app on the bar needs one there
/// first (an app pinned since the last drag has none yet): the order becomes the bar as it is
/// now, with the apps remembered but not shown where they were.
fn remember_order() {
    let keys: Vec<String> = dock_entries(&tracker::snapshot()).iter().map(Entry::key).collect();
    ORDER.with(|order| {
        let mut order = order.borrow_mut();
        *order = remembered_order(&order, keys);
    });
}

/// Saved, and the bar (and an open group panel) shows it.
fn done(what: String) {
    log::info(&what);
    save_settings();
    refresh();
    dump();
}

/// A new group of `apps`, where the first of them was on the bar. Returns its number.
pub(super) fn make(apps: &[Entry]) -> Option<u32> {
    let first = apps.first().filter(|_| apps.iter().all(|app| app.group.is_none()))?;
    remember_order();
    for app in apps {
        pin(app);
    }
    let keys: Vec<String> = apps.iter().map(Entry::key).collect();
    let (id, name) = GROUPS.with(|groups| {
        let mut groups = groups.borrow_mut();
        let id = groups.iter().map(|group| group.id).max().unwrap_or(0) + 1;
        let name = fresh_name(&groups);
        groups.push(apps::Group { id, name: name.clone(), apps: keys.clone() });
        (id, name)
    });
    ORDER.with(|order| {
        let mut order = order.borrow_mut();
        let at = order.iter().position(|key| *key == first.key()).unwrap_or(order.len());
        order.insert(at, apps::group_key(id));
        order.retain(|key| !keys.contains(key));
    });
    done(format!("Group made: \"{name}\" with {}.", apps.iter().map(|app| app.name.as_str()).collect::<Vec<_>>().join(", ")));
    Some(id)
}

/// Puts an app at the end of a group.
pub(super) fn add(id: u32, app: &Entry) {
    if app.group.is_some() {
        return;
    }
    pin(app);
    let key = app.key();
    let name = GROUPS.with(|groups| {
        let mut groups = groups.borrow_mut();
        let group = groups.iter_mut().find(|group| group.id == id)?;
        if !group.apps.contains(&key) {
            group.apps.push(key.clone());
        }
        Some(group.name.clone())
    });
    let Some(name) = name else { return };
    ORDER.with(|order| order.borrow_mut().retain(|known| *known != key));
    done(format!("{} went into the group \"{name}\".", app.name));
}

/// An app dragged onto another (a new group of the two) or onto a group (it joins it).
pub(super) fn drop_onto(app: &Entry, onto: &Entry) {
    match &onto.group {
        Some(folder) => add(folder.id, app),
        None => {
            make(&[onto.clone(), app.clone()]);
        }
    }
}

/// Takes an app out of its group: it comes back on the bar just after the group (or where
/// an emptied group was), still pinned; but not into a row of groups at an end of the apps
/// next to the tiles, nor between such a row and the tiles (see `apps::edge_place`). A group
/// left empty goes.
pub(super) fn take_out(id: u32, key: &str) {
    // The bar as it is, apps and groups in their order.
    let bar: Vec<(String, bool)> = dock_entries(&tracker::snapshot()).iter().map(|entry| (entry.key(), entry.group.is_some())).collect();
    remember_order();
    let emptied = GROUPS.with(|groups| {
        let mut groups = groups.borrow_mut();
        let group = groups.iter_mut().find(|group| group.id == id)?;
        group.apps.retain(|known| known != key);
        let emptied = group.apps.is_empty();
        if emptied {
            groups.retain(|group| group.id != id);
        }
        Some(emptied)
    });
    let Some(emptied) = emptied else { return };
    let group_key = apps::group_key(id);
    // The bar without the app (it was in the group) and without a group left empty, and
    // where on it the app goes.
    let at = bar.iter().position(|(known, _)| *known == group_key);
    let mut rest = bar;
    if emptied {
        rest.retain(|(known, _)| *known != group_key);
    }
    let kinds: Vec<bool> = rest.iter().map(|(_, group)| *group).collect();
    let place = at.map(|at| apps::edge_place(&kinds, if emptied { at } else { at + 1 }, tiles_beside_apps()));
    ORDER.with(|order| {
        let mut order = order.borrow_mut();
        order.retain(|known| known != key && !(emptied && *known == group_key));
        let position = |wanted: &str| order.iter().position(|known| known == wanted);
        let at = match place {
            Some(place) if place < rest.len() => position(&rest[place].0),
            Some(_) => rest.last().and_then(|(last, _)| position(last)).map(|at| at + 1),
            None => None,
        };
        let at = at.unwrap_or(order.len()).min(order.len());
        order.insert(at, key.to_string());
    });
    done(format!("{key} came out of its group{}, back at place {} of the apps.", if emptied { ", which is gone now" } else { "" }, place.map_or(0, |place| place + 1)));
}

/// Breaks a group up: its apps go back on the bar where it was, in its order.
pub(super) fn ungroup(id: u32) {
    let group = GROUPS.with(|groups| {
        let mut groups = groups.borrow_mut();
        let at = groups.iter().position(|group| group.id == id)?;
        Some(groups.remove(at))
    });
    let Some(group) = group else { return };
    let group_key = apps::group_key(id);
    ORDER.with(|order| {
        let mut order = order.borrow_mut();
        let at = order.iter().position(|known| *known == group_key).unwrap_or(order.len());
        order.retain(|known| *known != group_key && !group.apps.contains(known));
        let at = at.min(order.len());
        for (offset, key) in group.apps.iter().enumerate() {
            order.insert(at + offset, key.clone());
        }
    });
    done(format!("Group \"{}\" broken up.", group.name));
}

/// Gives a group a new name (empty names are not taken).
pub(super) fn rename(id: u32, name: &str) {
    let name: String = name.trim().chars().take(NAME_LIMIT).collect();
    if name.is_empty() {
        return;
    }
    let changed = GROUPS.with(|groups| {
        let mut groups = groups.borrow_mut();
        let group = groups.iter_mut().find(|group| group.id == id)?;
        (group.name != name).then(|| std::mem::replace(&mut group.name, name.clone()))
    });
    if let Some(before) = changed {
        done(format!("Group \"{before}\" renamed to \"{name}\"."));
    }
}

/// The apps of a group in a new order (dragged on its panel).
pub(super) fn reorder(id: u32, keys: Vec<String>) {
    let changed = GROUPS.with(|groups| {
        let mut groups = groups.borrow_mut();
        let group = groups.iter_mut().find(|group| group.id == id)?;
        let mut same = keys.clone();
        same.sort();
        let mut had = group.apps.clone();
        had.sort();
        (same == had && group.apps != keys).then(|| group.apps = keys.clone())
    });
    if changed.is_some() {
        done(format!("Group {id}: apps in a new order."));
    }
}

/// An app was unpinned: it is in no group any more.
pub(super) fn forget(key: &str) {
    let gone: Vec<u32> = GROUPS.with(|groups| {
        let mut groups = groups.borrow_mut();
        for group in groups.iter_mut() {
            group.apps.retain(|known| known != key);
        }
        let gone = groups.iter().filter(|group| group.apps.is_empty()).map(|group| group.id).collect();
        groups.retain(|group| !group.apps.is_empty());
        gone
    });
    if !gone.is_empty() {
        ORDER.with(|order| order.borrow_mut().retain(|known| !gone.iter().any(|id| *known == apps::group_key(*id))));
    }
}

/// The groups, by number and name (for the right-click menu).
pub(super) fn list() -> Vec<(u32, String)> {
    GROUPS.with(|groups| groups.borrow().iter().map(|group| (group.id, group.name.clone())).collect())
}

/// How long a group's name may be.
pub(super) const NAME_LIMIT: usize = 32;
