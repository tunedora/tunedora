use serde::{Deserialize, Serialize};

/// 곡 안에서 하나뿐인 번호. 지운 것의 번호를 다시 쓰지 않는다
pub trait Id: Copy + Ord {
    /// 오류에 적을 이름
    const KIND: &'static str;
    fn new(n: u64) -> Self;
    fn get(self) -> u64;
}

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident $kind:literal)*) => {$(
        $(#[$doc])*
        #[derive(
            Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        pub struct $name(pub u64);

        impl Id for $name {
            const KIND: &'static str = $kind;

            fn new(n: u64) -> Self {
                Self(n)
            }

            fn get(self) -> u64 {
                self.0
            }
        }
    )*};
}

ids! {
    /// 악기 하나와 그것이 내는 소리
    ChannelId "channel"
    PatternId "pattern"
    /// 플레이리스트의 줄
    LaneId "lane"
    /// 줄 위에 놓인 것
    ClipId "clip"
    /// 믹서의 칸
    InsertId "insert"
    /// 곡에서 쓰는 소리 파일
    AssetId "asset"
    /// 한 패턴의 한 채널 안에서 하나뿐이다. 패턴을 복사하면 노트를 함께 쓰므로 번호도 같다.
    /// 그래서 늘 패턴, 채널과 함께 가리킨다
    NoteId "note"
}
