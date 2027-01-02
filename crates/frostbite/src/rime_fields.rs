//! An ebx object's fields by name, for the Rime readers, which take most of an object's
//! fields: its type's fields are listed once, then each is found by its name's hash.

use crate::ebx::{Field, Object, Partition, Ref, Value, name_hash};
use crate::level::instance_object;
use crate::{Result, bail};

/// An enum read by its members' names, as the partition lists them.
pub(crate) trait Member: Sized {
    fn named(name: &str) -> Option<Self>;
}

/// An enum of Heat's: its members' common prefix, then each variant, with the rest of the
/// member's name where the variant's differs from it.
macro_rules! members {
    ($(#[$meta:meta])* $name:ident $prefix:literal { $($variant:ident $($member:literal)?),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant),+ }

        impl $crate::rime_fields::Member for $name {
            fn named(name: &str) -> Option<Self> {
                let name = name.strip_prefix($prefix)?;
                $(if name == members!(@member $variant $($member)?) {
                    return Some(Self::$variant);
                })+
                None
            }
        }
    };
    (@member $variant:ident) => { stringify!($variant) };
    (@member $variant:ident $member:literal) => { $member };
}
pub(crate) use members;

pub(crate) struct Fields<'p, 'a> {
    pub p: &'p Partition<'a>,
    object: Object,
    list: Vec<&'p Field>,
}

impl<'p, 'a> Fields<'p, 'a> {
    pub fn new(p: &'p Partition<'a>, object: Object) -> Result<Self> {
        let list = p.fields_of(object.type_index)?;
        Ok(Self { p, object, list })
    }

    pub fn instance(p: &'p Partition<'a>, index: usize) -> Result<Self> {
        Self::new(p, instance_object(p, index)?)
    }

    pub fn type_name(&self) -> String {
        self.p.type_name(self.object.type_index)
    }

    /// The field's value, if the type has one of that name.
    pub fn get(&self, name: &str) -> Result<Option<Value<'a>>> {
        let hash = name_hash(name);
        match self.list.iter().find(|f| f.name_hash == hash) {
            Some(f) => self.p.value(f, self.object.base).map(Some),
            None => Ok(None),
        }
    }

    pub fn has(&self, name: &str) -> bool {
        let hash = name_hash(name);
        self.list.iter().any(|f| f.name_hash == hash)
    }

    /// Every field's value, by its name's hash.
    pub fn all(&self) -> Result<Vec<(u32, Value<'a>)>> {
        let values = self.list.iter();
        let values = values.map(|f| Ok((f.name_hash, self.p.value(f, self.object.base)?)));
        values.collect()
    }

    fn wrong<T>(&self, name: &str, value: Option<Value>, wanted: &str) -> Result<T> {
        let ty = self.type_name();
        bail!("{}: {ty}'s {name} is {value:?}, not {wanted}", self.p.name)
    }

    pub fn float(&self, name: &str) -> Result<f32> {
        match self.get(name)? {
            Some(Value::Float32(x)) => Ok(x),
            v => self.wrong(name, v, "a float"),
        }
    }

    pub fn bool(&self, name: &str) -> Result<bool> {
        match self.get(name)? {
            Some(Value::Bool(b)) => Ok(b),
            v => self.wrong(name, v, "a bool"),
        }
    }

    /// An integer that fits 32 bits, an unsigned one as the same bits: ids are listed as
    /// either.
    pub fn int(&self, name: &str) -> Result<i32> {
        match self.get(name)? {
            Some(Value::Int(x)) if i32::try_from(x).is_ok() => Ok(x as i32),
            Some(Value::UInt(x)) if u32::try_from(x).is_ok() => Ok(x as u32 as i32),
            v => self.wrong(name, v, "a 32-bit integer"),
        }
    }

    pub fn string(&self, name: &str) -> Result<Option<String>> {
        match self.get(name)? {
            Some(Value::String(s)) => Ok(s.map(str::to_owned)),
            v => self.wrong(name, v, "a string"),
        }
    }

    pub fn guid(&self, name: &str) -> Result<[u8; 16]> {
        match self.get(name)? {
            Some(Value::Guid(g)) => Ok(g),
            v => self.wrong(name, v, "a GUID"),
        }
    }

    pub fn res(&self, name: &str) -> Result<u64> {
        match self.get(name)? {
            Some(Value::ResourceRef(id)) => Ok(id),
            v => self.wrong(name, v, "a res"),
        }
    }

    pub fn class(&self, name: &str) -> Result<Ref> {
        match self.get(name)? {
            Some(Value::Class(r)) => Ok(r),
            v => self.wrong(name, v, "a reference"),
        }
    }

    /// The instance of this partition the field names, `None` for null.
    pub fn internal(&self, name: &str) -> Result<Option<usize>> {
        match self.class(name)? {
            Ref::Null => Ok(None),
            Ref::Internal(i) => Ok(Some(i)),
            r => self.wrong(name, Some(Value::Class(r)), "in this partition"),
        }
    }

    pub fn object(&self, name: &str) -> Result<Fields<'p, 'a>> {
        match self.get(name)? {
            Some(Value::Struct(o)) => Fields::new(self.p, o),
            v => self.wrong(name, v, "a struct"),
        }
    }

    pub fn array(&self, name: &str) -> Result<Vec<Value<'a>>> {
        match self.get(name)? {
            Some(Value::Array(i, _)) => {
                let Some(array) = self.p.arrays.get(i) else {
                    bail!("{}: array {i} is out of range", self.p.name);
                };
                (0..array.count).map(|e| self.p.element(array, e)).collect()
            }
            v => self.wrong(name, v, "an array"),
        }
    }

    pub fn objects(&self, name: &str) -> Result<Vec<Fields<'p, 'a>>> {
        let elements = self.array(name)?.into_iter();
        elements
            .map(|v| match v {
                Value::Struct(o) => Fields::new(self.p, o),
                v => self.wrong(name, Some(v), "an array of structs"),
            })
            .collect()
    }

    pub fn floats(&self, name: &str) -> Result<Vec<f32>> {
        let elements = self.array(name)?.into_iter();
        elements
            .map(|v| match v {
                Value::Float32(x) => Ok(x),
                v => self.wrong(name, Some(v), "an array of floats"),
            })
            .collect()
    }

    pub fn classes(&self, name: &str) -> Result<Vec<Ref>> {
        let elements = self.array(name)?.into_iter();
        elements
            .map(|v| match v {
                Value::Class(r) => Ok(r),
                v => self.wrong(name, Some(v), "an array of references"),
            })
            .collect()
    }

    /// The instances of this partition the array lists, nulls left out.
    pub fn internals(&self, name: &str) -> Result<Vec<usize>> {
        let mut list = Vec::new();
        for r in self.classes(name)? {
            match r {
                Ref::Null => {}
                Ref::Internal(i) => list.push(i),
                r => return self.wrong(name, Some(Value::Class(r)), "in this partition"),
            }
        }
        Ok(list)
    }

    /// The name of the enum field's member, if its type lists the value.
    pub fn member_name(&self, name: &str) -> Result<Option<&'a str>> {
        match self.get(name)? {
            Some(Value::Enum(value, ty)) => Ok(self.p.enum_member(ty, value)),
            v => self.wrong(name, v, "an enum"),
        }
    }

    /// The enum field's member. Two members may share a value (a count and the last):
    /// the one `E` has.
    pub fn member<E: Member>(&self, name: &str) -> Result<E> {
        let v = self.get(name)?;
        if let Some(Value::Enum(value, ty)) = v {
            let members = self.p.own_fields(self.p.ty(ty)?).iter();
            let found = members
                .filter(|f| f.offset == value)
                .filter_map(|f| self.p.name(f.name_hash))
                .find_map(E::named);
            if let Some(member) = found {
                return Ok(member);
            }
        }
        self.wrong(name, v, "a member known")
    }

    /// A `Vec2`, `Vec3` or `Vec4`'s components.
    pub fn vector<const N: usize>(&self, name: &str) -> Result<[f32; N]> {
        self.object(name)?.components()
    }

    /// This `Vec2`, `Vec3` or `Vec4`'s components.
    pub fn components<const N: usize>(&self) -> Result<[f32; N]> {
        let mut out = [0.0; N];
        for (x, name) in out.iter_mut().zip(["x", "y", "z", "w"]) {
            *x = self.float(name)?;
        }
        Ok(out)
    }
}
