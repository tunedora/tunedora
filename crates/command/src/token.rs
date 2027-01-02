use std::sync::OnceLock;

/// 사람이 시킨 일이라는 표. 이것이 있어야 곡을 바로 바꿀 수 있다
pub struct UserToken(());

static ISSUED: OnceLock<()> = OnceLock::new();

impl UserToken {
    /// 프로세스에서 한 번만 얻을 수 있다. `apps/daw`가 AI를 만들기 전에 불러서 화면에 넘긴다
    pub fn issue() -> Option<Self> {
        ISSUED.set(()).ok().map(|()| Self(()))
    }
}
