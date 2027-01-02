use std::hash::{DefaultHasher, Hash, Hasher};

/// 부품 하나를 가리키는 번호. 화면을 다시 적어도 같은 것에는 같은 번호를 준다.
///
/// `Id::new("play")`나 `Id::new(("channel", 3, "volume"))`처럼 짓는다. 차례로 세지 않는다.
/// 앞에 무엇이 끼어들면 잡고 있던 것이 바뀐다.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Id(u64);

impl Id {
    pub fn new(from: impl Hash) -> Self {
        let mut h = DefaultHasher::new();
        from.hash(&mut h);
        Self(h.finish())
    }
}
