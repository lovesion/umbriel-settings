use crate::provenance::Closure;
use crate::{format_path, KeySegment};
use std::path::PathBuf;
use toml_edit::{ArrayOfTables, DocumentMut, InlineTable, Item, Table, TableLike, Value};

fn new_child(parent: &dyn TableLike, top: bool, inline: bool, rest: &[KeySegment]) -> Item {
    let sibling = parent.iter().find_map(|(_, item)| item.as_table_like().map(|t| {
        (item.is_inline_table(), t.is_dotted())
    }));
    let (sibling_inline, sibling_dotted) = sibling.unwrap_or((false, false));
    // A dotted top-level key such as `include.files` says nothing about how the file writes
    // sections, so new top-level tables always get a standard header.
    let dotted = parent.is_dotted() || (sibling_dotted && !top);
    if inline || (sibling_inline && !dotted) {
        let mut child = InlineTable::new();
        child.set_dotted(dotted);
        Item::Value(Value::InlineTable(child))
    } else {
        let mut child = Table::new();
        child.set_dotted(dotted);
        child.set_implicit(rest.len() > 1);
        Item::Table(child)
    }
}

fn set_at(item: &mut Item, top: bool, path: &[KeySegment], mut value: Value) -> Result<(), String> {
    let Some((first, rest)) = path.split_first() else {
        let old = item.as_value_mut().ok_or("expected a value")?;
        *value.decor_mut() = old.decor().clone();
        *old = value;
        return Ok(());
    };
    match first {
        KeySegment::Index(i) => {
            let child = item.get_mut(*i).ok_or_else(|| format!("no array entry [{i}]"))?;
            set_at(child, false, rest, value)
        }
        KeySegment::Key(key) => {
            let inline = item.is_inline_table();
            let table = item.as_table_like_mut().ok_or_else(|| format!("expected table before {key:?}"))?;
            if let Some(child) = table.get_mut(key) {
                return set_at(child, false, rest, value);
            }
            let child = if rest.is_empty() {
                Item::Value(value)
            } else {
                // Build off-tree so a bad index never leaves a partial edit.
                let mut child = new_child(table, top, inline, rest);
                set_at(&mut child, false, rest, value)?;
                child
            };
            table.insert(key, child);
            Ok(())
        }
    }
}

pub fn set_value(doc: &mut DocumentMut, path: &[KeySegment], value: Value) -> Result<(), String> {
    set_at(doc.as_item_mut(), true, path, value).map_err(|e| format!("{}: {e}", format_path(path)))
}

pub fn remove_value(doc: &mut DocumentMut, path: &[KeySegment]) -> Result<(), String> {
    let (last, parents) = path.split_last().ok_or("cannot remove the root")?;
    let mut parent = doc.as_item_mut();
    for part in parents {
        parent = match part {
            KeySegment::Key(key) => parent.as_table_like_mut().and_then(|t| t.get_mut(key)),
            KeySegment::Index(i) => parent.get_mut(*i),
        }.ok_or_else(|| format!("missing parent for {}", format_path(path)))?;
    }
    match last {
        KeySegment::Key(key) => {
            parent.as_table_like_mut().and_then(|t| t.remove(key))
                .ok_or_else(|| format!("missing key {}", format_path(path)))?;
        }
        KeySegment::Index(i) => {
            if parent.get(*i).is_none() {
                return Err(format!("missing array entry {}", format_path(path)));
            }
            if let Some(rows) = parent.as_array_of_tables_mut() {
                rows.remove(*i);
            } else {
                parent.as_array_mut().ok_or("expected an array")?.remove(*i);
            }
        }
    }
    Ok(())
}

pub fn append_table_array_entry(doc: &mut DocumentMut, name: &str, table: Table) -> Result<(), String> {
    let root = doc.as_table_mut();
    match root.get_mut(name) {
        Some(Item::ArrayOfTables(rows)) => rows.push(table),
        Some(Item::Value(Value::Array(array))) if array.iter().all(|v| v.is_inline_table()) => {
            array.push(Value::InlineTable(table.into_inline_table()));
        }
        Some(_) => return Err(format!("{name:?} is not an array of tables")),
        None => {
            let mut rows = ArrayOfTables::new();
            rows.push(table);
            root.insert(name, Item::ArrayOfTables(rows));
        }
    }
    Ok(())
}

pub fn set_keybind(doc: &mut DocumentMut, chord: &str, action: &str) -> Result<(), String> {
    let mut path: Vec<KeySegment> = vec!["keybinds".into(), chord.into()];
    if doc.get("keybinds").and_then(|binds| binds.get(chord)).is_some_and(Item::is_table_like) {
        // fields_keybinds.cpp:39-59: a table may also specify release, repeat, etc.
        path.push("action".into());
    }
    set_value(doc, &path, Value::from(action))
}

#[derive(Debug)]
pub enum WriteValue {
    Set(Value),
    Append(Table),
}

impl From<Value> for WriteValue {
    fn from(value: Value) -> Self { Self::Set(value) }
}

impl From<Table> for WriteValue {
    fn from(table: Table) -> Self { Self::Append(table) }
}

#[derive(Debug)]
pub struct WriteTarget {
    pub file: PathBuf,
    pub key_path_in_file: Vec<KeySegment>,
    pub value: WriteValue,
}

/// For Append, path names the collection. For Set, it names a concrete value.
pub fn plan_write(closure: &Closure, path: &[KeySegment], value: impl Into<WriteValue>) -> Result<WriteTarget, String> {
    let value = value.into();
    let origin = match &value {
        WriteValue::Set(_) => closure.leaves.get(&format_path(path)),
        WriteValue::Append(_) => None,
    };
    if let Some(origin) = origin {
        return Ok(WriteTarget { file: origin.file.clone(), key_path_in_file: origin.key_path_in_file.clone(), value });
    }
    // A new field of an existing rule goes to the file declaring that rule, at its file-local
    // index; the merged index differs whenever earlier files contributed rules.
    if let Some(i) = path.iter().rposition(|s| matches!(s, KeySegment::Index(_))) {
        let row_path = format_path(&path[..=i]);
        let row = closure.entries.get(&row_path).ok_or_else(|| format!("no merged entry {row_path}"))?;
        let mut local = row.key_path_in_file.clone();
        local.extend_from_slice(&path[i + 1..]);
        return Ok(WriteTarget { file: row.file.clone(), key_path_in_file: local, value });
    }
    Ok(WriteTarget { file: closure.root.clone(), key_path_in_file: path.to_vec(), value })
}
