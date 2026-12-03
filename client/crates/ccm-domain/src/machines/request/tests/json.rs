//! A JSON-shaped value that deserializes through serde's own value deserializers, so the raw shapes' serde attributes
//! are tested without a JSON parser in the domain's dependencies.

use serde::de::value::{Error, MapDeserializer, SeqDeserializer};
use serde::de::{Deserialize, Deserializer, IntoDeserializer, Visitor};

#[derive(Clone, Debug)]
pub(super) enum J {
    S(&'static str),
    B(bool),
    Null,
    A(Vec<J>),
    O(Vec<(&'static str, J)>),
}

pub(super) fn obj(pairs: &[(&'static str, J)]) -> J {
    J::O(pairs.to_vec())
}

/// `value` read as a `T`, or serde's complaint.
pub(super) fn from<T: for<'de> Deserialize<'de>>(value: J) -> Result<T, Error> {
    T::deserialize(value)
}

impl<'de> IntoDeserializer<'de, Error> for J {
    type Deserializer = J;
    fn into_deserializer(self) -> J {
        self
    }
}

impl<'de> Deserializer<'de> for J {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self {
            J::S(s) => visitor.visit_str(s),
            J::B(b) => visitor.visit_bool(b),
            J::Null => visitor.visit_unit(),
            J::A(items) => visitor.visit_seq(SeqDeserializer::new(items.into_iter())),
            J::O(pairs) => visitor.visit_map(MapDeserializer::new(pairs.into_iter())),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self {
            J::Null => visitor.visit_none(),
            other => visitor.visit_some(other),
        }
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}
