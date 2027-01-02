//! 색과 글자 크기. 그라파이트 바탕에 뜻이 있는 색만 얹는다.

use tunedora_platform::screen::{Color, Font, Typeface, Weight};

/// 어두운 쪽부터. 번호가 클수록 밝다
pub const G0: Color = Color::rgb(0x16171a);
/// 작업하는 면
pub const G1: Color = Color::rgb(0x1c1d20);
pub const G2: Color = Color::rgb(0x25272a);
/// 올라온 부품
pub const G3: Color = Color::rgb(0x2f3236);
/// 경계, 누른 자리
pub const G4: Color = Color::rgb(0x3b3f45);
pub const G5: Color = Color::rgb(0x50555d);
/// 꺼진 것
pub const G6: Color = Color::rgb(0x858b95);
/// 보조 글자
pub const G7: Color = Color::rgb(0xa3a9b3);
/// 기본 글자
pub const G8: Color = Color::rgb(0xd3d7dd);
/// 제목과 값
pub const G9: Color = Color::rgb(0xf1f3f5);

/// 키보드가 가 있는 곳
pub const FOCUS: Color = Color::rgb(0x5b93f5);
/// 재생 위치와 미터
pub const PLAY: Color = Color::rgb(0x62b36f);
/// 연동이 움직이는 것에만 쓴다
pub const MOVE: Color = Color::rgb(0xf08a4b);

/// 한글과 영어의 굵기가 맞는 글꼴. 깔려 있지 않아도 되게 프로그램에 넣는다
pub const TYPEFACE: Typeface = Typeface {
    family: "Pretendard",
    files: &[
        include_bytes!("../../../../assets/fonts/Pretendard-Regular.otf"),
        include_bytes!("../../../../assets/fonts/Pretendard-Medium.otf"),
        include_bytes!("../../../../assets/fonts/Pretendard-SemiBold.otf"),
    ],
    // 6과 9의 팔이 곧다. 작을 때 8과 잘 구별된다
    features: &[*b"ss01"],
};

const fn font(size: f32, weight: Weight) -> Font {
    Font {
        size,
        weight,
        tabular: false,
    }
}

pub const BODY: Font = font(13.0, Weight::Regular);
pub const STRONG: Font = font(13.0, Weight::Bold);
/// 클립과 노브의 이름
pub const SMALL: Font = font(12.0, Weight::Medium);
/// 노브의 값처럼 바뀌는 숫자
pub const VALUE: Font = Font {
    tabular: true,
    ..SMALL
};
pub const TITLE: Font = font(15.0, Weight::Bold);
