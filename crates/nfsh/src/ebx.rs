//! `nfsh ebx`: one ebx partition from a store, printed as text.

use std::fmt::Write;
use std::path::Path;

use frostbite::Result;
use frostbite::ebx::{Object, Partition, Ref, Value};
use frostbite::store::Store;

/// How deep structs and arrays are printed; deeper ones are elided.
const MAX_DEPTH: usize = 24;

/// The 16 bytes of `text`, 32 hex digits as this command prints GUIDs, if it is one.
fn parse_guid(text: &str) -> Option<[u8; 16]> {
    let mut g = [0; 16];
    if text.len() != 32 || !text.is_ascii() {
        return None;
    }
    for (k, b) in g.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * k..2 * k + 2], 16).ok()?;
    }
    Some(g)
}

/// Reads the ebx `name` (or the partition whose GUID `name` is, as this command prints
/// GUIDs) from the store in `dir` and prints it.
pub fn run(dir: &Path, name: &str) -> Result<String> {
    let store = Store::open(dir)?;
    if name.contains('*') {
        return Ok(list(&store, name));
    }
    let by_guid = parse_guid(name).and_then(|g| store.partition_name(&g));
    let name = by_guid.unwrap_or(name);
    let Some(asset) = store.ebx(name) else {
        return Err(frostbite::Error(format!(
            "no ebx named {name} in the store"
        )));
    };
    let data = store.entries()?.read(asset.location)?;
    let p = Partition::parse(&data)?;
    // Each import's partition by name, where the store lists it.
    let names: Vec<Option<String>> = p
        .imports
        .iter()
        .map(|i| {
            let at = store.partitions(&i.partition).ok()?.next()?;
            Some(store.ebx_at(at)?.1.name.clone())
        })
        .collect();
    text(&p, &names)
}

/// Each ebx matching `glob` whose text holds `needle` (ignoring case): its name, then
/// each such line with its instance's line above it, to find which assets carry a field.
pub fn search(dir: &Path, glob: &str, needle: &str) -> Result<String> {
    let store = Store::open(dir)?;
    let mut entries = store.entries()?;
    let needle = needle.to_lowercase();
    let mut out = String::new();
    for name in list(&store, glob).lines() {
        let Some(asset) = store.ebx(name) else {
            continue;
        };
        // A partition that doesn't read or print is skipped: the search goes on.
        let Ok(data) = entries.read(asset.location) else {
            continue;
        };
        let Ok(p) = Partition::parse(&data) else {
            continue;
        };
        let Ok(body) = text(&p, &[]) else { continue };
        let mut instance = "";
        let mut hits = String::new();
        for line in body.lines() {
            if line.starts_with("instance ") {
                instance = line;
            } else if line.to_lowercase().contains(&needle) {
                let _ = writeln!(hits, "  {instance}\n  {line}");
                instance = "";
            }
        }
        if !hits.is_empty() {
            let _ = write!(out, "{name}\n{hits}");
        }
    }
    Ok(out)
}

/// Whether `name` matches `glob`, ignoring case: `*` stands for any run of characters.
pub fn matches(glob: &str, name: &str) -> bool {
    let (glob, name) = (glob.to_lowercase(), name.to_lowercase());
    let mut parts = glob.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let mut parts: Vec<&str> = parts.collect();
    let last = parts.pop();
    for part in parts {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    last.is_none_or(|l| rest.ends_with(l))
}

/// Every ebx name in the store matching `glob`, sorted, one a line.
fn list(store: &Store, glob: &str) -> String {
    let mut names: Vec<&str> = (store.superbundles.iter())
        .flat_map(|sb| &sb.bundles)
        .flat_map(|b| &b.bundle.ebx)
        .map(|e| e.name.as_str())
        .filter(|n| matches(glob, n))
        .collect();
    names.sort_unstable();
    names.dedup();
    names.iter().map(|n| format!("{n}\n")).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn guid(g: &[u8; 16]) -> String {
    hex(g)
}

/// The partition as text: its imports (with their partitions' `names`, where known),
/// then each instance with its fields.
pub fn text(p: &Partition, names: &[Option<String>]) -> Result<String> {
    let mut out = String::new();
    let _ = writeln!(out, "partition {} {}", p.name, guid(&p.header.guid));
    let _ = writeln!(
        out,
        "{} imports, {} types, {} instances, {} arrays",
        p.imports.len(),
        p.types.len(),
        p.instances.len(),
        p.arrays.len()
    );
    for (i, import) in p.imports.iter().enumerate() {
        let name = match names.get(i) {
            Some(Some(name)) => format!(" {name}"),
            _ => String::new(),
        };
        let _ = writeln!(
            out,
            "import {i}: {}/{}{name}",
            guid(&import.partition),
            guid(&import.instance)
        );
    }
    for (i, instance) in p.instances.iter().enumerate() {
        let id = instance.guid.as_ref().map(guid).unwrap_or_default();
        let _ = writeln!(
            out,
            "\ninstance {i} {} {id}",
            p.type_name(instance.type_index)
        );
        object(p, &mut out, p.object(instance), 1)?;
    }
    Ok(out)
}

fn object(p: &Partition, out: &mut String, o: Object, depth: usize) -> Result<()> {
    for field in p.fields_of(o.type_index)? {
        let name = p.name(field.name_hash).unwrap_or("?");
        let _ = write!(out, "{:indent$}{name} = ", "", indent = 2 * depth);
        value(p, out, p.value(field, o.base)?, depth)?;
    }
    Ok(())
}

fn value(p: &Partition, out: &mut String, v: Value, depth: usize) -> Result<()> {
    let _ = match v {
        Value::Bool(b) => writeln!(out, "{b}"),
        Value::Int(n) => writeln!(out, "{n}"),
        Value::UInt(n) => writeln!(out, "{n}"),
        Value::Float32(x) => writeln!(out, "{x}"),
        Value::Float64(x) => writeln!(out, "{x}"),
        Value::String(Some(s)) => writeln!(out, "{s:?}"),
        Value::String(None) => writeln!(out, "null"),
        Value::Enum(n, ty) => match p.enum_member(ty, n) {
            Some(member) => writeln!(out, "{member}"),
            None => writeln!(out, "{n} ({})", p.type_name(ty)),
        },
        Value::Guid(g) => writeln!(out, "{}", guid(&g)),
        Value::ResourceRef(id) => writeln!(out, "res {id:016x}"),
        Value::TypeRef(t) => writeln!(out, "type {t:016x}"),
        Value::BoxedValue(b) => match p.boxed(&b) {
            Ok(None) => writeln!(out, "boxed none"),
            Ok(Some(Value::Float32(x))) => writeln!(out, "boxed {x}"),
            Ok(Some(Value::Int(n))) => writeln!(out, "boxed {n}"),
            Ok(Some(Value::UInt(n))) => writeln!(out, "boxed {n}"),
            Ok(Some(Value::Bool(b))) => writeln!(out, "boxed {b}"),
            Ok(Some(Value::Struct(s))) => {
                let _ = writeln!(out, "boxed {}", p.type_name(s.type_index));
                return object(p, out, s, depth + 1);
            }
            Ok(Some(v)) => writeln!(out, "boxed {v:?}"),
            Err(_) => writeln!(out, "boxed {}", guid(&b)),
        },
        Value::Class(Ref::Null) => writeln!(out, "null"),
        Value::Class(Ref::Internal(i)) => writeln!(out, "-> instance {i}"),
        Value::Class(Ref::Import(i)) => writeln!(out, "-> import {i}"),
        Value::Other(kind, bytes) => writeln!(out, "(kind {kind:#04x}) {}", hex(bytes)),
        Value::Struct(s) if depth >= MAX_DEPTH => {
            writeln!(out, "{} {{…}}", p.type_name(s.type_index))
        }
        Value::Struct(s) => {
            let _ = writeln!(out, "{}", p.type_name(s.type_index));
            return object(p, out, s, depth + 1);
        }
        Value::Array(i, ty) => {
            let Some(&array) = p.arrays.get(i) else {
                return Err(frostbite::Error(format!("ebx array {i} is out of range")));
            };
            let _ = writeln!(out, "{} [{}]", p.type_name(ty), array.count);
            if depth >= MAX_DEPTH {
                return Ok(());
            }
            for e in 0..array.count {
                let _ = write!(out, "{:indent$}[{e}] ", "", indent = 2 * (depth + 1));
                value(p, out, p.element(&array, e)?, depth + 1)?;
            }
            Ok(())
        }
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glob_matches_runs_of_characters_ignoring_case() {
        assert!(matches(
            "audio/*skid*",
            "Audio/Vehicles/Shared/skid_asphalt"
        ));
        assert!(matches("*_impact", "a_b_impact"));
        assert!(!matches("*_impact", "a_impact_b"));
        assert!(!matches("ab*b", "ab"));
        assert!(matches("a*b*c", "aXbYc"));
        assert!(!matches("a*c*b", "abc"));
    }

    #[test]
    fn a_guid_is_read_as_this_command_prints_it() {
        let g: [u8; 16] = std::array::from_fn(|k| (k * 17) as u8);
        assert_eq!(parse_guid(&guid(&g)), Some(g));
        // A name, a short or long string, or one that isn't hex is no GUID.
        assert_eq!(parse_guid("items/car_nissan_gtr_2017/car_nis"), None);
        assert_eq!(parse_guid(&guid(&g)[1..]), None);
        assert_eq!(parse_guid(&format!("{}0", guid(&g))), None);
        assert_eq!(parse_guid("zz0102030405060708090a0b0c0d0e0f"), None);
        assert_eq!(parse_guid("é102030405060708090a0b0c0d0e0f0"), None);
    }
}
