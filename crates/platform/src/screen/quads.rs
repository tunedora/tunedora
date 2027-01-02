//! 네모를 그래픽 카드에 한꺼번에 맡긴다.
//!
//! Direct2D로 둥근 네모를 그리면 하나마다 CPU가 모양을 잘게 나눈다. 노트가 수천 개면 그 일만으로 한 장의
//! 시간을 다 쓴다. 여기서는 네모마다 숫자 몇 개만 넘기고 모양은 그래픽 카드가 셈한다.

use super::tiles::Area;
use std::ffi::{CStr, c_void};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, ID3DBlob, ID3DInclude,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC,
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA,
    D3D11_BLEND_ZERO, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_CPU_ACCESS_WRITE,
    D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_INSTANCE_DATA,
    D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_VIEWPORT,
    ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32G32_FLOAT,
    DXGI_FORMAT_R32G32B32A32_FLOAT,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
use windows::core::{PCSTR, Result, s};

/// 네모 하나. `quads.hlsl`의 `Quad`와 같은 차례다
#[repr(C)]
#[derive(Copy, Clone)]
pub(super) struct Quad {
    pub rect: [f32; 4],
    pub clip: [f32; 4],
    pub radius: f32,
    /// 0이면 채운다
    pub width: f32,
    pub color: [u8; 4],
}

pub(super) struct Quads {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    size: ID3D11Buffer,
    /// 네모를 담는 곳과 거기 들어가는 수
    store: Option<(ID3D11Buffer, usize)>,
}

fn made<T>(it: Option<T>) -> Result<T> {
    it.ok_or_else(|| DXGI_ERROR_DEVICE_REMOVED.into())
}

fn compile(entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    const SOURCE: &str = include_str!("quads.hlsl");
    let mut code = None;
    // SAFETY: 글과 이름은 살아 있고 결과를 적을 곳을 준다
    unsafe {
        let from = SOURCE.as_ptr().cast::<c_void>();
        let none = None::<&ID3DInclude>;
        D3DCompile(
            from,
            SOURCE.len(),
            s!("quads.hlsl"),
            None,
            none,
            entry,
            target,
            0,
            0,
            &raw mut code,
            None,
        )?;
    }
    made(code)
}

fn bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: 덩어리가 사는 동안 그 크기만큼 읽을 수 있다
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

impl Quads {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let vertex_code = compile(s!("corner"), s!("vs_4_0"))?;
        let pixel_code = compile(s!("fill"), s!("ps_4_0"))?;
        let field =
            |name: &'static CStr, format: DXGI_FORMAT, at: usize| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(name.as_ptr().cast()),
                Format: format,
                AlignedByteOffset: at as u32,
                InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                InstanceDataStepRate: 1,
                ..Default::default()
            };
        let fields = [
            field(c"RECT", DXGI_FORMAT_R32G32B32A32_FLOAT, 0),
            field(c"CLIP", DXGI_FORMAT_R32G32B32A32_FLOAT, 16),
            field(c"SHAPE", DXGI_FORMAT_R32G32_FLOAT, 32),
            field(c"COLOR", DXGI_FORMAT_R8G8B8A8_UNORM, 40),
        ];
        let mut blend = D3D11_BLEND_DESC::default();
        blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ZERO,
            DestBlendAlpha: D3D11_BLEND_ONE,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let raster = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            ScissorEnable: true.into(),
            DepthClipEnable: true.into(),
            ..Default::default()
        };
        let size = D3D11_BUFFER_DESC {
            ByteWidth: 16,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let (mut v, mut p, mut l, mut b, mut r, mut z) = (None, None, None, None, None, None);
        // SAFETY: 구조체와 코드는 살아 있고, 만든 것을 적을 곳을 준다
        unsafe {
            device.CreateVertexShader(bytes(&vertex_code), None, Some(&raw mut v))?;
            device.CreatePixelShader(bytes(&pixel_code), None, Some(&raw mut p))?;
            device.CreateInputLayout(&fields, bytes(&vertex_code), Some(&raw mut l))?;
            device.CreateBlendState(&raw const blend, Some(&raw mut b))?;
            device.CreateRasterizerState(&raw const raster, Some(&raw mut r))?;
            device.CreateBuffer(&raw const size, None, Some(&raw mut z))?;
        }
        Ok(Self {
            vertex: made(v)?,
            pixel: made(p)?,
            layout: made(l)?,
            blend: made(b)?,
            raster: made(r)?,
            size: made(z)?,
            store: None,
        })
    }

    /// 이번 장에 쓸 네모를 모두 올린다
    pub fn load(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        quads: &[Quad],
    ) -> Result<()> {
        if quads.is_empty() {
            return Ok(());
        }
        if self
            .store
            .as_ref()
            .is_none_or(|(_, room)| *room < quads.len())
        {
            let room = quads.len().next_power_of_two().max(1024);
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: (room * size_of::<Quad>()) as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut buffer = None;
            // SAFETY: 구조체는 살아 있고, 만든 것을 적을 곳을 준다
            unsafe { device.CreateBuffer(&raw const desc, None, Some(&raw mut buffer))? };
            self.store = Some((made(buffer)?, room));
        }
        let Some((buffer, _)) = &self.store else {
            return Ok(());
        };
        let mut view = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: 잡은 자리는 `quads`보다 크다
        unsafe {
            context.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&raw mut view))?;
            let to = view.pData.cast::<Quad>();
            to.copy_from_nonoverlapping(quads.as_ptr(), quads.len());
            context.Unmap(buffer, 0);
        }
        Ok(())
    }

    /// 올린 것 가운데 `from`부터 `count`개를 `areas` 안에만 그린다
    pub fn draw(
        &self,
        context: &ID3D11DeviceContext,
        target: &ID3D11RenderTargetView,
        size: (u32, u32),
        areas: &[Area],
        (from, count): (usize, usize),
    ) {
        let Some((buffer, _)) = self.store.as_ref().filter(|_| count > 0) else {
            return;
        };
        let (width, height) = (size.0 as f32, size.1 as f32);
        let view = D3D11_VIEWPORT {
            Width: width,
            Height: height,
            MaxDepth: 1.0,
            ..Default::default()
        };
        let constants = [width, height, 0.0, 0.0];
        let (stride, offset) = (size_of::<Quad>() as u32, 0);
        let buffer = Some(buffer.clone());
        // SAFETY: 모두 같은 장치에서 만든 것이고 가리키는 것은 부르는 동안 살아 있다.
        // Direct2D가 상태를 바꿔 놓으므로 그릴 때마다 처음부터 다시 정한다
        unsafe {
            let from_ptr = (&raw const constants).cast();
            context.UpdateSubresource(&self.size, 0, None, from_ptr, 0, 0);
            context.IASetInputLayout(&self.layout);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            let buffers = Some(&raw const buffer);
            context.IASetVertexBuffers(
                0,
                1,
                buffers,
                Some(&raw const stride),
                Some(&raw const offset),
            );
            context.VSSetShader(&self.vertex, None);
            context.VSSetConstantBuffers(0, Some(&[Some(self.size.clone())]));
            context.PSSetShader(&self.pixel, None);
            context.RSSetViewports(Some(&[view]));
            context.RSSetState(&self.raster);
            context.OMSetBlendState(&self.blend, None, u32::MAX);
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            for a in areas {
                let inside = RECT {
                    left: a.left as i32,
                    top: a.top as i32,
                    right: a.right as i32,
                    bottom: a.bottom as i32,
                };
                context.RSSetScissorRects(Some(&[inside]));
                context.DrawInstanced(4, count as u32, 0, from as u32);
            }
            context.OMSetRenderTargets(None, None);
        }
    }
}
