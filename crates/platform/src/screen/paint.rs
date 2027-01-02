//! 장면을 Direct2D로 그린다.

use super::scene::{Color, Point, Rect, Scene, Shape};
use super::tiles::{Area, Tiles};
use windows::Win32::Foundation::{
    CloseHandle, D2DERR_RECREATE_TARGET, HANDLE, HMODULE, HWND, RECT, WAIT_OBJECT_0,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_CAP_STYLE_ROUND, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_LINE_JOIN_ROUND, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES1, D2D1CreateFactory,
    ID2D1Bitmap1, ID2D1DeviceContext4, ID2D1Factory5, ID2D1PathGeometry1, ID2D1SolidColorBrush,
    ID2D1StrokeStyle1,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice,
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_PRESENT_PARAMETERS,
    DXGI_SCALING_NONE, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIDevice,
    IDXGIFactory2, IDXGISurface, IDXGISwapChain2,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::{Interface, Result};
use windows_numerics::Vector2;

/// 그래픽 장치와 거기서 만든 것. 장치가 사라지면 통째로 다시 만든다
struct Gpu {
    device: ID3D11Device,
    copier: ID3D11DeviceContext,
    factory: ID2D1Factory5,
    pen: ID2D1DeviceContext4,
    brush: ID2D1SolidColorBrush,
    round: ID2D1StrokeStyle1,
}

/// 그림을 쌓아 두는 종이. 다음 장면에서 바뀐 곳만 그 위에 다시 그린다
struct Sheet {
    texture: ID3D11Texture2D,
    bitmap: ID2D1Bitmap1,
    size: (u32, u32),
}

impl Gpu {
    fn new() -> Result<Self> {
        let (device, copier) = device()?;
        // SAFETY: 방금 만든 장치로 이 스레드에서만 쓴다
        unsafe {
            let factory: ID2D1Factory5 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&device.cast::<IDXGIDevice>()?)?;
            let pen = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let brush = pen.CreateSolidColorBrush(&raw const BLACK, None)?;
            let style = D2D1_STROKE_STYLE_PROPERTIES1 {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 1.0,
                ..Default::default()
            };
            let round = factory.CreateStrokeStyle(&raw const style, None)?;
            Ok(Self {
                device,
                copier,
                factory,
                pen,
                brush,
                round,
            })
        }
    }

    fn texture(&self, size: (u32, u32), readable: bool) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0.max(1),
            Height: size.1.max(1),
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if readable {
                D3D11_USAGE_STAGING
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: if readable {
                0
            } else {
                (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32
            },
            CPUAccessFlags: if readable {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            MiscFlags: 0,
        };
        let mut texture = None;
        // SAFETY: `desc`는 살아 있고 `texture`에 쓴다
        unsafe {
            self.device
                .CreateTexture2D(&raw const desc, None, Some(&raw mut texture))?
        };
        texture.ok_or_else(|| DXGI_ERROR_DEVICE_REMOVED.into())
    }

    fn sheet(&self, size: (u32, u32)) -> Result<Sheet> {
        let texture = self.texture(size, false)?;
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
            ..Default::default()
        };
        let surface: IDXGISurface = texture.cast()?;
        // SAFETY: 같은 장치에서 만든 것이다
        let bitmap = unsafe {
            self.pen
                .CreateBitmapFromDxgiSurface(&surface, Some(&raw const properties))?
        };
        Ok(Sheet {
            texture,
            bitmap,
            size,
        })
    }

    /// `areas`만 다시 그린다
    fn draw(&self, sheet: &Sheet, scene: &Scene, areas: &[Area], scale: f32) -> Result<()> {
        let pen = Pen {
            gpu: self,
            scene,
            scale,
        };
        // SAFETY: 그리기를 시작하고 끝내는 것이 짝이 맞는다
        unsafe {
            self.pen.SetTarget(&sheet.bitmap);
            self.pen.SetDpi(96.0 * scale, 96.0 * scale);
            self.pen.BeginDraw();
        }
        let drawn = areas.iter().try_for_each(|a| pen.area(a));
        // SAFETY: 위와 같다
        let ended = unsafe {
            let ended = self.pen.EndDraw(None, None);
            self.pen.SetTarget(None);
            ended
        };
        drawn.and(ended)
    }
}

static BLACK: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 1.0,
};

/// 그래픽 카드를 쓰고, 안 되면 CPU로 그린다
fn device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let make = |kind| {
        let (mut device, mut context) = (None, None);
        // SAFETY: 두 자리에 쓴다
        unsafe {
            D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&raw mut device),
                None,
                Some(&raw mut context),
            )?;
        }
        device
            .zip(context)
            .ok_or_else(|| DXGI_ERROR_DEVICE_REMOVED.into())
    };
    make(D3D_DRIVER_TYPE_HARDWARE).or_else(|_: windows::core::Error| make(D3D_DRIVER_TYPE_WARP))
}

struct Pen<'a> {
    gpu: &'a Gpu,
    scene: &'a Scene,
    scale: f32,
}

impl Pen<'_> {
    fn area(&self, a: &Area) -> Result<()> {
        let at = |v: u32| v as f32 / self.scale;
        let area = Rect::new(
            at(a.left),
            at(a.top),
            at(a.right - a.left),
            at(a.bottom - a.top),
        );
        let pen = &self.gpu.pen;
        let (mut clip, mut pushed) = (Rect::default(), false);
        // SAFETY: 자를 곳을 넣고 빼는 것이 짝이 맞는다. 가리키는 것은 부르는 동안 살아 있다
        unsafe {
            pen.PushAxisAlignedClip(&raw const *&raw_rect(area), D2D1_ANTIALIAS_MODE_ALIASED);
            pen.Clear(Some(&raw const *&raw_color(self.scene.background)));
            for c in &self.scene.cmds {
                if c.bounds.intersect(&area).is_empty() {
                    continue;
                }
                if !pushed || clip != c.clip {
                    if pushed {
                        pen.PopAxisAlignedClip();
                    }
                    let inner = self.snap(c.clip.intersect(&area));
                    pen.PushAxisAlignedClip(
                        &raw const *&raw_rect(inner),
                        D2D1_ANTIALIAS_MODE_ALIASED,
                    );
                    (clip, pushed) = (c.clip, true);
                }
                self.gpu.brush.SetColor(&raw const *&raw_color(c.color));
                self.shape(&c.shape)?;
            }
            if pushed {
                pen.PopAxisAlignedClip();
            }
            pen.PopAxisAlignedClip();
        }
        Ok(())
    }

    /// 네모의 가장자리를 픽셀에 맞춘다. 배율이 125%여도 선이 흐려지지 않는다. 아무리 얇아도 한 픽셀은 된다
    fn snap(&self, r: Rect) -> Rect {
        let to = |v: f32| (v * self.scale).round() / self.scale;
        let (x, y, one) = (to(r.x), to(r.y), 1.0 / self.scale);
        Rect::new(
            x,
            y,
            (to(r.right()) - x).max(one),
            (to(r.bottom()) - y).max(one),
        )
    }

    fn shape(&self, shape: &Shape) -> Result<()> {
        let (pen, brush) = (&self.gpu.pen, &self.gpu.brush);
        // SAFETY: 그리는 중이고, 가리키는 것은 부르는 동안 살아 있다
        unsafe {
            match shape {
                Shape::Fill { rect, radius } => {
                    let rect = self.snap(*rect);
                    if *radius > 0.0 {
                        pen.FillRoundedRectangle(&raw const *&rounded(rect, *radius), brush);
                    } else {
                        pen.FillRectangle(&raw const *&raw_rect(rect), brush);
                    }
                }
                Shape::Stroke {
                    rect,
                    radius,
                    width,
                } => {
                    let width = (width * self.scale).round().max(1.0) / self.scale;
                    // 선의 가운데가 지나는 곳
                    let rect = self.snap(*rect).inset(width / 2.0);
                    let radius = (radius - width / 2.0).max(0.0);
                    pen.DrawRoundedRectangle(
                        &raw const *&rounded(rect, radius),
                        brush,
                        width,
                        None,
                    );
                }
                Shape::Line { points, width } => {
                    let path = self.path(&self.scene.points[points.clone()], false)?;
                    pen.DrawGeometry(&path, brush, *width, &self.gpu.round);
                }
                Shape::Area { points } => {
                    let path = self.path(&self.scene.points[points.clone()], true)?;
                    pen.FillGeometry(&path, brush, None);
                }
                Shape::Text { layout, at } => pen.DrawTextLayout(
                    vector(*at),
                    &layout.raw,
                    brush,
                    None,
                    0,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                ),
            }
        }
        Ok(())
    }

    fn path(&self, points: &[Point], filled: bool) -> Result<ID2D1PathGeometry1> {
        let (begin, end) = if filled {
            (D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED)
        } else {
            (D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN)
        };
        let all: Vec<Vector2> = points.iter().map(|p| vector(*p)).collect();
        // SAFETY: 열고, 점을 넣고, 닫는 차례를 지킨다
        unsafe {
            let path = self.gpu.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            if let Some((first, rest)) = all.split_first() {
                sink.BeginFigure(*first, begin);
                sink.AddLines(rest);
                sink.EndFigure(end);
            }
            sink.Close()?;
            Ok(path)
        }
    }
}

fn raw_rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

fn rounded(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: raw_rect(r),
        radiusX: radius,
        radiusY: radius,
    }
}

fn raw_color(c: Color) -> D2D1_COLOR_F {
    let [r, g, b, a] = c.0.map(|v| f32::from(v) / 255.0);
    D2D1_COLOR_F { r, g, b, a }
}

fn vector(p: Point) -> Vector2 {
    Vector2 { x: p.x, y: p.y }
}

/// 창 안의 그림
pub struct Canvas {
    window: HWND,
    screen: Screen,
    tiles: Tiles,
}

struct Screen {
    gpu: Gpu,
    chain: IDXGISwapChain2,
    /// 다음 장을 받을 수 있을 때 켜진다
    ready: HANDLE,
    /// 켜진 것을 보았다. 한 장을 낼 때까지 다시 켜지지 않으므로 기억해 둔다
    room: bool,
    sheet: Sheet,
}

impl Screen {
    fn new(window: HWND, size: (u32, u32)) -> Result<Self> {
        let gpu = Gpu::new()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.0.max(1),
            Height: size.1.max(1),
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_NONE,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
            ..Default::default()
        };
        // SAFETY: 살아 있는 창과 방금 만든 장치다
        let (chain, ready) = unsafe {
            let adapter = gpu.device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let chain =
                factory.CreateSwapChainForHwnd(&gpu.device, window, &raw const desc, None, None)?;
            let chain: IDXGISwapChain2 = chain.cast()?;
            // 한 장만 앞서 그린다. 쌓아 두면 손보다 늦게 움직인다
            chain.SetMaximumFrameLatency(1)?;
            let ready = chain.GetFrameLatencyWaitableObject();
            (chain, ready)
        };
        let sheet = gpu.sheet(size)?;
        Ok(Self {
            gpu,
            chain,
            ready,
            room: false,
            sheet,
        })
    }

    fn resize(&mut self, size: (u32, u32)) -> Result<()> {
        let flags = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;
        // SAFETY: 뒷장을 쥐고 있는 것이 없다
        unsafe {
            let format = DXGI_FORMAT_B8G8R8A8_UNORM;
            (self.chain).ResizeBuffers(0, size.0.max(1), size.1.max(1), format, flags)?;
        }
        self.sheet = self.gpu.sheet(size)?;
        Ok(())
    }

    fn show(&mut self, scene: &Scene, areas: &[Area], scale: f32) -> Result<()> {
        self.gpu.draw(&self.sheet, scene, areas, scale)?;
        let mut dirty: Vec<RECT> = areas
            .iter()
            .map(|a| RECT {
                left: a.left as i32,
                top: a.top as i32,
                right: a.right as i32,
                bottom: a.bottom as i32,
            })
            .collect();
        let present = DXGI_PRESENT_PARAMETERS {
            DirtyRectsCount: dirty.len() as u32,
            pDirtyRects: dirty.as_mut_ptr(),
            ..Default::default()
        };
        // SAFETY: 같은 장치의 같은 크기다. `dirty`는 부르는 동안 살아 있다
        unsafe {
            let back: ID3D11Texture2D = self.chain.GetBuffer(0)?;
            self.gpu.copier.CopyResource(&back, &self.sheet.texture);
            drop(back);
            self.room = false;
            self.chain
                .Present1(1, DXGI_PRESENT(0), &raw const present)
                .ok()
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        // SAFETY: 이 핸들의 주인은 우리다
        let _ = unsafe { CloseHandle(self.ready) };
    }
}

impl Canvas {
    pub(super) fn new(window: HWND, size: (u32, u32)) -> Result<Self> {
        Ok(Self {
            window,
            screen: Screen::new(window, size)?,
            tiles: Tiles::default(),
        })
    }

    /// 다음 장을 받을 수 있을 때까지 기다리는 핸들
    pub(super) fn ready(&self) -> HANDLE {
        self.screen.ready
    }

    /// 지금 한 장을 낼 수 있는가. 기다리지 않는다
    pub(super) fn is_ready(&mut self) -> bool {
        let s = &mut self.screen;
        // SAFETY: 살아 있는 핸들이다
        s.room = s.room || unsafe { WaitForSingleObject(s.ready, 0) } == WAIT_OBJECT_0;
        s.room
    }

    /// 달라진 곳을 그려 화면에 낸다. 달라진 것이 없으면 아무것도 하지 않고 거짓을 돌려준다
    pub(super) fn paint(&mut self, scene: &Scene, size: (u32, u32), scale: f32) -> Result<bool> {
        if self.screen.sheet.size != size {
            self.screen.resize(size)?;
            self.tiles.forget();
        }
        let areas = self.tiles.changed(scene, size, scale);
        if areas.is_empty() {
            return Ok(false);
        }
        match self.screen.show(scene, &areas, scale) {
            Err(e) if is_lost(&e) => {
                // 드라이버를 새로 깔거나 화면을 원격으로 넘기면 장치가 사라진다. 처음부터 다시 그린다
                self.screen = Screen::new(self.window, size)?;
                self.tiles.forget();
                let all = self.tiles.changed(scene, size, scale);
                self.screen.show(scene, &all, scale)?;
            }
            shown => shown?,
        }
        Ok(true)
    }
}

fn is_lost(e: &windows::core::Error) -> bool {
    [
        DXGI_ERROR_DEVICE_REMOVED,
        DXGI_ERROR_DEVICE_RESET,
        D2DERR_RECREATE_TARGET,
    ]
    .contains(&e.code())
}

/// 창 없이 그리는 종이. 시험과 속도 재기에 쓴다
pub struct Offscreen {
    gpu: Gpu,
    sheet: Sheet,
    tiles: Tiles,
    scale: f32,
}

impl Offscreen {
    pub fn new(size: (u32, u32), scale: f32) -> Result<Self> {
        let gpu = Gpu::new()?;
        let sheet = gpu.sheet(size)?;
        let tiles = Tiles::default();
        Ok(Self {
            gpu,
            sheet,
            tiles,
            scale,
        })
    }

    /// 달라진 곳의 수. 0이면 그리지 않았다
    pub fn paint(&mut self, scene: &Scene) -> Result<usize> {
        let areas = self.tiles.changed(scene, self.sheet.size, self.scale);
        if !areas.is_empty() {
            self.gpu.draw(&self.sheet, scene, &areas, self.scale)?;
        }
        Ok(areas.len())
    }

    /// 다음에는 모두 다시 그린다
    pub fn forget(&mut self) {
        self.tiles.forget();
    }

    /// 그래픽 카드가 다 그릴 때까지 기다려 픽셀을 읽는다. 줄마다 왼쪽부터다
    pub fn pixels(&self) -> Result<Vec<Color>> {
        let (width, height) = self.sheet.size;
        let copy = self.gpu.texture(self.sheet.size, true)?;
        let mut view = D3D11_MAPPED_SUBRESOURCE::default();
        let mut out = Vec::with_capacity((width * height) as usize);
        // SAFETY: 읽을 수 있게 만든 같은 크기의 사본이다. 줄마다 `RowPitch`만큼 떨어져 있다
        unsafe {
            let copier = &self.gpu.copier;
            copier.CopyResource(&copy, &self.sheet.texture);
            copier.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&raw mut view))?;
            for row in 0..height as usize {
                let line = view.pData.cast::<u8>().add(row * view.RowPitch as usize);
                let line = std::slice::from_raw_parts(line, width as usize * 4);
                let (pixels, _) = line.as_chunks::<4>();
                out.extend(pixels.iter().map(|[b, g, r, _]| Color([*r, *g, *b, 255])));
            }
            copier.Unmap(&copy, 0);
        }
        Ok(out)
    }

    /// 그래픽 카드가 지금까지 맡긴 것을 다 그릴 때까지 기다린다
    pub fn finish(&self) -> Result<()> {
        let copy = self.gpu.texture((1, 1), true)?;
        let corner = windows::Win32::Graphics::Direct3D11::D3D11_BOX {
            right: 1,
            bottom: 1,
            back: 1,
            ..Default::default()
        };
        let mut view = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: 한 픽셀을 옮겨 읽는다. 앞의 그리기가 끝나야 읽을 수 있다
        unsafe {
            let (copier, from) = (&self.gpu.copier, &self.sheet.texture);
            copier.CopySubresourceRegion(&copy, 0, 0, 0, 0, from, 0, Some(&raw const corner));
            copier.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&raw mut view))?;
            copier.Unmap(&copy, 0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::text::{Font, Fonts, Weight};
    use super::*;

    const SIZE: (u32, u32) = (300, 200);
    const INK: Color = Color::rgb(0xf0_8a_4b);
    const PAPER: Color = Color::rgb(0x1c_1d_20);

    fn scene(fonts: &mut Fonts, x: f32) -> Scene {
        let mut s = Scene::new(PAPER);
        s.fill(Rect::new(10.0, 10.0, 80.0, 30.0), 6.0, Color::rgb(0x2f3236));
        let font = Font {
            size: 13.0,
            weight: Weight::Regular,
        };
        let text = fonts.line("킥 Kick", font, None);
        s.text(&text, Point { x: 16.0, y: 15.0 }, INK);
        let wave = (0..40).map(|n| Point {
            x: 100.0 + n as f32 * 2.0,
            y: 60.0 + (n as f32 * 0.4).sin() * 20.0,
        });
        s.line(wave, 1.5, INK);
        let before = s.push_clip(Rect::new(0.0, 100.0, 120.0, 60.0));
        s.fill(Rect::new(x, 110.0, 40.0, 20.0), 4.0, INK);
        s.stroke(
            Rect::new(x, 110.0, 40.0, 20.0),
            4.0,
            1.5,
            Color::rgb(0xffffff),
        );
        s.set_clip(before);
        s
    }

    /// 바뀐 곳만 그린 것이 처음부터 다 그린 것과 픽셀까지 같다
    #[test]
    fn repainting_only_what_changed_gives_the_same_picture() {
        let mut fonts = Fonts::new().unwrap();
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let mut part = Offscreen::new(SIZE, scale).unwrap();
            for x in [5.0, 30.5, 90.0, 90.0, 7.25] {
                let scene = scene(&mut fonts, x);
                part.paint(&scene).unwrap();
                let mut whole = Offscreen::new(SIZE, scale).unwrap();
                whole.paint(&scene).unwrap();
                assert!(
                    part.pixels().unwrap() == whole.pixels().unwrap(),
                    "{scale} {x}"
                );
            }
            assert_eq!(part.paint(&scene(&mut fonts, 7.25)).unwrap(), 0);
        }
    }

    /// 배율이 어중간해도 네모의 가장자리가 흐려지지 않는다
    #[test]
    fn edges_are_sharp_at_any_scale() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let mut s = Scene::new(PAPER);
            s.fill(Rect::new(10.3, 10.0, 1.0, 50.0), 0.0, INK);
            s.fill(Rect::new(50.0, 20.7, 60.1, 20.2), 0.0, INK);
            let mut sheet = Offscreen::new(SIZE, scale).unwrap();
            sheet.paint(&s).unwrap();
            let pixels = sheet.pixels().unwrap();
            assert!(pixels.iter().all(|p| *p == PAPER || *p == INK), "{scale}");
            assert!(pixels.contains(&INK));
        }
    }

    #[test]
    fn nothing_is_drawn_outside_the_clip() {
        let mut fonts = Fonts::new().unwrap();
        let mut sheet = Offscreen::new(SIZE, 1.0).unwrap();
        sheet.paint(&scene(&mut fonts, 100.0)).unwrap();
        let pixels = sheet.pixels().unwrap();
        let at = |x: usize, y: usize| pixels[y * SIZE.0 as usize + x];
        assert_eq!((at(110, 120), at(125, 120)), (INK, PAPER));
    }
}
