use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::sync::Arc;

/// 이 판이 모르는 칸. 나중 판에서 만든 곡을 열었다 저장해도 사라지지 않게, 그 물건에 붙여 지닌다
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra(Option<Arc<Map<String, Value>>>);

impl Extra {
    pub(crate) fn new(fields: Map<String, Value>) -> Self {
        Self((!fields.is_empty()).then(|| Arc::new(fields)))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.0.iter().flat_map(|m| m.iter())
    }
}

impl Serialize for Extra {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(self.iter())
    }
}

impl<'de> Deserialize<'de> for Extra {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Map::deserialize(d).map(Self::new)
    }
}

/// 이 판이 모르는 종류의 것. 꺼진 것으로 다루고 통째로 그대로 적는다
#[derive(Clone, Debug, PartialEq)]
pub struct Unknown(pub(crate) Arc<Map<String, Value>>);
