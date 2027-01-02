use super::scene::mix;
use std::collections::HashMap;
use std::rc::Rc;
use windows::Win32::Foundation::DWRITE_E_NOFONT;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory5, IDWriteFontCollection1, IDWriteInMemoryFontFileLoader, IDWriteTextFormat,
    IDWriteTextLayout, IDWriteTextLayout1, IDWriteTypography,
};
use windows::core::{HSTRING, IUnknown, Interface, Result, w};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Medium,
    Bold,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Font {
    pub size: f32,
    pub weight: Weight,
    /// 숫자의 폭이 모두 같다. 값이 바뀌어도 글이 흔들리지 않는다
    pub tabular: bool,
}

/// 글꼴 한 벌
#[derive(Copy, Clone)]
pub struct Typeface {
    pub family: &'static str,
    /// 굵기마다의 글꼴 파일. 비어 있으면 Windows에 깔린 것을 쓴다
    pub files: &'static [&'static [u8]],
    /// 늘 켜 두는 OpenType 설정. `*b"ss01"`처럼 적는다
    pub features: &'static [[u8; 4]],
}

impl Typeface {
    /// 따로 넣은 글꼴이 없을 때 쓰는 것
    pub const SYSTEM: Self = Self {
        family: "Segoe UI",
        files: &[],
        features: &[],
    };
}

/// 놓을 준비가 된 글 한 줄
pub struct Layout {
    pub(super) raw: IDWriteTextLayout,
    pub width: f32,
    pub height: f32,
    pub(super) hash: u64,
    /// 글자의 경계마다 바이트 자리와 왼쪽에서 잰 거리
    edges: Vec<(usize, f32)>,
}

impl Layout {
    /// 이 바이트 자리까지의 너비
    pub fn x_of(&self, byte: usize) -> f32 {
        let n = self.edges.partition_point(|e| e.0 <= byte);
        self.edges[n.max(1) - 1].1
    }

    /// 가장 가까운 글자 경계의 바이트 자리
    pub fn byte_at(&self, x: f32) -> usize {
        let near = |e: &&(usize, f32)| (e.1 - x).abs();
        let found = self.edges.iter().min_by(|a, b| near(a).total_cmp(&near(b)));
        found.map_or(0, |e| e.0)
    }

    /// 앞이나 뒤의 글자 경계. 여러 부호로 된 글자를 가운데서 자르지 않는다
    pub fn next(&self, byte: usize, forward: bool) -> usize {
        let stops = self.edges.iter().map(|e| e.0);
        let found = if forward {
            stops.into_iter().find(|b| *b > byte)
        } else {
            stops.rev().find(|b| *b < byte)
        };
        found.unwrap_or(byte)
    }
}

type Key = (String, u32, Weight, bool, u32);

/// 글을 재고 늘어놓는 것. 한 번 만든 것은 다시 쓴다
pub struct Fonts {
    factory: IDWriteFactory5,
    family: HSTRING,
    /// 우리가 넣은 글꼴. 없으면 깔린 것에서 찾는다
    own: Option<Own>,
    /// 글에 거는 설정. 뒤의 것은 바뀌는 값에 쓴다
    plain: IDWriteTypography,
    tabular: IDWriteTypography,
    formats: HashMap<(u32, Weight), IDWriteTextFormat>,
    layouts: HashMap<Key, (Rc<Layout>, u32)>,
    /// 몇 번째 장면인가. 오래 안 쓴 것을 버릴 때 본다
    age: u32,
}

/// 메모리에서 읽은 글꼴들
struct Own {
    factory: IDWriteFactory5,
    loader: IDWriteInMemoryFontFileLoader,
    fonts: IDWriteFontCollection1,
}

impl Own {
    fn load(factory: &IDWriteFactory5, typeface: &Typeface) -> Result<Self> {
        // SAFETY: 파일의 내용은 프로그램이 끝날 때까지 있다. 그래서 주인으로 아무것이나 주어 베끼지 않게 한다
        unsafe {
            let loader = factory.CreateInMemoryFontFileLoader()?;
            factory.RegisterFontFileLoader(&loader)?;
            let gather = || {
                let owner = factory.cast::<IUnknown>()?;
                let builder = factory.CreateFontSetBuilder()?;
                for file in typeface.files {
                    let (data, size) = (file.as_ptr().cast(), file.len() as u32);
                    let file =
                        loader.CreateInMemoryFontFileReference(factory, data, size, &owner)?;
                    builder.AddFontFile(&file)?;
                }
                let fonts = factory.CreateFontCollectionFromFontSet(&builder.CreateFontSet()?)?;
                // 이름이 틀리면 DirectWrite는 말없이 다른 글꼴로 그린다
                let (mut at, mut found) = (0, Default::default());
                let family = HSTRING::from(typeface.family);
                fonts.FindFamilyName(&family, &raw mut at, &raw mut found)?;
                found
                    .as_bool()
                    .then_some(fonts)
                    .ok_or(DWRITE_E_NOFONT.into())
            };
            match gather() {
                Ok(fonts) => Ok(Self {
                    factory: factory.clone(),
                    loader,
                    fonts,
                }),
                Err(e) => {
                    let _ = factory.UnregisterFontFileLoader(&loader);
                    Err(e)
                }
            }
        }
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        // SAFETY: `load`에서 등록한 것을 한 번만 뺀다
        let _ = unsafe { self.factory.UnregisterFontFileLoader(&self.loader) };
    }
}

/// 한 장면에 쓰는 글보다 넉넉한 수
const KEEP: usize = 4096;

impl Fonts {
    pub fn new(typeface: &Typeface) -> Result<Self> {
        // SAFETY: 아무 때나 불러도 된다
        let factory: IDWriteFactory5 = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let features = |more: &[[u8; 4]]| {
            // SAFETY: 설정은 값으로 넘긴다
            unsafe {
                let all = factory.CreateTypography()?;
                for tag in typeface.features.iter().chain(more) {
                    all.AddFontFeature(DWRITE_FONT_FEATURE {
                        nameTag: DWRITE_FONT_FEATURE_TAG(u32::from_le_bytes(*tag)),
                        parameter: 1,
                    })?;
                }
                Ok::<_, windows::core::Error>(all)
            }
        };
        // AV나 To처럼 벌어져 보이는 짝을 당긴다. 바뀌는 숫자는 짝마다 달라지면 안 된다
        let (plain, tabular) = (features(&[*b"kern"])?, features(&[*b"tnum"])?);
        let own = match typeface.files {
            [] => None,
            _ => Some(Own::load(&factory, typeface)?),
        };
        Ok(Self {
            factory,
            family: typeface.family.into(),
            own,
            plain,
            tabular,
            formats: HashMap::new(),
            layouts: HashMap::new(),
            age: 0,
        })
    }

    /// 한 장면이 끝났다
    pub(super) fn turn(&mut self) {
        self.age = self.age.wrapping_add(1);
        if self.layouts.len() > KEEP {
            let age = self.age;
            self.layouts.retain(|_, l| age.wrapping_sub(l.1) < 120);
        }
    }

    /// 글 한 줄. `max`보다 길면 끝을 줄임표로 바꾼다
    pub fn line(&mut self, text: &str, font: Font, max: Option<f32>) -> Rc<Layout> {
        let max = max.map_or(f32::MAX, |m| m.max(1.0));
        // 찾을 때마다 글을 복사하지만 글은 짧다
        let key = (
            text.to_owned(),
            font.size.to_bits(),
            font.weight,
            font.tabular,
            max.to_bits(),
        );
        let age = self.age;
        if let Some((layout, used)) = self.layouts.get_mut(&key) {
            *used = age;
            return Rc::clone(layout);
        }
        let layout = Rc::new(self.make(&key.0, font, max));
        self.layouts.insert(key, (Rc::clone(&layout), age));
        layout
    }

    fn make(&mut self, text: &str, font: Font, max: f32) -> Layout {
        let units: Vec<u16> = text.encode_utf16().collect();
        let format = self.format(font);
        let most = if max == f32::MAX { 1e5 } else { max };
        // 바뀌는 값의 숫자는 모두 0의 폭을 쓴다
        let digit = (font.tabular && text != "0").then(|| self.line("0", font, None).width);
        // SAFETY: 글과 모양은 살아 있다. 실패는 메모리가 없을 때뿐이라 더 할 수 있는 일이 없다
        let raw = unsafe {
            let raw = self.factory.CreateTextLayout(&units, &format, most, 1e5);
            let raw = raw.expect("글을 늘어놓는다");
            let all = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: units.len() as u32,
            };
            let features = if font.tabular {
                &self.tabular
            } else {
                &self.plain
            };
            let _ = raw.SetTypography(features, all);
            if let Some(digit) = digit
                && let Ok(raw) = raw.cast()
            {
                even_digits(&raw, &units, digit);
            }
            raw
        };
        // 줄임표로 바뀐 뒤의 너비는 `most`를 넘지 않는다
        let (mut edges, mut at, mut width) = (vec![(0, 0.0)], 0, 0.0f32);
        for (place, c) in text.char_indices() {
            at += c.len_utf16() as u32;
            let (x, starts) = edge(&raw, at);
            width = width.max(x);
            if starts {
                edges.push((place + c.len_utf8(), x));
            }
        }
        let bytes = text
            .bytes()
            .fold(u64::from(font.size.to_bits()), |h, b| mix(h, b.into()));
        Layout {
            raw,
            width: width.min(most),
            height: line_height(font.size),
            hash: {
                let look = font.weight as u64 * 2 + u64::from(font.tabular);
                mix(mix(bytes, look), max.to_bits().into())
            },
            edges,
        }
    }

    fn format(&mut self, font: Font) -> IDWriteTextFormat {
        let key = (font.size.to_bits(), font.weight);
        if let Some(f) = self.formats.get(&key) {
            return f.clone();
        }
        let weight = DWRITE_FONT_WEIGHT(match font.weight {
            Weight::Regular => 400,
            Weight::Medium => 500,
            Weight::Bold => 600,
        });
        let own = self.own.as_ref().map(|o| &*o.fonts);
        // SAFETY: 이름은 끝이 0인 글이다. 이 글꼴에 없는 글자는 Windows가 알맞은 것을 찾는다
        let format = unsafe {
            let (style, stretch) = (DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL);
            let format = self.factory.CreateTextFormat(
                &self.family,
                own,
                weight,
                style,
                stretch,
                font.size,
                w!("ko-KR"),
            );
            let format = format.expect("글꼴을 연다");
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            // 한글이 섞여도 줄의 높이와 글자가 앉는 자리가 같다
            let (height, base) = (line_height(font.size), font.size * 1.06);
            let _ = format.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, height, base);
            if let Ok(dots) = self.factory.CreateEllipsisTrimmingSign(&format) {
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                let _ = format.SetTrimming(&raw const trim, &dots);
            }
            format
        };
        self.formats.insert(key, format.clone());
        format
    }
}

/// 숫자마다 양옆을 같게 벌려 폭을 `wide`로 맞춘다.
/// 글꼴의 `tnum`은 다른 설정으로 모양이 바뀐 숫자까지 맞춰 주지 않는다
fn even_digits(layout: &IDWriteTextLayout1, units: &[u16], wide: f32) {
    let (mut clusters, mut count) = (vec![Default::default(); units.len()], 0);
    // SAFETY: 글자 묶음은 부호의 수보다 많지 않다
    if unsafe { layout.GetClusterMetrics(Some(&mut clusters), &raw mut count) }.is_err() {
        return;
    }
    let mut at = 0;
    for cluster in &clusters[..count as usize] {
        let length = u32::from(cluster.length);
        let digit = units
            .get(at as usize)
            .is_some_and(|u| (0x30..0x3a).contains(u));
        let side = (wide - cluster.width) / 2.0;
        if digit && side.abs() > 0.001 {
            let range = DWRITE_TEXT_RANGE {
                startPosition: at,
                length,
            };
            // SAFETY: 범위는 글 안이다
            let _ = unsafe { layout.SetCharacterSpacing(side, side, 0.0, range) };
        }
        at += length;
    }
}

fn line_height(size: f32) -> f32 {
    (size * 1.35).round()
}

/// UTF-16으로 `at`번째 앞의 자리와, 거기서 글자가 새로 시작하는지
fn edge(layout: &IDWriteTextLayout, at: u32) -> (f32, bool) {
    let (mut x, mut y, mut hit) = (0.0, 0.0, Default::default());
    // SAFETY: 세 자리에 쓴다
    let found =
        unsafe { layout.HitTestTextPosition(at, false, &raw mut x, &raw mut y, &raw mut hit) };
    (x, found.is_ok() && hit.textPosition == at)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: Font = Font {
        size: 13.0,
        weight: Weight::Regular,
        tabular: false,
    };

    /// 같은 이름의 글꼴이 컴퓨터에 깔려 있어도 넣은 것으로 그린다
    #[test]
    fn given_files_win_over_installed_ones() {
        let typeface = Typeface {
            family: "Pretendard",
            files: &[include_bytes!(
                "../../../../assets/fonts/Pretendard-Regular.otf"
            )],
            features: &[],
        };
        let mut f = Fonts::new(&typeface).unwrap();
        let format = f.format(BODY);
        let ours: IUnknown = f.own.as_ref().unwrap().fonts.cast().unwrap();
        // SAFETY: 모양에서 모음을 꺼내 보기만 한다
        let used: IUnknown = unsafe { format.GetFontCollection() }
            .unwrap()
            .cast()
            .unwrap();
        assert!(used == ours);

        let wrong = Typeface {
            family: "Segoe UI",
            ..typeface
        };
        assert!(Fonts::new(&wrong).is_err(), "넣은 파일에서만 찾는다");
    }

    #[test]
    fn hangul_and_latin_share_one_line() {
        let mut f = Fonts::new(&Typeface::SYSTEM).unwrap();
        let (a, b) = (f.line("Kick", BODY, None), f.line("킥 드럼", BODY, None));
        assert!(a.width > 10.0 && b.width > 20.0);
        assert_eq!(a.height, b.height);
        assert!(Rc::ptr_eq(&a, &f.line("Kick", BODY, None)));
    }

    #[test]
    fn places_and_bytes_go_both_ways() {
        let mut f = Fonts::new(&Typeface::SYSTEM).unwrap();
        // 마지막은 부호 둘이 모인 글자다
        let text = "a한b👍🏽";
        let l = f.line(text, BODY, None);
        let stops = [0, 1, 4, 5, text.len()];
        for pair in stops.windows(2) {
            assert!(l.x_of(pair[0]) < l.x_of(pair[1]));
            assert_eq!(l.next(pair[0], true), pair[1]);
            assert_eq!(l.next(pair[1], false), pair[0]);
            assert_eq!(l.byte_at(l.x_of(pair[1]) - 0.1), pair[1]);
        }
        assert_eq!((l.next(0, false), l.byte_at(-50.0)), (0, 0));
        assert_eq!(l.next(text.len(), true), text.len());
    }

    #[test]
    fn long_text_is_cut_to_fit() {
        let mut f = Fonts::new(&Typeface::SYSTEM).unwrap();
        let l = f.line("아주 길어서 다 보이지 않는 이름", BODY, Some(60.0));
        assert!(l.width <= 60.0);
        assert_eq!(f.line("", BODY, Some(60.0)).width, 0.0);
    }
}
