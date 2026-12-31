//! Draws the screens: one shader, one glyph atlas and one instance per shape or letter for
//! all of them. A surface keeps its pixels, and only the part that changed is drawn.

use asprena_gui::{Quad, Quads};

use super::*;

const VS_CODE: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/bin/quad_vs.dxbc"));
const PS_CODE: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/bin/quad_ps.dxbc"));

const STRIDE: u32 = std::mem::size_of::<Quad>() as u32;
unsafe impl Plain for Quad {}
unsafe impl Plain for [f32; 2] {}
const _: () = assert!(STRIDE == 60);

pub(super) struct Gui {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    /// The size of the surface, for the vertex shader.
    view: ID3D11Buffer,
    /// Of lines; grown when too small.
    points: Option<(ID3D11Buffer, ID3D11ShaderResourceView, usize)>,
    quads: Quads,
    atlas: Option<Picture>,
    images: HashMap<u64, Picture>,
}

struct Picture {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    size: (u32, u32),
}

pub(super) struct GuiUsage {
    pub atlas_size: Option<(u32, u32)>,
    pub atlas_bytes: u64,
    pub images_count: usize,
    pub images_bytes: u64,
    pub points_bytes: u64,
}

impl Gui {
    /// GPU resources held by the GUI renderer (atlas, images, polyline point buffer).
    pub(super) fn held(&self) -> GuiUsage {
        let bytes = |p: &Picture, per: u64| u64::from(p.size.0) * u64::from(p.size.1) * per;
        let images_bytes = self.images.values().map(|p| bytes(p, 4)).sum::<u64>();
        let (atlas_size, atlas_bytes) = self
            .atlas
            .as_ref()
            .map_or((None, 0), |p| (Some(p.size), bytes(p, 1)));
        let points_bytes = self
            .points
            .as_ref()
            .map_or(0, |(_, _, room)| (*room as u64) * std::mem::size_of::<[f32; 2]>() as u64);
        GuiUsage {
            atlas_size,
            atlas_bytes,
            images_count: self.images.len(),
            images_bytes,
            points_bytes,
        }
    }
}

impl Picture {
    fn new(device: &ID3D11Device, format: DXGI_FORMAT, bytes: u32, size: (u32, u32), data: &[u8]) -> Result<Self> {
        // Checked: a wrapping product could match a far too short `data`.
        let needed = (size.0 as usize).checked_mul(size.1 as usize).and_then(|n| n.checked_mul(bytes as usize));
        let pitch = size.0.checked_mul(bytes).filter(|_| size.0 > 0 && size.1 > 0 && needed == Some(data.len()));
        let Some(pitch) = pitch else {
            return Err(anyhow!("{} bytes for a picture of {size:?}", data.len()));
        };
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr().cast(), SysMemPitch: pitch, SysMemSlicePitch: 0 };
        let (mut texture, mut srv) = (None, None);
        unsafe {
            device.CreateTexture2D(&desc, Some(&init), Some(&mut texture))?;
            let texture = texture.ok_or_else(|| anyhow!("gui texture"))?;
            device.CreateShaderResourceView(&texture, None, Some(&mut srv))?;
            Ok(Self { texture, srv: srv.ok_or_else(|| anyhow!("gui srv"))?, size })
        }
    }
}

impl Gui {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let field = |name, format, at| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            SemanticIndex: 0,
            Format: format,
            InputSlot: 0,
            AlignedByteOffset: at,
            InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
            InstanceDataStepRate: 1,
        };
        // The fields of `Quad`.
        let fields = [
            field(s!("COVER"), DXGI_FORMAT_R16G16B16A16_UINT, 0),
            field(s!("BODY"), DXGI_FORMAT_R32G32B32A32_FLOAT, 8),
            field(s!("MORE"), DXGI_FORMAT_R32G32B32A32_FLOAT, 24),
            field(s!("FILL"), DXGI_FORMAT_R8G8B8A8_UNORM, 40),
            field(s!("EDGE"), DXGI_FORMAT_R8G8B8A8_UNORM, 44),
            field(s!("WIDTHS"), DXGI_FORMAT_R32G32_FLOAT, 48),
            field(s!("KIND"), DXGI_FORMAT_R32_UINT, 56),
        ];
        let view = D3D11_BUFFER_DESC { ByteWidth: 16, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
        let (mut vs, mut ps, mut layout, mut buffer) = (None, None, None, None);
        unsafe {
            device.CreateVertexShader(VS_CODE, None::<&ID3D11ClassLinkage>, Some(&mut vs))?;
            device.CreatePixelShader(PS_CODE, None::<&ID3D11ClassLinkage>, Some(&mut ps))?;
            device.CreateInputLayout(&fields, VS_CODE, Some(&mut layout))?;
            device.CreateBuffer(&view, None, Some(&mut buffer))?;
        }
        Ok(Self {
            vs: vs.ok_or_else(|| anyhow!("quad vs"))?,
            ps: ps.ok_or_else(|| anyhow!("quad ps"))?,
            layout: layout.ok_or_else(|| anyhow!("quad layout"))?,
            view: buffer.ok_or_else(|| anyhow!("quad view"))?,
            points: None,
            quads: Quads::default(),
            atlas: None,
            images: HashMap::new(),
        })
    }

    pub fn set_image(&mut self, device: &ID3D11Device, id: u64, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
        let p = Picture::new(device, DXGI_FORMAT_R8G8B8A8_UNORM, 4, (width, height), rgba)?;
        self.images.insert(id, p);
        Ok(())
    }

    pub fn remove_image(&mut self, id: u64) {
        self.images.remove(&id);
    }

    unsafe fn upload_points(&mut self, device: &ID3D11Device, context: &ID3D11DeviceContext, points: &[[f32; 2]]) -> Result<()> {
        if points.is_empty() {
            return Ok(());
        }
        if self.points.as_ref().map_or(true, |(_, _, room)| *room < points.len()) {
            let room = points.len().max(512).next_power_of_two();
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: u32::try_from(room * 8)?,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let view = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32G32_FLOAT,
                ViewDimension: D3D_SRV_DIMENSION_BUFFER,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Buffer: D3D11_BUFFER_SRV {
                        Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 },
                        Anonymous2: D3D11_BUFFER_SRV_1 { NumElements: room as u32 },
                    },
                },
            };
            let (mut buffer, mut srv) = (None, None);
            device.CreateBuffer(&desc, None, Some(&mut buffer))?;
            let buffer = buffer.ok_or_else(|| anyhow!("points"))?;
            device.CreateShaderResourceView(&buffer, Some(&view), Some(&mut srv))?;
            self.points = Some((buffer, srv.ok_or_else(|| anyhow!("points srv"))?, room));
        }
        if let Some((buffer, ..)) = &self.points {
            write_buffer(context, buffer, as_bytes(points))?;
        }
        Ok(())
    }

    /// Brings the atlas's changed rows to the GPU.
    unsafe fn update_atlas(&mut self, device: &ID3D11Device, context: &ID3D11DeviceContext, atlas: &mut Atlas) -> Result<()> {
        let size = atlas.size();
        let dirty = atlas.take_dirty();
        if let Some(p) = &self.atlas {
            if p.size == size {
                match dirty {
                    None => return Ok(()),
                    // Rows in usize, and only a range inside the atlas: the
                    // Atlas keeps it so, but a bad range would slice-panic
                    // or hand D3D11 a box outside the texture.
                    Some((from, to)) if from < to && to <= size.1 => {
                        let rows = atlas.pixels().get(from as usize * size.0 as usize..to as usize * size.0 as usize);
                        if let Some(rows) = rows {
                            let part = D3D11_BOX { left: 0, top: from, front: 0, right: size.0, bottom: to, back: 1 };
                            context.UpdateSubresource(&p.texture, 0, Some(&part), rows.as_ptr().cast(), size.0, 0);
                            return Ok(());
                        }
                    }
                    Some(_) => {}
                }
            }
        }
        self.atlas = None;
        self.atlas = Some(Picture::new(device, DXGI_FORMAT_R8_UNORM, 1, size, atlas.pixels())?);
        Ok(())
    }
}

impl D3d11Renderer {
    pub(super) fn render_gui_target(&mut self, key: &str, frame: &GuiFrame, atlas: &mut Atlas) -> Result<()> {
        let (w, h) = frame.size;
        self.ns = key.to_string();
        self.ensure_target(key, w, h)?;
        let target = self.targets.get_mut(key).unwrap();
        // Until this draw is through, the picture counts as broken; SteamVR keeps the copy it has.
        let kept = std::mem::replace(&mut target.drawn, false);
        let (rtv, texture, copy) = (target.rtv.clone(), target.texture.clone(), target.copy.clone());
        let changed = frame.changed.filter(|_| kept).unwrap_or(Region::whole(frame.size));
        unsafe {
            self.draw_gui(&rtv, frame, &changed, atlas)?;
            // One copy, around all that changed: SteamVR never sees only some of it.
            let r = changed.bounds();
            if !r.is_empty() {
                let part = D3D11_BOX { left: r.left as u32, top: r.top as u32, front: 0, right: r.right as u32, bottom: r.bottom as u32, back: 1 };
                self.context.CopySubresourceRegion(&copy, 0, part.left, part.top, 0, &texture, 0, Some(&part));
            }
            // SteamVR reads it on another device: what was asked of the GPU must reach it.
            self.context.Flush();
        }
        if !kept {
            // A new copy is blank until then, and the surface would blink.
            self.wait_for_gpu()?;
        }
        if let Some(t) = self.targets.get_mut(key) {
            t.drawn = true;
        }
        Ok(())
    }

    /// The same for the desktop window.
    pub fn render_gui_backbuffer(&mut self, frame: &GuiFrame, atlas: &mut Atlas) -> Result<()> {
        let (w, h) = frame.size;
        if w == 0 || h == 0 {
            // Nothing to show (minimised): resize() would keep the old size
            // while the frame says 0, and Present would run for nothing.
            return Ok(());
        }
        self.resize(w, h)?;
        let whole = Region::whole(frame.size);
        let Some(sc) = &mut self.swapchain else {
            return Ok(());
        };
        // The two buffers take turns: this one also lacks what changed the last time.
        let changed = frame.changed.unwrap_or(whole);
        sc.stale = sc.stale.map(|s| s.union(&changed));
        let was_occluded = sc.occluded;
        if was_occluded {
            match self.test_present() {
                PresentOutcome::Occluded => return Ok(()),
                PresentOutcome::Failed(hr) => {
                    if let Some(sc) = &mut self.swapchain {
                        sc.occluded = false;
                        sc.stale = [whole; 2];
                    }
                    return hr.ok().map_err(|e| anyhow!("desktop present test: {e}"));
                }
                PresentOutcome::Shown | PresentOutcome::Skipped(_) => {
                    // Occlusion cleared: redraw the whole surface once.
                    if let Some(sc) = &mut self.swapchain {
                        sc.occluded = false;
                        sc.stale = [whole; 2];
                    }
                }
            }
        }
        let part = self.swapchain.as_ref().unwrap().stale[0];
        if changed.is_empty() && !part.is_whole(frame.size) {
            // The buffer on the screen is right already.
            return Ok(());
        }
        self.ns = "desktop".into();
        let drawn = self
            .backbuffer()
            .and_then(|rtv| unsafe { self.draw_gui(&rtv, frame, &part, atlas) });
        if let Err(e) = drawn {
            // Leave both buffers marked whole-stale so the next frame redraws everything.
            if let Some(sc) = &mut self.swapchain {
                sc.stale = [whole; 2];
            }
            return Err(e);
        }
        match self.show_backbuffer() {
            PresentOutcome::Shown => {
                if let Some(sc) = &mut self.swapchain {
                    sc.stale = [sc.stale[1], Region::EMPTY];
                }
                Ok(())
            }
            PresentOutcome::Occluded => {
                // Skip drawing while hidden behind another window or locked screen.
                if let Some(sc) = &mut self.swapchain {
                    sc.occluded = true;
                }
                Ok(())
            }
            PresentOutcome::Skipped(hr) => {
                log::warn!("desktop present did not show: {hr:?}");
                if let Some(sc) = &mut self.swapchain {
                    sc.stale = [whole; 2];
                }
                Ok(())
            }
            PresentOutcome::Failed(hr) => {
                if let Some(sc) = &mut self.swapchain {
                    sc.stale = [whole; 2];
                }
                hr.ok().map_err(|e| anyhow!("desktop present: {e}"))
            }
        }
    }

    unsafe fn draw_gui(&mut self, rtv: &ID3D11RenderTargetView, frame: &GuiFrame, changed: &Region, atlas: &mut Atlas) -> Result<()> {
        if changed.is_empty() {
            return Ok(());
        }
        self.gui.update_atlas(&self.device, &self.context, atlas)?;
        self.bind_target(rtv, frame.size.0, frame.size.1);
        let drawn = changed.rects().iter().try_for_each(|part| self.draw_part(rtv, frame, *part));
        // Even when a part failed: no capture/atlas SRV stays bound.
        self.context.PSSetShaderResources(0, Some(&[None, None, None]));
        drawn
    }

    unsafe fn draw_part(&mut self, rtv: &ID3D11RenderTargetView, frame: &GuiFrame, part: PixelRect) -> Result<()> {
        let (_, h) = frame.size;
        let part = part.intersect(PixelRect::whole(frame.size));
        if part.is_empty() {
            return Ok(());
        }
        if part == PixelRect::whole(frame.size) {
            self.context.ClearRenderTargetView(rtv, &frame.clear.0.map(|c| f32::from(c) / 255.0));
        } else {
            // ClearRenderTargetView ignores the scissor: a plain square, not blended.
            let cover = [part.left, part.top, part.right, part.bottom].map(|v| v as u16);
            let square = Quad {
                cover,
                body: cover.map(f32::from),
                more: [0.0; 4],
                fill: frame.clear,
                line: Color::TRANSPARENT,
                width: 0.0,
                soft: 1.0,
                kind: asprena_gui::quads::kind::BOX,
            };
            let vb = self.upload(as_bytes(&[square]))?;
            self.bind_quads(vb, frame.size);
            self.context.OMSetBlendState(None::<&ID3D11BlendState>, None, 0xffffffff);
            self.context.DrawInstanced(4, 1, 0, 0);
            self.context.OMSetBlendState(&self.blend, None, 0xffffffff);
        }
        // The same clamp draw_background and the CPU renderer apply, or a
        // bg.top past 90% of a small surface skips the background whole.
        if let Some(bg) = frame.background.as_ref().filter(|bg| part.bottom as f32 > bg.top.clamp(0.0, 0.9 * h as f32)) {
            self.scissor(part);
            self.draw_background(bg, h)?;
        }

        // Taken out while uploading; put back so its memory is reused.
        let mut quads = std::mem::take(&mut self.gui.quads);
        quads.fill(frame.list, frame.pixels_per_point, frame.size, part);
        let drawn = self.draw_quads(&quads, frame.size);
        self.gui.quads = quads;
        drawn
    }

    /// Each quad knows its pixels, so all of them need no scissor and mostly one call.
    unsafe fn draw_quads(&mut self, quads: &Quads, size: (u32, u32)) -> Result<()> {
        if quads.quads.is_empty() {
            return Ok(());
        }
        let vb = self.upload(as_bytes(&quads.quads))?;
        self.gui.upload_points(&self.device, &self.context, &quads.points)?;
        self.bind_quads(vb, size);
        let srv = |p: Option<&Picture>| p.map(|p| p.srv.clone());
        let points = self.gui.points.as_ref().map(|(_, srv, _)| srv.clone());
        self.context.PSSetShaderResources(0, Some(&[srv(self.gui.atlas.as_ref()), points]));
        for b in &quads.batches {
            if let Some(id) = b.image {
                // One nobody registered shows nothing.
                self.context.PSSetShaderResources(2, Some(&[srv(self.gui.images.get(&id))]));
            }
            self.context.DrawInstanced(4, b.quads.len() as u32, 0, b.quads.start);
        }
        Ok(())
    }

    unsafe fn scissor(&self, r: PixelRect) {
        self.context.RSSetScissorRects(Some(&[RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }]));
    }

    unsafe fn bind_quads(&self, vb: ID3D11Buffer, size: (u32, u32)) {
        self.scissor(PixelRect::whole(size));
        let (c, g) = (&self.context, &self.gui);
        let view = [2.0 / size.0 as f32, 2.0 / size.1 as f32, 0.0, 0.0];
        c.UpdateSubresource(&g.view, 0, None, view.as_ptr().cast(), 0, 0);
        c.IASetInputLayout(&g.layout);
        c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        c.IASetVertexBuffers(0, 1, Some(&Some(vb)), Some(&STRIDE), Some(&0));
        c.VSSetShader(&g.vs, None);
        c.VSSetConstantBuffers(0, Some(&[Some(g.view.clone())]));
        c.PSSetShader(&g.ps, None);
    }
}

#[cfg(test)]
mod tests;
