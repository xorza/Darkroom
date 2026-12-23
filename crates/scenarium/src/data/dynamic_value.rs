use std::any;
use std::any::Any;
use std::fmt;
use std::fmt::Debug;
use std::fmt::Display;
use std::fmt::Formatter;
use std::str::FromStr;
use std::sync::Arc;

use crate::data::const_value::ConstValue;
use crate::data::data_type::custom_type::CustomTypeId;
use crate::data::data_type::{DataType, Strictness};
use crate::data::ram_counter::RamCounter;
use crate::data::ram_usage::RamUsage;

/// A value of a type the library registered, carried between nodes behind an `Arc`. `Any` as a
/// supertrait upcasts it for a downcast (Rust 1.86's trait upcasting). Its type id is
/// [`Self::custom_type_id`], never `type_id`, which `Any` names for std's.
pub trait CustomValue: Any + Send + Sync + Display {
    fn custom_type_id(&self) -> CustomTypeId;

    /// Add the RAM this value holds to `ram`: its own, and what it shares with other values
    /// through [`RamCounter::share`]. A value of no weight adds nothing.
    fn count_ram(&self, _ram: &mut RamCounter) {}
}

impl dyn CustomValue {
    /// The value as a `T`, if it is one, as `dyn Error::downcast_ref` does.
    pub fn downcast_ref<T: CustomValue>(&self) -> Option<&T> {
        let any: &dyn Any = self;
        any.downcast_ref()
    }
}

#[derive(Default, Clone)]
pub enum DynamicValue {
    #[default]
    Unbound,
    Static(ConstValue),
    Custom(Arc<dyn CustomValue>),
}

impl Debug for DynamicValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unbound => write!(f, "Unbound"),
            Self::Static(value) => write!(f, "{value:?}"),
            Self::Custom(data) => f
                .debug_struct("Custom")
                .field("type_id", &data.custom_type_id())
                .finish_non_exhaustive(),
        }
    }
}

impl DynamicValue {
    pub fn from_custom<T: CustomValue>(value: T) -> Self {
        Self::Custom(Arc::new(value))
    }

    pub const fn as_static(&self) -> Option<&ConstValue> {
        match self {
            Self::Static(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        self.as_static().and_then(ConstValue::as_f64)
    }

    pub fn as_i64(&self) -> Option<i64> {
        self.as_static().and_then(ConstValue::as_i64)
    }

    pub fn as_bool(&self) -> Option<bool> {
        self.as_static().and_then(ConstValue::as_bool)
    }

    pub fn as_string(&self) -> Option<&str> {
        self.as_static().and_then(ConstValue::as_string)
    }

    pub fn as_enum(&self) -> Option<&str> {
        self.as_static().and_then(ConstValue::as_enum)
    }

    pub fn as_fs_path(&self) -> Option<&str> {
        self.as_static().and_then(ConstValue::as_fs_path)
    }

    pub fn as_fs_paths(&self) -> Option<&[String]> {
        self.as_static().and_then(ConstValue::as_fs_paths)
    }

    pub fn as_custom<T: CustomValue>(&self) -> Option<&T> {
        match self {
            Self::Custom(data) => data.downcast_ref::<T>(),
            _ => None,
        }
    }

    /// Whether a lambda may leave this value on an output declared `data_type`: a scalar of the
    /// coercion class, a constant of the kind, a custom value of the type, anything for `Any`.
    /// An enum's variant is not checked, as a run holds no registry. A method of the value, as the
    /// type knows nothing of a run's values.
    pub(crate) fn fits(&self, data_type: DataType) -> bool {
        match self {
            Self::Unbound => true,
            Self::Static(ConstValue::Null) => data_type == DataType::Any,
            Self::Static(value) => {
                data_type.accepts_const(value, Strictness::Authored, |_, _| true)
            }
            Self::Custom(value) => match data_type {
                DataType::Any => true,
                DataType::Custom(id) => value.custom_type_id() == id,
                _ => false,
            },
        }
    }

    /// The text of a `String` value, taken rather than cloned; `self` back for any other.
    pub fn into_string(self) -> Result<String, Self> {
        match self {
            Self::Static(ConstValue::String(value)) => Ok(value),
            other => Err(other),
        }
    }

    /// The paths of a path-list value, taken rather than cloned; `self` back for any other.
    pub fn into_fs_paths(self) -> Result<Vec<String>, Self> {
        match self {
            Self::Static(ConstValue::FsPaths(paths)) => Ok(paths),
            other => Err(other),
        }
    }

    pub fn into_custom<T: CustomValue>(self) -> Result<T, Self> {
        let Self::Custom(data) = self else {
            return Err(self);
        };
        if data.downcast_ref::<T>().is_none() {
            return Err(Self::Custom(data));
        }
        let any: Arc<dyn Any + Send + Sync> = data;
        let typed = any
            .downcast::<T>()
            .expect("custom type checked before downcast");
        Arc::try_unwrap(typed).map_err(|shared| Self::Custom(shared))
    }

    /// The value of a required input declared `Float` (or any scalar the declaration coerces).
    ///
    /// The `required_*` reads rely on the load contract: a node runs only with every required
    /// input bound to a value of its declared type, so a lambda reading one as declared cannot
    /// fail. A panic here means a port was read as a type it does not declare.
    #[track_caller]
    pub fn required_f64(&self) -> f64 {
        self.as_f64().unwrap_or_else(|| self.misread("a number"))
    }

    /// The value of a required input declared `Int`; see [`required_f64`](Self::required_f64).
    #[track_caller]
    pub fn required_i64(&self) -> i64 {
        self.as_i64().unwrap_or_else(|| self.misread("an integer"))
    }

    /// The value of a required input declared `Bool`; see [`required_f64`](Self::required_f64).
    #[track_caller]
    pub fn required_bool(&self) -> bool {
        self.as_bool().unwrap_or_else(|| self.misread("a boolean"))
    }

    /// The value of a required input declared `String`; see [`required_f64`](Self::required_f64).
    #[track_caller]
    pub fn required_string(&self) -> &str {
        self.as_string().unwrap_or_else(|| self.misread("a string"))
    }

    /// The variant of a required input declared `Enum`; see [`required_f64`](Self::required_f64).
    #[track_caller]
    pub fn required_enum(&self) -> &str {
        self.as_enum()
            .unwrap_or_else(|| self.misread("an enum variant"))
    }

    /// The variant of a required `Enum` input, parsed as `T`. The load and the edit gate admitted
    /// the variant against the enum's names, so this holds for a `T` that reads them; see
    /// [`required_f64`](Self::required_f64).
    #[track_caller]
    pub fn required_enum_as<T: FromStr>(&self) -> T {
        self.required_enum()
            .parse()
            .unwrap_or_else(|_unread| self.misread(any::type_name::<T>()))
    }

    /// The path of a required directory or file input taken one at a time; see
    /// [`required_f64`](Self::required_f64).
    #[track_caller]
    pub fn required_fs_path(&self) -> &str {
        self.as_fs_path().unwrap_or_else(|| self.misread("a path"))
    }

    /// The paths of a required file input taken several at a time; see
    /// [`required_f64`](Self::required_f64).
    #[track_caller]
    pub fn required_fs_paths(&self) -> &[String] {
        self.as_fs_paths().unwrap_or_else(|| self.misread("paths"))
    }

    /// The value of a required input declared `Custom` as `T`; see
    /// [`required_f64`](Self::required_f64).
    #[track_caller]
    pub fn required_custom<T: CustomValue>(&self) -> &T {
        self.as_custom()
            .unwrap_or_else(|| self.misread(any::type_name::<T>()))
    }

    #[cold]
    #[track_caller]
    fn misread(&self, expected: &str) -> ! {
        panic!(
            "a required input holds {self:?}, not {expected}: a run delivers every required \
             input bound and of its declared type, so the lambda read a port as another type"
        )
    }

    pub fn to_value_string(&self) -> String {
        match self {
            Self::Unbound => String::new(),
            Self::Static(value) => value.to_value_string(),
            Self::Custom(data) => data.to_string(),
        }
    }

    /// Add the RAM this value holds to `ram`, unless `ram` has met it.
    pub fn count_ram(&self, ram: &mut RamCounter) {
        if let Self::Custom(data) = self {
            ram.share(data, CustomValue::count_ram);
        }
    }

    /// The RAM this value holds, what it shares with others included.
    pub fn ram_usage(&self) -> RamUsage {
        let mut ram = RamCounter::default();
        self.count_ram(&mut ram);
        ram.usage()
    }
}

impl Display for DynamicValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unbound => write!(f, "-"),
            Self::Static(value) => write!(f, "{}", value.value_text()),
            Self::Custom(data) => write!(f, "{data}"),
        }
    }
}

impl From<&ConstValue> for DynamicValue {
    fn from(value: &ConstValue) -> Self {
        Self::Static(value.clone())
    }
}

impl From<ConstValue> for DynamicValue {
    fn from(value: ConstValue) -> Self {
        Self::Static(value)
    }
}

macro_rules! dynamic_from_static {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl From<$ty> for DynamicValue {
                fn from(value: $ty) -> Self {
                    DynamicValue::Static(value.into())
                }
            }
        )+
    };
}

dynamic_from_static!(i64, i32, f32, f64, String, bool);

impl From<&str> for DynamicValue {
    fn from(value: &str) -> Self {
        Self::Static(value.into())
    }
}

#[cfg(test)]
mod tests {
    use std::panic;
    use std::panic::AssertUnwindSafe;

    use super::*;

    #[derive(Debug)]
    struct Tag(&'static str);

    #[derive(Debug, PartialEq)]
    enum Pick {
        Auto,
    }

    #[derive(Debug)]
    struct UnknownPick;

    impl Display for UnknownPick {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            write!(f, "unknown pick")
        }
    }

    impl CustomValue for UnknownPick {
        fn custom_type_id(&self) -> CustomTypeId {
            CustomTypeId::from_u128(0xbb)
        }
    }

    impl FromStr for Pick {
        type Err = UnknownPick;

        fn from_str(name: &str) -> Result<Self, UnknownPick> {
            (name == "auto").then_some(Self::Auto).ok_or(UnknownPick)
        }
    }

    impl Display for Tag {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            write!(f, "tag:{}", self.0)
        }
    }

    impl CustomValue for Tag {
        fn custom_type_id(&self) -> CustomTypeId {
            CustomTypeId::from_u128(0xaa)
        }
    }

    #[test]
    fn scalar_conversions_and_runtime_states() {
        let value: DynamicValue = 3.5f64.into();
        assert_eq!(value.as_f64(), Some(3.5));
        assert_eq!(DynamicValue::from(true).as_bool(), Some(true));
        assert_eq!(DynamicValue::Unbound.as_f64(), None);
        assert_eq!(DynamicValue::Unbound.to_value_string(), "");
        assert!(matches!(DynamicValue::default(), DynamicValue::Unbound));
        assert_eq!(
            DynamicValue::from_custom(Tag("z")).to_value_string(),
            "tag:z"
        );
        // The owning reads take their kind and hand any other back whole.
        assert_eq!(
            DynamicValue::Static(ConstValue::String("s".into()))
                .into_string()
                .ok(),
            Some("s".to_owned())
        );
        let paths = vec!["a".to_owned(), "b".to_owned()];
        assert_eq!(
            DynamicValue::Static(ConstValue::FsPaths(paths.clone()))
                .into_fs_paths()
                .ok(),
            Some(paths)
        );
        assert!(matches!(
            DynamicValue::from(2i64).into_string(),
            Err(DynamicValue::Static(ConstValue::Int(2)))
        ));
        assert!(matches!(
            DynamicValue::Static(ConstValue::FsPath("a".into())).into_fs_paths(),
            Err(DynamicValue::Static(ConstValue::FsPath(path))) if path == "a"
        ));
        // A small float reads whole, never rounded to a zero it is not.
        assert_eq!(DynamicValue::from(0.00004f64).to_string(), "0.00004");
        assert_eq!(DynamicValue::Unbound.to_string(), "-");
    }

    /// Each required read returns its declared kind (a scalar coerced per the declaration's
    /// class) and panics naming the misread on anything else.
    #[test]
    fn required_reads_return_the_declared_kind_and_name_a_misread() {
        assert_eq!(DynamicValue::from(3i64).required_f64(), 3.0);
        assert_eq!(DynamicValue::from(2.75f64).required_f64(), 2.75);
        assert_eq!(DynamicValue::from(7i64).required_i64(), 7);
        assert!(DynamicValue::from(true).required_bool());
        let string = DynamicValue::Static(ConstValue::String("text".into()));
        assert_eq!(string.required_string(), "text");
        let variant = DynamicValue::Static(ConstValue::Enum("auto".into()));
        assert_eq!(variant.required_enum(), "auto");
        assert_eq!(variant.required_enum_as::<Pick>(), Pick::Auto);
        let other = DynamicValue::Static(ConstValue::Enum("manual".into()));
        assert!(
            panic::catch_unwind(AssertUnwindSafe(|| other.required_enum_as::<Pick>()))
                .unwrap_err()
                .downcast_ref::<String>()
                .unwrap()
                .contains(any::type_name::<Pick>())
        );
        let path = DynamicValue::Static(ConstValue::FsPath("a.fits".into()));
        assert_eq!(path.required_fs_path(), "a.fits");
        assert_eq!(path.required_fs_paths(), ["a.fits"]);
        let tag = DynamicValue::from_custom(Tag("t"));
        assert_eq!(tag.required_custom::<Tag>().0, "t");

        let message = |read: fn(&DynamicValue) -> String| {
            let panic = panic::catch_unwind(|| read(&DynamicValue::Unbound)).unwrap_err();
            panic.downcast_ref::<String>().cloned().unwrap()
        };
        assert!(
            message(|v| v.required_f64().to_string())
                .starts_with("a required input holds Unbound, not a number")
        );
        assert!(
            message(|v| v.required_string().to_owned())
                .starts_with("a required input holds Unbound, not a string")
        );
        assert!(
            message(|v| v.required_custom::<Tag>().0.to_owned()).contains(any::type_name::<Tag>())
        );
    }

    #[test]
    fn into_custom_requires_the_right_unique_value() {
        let unique = DynamicValue::from_custom(Tag("solo"));
        assert_eq!(unique.into_custom::<Tag>().unwrap().0, "solo");

        let first = DynamicValue::from_custom(Tag("shared"));
        let second = first.clone();
        let returned = first.into_custom::<Tag>().unwrap_err();
        assert_eq!(returned.as_custom::<Tag>().unwrap().0, "shared");
        drop(second);
        assert_eq!(returned.into_custom::<Tag>().unwrap().0, "shared");

        assert!(matches!(
            DynamicValue::Unbound.into_custom::<Tag>().unwrap_err(),
            DynamicValue::Unbound
        ));

        // Another type's downcast misses; the debug form names the library's type id, not std's.
        let tag = DynamicValue::from_custom(Tag("t"));
        assert!(tag.as_custom::<UnknownPick>().is_none());
        assert!(matches!(
            tag.into_custom::<UnknownPick>(),
            Err(DynamicValue::Custom(_))
        ));
        assert_eq!(
            format!("{:?}", DynamicValue::from_custom(Tag("t"))),
            format!(
                "Custom {{ type_id: {:?}, .. }}",
                CustomTypeId::from_u128(0xaa)
            )
        );
    }
}
