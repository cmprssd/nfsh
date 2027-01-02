//! Heat's screens (FORMATS "Rime widgets"): a `RimeWidgetBlueprint` partition as a tree of
//! elements with their layout, colours, textures and fonts, its timelines, and the
//! connections between them. What several widgets share (colour lists, fonts, fills) is
//! read once by a [`Library`].

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::ebx::{Partition, Ref, Value};
use crate::level::{Transform, transform};
use crate::rime_fields::{Fields, members};
use crate::rime_logic::{self, Data, Entity, Logic};
use crate::rime_timeline::{self, Sequence, Timeline};
use crate::store::{Entries, Store};
use crate::{Location, Result, bail};

/// How deep elements nest at most.
const MAX_DEPTH: usize = 64;
/// The link from a track group to the element it drives.
const DRIVES: i32 = 1_697_507_582;

members!(BlendMode "RimeBlendMode_" {
    Normal, Solid, Darken, Multiply, Subtract, Lighten, Screen, Add, Overlay, HardLight, Difference,
});
members!(Flow "RimeFlowDirection_" { Default, Reverse, TextDirection });
members!(Orientation "RimeOrientation_" { Horizontal, Vertical });
members!(Overflow "RimeStackOverflowMode_" { Visible, Wrap, Compress });
members!(SizeDistribution "RimeStackSizeDistribution_" { None, Equally, Proportionally });
members!(SpaceDistribution "RimeStackSpaceDistribution_" { None, Between, Around, Evenly });
members!(MaskingMode "RimeMaskingMode_" { Stencil, Gradient });
members!(ResizeMode "RimeTextureResizeMode_" { Stretch, Fit, Fill, None, Custom });
members!(ContentX "RimeHorizontalContentAlignment_" { Left, Center, Right });
members!(ContentY "RimeVerticalContentAlignment_" { Top, Center, Bottom });
members!(Address "Ta" { Wrap, Mirror, Clamp, Border, MirrorOnce });
members!(TextX "RimeHorizontalTextAlignment_" { Left, Right, Center, Justify });
members!(TextY "RimeVerticalTextAlignment_" { Center, Top, Bottom, Baseline, GlyphTop });
members!(TextFit "RimeTextFit_" {
    Overflow, GrowField, Clip, WordWrapOverflow, WordWrapGrowField, WordWrapClip, AutoScroll,
    Squash, ProportionalSquash, Truncate,
});
members!(Capitalization "RimeTextCapitalization_" { None, Uppercase, Lowercase, Title, Reverse });
members!(Decoration "RimeTextDecoration_" { None, Underline, Strikethrough, Overline });
members!(OutlineAlignment "RimeOutlineAlignment_" { Inside, Center, Outside });
members!(LetterboxArea "LetterboxArea_" { TopAndBottom, LeftAndRight, AllSides });
members!(MeterType "CircularMeterType_" { GrowClockwise, GrowCounterClockwise, GrowBothDirections });
members!(Wrap "WrapAction_" { None, Step, Wrap, Snap });

/// An asset in another partition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetRef {
    pub partition: [u8; 16],
    /// Its name in the store.
    pub name: String,
}

/// A colour as each kind of sight has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    pub default: [f32; 3],
    pub deuteranopia: [f32; 3],
    pub protanopia: [f32; 3],
    pub tritanopia: [f32; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Color {
    /// The list entry it is, `None` for a colour of its own.
    pub name: Option<Arc<str>>,
    pub values: Colors,
}

/// An entry of a named list.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub name: Arc<str>,
    /// A colour's id, by which elements select it.
    pub id: Option<[u8; 16]>,
    pub value: NamedValue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NamedValue {
    Float(f32),
    Color(Colors),
    Texture(Option<AssetRef>),
    Font(Option<Arc<FontStyle>>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FontStyle {
    pub name: String,
    pub size: f32,
    /// 0 for the font's own.
    pub line_height: f32,
    pub letter_spacing: f32,
    pub capitalization: Capitalization,
    pub decoration: Decoration,
    /// Each language's font asset ([`crate::font::ttf`]), by its `LanguageFormat` name.
    pub fonts: Vec<(String, String)>,
    pub overrides: Vec<FontOverride>,
}

/// A language's own metrics in a font style.
#[derive(Debug, Clone, PartialEq)]
pub struct FontOverride {
    pub language: String,
    pub size: f32,
    pub line_height: f32,
    pub letter_spacing: f32,
}

/// Glyph effects, as a script of commands (`SetGlyphColor 0xffffffff`), one a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontEffect {
    pub name: String,
    pub script: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FillStyle {
    pub name: String,
    pub layers: Vec<FillLayer>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FillLayer {
    pub offset: [f32; 2],
    pub expand: f32,
    pub blend: BlendMode,
    pub alpha: f32,
    pub color: Color,
    pub smooth_edges: bool,
    pub kind: FillKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FillKind {
    Solid,
    Outline {
        thickness: f32,
        alignment: OutlineAlignment,
    },
    Texture(Option<AssetRef>),
}

/// One axis of an element's place in its parent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    /// 0 to 1 of the parent.
    pub anchor_start: f32,
    pub anchor_end: f32,
    pub offset_start: f32,
    pub offset_end: f32,
    pub sizing_pivot: f32,
    pub sizing_weight: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    /// Its own, which connections name.
    pub instance: usize,
    pub type_name: String,
    pub name: Option<String>,
    pub horizontal: Axis,
    pub vertical: Axis,
    /// The two axes for a right-to-left language, where they differ.
    pub rtl: Option<[Axis; 2]>,
    pub width: f32,
    pub height: f32,
    pub fit_width: bool,
    pub fit_height: bool,
    pub transform: Transform,
    pub pivot: [f32; 3],
    /// `Normal` for a widget reference, which has none.
    pub blend: BlendMode,
    pub color: Color,
    /// `Color`: 1 but on letterboxes, where it is the bars' colour.
    pub tint: [f32; 3],
    pub alpha: f32,
    pub visible: bool,
    /// The elements in it, by instance.
    pub children: Vec<usize>,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Container(Flow),
    Stack {
        flow: Flow,
        orientation: Orientation,
        spacing: f32,
        wrap_spacing: f32,
        overflow: Overflow,
        sizes: SizeDistribution,
        spaces: SpaceDistribution,
    },
    Mask {
        /// The elements it masks with, by instance.
        masks: Vec<usize>,
        mode: MaskingMode,
        threshold: f32,
        gradient: [f32; 2],
        invert: bool,
    },
    Texture {
        texture: Option<AssetRef>,
        /// `UvRect`'s x, y, z and w.
        uv: [f32; 4],
        resize: ResizeMode,
        align: (ContentX, ContentY),
        address: [Address; 2],
        /// Horizontally and vertically.
        flip: [bool; 2],
        clip: bool,
    },
    Fill(Option<Arc<FillStyle>>),
    Text(Box<Text>),
    Widget {
        blueprint: Option<AssetRef>,
        flow: Flow,
        /// It takes the widget's own width and height.
        own_size: [bool; 2],
        /// The widget is made when an event asks, not with this one.
        on_event: bool,
    },
    LayoutItem {
        z: i32,
    },
    /// A menu's list.
    StackPanel {
        panel: Panel,
        next: Option<String>,
        previous: Option<String>,
        wrap: bool,
    },
    /// A menu's grid.
    GridPanel {
        panel: Panel,
        columns: i32,
        /// The keys for the next and previous row, then column.
        keys: [Option<String>; 4],
        /// At a row's end, then a column's.
        wrap: [Wrap; 2],
    },
    Letterbox {
        portion: f32,
        area: LetterboxArea,
    },
    Meter {
        texture: Option<AssetRef>,
        center: [f32; 2],
        /// In radians.
        start: f32,
        sweep: f32,
        value: f32,
        grows: MeterType,
        fuzzy_edge: bool,
        /// Where the start and the sweep may be set at run time: their first values, in
        /// degrees.
        runtime: Option<[f32; 2]>,
    },
    /// The city's map, cut in tiles, through `gParams`.
    TiledTexture {
        parameter: [f32; 4],
    },
    /// What its `Texture1` is connected to, shown through a mask.
    ShaderTextures {
        mask: Option<AssetRef>,
    },
    /// The way to the waypoint, drawn on the map with this across it.
    MapRoute {
        texture: Option<AssetRef>,
    },
    /// A type not read further than what every element has.
    Unknown,
}

/// What a menu's list and grid share.
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub selected: i32,
    /// The items kept clear of the ends while scrolling, -1 for none.
    pub dead_zone: [i32; 2],
    /// In seconds.
    pub scroll_time: f32,
    /// The tween's name (`QuadraticEaseOut`).
    pub scroll: Option<String>,
    pub selected_last: bool,
    pub auto_activate: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub text: Option<String>,
    /// The localised string's id (`ID_…`), in a text field.
    pub id: Option<String>,
    pub font: Option<Arc<FontStyle>>,
    pub effect: Option<Arc<FontEffect>>,
    pub fit: TextFit,
    pub align: (TextX, TextY),
    /// Left and right swap in a right-to-left language.
    pub locale_direction: bool,
    pub markup: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub visible: bool,
    pub elements: Vec<usize>,
}

/// A property, link or event carried from one instance to another. Ids are the name
/// hashes of their fields and events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    /// `None` for the null end two of Heat's links have.
    pub source: Option<usize>,
    pub source_id: i32,
    pub target: Option<usize>,
    pub target_id: i32,
}

/// What a widget offers whoever uses it.
#[derive(Debug, Clone, PartialEq)]
pub struct Interface {
    /// Its instance, which connections name.
    pub instance: usize,
    pub fields: Vec<(i32, Option<Default>)>,
    pub events_in: Vec<i32>,
    pub events_out: Vec<i32>,
    pub links_in: Vec<i32>,
    pub links_out: Vec<i32>,
}

/// An interface field's value until something sets it.
#[derive(Debug, Clone, PartialEq)]
pub enum Default {
    Bool(bool),
    Int(i64),
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Transform(Transform),
    Axis(Axis),
    Text(String),
    /// An enum's member, by name.
    Member(String),
    Asset(AssetRef),
}

/// A widget's own type.
const WIDGET: &str = "RimeWidgetBlueprint";
/// The type of logic that widgets share.
const PREFAB: &str = "LogicPrefabBlueprint";

/// A widget. Everything in it is by its instance in the partition, as connections name it.
#[derive(Debug, Clone, PartialEq)]
pub struct Widget {
    pub name: String,
    /// Its entity's type: `RimeWidgetEntityData`, or one of a menu's or a panel's own.
    pub type_name: String,
    pub instance: usize,
    pub width: f32,
    pub height: f32,
    pub layers: Vec<(usize, Layer)>,
    pub elements: BTreeMap<usize, Element>,
    pub timelines: BTreeMap<usize, Timeline>,
    pub sequences: BTreeMap<usize, Sequence>,
    /// The named values each `ConfigEntityData` gives, an output each by its name's hash.
    pub values: BTreeMap<usize, Vec<Named>>,
    /// Its other logic entities.
    pub entities: BTreeMap<usize, Entity>,
    pub properties: Vec<Connection>,
    pub links: Vec<Connection>,
    pub events: Vec<Connection>,
    pub interface: Option<Interface>,
    /// The widget each of its references and render targets shows, and the logic prefab each
    /// of those to one runs, as a widget with no layers, by the reference's instance; only
    /// [`Library::tree`] reads them.
    pub inner: BTreeMap<usize, Widget>,
}

/// An asset widgets share, by what it is.
#[derive(Debug, Clone)]
enum Shared {
    List(Arc<Vec<Named>>),
    Font(Arc<FontStyle>),
    Effect(Arc<FontEffect>),
    Fill(Arc<FillStyle>),
}

/// Reads widgets from a store, each asset they share once.
pub struct Library<'s> {
    store: &'s Store,
    entries: Entries<'s>,
    /// By partition; `None` while it is read, or for one of a type not read.
    shared: HashMap<[u8; 16], Option<Shared>>,
    res: HashMap<u64, Arc<Vec<u8>>>,
    /// Element, track and shared asset types met that aren't read, and how often.
    pub unknown: BTreeMap<String, usize>,
    /// Fields naming a partition that isn't in the store, and how often.
    pub missing: BTreeMap<String, usize>,
    /// Colours whose id isn't in the list they name, which keep their own colour.
    pub unlisted: usize,
}

impl<'s> Library<'s> {
    pub fn new(store: &'s Store) -> Result<Self> {
        Ok(Self {
            store,
            entries: store.entries()?,
            shared: HashMap::new(),
            res: HashMap::new(),
            unknown: BTreeMap::new(),
            missing: BTreeMap::new(),
            unlisted: 0,
        })
    }

    pub(crate) fn count_unknown(&mut self, ty: String) {
        *self.unknown.entry(ty).or_default() += 1;
    }

    pub(crate) fn res(&mut self, id: u64) -> Result<Arc<Vec<u8>>> {
        if let Some(res) = self.res.get(&id) {
            return Ok(res.clone());
        }
        let Some(location) = self.store.res_by_id(id) else {
            bail!("res {id:016x} is not in the store");
        };
        let res = Arc::new(self.entries.read(location)?);
        self.res.insert(id, res.clone());
        Ok(res)
    }

    /// The widget of the ebx at `location`, `None` for a partition that isn't one.
    pub fn widget(&mut self, location: Location) -> Result<Option<Widget>> {
        self.blueprint(location, WIDGET)
    }

    /// The same of a blueprint of the type `of`: a widget's or a `LogicPrefabBlueprint`,
    /// which has the same logic but nothing that shows.
    fn blueprint(&mut self, location: Location, of: &str) -> Result<Option<Widget>> {
        let data = self.entries.read(location)?;
        let p = Partition::parse(&data)?;
        if p.instances.is_empty() {
            return Ok(None);
        }
        let blueprint = Fields::instance(&p, 0)?;
        if blueprint.type_name() != of {
            return Ok(None);
        }
        let (instance, entity) = if of == PREFAB {
            (0, None)
        } else {
            let Some(instance) = blueprint.internal("Object")? else {
                bail!("{}: the widget has no entity", p.name);
            };
            (instance, Some(Fields::instance(&p, instance)?))
        };
        let length = |name| entity.as_ref().map_or(Ok(0.0), |e| e.float(name));
        let ids = ("SourceFieldId", "TargetFieldId");
        let links = connections(&blueprint, "LinkConnections", |c| {
            Ok((c.int(ids.0)?, c.int(ids.1)?))
        })?;
        let mut widget = Widget {
            name: p.name.to_owned(),
            type_name: entity.as_ref().unwrap_or(&blueprint).type_name(),
            instance,
            width: length("Width")?,
            height: length("Height")?,
            layers: Vec::new(),
            elements: BTreeMap::new(),
            timelines: BTreeMap::new(),
            sequences: BTreeMap::new(),
            values: BTreeMap::new(),
            entities: BTreeMap::new(),
            properties: connections(&blueprint, "PropertyConnections", |c| {
                Ok((c.int(ids.0)?, c.int(ids.1)?))
            })?,
            events: connections(&blueprint, "EventConnections", |c| {
                let id = |name| c.object(name)?.int("Id");
                Ok((id("SourceEvent")?, id("TargetEvent")?))
            })?,
            interface: match blueprint.internal("Interface")? {
                Some(index) => Some(self.interface(&p, index)?),
                None => None,
            },
            links,
            inner: BTreeMap::new(),
        };
        let (layers, entities) = match &entity {
            Some(entity) => (entity.internals("Layers")?, entity.internals("Components")?),
            None => (Vec::new(), blueprint.internals("Objects")?),
        };
        for index in layers {
            let o = Fields::instance(&p, index)?;
            let elements = o.internals("Elements")?;
            for &e in &elements {
                self.element(&p, e, 0, &mut widget.elements)?;
            }
            let visible = o.bool("Visible")?;
            widget.layers.push((index, Layer { visible, elements }));
        }
        let driven = widget.links.iter().filter(|l| l.source_id == DRIVES);
        let targets = driven.filter_map(|l| Some((l.source?, l.target?)));
        let targets: HashMap<usize, usize> = targets.collect();
        for index in entities {
            let o = Fields::instance(&p, index)?;
            let ty = o.type_name();
            match ty.as_str() {
                "TimelineEntityData" => {
                    let timeline = rime_timeline::timeline(self, &o, &targets)?;
                    widget.timelines.insert(index, timeline);
                }
                "SequenceEntityData" => {
                    let sequence = rime_timeline::sequence(self, &o)?;
                    widget.sequences.insert(index, sequence);
                }
                "ConfigEntityData" => {
                    let list = self.list(&o, "AssetToOutput")?;
                    let list = list.map_or_else(Vec::new, |l| l.to_vec());
                    widget.values.insert(index, list);
                }
                _ => {
                    let mut entity = rime_logic::entity(&o, ty)?;
                    if let Some(logic) = self.outside(&o, &entity.type_name)? {
                        entity.logic = Some(logic);
                    }
                    widget.entities.insert(index, entity);
                }
            }
        }
        Ok(Some(widget))
    }

    /// The widget `name` with those it holds in it, and theirs, each where it is referred
    /// to. One made on an event is left out, and so is one inside itself.
    pub fn tree(&mut self, name: &str) -> Result<Widget> {
        self.branch(name, &mut Vec::new())
    }

    fn branch(&mut self, name: &str, around: &mut Vec<String>) -> Result<Widget> {
        let Some(asset) = self.store.ebx(name) else {
            bail!("no ebx named {name} in the store");
        };
        let Some(widget) = self.widget(asset.location)? else {
            bail!("{name} is not a widget");
        };
        self.filled(widget, name, around)
    }

    /// `widget`, which is `name`'s, with those it holds.
    fn filled(
        &mut self,
        mut widget: Widget,
        name: &str,
        around: &mut Vec<String>,
    ) -> Result<Widget> {
        around.push(name.to_lowercase());
        for (&instance, e) in &widget.elements {
            if let Kind::Widget {
                blueprint: Some(b),
                on_event: false,
                ..
            } = &e.kind
                && around.len() < MAX_DEPTH
                && !around.contains(&b.name.to_lowercase())
            {
                let inner = self.branch(&b.name, around)?;
                widget.inner.insert(instance, inner);
            }
        }
        for (&instance, entity) in &widget.entities {
            let (b, of) = match &entity.logic {
                Some(Logic::Prefab(b)) => (b, PREFAB),
                Some(Logic::Screen(b)) => (b, WIDGET),
                _ => continue,
            };
            if around.len() < MAX_DEPTH
                && !around.contains(&b.name.to_lowercase())
                && let Some(asset) = self.store.ebx(&b.name)
                && let Some(prefab) = self.blueprint(asset.location, of)?
            {
                let inner = self.filled(prefab, &b.name, around)?;
                widget.inner.insert(instance, inner);
            }
        }
        around.pop();
        Ok(widget)
    }

    /// What the entity `o` gives, for one that gives a value another partition names.
    fn outside(&mut self, o: &Fields, type_name: &str) -> Result<Option<Logic>> {
        Ok(match type_name {
            "BoolPresentationDataProviderEntityData"
            | "IntPresentationDataProviderEntityData"
            | "FloatPresentationDataProviderEntityData" => {
                let Some(key) = self.asset(o, "Key")? else {
                    return Ok(None);
                };
                let default = match o.has("DefaultValue") {
                    true => o.member_name("DefaultValue")?,
                    false => None,
                };
                Some(Logic::Key {
                    name: last(&key),
                    default: default.map(|d| Data::Bool(d == "DefaultValue_True")),
                })
            }
            "ParticipantDataQueryEntityData" | "SchematicChannelEntityData" => {
                let query = type_name == "ParticipantDataQueryEntityData";
                let asset = self.asset(o, if query { "MetaData" } else { "Channel" })?;
                let Some(asset) = asset else {
                    return Ok(None);
                };
                Some(Logic::Channel {
                    name: last(&asset),
                    updates: query && o.bool("UpdateContinously")?,
                })
            }
            "UIProfileOptionEntityBoolData" => {
                let Some(option) = self.asset(o, "ProfileOption")? else {
                    return Ok(None);
                };
                Some(Logic::Key {
                    name: last(&option),
                    default: self.first(&option, "Value")?,
                })
            }
            "ConditionalTextureAssetEntityData" => Some(Logic::Textures([
                self.asset(o, "ValueIfFalse")?,
                self.asset(o, "ValueIfTrue")?,
            ])),
            "ColorEntityData" => {
                let Some(Value::Struct(color)) = o.get("DefaultColor")? else {
                    return Ok(None);
                };
                let color = self.color(&Fields::new(o.p, color)?)?;
                Some(Logic::Color(color.values.default))
            }
            "LogicPrefabReferenceObjectData" => match o.class("Blueprint")? {
                // One that isn't in the store does nothing.
                Ref::Import(i) => {
                    let partition = o.p.imports.get(i).map(|i| i.partition);
                    partition.and_then(|partition| {
                        let name = self.store.partition_name(&partition)?.to_owned();
                        Some(Logic::Prefab(AssetRef { partition, name }))
                    })
                }
                _ => None,
            },
            "RimeScreenRenderTargetEntityData" => self.asset(o, "Blueprint")?.map(Logic::Screen),
            "TweakableVarEntityData" => {
                let Some(asset) = self.asset(o, "Asset")? else {
                    return Ok(None);
                };
                let value = self.first(&asset, "DefaultValue")?;
                value.map(Logic::Constant)
            }
            _ => None,
        })
    }

    /// The bool, or the value a text stands for, in the field `name` of an option's `asset`.
    fn first(&mut self, asset: &AssetRef, name: &str) -> Result<Option<Data>> {
        let Some(ebx) = self.store.ebx(&asset.name) else {
            return Ok(None);
        };
        let data = self.entries.read(ebx.location)?;
        let p = Partition::parse(&data)?;
        Ok(match Fields::instance(&p, 0)?.get(name)? {
            Some(Value::Bool(b)) => Some(Data::Bool(b)),
            Some(Value::String(Some(text))) => Some(Data::parse(text)),
            _ => None,
        })
    }

    fn interface(&mut self, p: &Partition, instance: usize) -> Result<Interface> {
        let o = Fields::instance(p, instance)?;
        let mut fields = Vec::new();
        for f in o.objects("Fields")? {
            fields.push((f.int("Id")?, self.default(&f)?));
        }
        let ids =
            |name| -> Result<Vec<i32>> { o.objects(name)?.iter().map(|d| d.int("Id")).collect() };
        Ok(Interface {
            instance,
            fields,
            events_in: ids("InputEvents")?,
            events_out: ids("OutputEvents")?,
            links_in: ids("InputLinks")?,
            links_out: ids("OutputLinks")?,
        })
    }

    /// The default of the `DataField` `f`.
    fn default(&mut self, f: &Fields) -> Result<Option<Default>> {
        let boxed = match f.get("BoxedValue")? {
            Some(Value::BoxedValue(b)) => f.p.boxed(&b)?,
            v => bail!("{}: an interface field's value is {v:?}", f.p.name),
        };
        let Some(value) = boxed else {
            if let Some(asset) = self.asset(f, "ValueRef")? {
                return Ok(Some(Default::Asset(asset)));
            }
            return Ok(f.string("Value")?.map(Default::Text));
        };
        Ok(Some(match value {
            Value::Bool(b) => Default::Bool(b),
            Value::Int(x) => Default::Int(x),
            Value::UInt(x) => Default::Int(x as i64),
            Value::Float32(x) => Default::Float(x),
            Value::String(s) => Default::Text(s.unwrap_or_default().to_owned()),
            Value::Enum(x, ty) => {
                let name = f.p.enum_member(ty, x);
                Default::Member(name.map_or_else(|| x.to_string(), str::to_owned))
            }
            Value::Class(Ref::Null) => return Ok(None),
            Value::Class(Ref::Import(i)) => match self.import(f.p, i, "BoxedValue") {
                Some(asset) => Default::Asset(asset),
                None => return Ok(None),
            },
            Value::Struct(o) => {
                let s = Fields::new(f.p, o)?;
                match s.type_name().as_str() {
                    "Vec2" => Default::Vec2(s.components()?),
                    "Vec3" => Default::Vec3(s.components()?),
                    "Vec4" => Default::Vec4(s.components()?),
                    "LinearTransform" => Default::Transform(transform(f.p, Some(value))?),
                    "RimeAxisLayoutData" => Default::Axis(axis(&s)?),
                    ty => bail!("{}: an interface field's default is a {ty}", f.p.name),
                }
            }
            v => bail!("{}: an interface field's default is {v:?}", f.p.name),
        }))
    }

    /// Reads the element `index`, then those in it.
    fn element(
        &mut self,
        p: &Partition,
        index: usize,
        depth: usize,
        out: &mut BTreeMap<usize, Element>,
    ) -> Result<()> {
        if depth >= MAX_DEPTH || out.contains_key(&index) {
            bail!("{}: element {index} is listed twice or too deep", p.name);
        }
        let o = Fields::instance(p, index)?;
        let type_name = o.type_name();
        let kind = self.kind(&o, &type_name)?;
        let reference = matches!(kind, Kind::Widget { .. });
        let placed = match reference {
            true => "BlueprintTransform",
            false => "Transform",
        };
        let children = match o.has("Elements") {
            true => o.internals("Elements")?,
            false => Vec::new(),
        };
        let mut below = children.clone();
        if let Kind::Mask { masks, .. } = &kind {
            below.extend(masks);
        }
        let rtl = match o.internal("RtlAlternativeLayout")? {
            Some(rtl) => {
                let rtl = Fields::instance(p, rtl)?;
                let axis_of = |name| axis(&rtl.object(name)?);
                Some([axis_of("HorizontalLayout")?, axis_of("VerticalLayout")?])
            }
            None => None,
        };
        let element = Element {
            instance: index,
            type_name,
            name: o.string("InstanceName")?,
            horizontal: axis(&o.object("HorizontalLayout")?)?,
            vertical: axis(&o.object("VerticalLayout")?)?,
            rtl,
            width: o.float("Width")?,
            height: o.float("Height")?,
            fit_width: o.bool("FitWidthToContent")?,
            fit_height: o.bool("FitHeightToContent")?,
            transform: transform(p, o.get(placed)?)?,
            pivot: o.vector("TransformPivot")?,
            blend: match reference {
                true => BlendMode::Normal,
                false => o.member("BlendMode")?,
            },
            color: self.color(&o.object("ColorValue")?)?,
            tint: o.vector("Color")?,
            alpha: o.float("Alpha")?,
            visible: o.bool("Visible")?,
            children,
            kind,
        };
        out.insert(index, element);
        for child in below {
            self.element(p, child, depth + 1, out)?;
        }
        Ok(())
    }

    fn kind(&mut self, o: &Fields, type_name: &str) -> Result<Kind> {
        Ok(match type_name {
            "RimeContainerElementData" => Kind::Container(o.member("FlowDirection")?),
            "RimeStackContainerElementData" => Kind::Stack {
                flow: o.member("FlowDirection")?,
                orientation: o.member("Orientation")?,
                spacing: o.float("ItemSpacing")?,
                wrap_spacing: o.float("WrapSpacing")?,
                overflow: o.member("OverflowMode")?,
                sizes: o.member("SizeDistribution")?,
                spaces: o.member("SpaceDistribution")?,
            },
            "RimeMaskingContainerElementData" => Kind::Mask {
                masks: o.internals("Masks")?,
                mode: o.member("MaskingMode")?,
                threshold: o.float("MaskThreshold")?,
                gradient: [o.float("GradientStart")?, o.float("GradientEnd")?],
                invert: o.bool("InvertMask")?,
            },
            "RimeTextureElementData" => Kind::Texture {
                texture: self.asset(o, "Texture")?,
                uv: o.vector("UvRect")?,
                resize: o.member("ResizeMode")?,
                align: (
                    o.member("HorizontalAlignment")?,
                    o.member("VerticalAlignment")?,
                ),
                address: [o.member("AddressU")?, o.member("AddressV")?],
                flip: [o.bool("FlipHorizontal")?, o.bool("FlipVertical")?],
                clip: o.bool("ClipToBounds")?,
            },
            "RimeFillElementData" => Kind::Fill(match self.shared(o, "FillStyle")? {
                Some(Shared::Fill(fill)) => Some(fill),
                None => None,
                Some(_) => bail!("{}: a fill's style isn't one", o.p.name),
            }),
            "RimeLabelElementData" | "RimeTextFieldElementData" => {
                Kind::Text(Box::new(self.text(o)?))
            }
            "RimeWidgetReferenceElementData" => Kind::Widget {
                blueprint: self.asset(o, "Blueprint")?,
                flow: o.member("FlowDirection")?,
                own_size: [o.bool("UseWidgetWidth")?, o.bool("UseWidgetHeight")?],
                on_event: o.bool("CreateWidgetOnEvent")?,
            },
            "LayoutItemElementData" => Kind::LayoutItem {
                z: o.int("ZIndex")?,
            },
            "StackPanelElementData" => Kind::StackPanel {
                panel: panel(o)?,
                next: key(o, "Next")?,
                previous: key(o, "Previous")?,
                wrap: o.bool("Wrap")?,
            },
            "GridPanelElementData" => Kind::GridPanel {
                panel: panel(o)?,
                columns: o.int("NumColumns")?,
                keys: [
                    key(o, "NextRow")?,
                    key(o, "PreviousRow")?,
                    key(o, "NextColumn")?,
                    key(o, "PreviousColumn")?,
                ],
                wrap: [o.member("RowWrapAction")?, o.member("ColumnWrapAction")?],
            },
            "RimeLetterBoxElementData" => Kind::Letterbox {
                portion: o.float("PortionToDraw")?,
                area: o.member("DrawArea")?,
            },
            "RimeCircularMeterElementData" => Kind::Meter {
                texture: self.asset(o, "Texture")?,
                center: o.vector("RelativeCenterOfCircle")?,
                start: o.float("StartAngleRadians")?,
                sweep: o.float("MaxRotationRadians")?,
                value: o.float("MeterValue")?,
                grows: o.member("MeterType")?,
                fuzzy_edge: o.bool("UseFuzzyEdge")?,
                runtime: match o.bool("AllowRuntimeAngleUpdates")? {
                    true => Some([
                        o.float("RuntimeStartAngle")?,
                        o.float("RuntimeMaxRotation")?,
                    ]),
                    false => None,
                },
            },
            "RimeTiledTextureElementData" => Kind::TiledTexture {
                parameter: o.vector("ShaderParameter")?,
            },
            "RimeShaderTexturesElementData" => Kind::ShaderTextures {
                mask: self.asset(o, "Texture2")?,
            },
            "MapRouteDrawerElementData" => Kind::MapRoute {
                texture: self.asset(o, "MapLineTexture")?,
            },
            _ => {
                self.count_unknown(type_name.to_owned());
                Kind::Unknown
            }
        })
    }

    fn text(&mut self, o: &Fields) -> Result<Text> {
        Ok(Text {
            text: o.string("Text")?,
            id: match o.has("StringId") {
                true => o.string("StringId")?,
                false => None,
            },
            font: self.font(o)?,
            effect: match self.shared(o, "FontEffect")? {
                Some(Shared::Effect(effect)) => Some(effect),
                None => None,
                Some(_) => bail!("{}: a text's effect isn't one", o.p.name),
            },
            fit: o.member("TextFit")?,
            align: (
                o.member("HorizontalAlignment")?,
                o.member("VerticalAlignment")?,
            ),
            locale_direction: o.bool("UseLocaleDirection")?,
            markup: o.bool("ParseMarkup")?,
        })
    }

    fn font(&mut self, o: &Fields) -> Result<Option<Arc<FontStyle>>> {
        match self.shared(o, "FontStyle")? {
            Some(Shared::Font(font)) => Ok(Some(font)),
            None => Ok(None),
            Some(_) => bail!("{}: a font style isn't one", o.p.name),
        }
    }

    /// The `ColorListValue` `o`.
    fn color(&mut self, o: &Fields) -> Result<Color> {
        let raw = o.vector("RawColor")?;
        let own = Color {
            name: None,
            values: Colors {
                default: raw,
                deuteranopia: raw,
                protanopia: raw,
                tritanopia: raw,
            },
        };
        let list = match self.list(o, "AccessibleAsset")? {
            Some(list) => list,
            None => match self.list(o, "Asset")? {
                Some(list) => list,
                None => return Ok(own),
            },
        };
        let id = Some(o.guid("SelectedColorId")?);
        for entry in list.iter().filter(|e| e.id == id) {
            if let NamedValue::Color(values) = entry.value {
                let name = Some(entry.name.clone());
                return Ok(Color { name, values });
            }
        }
        self.unlisted += 1;
        Ok(own)
    }

    fn list(&mut self, o: &Fields, name: &str) -> Result<Option<Arc<Vec<Named>>>> {
        match self.shared(o, name)? {
            Some(Shared::List(list)) => Ok(Some(list)),
            None => Ok(None),
            Some(_) => bail!("{}: {name} isn't a list", o.p.name),
        }
    }

    /// The asset the field `name` of `o` names, `None` for null or one not in the store.
    fn asset(&mut self, o: &Fields, name: &str) -> Result<Option<AssetRef>> {
        match o.class(name)? {
            Ref::Null => Ok(None),
            Ref::Import(i) => Ok(self.import(o.p, i, name)),
            r => bail!("{}: {name} is {r:?}, not another partition's", o.p.name),
        }
    }

    fn import(&mut self, p: &Partition, index: usize, field: &str) -> Option<AssetRef> {
        let partition = p.imports.get(index)?.partition;
        match self.store.partition_name(&partition) {
            Some(name) => Some(AssetRef {
                partition,
                name: name.to_owned(),
            }),
            None => {
                *self.missing.entry(field.to_owned()).or_default() += 1;
                None
            }
        }
    }

    /// The shared asset the field `name` of `o` names, read the first time.
    fn shared(&mut self, o: &Fields, name: &str) -> Result<Option<Shared>> {
        match o.class(name)? {
            Ref::Null => Ok(None),
            Ref::Internal(i) => self.read_shared(&Fields::instance(o.p, i)?),
            Ref::Import(i) => {
                let Some(asset) = self.import(o.p, i, name) else {
                    return Ok(None);
                };
                self.load(&asset.partition)
            }
        }
    }

    fn load(&mut self, partition: &[u8; 16]) -> Result<Option<Shared>> {
        if let Some(shared) = self.shared.get(partition) {
            return Ok(shared.clone());
        }
        // Marked first: a list naming itself reads as nothing, not for ever.
        self.shared.insert(*partition, None);
        let at = self.store.partitions(partition)?.next();
        let Some((_, ebx)) = at.and_then(|at| self.store.ebx_at(at)) else {
            return Ok(None);
        };
        let data = self.entries.read(ebx.location)?;
        let p = Partition::parse(&data)?;
        let shared = self.read_shared(&Fields::instance(&p, 0)?)?;
        self.shared.insert(*partition, shared.clone());
        Ok(shared)
    }

    fn read_shared(&mut self, o: &Fields) -> Result<Option<Shared>> {
        let mut list = Vec::new();
        let ty = o.type_name();
        match ty.as_str() {
            "AccessibleColorListAsset" => {
                for e in o.objects("AccessibleColorTypes")? {
                    let value = NamedValue::Color(Colors {
                        default: e.vector("DefaultColorValue")?,
                        deuteranopia: e.vector("DeuteranopiaColorValue")?,
                        protanopia: e.vector("ProtanopiaColorValue")?,
                        tritanopia: e.vector("TritanopiaColorValue")?,
                    });
                    list.push(named(&e, Some(e.guid("ColorId")?), value)?);
                }
            }
            "FloatListAsset" => {
                for e in o.objects("FloatTypes")? {
                    let value = NamedValue::Float(e.float("FloatValue")?);
                    list.push(named(&e, None, value)?);
                }
            }
            "TextureListAsset" => {
                for e in o.objects("Textures")? {
                    let value = NamedValue::Texture(self.asset(&e, "Texture")?);
                    list.push(named(&e, None, value)?);
                }
            }
            "FontStyleListAsset" => {
                for e in o.objects("FontStyles")? {
                    let value = NamedValue::Font(self.font(&e)?);
                    list.push(named(&e, None, value)?);
                }
            }
            "ConfigEntityAssetData" => {
                for r in o.classes("DataLists")? {
                    let Ref::Import(i) = r else { continue };
                    let Some(asset) = self.import(o.p, i, "DataLists") else {
                        continue;
                    };
                    if let Some(Shared::List(l)) = self.load(&asset.partition)? {
                        list.extend(l.iter().cloned());
                    }
                }
            }
            "RimeFontStyle" => return Ok(Some(Shared::Font(Arc::new(font_style(o)?)))),
            "RimeFontEffect" => {
                return Ok(Some(Shared::Effect(Arc::new(FontEffect {
                    name: o.string("Name")?.unwrap_or_default(),
                    script: o.string("EffectScript")?.unwrap_or_default(),
                }))));
            }
            "RimeFillStyle" => return Ok(Some(Shared::Fill(Arc::new(self.fill_style(o)?)))),
            _ => {
                self.count_unknown(ty);
                return Ok(None);
            }
        }
        Ok(Some(Shared::List(Arc::new(list))))
    }

    fn fill_style(&mut self, o: &Fields) -> Result<FillStyle> {
        let mut layers = Vec::new();
        for index in o.internals("Layers")? {
            let l = Fields::instance(o.p, index)?;
            let ty = l.type_name();
            let kind = match ty.as_str() {
                "RimeSolidFillLayer" => FillKind::Solid,
                "RimeSolidOutlineLayer" => FillKind::Outline {
                    thickness: l.float("Thickness")?,
                    alignment: l.member("Alignment")?,
                },
                "RimeTextureFillLayer" => FillKind::Texture(self.asset(&l, "Texture")?),
                _ => {
                    self.count_unknown(ty);
                    continue;
                }
            };
            layers.push(FillLayer {
                offset: l.vector("Offset")?,
                expand: l.float("Expand")?,
                blend: l.member("BlendMode")?,
                alpha: l.float("Alpha")?,
                color: self.color(&l.object("Color")?)?,
                smooth_edges: l.bool("SmoothEdges")?,
                kind,
            });
        }
        Ok(FillStyle {
            name: o.string("Name")?.unwrap_or_default(),
            layers,
        })
    }
}

/// An asset's name without its folder, in lowercase.
fn last(asset: &AssetRef) -> String {
    let name = asset.name.rsplit('/').next().unwrap_or_default();
    name.to_lowercase()
}

fn named(entry: &Fields, id: Option<[u8; 16]>, value: NamedValue) -> Result<Named> {
    let name = entry.string("Name")?.unwrap_or_default().into();
    Ok(Named { name, id, value })
}

fn font_style(o: &Fields) -> Result<FontStyle> {
    let language = |e: &Fields| -> Result<String> {
        let name = e.member_name("Language")?.unwrap_or_default();
        Ok(name.trim_start_matches("LanguageFormat_").to_owned())
    };
    let mut fonts = Vec::new();
    for e in o.objects("FontLookup")? {
        let path = e.string("FontAssetPath")?.unwrap_or_default();
        fonts.push((language(&e)?, path));
    }
    let mut overrides = Vec::new();
    for e in o.objects("LanguageOverrides")? {
        overrides.push(FontOverride {
            language: language(&e)?,
            size: e.float("PointSize")?,
            line_height: e.float("LineHeight")?,
            letter_spacing: e.float("LetterSpacing")?,
        });
    }
    Ok(FontStyle {
        name: o.string("Name")?.unwrap_or_default(),
        size: o.float("PointSize")?,
        line_height: o.float("LineHeight")?,
        letter_spacing: o.float("LetterSpacing")?,
        capitalization: o.member("Capitalization")?,
        decoration: o.member("Decoration")?,
        fonts,
        overrides,
    })
}

fn axis(o: &Fields) -> Result<Axis> {
    Ok(Axis {
        anchor_start: o.float("AnchorStart")?,
        anchor_end: o.float("AnchorEnd")?,
        offset_start: o.float("OffsetStart")?,
        offset_end: o.float("OffsetEnd")?,
        sizing_pivot: o.float("SizingPivot")?,
        sizing_weight: o.float("SizingWeight")?,
    })
}

fn panel(o: &Fields) -> Result<Panel> {
    Ok(Panel {
        selected: o.int("DefaultSelectedIndex")?,
        dead_zone: [o.int("DeadZoneStart")?, o.int("DeadZoneEnd")?],
        scroll_time: o.float("AnimationDuration")?,
        scroll: key(o, "ScrollAnimation")?,
        selected_last: o.bool("DrawActiveItemLast")?,
        auto_activate: o.bool("AutoActivate")?,
    })
}

/// The enum field `name` by its member's name, `None` for a value no member has (0, no key).
fn key(o: &Fields, name: &str) -> Result<Option<String>> {
    Ok(o.member_name(name)?.map(str::to_owned))
}

/// The blueprint's connections in the array `name`; `ids` gives a connection's source and
/// target ids.
fn connections(
    blueprint: &Fields,
    name: &str,
    ids: impl Fn(&Fields) -> Result<(i32, i32)>,
) -> Result<Vec<Connection>> {
    let list = blueprint.objects(name)?;
    list.iter()
        .map(|c| {
            let (source_id, target_id) = ids(c)?;
            Ok(Connection {
                source: c.internal("Source")?,
                source_id,
                target: c.internal("Target")?,
                target_id,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rime_timeline::Keys;
    use std::path::Path;

    /// Every widget under `ui/`, read from the store `NFSH_STORE` points at: the counts
    /// FORMATS gives, which came from the partitions' text.
    #[test]
    fn every_widget_of_heats_reads() {
        let Some(dir) = std::env::var_os("NFSH_STORE") else {
            eprintln!("NFSH_STORE not set; skipped");
            return;
        };
        let store = Store::open(Path::new(&dir)).unwrap();
        let mut found = BTreeMap::new();
        for b in store.superbundles.iter().flat_map(|sb| &sb.bundles) {
            for e in &b.bundle.ebx {
                if e.name.starts_with("ui/") {
                    found.entry(e.name.as_str()).or_insert(e.location);
                }
            }
        }
        let mut library = Library::new(&store).unwrap();
        let mut widgets = BTreeMap::new();
        for (name, location) in found {
            if let Some(widget) = library.widget(location).unwrap() {
                widgets.insert(name, widget);
            }
        }
        assert_eq!(widgets.len(), 973);
        let elements = widgets.values().map(|w| w.elements.len());
        assert_eq!(elements.sum::<usize>(), 6_893);
        let timelines = widgets.values().map(|w| w.timelines.len());
        assert_eq!(timelines.sum::<usize>(), 179);
        assert_eq!(library.missing, BTreeMap::new());
        assert_eq!(library.unlisted, 43);
        assert_eq!(library.unknown.get("MapPoiDrawerElementData"), Some(&2));

        // The count before a race: each number shows for a second, then GO.
        let countdown = &widgets["ui/hud/hud_eventcountdown_screen"];
        let root = &countdown.elements[&2];
        assert_eq!((root.width, root.height), (1920.0, 1080.0));
        assert_eq!(root.children, [9, 6, 5, 3, 8, 4, 7]);
        let Kind::Text(go) = &countdown.elements[&3].kind else {
            panic!("{:?}", countdown.elements[&3]);
        };
        assert_eq!(go.id.as_deref(), Some("ID_GAMEMODES_COUNTDOWN_GO"));
        assert_eq!(go.font.as_ref().unwrap().size, 108.0);
        let timeline = &countdown.timelines[&217];
        assert_eq!((timeline.start, timeline.end), (0.0, 4.0));
        let visible = crate::ebx::name_hash("Visible") as i32;
        let mut tracks = timeline.tracks.iter();
        let shown = tracks.find(|t| t.element == Some(7) && t.field == visible);
        assert_eq!(
            shown.unwrap().keys,
            Keys::Bool(vec![(0.0, false), (0.016_666_668, true), (1.0, false)])
        );
    }
}
