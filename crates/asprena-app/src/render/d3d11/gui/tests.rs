use std::sync::Arc;

use asprena_gui::{xy, Color, DrawList, Rect, Corners, Shape, Stroke, Text, TextStyle};
use windows::core::w;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP};

use super::*;
use crate::render::cpu::CpuRenderer;
use crate::render::dwrite::DirectWrite;
use crate::state::SurfaceId;

const SIZE: (u32, u32) = (320, 232);

fn read(r: &D3d11Renderer, t: &ID3D11Texture2D) -> Vec<u8> {
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        t.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut copy = None;
        r.device.CreateTexture2D(&desc, None, Some(&mut copy)).unwrap();
        let copy = copy.unwrap();
        r.context.CopyResource(&copy, t);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        r.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        let mut out = Vec::new();
        for y in 0..desc.Height {
            let row = std::slice::from_raw_parts(m.pData.cast::<u8>().add((y * m.RowPitch) as usize), desc.Width as usize * 4);
            out.extend(row.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]));
        }
        r.context.Unmap(&copy, 0);
        out
    }
}

fn surface(r: &D3d11Renderer, key: &str) -> Vec<u8> {
    read(r, &r.targets[key].copy)
}

/// `x` moves one square, as a hover or an animation would.
fn scene(text: &mut Text, ppp: f32, x: f32) -> DrawList {
    let mut l = DrawList::default();
    let all = Rect::ALL;
    let r = |x: f32, y: f32, w: f32, h: f32| Rect::new(xy(x, y), xy(w, h));
    let card = Shape::Rect { rect: r(12.0, 12.0, 120.0, 60.0), rounding: Corners::all(8.0), fill: Color::rgb(40, 44, 60), stroke: Stroke::new(1.0, Color::white(60)), blur: 0.0 };
    l.push(all, Shape::shadow(r(12.0, 12.0, 120.0, 60.0), Corners::all(8.0), xy(0.0, 4.0), 10.0, Color::black(120)));
    l.push(all, card);
    let uv = Rect::corners(xy(0.0, 0.0), xy(1.0, 1.0));
    l.push(all, Shape::Image { rect: r(140.0, 10.0, 32.0, 32.0), rounding: Corners::all(6.0), image: 7, uv, tint: Color::WHITE });
    l.push(all, Shape::circle_filled(xy(160.0, 70.0), 14.0, Color::rgb(250, 120, 60)));
    l.push(r(20.0, 80.0, 60.0, 30.0), Shape::rect_filled(r(10.0, 70.0, 100.0, 34.3), Corners::SQUARE, Color::rgba(90, 200, 120, 128)));
    let colors = [Color::rgb(255, 0, 0), Color::rgb(0, 255, 0), Color::TRANSPARENT, Color::premultiplied(9, 80, 255, 255)];
    l.push(all, Shape::Gradient { rect: r(100.0, 80.0, 40.0, 40.3), rounding: Corners { left_top: 9.0, right_bottom: 4.0, ..Corners::SQUARE }, colors });
    let bent = vec![xy(190.0, 20.0), xy(230.0, 24.0), xy(228.0, 60.0), xy(200.0, 30.0), xy(260.0, 70.0)];
    for (i, width) in [0.6, 1.5, 7.0].into_iter().enumerate() {
        let points = |down: f32| bent.iter().map(|p| *p + xy(20.0 * i as f32, down)).collect::<Vec<_>>();
        let stroke = Stroke::new(width, Color::rgba(250, 200, 60, 160));
        l.push(all, Shape::line(points(0.0), stroke));
        l.push(all, Shape::convex_polygon(points(60.0), Color::rgba(60, 90, 220, 200), stroke));
    }
    for (y, s) in [(18.0, "設定 Settings"), (38.0, "12:34 …")] {
        let run = text.layout(s, &TextStyle::new(14.0), ppp);
        l.push(all, Shape::Text { pos: xy(20.0, y), run, color: Color::rgb(230, 230, 240) });
    }
    l.push(all, Shape::rect_filled(r(x, 50.0, 20.0, 16.0), Corners::all(4.0), Color::rgb(80, 120, 250)));
    l
}

fn part(from: f32, to: f32, ppp: f32) -> PixelRect {
    let r = Rect::corners(xy(from.min(to), 50.0), xy(from.max(to) + 20.0, 66.0));
    PixelRect::around(r.grow(2.0 / ppp), ppp, SIZE)
}

fn capture() -> CaptureImage {
    let pixels = (0..16 * 12u32).flat_map(|i| [(i * 37 % 256) as u8, (i * 11 % 256) as u8, (i * 91 % 256) as u8, 255]).collect();
    CaptureImage::Cpu { width: 16, height: 12, pixels: Arc::new(pixels), bgra: false }
}

/// The largest difference, and how many pixels differ by more than 2.
fn difference(a: &[u8], b: &[u8]) -> (u8, usize) {
    assert_eq!(a.len(), b.len());
    let each = || a.chunks_exact(4).zip(b.chunks_exact(4)).map(|(a, b)| (0..4).map(|i| a[i].abs_diff(b[i])).max().unwrap());
    (each().max().unwrap(), each().filter(|d| *d > 2).count())
}

fn renderers() -> (D3d11Renderer, CpuRenderer, Text) {
    let (mut gpu, mut cpu) = (D3d11Renderer::without_window().unwrap(), CpuRenderer::new());
    let image: Vec<u8> = (0..8 * 8u32).flat_map(|i| [(i * 4) as u8, 100, 255 - (i * 4) as u8, 255]).collect();
    gpu.set_image(7, 8, 8, &image).unwrap();
    cpu.set_image(7, 8, 8, &image).unwrap();
    (gpu, cpu, Text::new(Box::new(DirectWrite::new().unwrap())))
}

#[test]
fn gpu_and_cpu_agree_and_a_part_is_like_the_whole() {
    let (mut gpu, mut cpu, mut text) = renderers();
    let image = capture();
    let bg = Background { image: &image, crop: [0.0, 0.0, 1.0, 1.0], brightness: 1.0, sharpness: 0.0, top: 40.0, smooth: false };
    for (ppp, background) in [(1.0, None), (1.5, None), (2.0, None), (1.0, Some(bg))] {
        let (a, b) = (scene(&mut text, ppp, 60.0), scene(&mut text, ppp, 75.0));
        let clear = Color::rgba(20, 22, 30, 200);
        let mut frame = GuiFrame { size: SIZE, pixels_per_point: ppp, list: &a, changed: None, clear, background };
        gpu.render_gui("part", &frame, &mut text.atlas).unwrap();
        cpu.render_gui("part", &frame, &mut text.atlas).unwrap();
        let before = surface(&gpu, "part");
        assert!(before.chunks_exact(4).any(|p| p[0] > 200), "something is drawn");
        let (most, many) = difference(&before, &cpu.render_rgba("part").unwrap().2);
        assert!(many == 0, "{ppp}: {many} pixels differ, by up to {most}");

        frame.list = &b;
        gpu.render_gui("whole", &frame, &mut text.atlas).unwrap();
        frame.changed = Some(part(60.0, 75.0, ppp).into());
        gpu.render_gui("part", &frame, &mut text.atlas).unwrap();
        cpu.render_gui("part", &frame, &mut text.atlas).unwrap();
        let after = surface(&gpu, "part");
        assert_ne!(before, after);
        assert!(after == surface(&gpu, "whole"), "{ppp}: {:?}", difference(&after, &surface(&gpu, "whole")));
        assert_eq!(difference(&after, &cpu.render_rgba("part").unwrap().2).1, 0);
        gpu.remove("part");
        gpu.remove("whole");
    }
}

#[test]
fn only_the_changed_part_is_touched() {
    let (mut gpu, _, mut text) = renderers();
    let (a, empty) = (scene(&mut text, 1.0, 60.0), DrawList::default());
    let mut frame = GuiFrame { size: SIZE, pixels_per_point: 1.0, list: &a, changed: None, clear: Color::TRANSPARENT, background: None };
    gpu.render_gui("p", &frame, &mut text.atlas).unwrap();
    let before = surface(&gpu, "p");
    let hole = PixelRect { left: 30, top: 20, right: 70, bottom: 60 };
    (frame.list, frame.changed) = (&empty, Some(hole.into()));
    gpu.render_gui("p", &frame, &mut text.atlas).unwrap();
    for (i, (a, b)) in surface(&gpu, "p").chunks_exact(4).zip(before.chunks_exact(4)).enumerate() {
        let (x, y) = ((i as u32 % SIZE.0) as i32, (i as u32 / SIZE.0) as i32);
        let inside = (hole.left..hole.right).contains(&x) && (hole.top..hole.bottom).contains(&y);
        assert_eq!(a, if inside { &[0; 4] } else { b }, "{x} {y}");
    }
    // A new size has nothing to keep: all is drawn whatever the caller says.
    frame.size = (200, 100);
    frame.clear = Color::rgb(1, 2, 3);
    gpu.render_gui("p", &frame, &mut text.atlas).unwrap();
    assert!(surface(&gpu, "p").chunks_exact(4).all(|p| p == [1, 2, 3, 255]));
}

/// SteamVR keeps reading the one texture it was given: each picture is there whole, and there are
/// no smaller mips, which SteamVR would sample (left empty, they made panels see-through).
#[test]
fn steamvr_reads_one_texture_without_smaller_mips() {
    let (mut gpu, mut cpu, mut text) = renderers();
    let (mut last, mut given) = (60.0, None);
    for (i, x) in [60.0, 75.0, 90.0, 40.0, 40.0, 100.0, 20.0].into_iter().enumerate() {
        let list = scene(&mut text, 1.0, x);
        let mut frame = GuiFrame { size: SIZE, pixels_per_point: 1.0, list: &list, changed: None, clear: Color::rgb(10, 10, 14), background: None };
        cpu.render_gui("s", &frame, &mut text.atlas).unwrap();
        if i > 0 {
            frame.changed = Some(part(last, x, 1.0).into());
        }
        last = x;
        gpu.render_gui("s", &frame, &mut text.atlas).unwrap();
        let Some(RenderTexture::D3d11(now)) = gpu.texture("s") else { panic!("no texture") };
        assert_eq!(*given.get_or_insert(now.as_raw()), now.as_raw(), "frame {i}");
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { now.GetDesc(&mut desc) };
        assert_eq!(desc.MipLevels, 1);
        let got = read(&gpu, &now);
        assert_eq!(difference(&got, &cpu.render_rgba("s").unwrap().2).1, 0, "frame {i}");
    }
    assert!(gpu.usage().contains("1 target(s)"));
}

#[test]
fn the_window_keeps_up_with_its_two_buffers() {
    let (_, mut cpu, mut text) = renderers();
    unsafe {
        // Never shown.
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("asprena test"), WS_POPUP, 0, 0, SIZE.0 as i32, SIZE.1 as i32, None, None, None, None).unwrap();
        let mut gpu = D3d11Renderer::new(hwnd, SIZE.0, SIZE.1).unwrap();
        gpu.set_image(7, 8, 8, &[200; 256]).unwrap();
        cpu.set_image(7, 8, 8, &[200; 256]).unwrap();
        let mut last = 60.0;
        for (i, x) in [60.0, 75.0, 90.0, 40.0, 40.0, 100.0].into_iter().enumerate() {
            let list = scene(&mut text, 1.0, x);
            let mut frame = GuiFrame { size: SIZE, pixels_per_point: 1.0, list: &list, changed: None, clear: Color::rgb(10, 10, 14), background: None };
            cpu.render_gui("w", &frame, &mut text.atlas).unwrap();
            if i > 0 {
                frame.changed = Some(part(last, x, 1.0).into());
            }
            last = x;
            gpu.render_gui_backbuffer(&frame, &mut text.atlas).unwrap();
            let sc = gpu.swapchain.as_ref().unwrap();
            if i > 0 {
                assert!(!sc.stale[0].is_whole(SIZE), "frame {i}: not shown, so always drawn whole");
            }
            // The one just shown.
            let shown: ID3D11Texture2D = sc.swapchain.GetBuffer(1).unwrap();
            let mut got = read(&gpu, &shown);
            got.chunks_exact_mut(4).for_each(|p| p[3] = 255);
            assert_eq!(difference(&got, &cpu.render_rgba("w").unwrap().2).1, 0, "frame {i}");
        }
        drop(gpu);
        let _ = DestroyWindow(hwnd);
    }
}

#[test]
fn bgra_cpu_capture_matches_rgba() {
    let (mut gpu, mut cpu, mut text) = renderers();
    let rgba_px: Vec<u8> = (0..16 * 12u32)
        .flat_map(|i| [(i * 37 % 256) as u8, (i * 11 % 256) as u8, (i * 91 % 256) as u8, 255])
        .collect();
    let bgra_px: Vec<u8> = rgba_px
        .chunks_exact(4)
        .flat_map(|p| [p[2], p[1], p[0], 0])
        .collect();
    let rgba = CaptureImage::Cpu { width: 16, height: 12, pixels: Arc::new(rgba_px), bgra: false };
    let bgra = CaptureImage::Cpu { width: 16, height: 12, pixels: Arc::new(bgra_px), bgra: true };
    let list = DrawList::default();
    let mk = |img| GuiFrame {
        size: SIZE,
        pixels_per_point: 1.0,
        list: &list,
        changed: None,
        clear: Color::rgb(0, 0, 0),
        background: Some(Background { image: img, crop: [0.0, 0.0, 1.0, 1.0], brightness: 1.0, sharpness: 0.0, top: 0.0, smooth: false }),
    };
    gpu.render_gui("rgba", &mk(&rgba), &mut text.atlas).unwrap();
    gpu.render_gui("bgra", &mk(&bgra), &mut text.atlas).unwrap();
    assert_eq!(difference(&surface(&gpu, "rgba"), &surface(&gpu, "bgra")).0, 0);
    cpu.render_gui("rgba", &mk(&rgba), &mut text.atlas).unwrap();
    cpu.render_gui("bgra", &mk(&bgra), &mut text.atlas).unwrap();
    assert_eq!(difference(&cpu.render_rgba("rgba").unwrap().2, &cpu.render_rgba("bgra").unwrap().2).0, 0);
}

#[test]
fn usage_reports_swapchain_atlas_images_and_buffers() {
    let (mut gpu, _, mut text) = renderers();
    let list = scene(&mut text, 1.0, 60.0);
    let frame = GuiFrame { size: SIZE, pixels_per_point: 1.0, list: &list, changed: None, clear: Color::rgb(0, 0, 0), background: None };
    gpu.render_gui("p", &frame, &mut text.atlas).unwrap();
    let u = gpu.usage();
    assert!(u.contains("1 target(s)"), "{u}");
    assert!(u.contains("0 swapchain 0.0 MB"), "{u}");
    assert!(u.contains("atlas ") && !u.contains("atlas none"), "{u}");
    assert!(u.contains("1 gui image(s)"), "{u}");
    assert!(u.contains("bufs ") && !u.contains("bufs 0.0 KB"), "{u}");
}

#[test]
fn backbuffer_resizes_after_drawing() {
    let mut text = Text::new(Box::new(DirectWrite::new().unwrap()));
    unsafe {
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("asprena test"), WS_POPUP, 0, 0, SIZE.0 as i32, SIZE.1 as i32, None, None, None, None).unwrap();
        let mut gpu = D3d11Renderer::new(hwnd, SIZE.0, SIZE.1).unwrap();
        let list = scene(&mut text, 1.0, 60.0);
        let mut frame = GuiFrame { size: SIZE, pixels_per_point: 1.0, list: &list, changed: None, clear: Color::rgb(10, 10, 14), background: None };
        gpu.render_gui_backbuffer(&frame, &mut text.atlas).unwrap();

        let bigger = (SIZE.0 + 40, SIZE.1 + 20);
        gpu.resize(bigger.0, bigger.1).unwrap();
        frame.size = bigger;
        gpu.render_gui_backbuffer(&frame, &mut text.atlas).unwrap();
        let sc = gpu.swapchain.as_ref().unwrap();
        assert_eq!((sc.width, sc.height), bigger);

        // Also cover resizing while the backbuffer RTV is still bound on the context.
        let rtv = gpu.backbuffer().unwrap();
        gpu.bind_target(&rtv, bigger.0, bigger.1);
        drop(rtv);
        gpu.resize(SIZE.0, SIZE.1).unwrap();
        frame.size = SIZE;
        gpu.render_gui_backbuffer(&frame, &mut text.atlas).unwrap();
        let sc = gpu.swapchain.as_ref().unwrap();
        assert_eq!((sc.width, sc.height), SIZE);

        drop(gpu);
        let _ = DestroyWindow(hwnd);
    }
}

#[test]
fn remake_preserves_swapchain_intent() {
    unsafe {
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("asprena test"), WS_POPUP, 0, 0, SIZE.0 as i32, SIZE.1 as i32, None, None, None, None).unwrap();
        let mut gpu = D3d11Renderer::new(hwnd, SIZE.0, SIZE.1).unwrap();
        assert!(gpu.has_swapchain());

        // Failing create_swapchain leaves swapchain_wanted set so a later rebuild recovers it.
        assert!(gpu.rebuild(HWND::default(), SIZE.0, SIZE.1).is_err());
        assert!(!gpu.has_swapchain());
        assert!(gpu.swapchain_wanted);
        gpu.rebuild(hwnd, SIZE.0, SIZE.1).unwrap();
        assert!(gpu.has_swapchain());

        // An intentional tray release is not undone by rebuild.
        gpu.release_swapchain();
        assert!(!gpu.has_swapchain());
        gpu.rebuild(hwnd, SIZE.0, SIZE.1).unwrap();
        assert!(!gpu.has_swapchain());

        drop(gpu);
        let _ = DestroyWindow(hwnd);
    }
}

#[test]
fn classify_present_splits_shown_occluded_skipped_and_failed() {
    assert_eq!(classify_present(S_OK), PresentOutcome::Shown);
    assert_eq!(classify_present(DXGI_STATUS_OCCLUDED), PresentOutcome::Occluded);
    // Raw HRESULTs for DXGI_ERROR_DEVICE_REMOVED / DXGI_ERROR_DEVICE_RESET.
    let removed = HRESULT(0x887A_0005u32 as i32);
    let reset = HRESULT(0x887A_0007u32 as i32);
    assert_eq!(classify_present(removed), PresentOutcome::Failed(removed));
    assert_eq!(classify_present(reset), PresentOutcome::Failed(reset));
    // Non-error status other than S_OK/OCCLUDED (e.g. DXGI_STATUS_MODE_CHANGED).
    let mode_changed = HRESULT(0x087A_0007u32 as i32);
    assert_eq!(classify_present(mode_changed), PresentOutcome::Skipped(mode_changed));
}

#[test]
fn move_to_unknown_luid_fails_without_dropping_device() {
    unsafe {
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("asprena test"), WS_POPUP, 0, 0, SIZE.0 as i32, SIZE.1 as i32, None, None, None, None).unwrap();
        let mut gpu = D3d11Renderer::new(hwnd, SIZE.0, SIZE.1).unwrap();
        let before = gpu.adapter_luid().map(luid_u64);
        // Assumes no real GPU adapter on the test host uses this synthetic LUID.
        let bogus = luid_from_u64(0xdead_beef);
        assert!(gpu.move_to(hwnd, SIZE.0, SIZE.1, bogus).is_err());
        assert!(gpu.has_swapchain());
        assert_eq!(gpu.adapter_luid().map(luid_u64), before);
        assert_eq!(gpu.wanted.map(luid_u64), Some(0xdead_beef));
        drop(gpu);
        let _ = DestroyWindow(hwnd);
    }
}

#[test]
fn a_plugins_picture_is_shared_as_one_copy() {
    let (mut gpu, _, _) = renderers();
    let picture = |gpu: &D3d11Renderer, side: u32, grey: u8, mips: u32| {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: side,
            Height: side,
            MipLevels: mips,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let mut t = None;
        unsafe { gpu.device.CreateTexture2D(&desc, None, Some(&mut t)).unwrap() };
        let t: ID3D11Texture2D = t.unwrap();
        let px = vec![grey; (side * side * 4) as usize];
        unsafe { gpu.context.UpdateSubresource(&t, 0, None, px.as_ptr().cast(), side * 4, 0) };
        t
    };
    let first = picture(&gpu, 16, 90, 0);
    let copy = gpu.share_copy("plugin.a", &first).unwrap();
    let mut desc = Default::default();
    unsafe { copy.GetDesc(&mut desc) };
    assert_eq!((desc.MipLevels, desc.Format), (1, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB));
    assert!(!unsafe { copy.cast::<IDXGIResource>().unwrap().GetSharedHandle().unwrap() }.is_invalid());
    assert!(read(&gpu, &copy).iter().all(|&p| p == 90), "the values as the plugin drew them");
    let second = picture(&gpu, 16, 200, 1);
    assert!(gpu.share_copy("plugin.a", &second).unwrap() == copy, "one copy, used again");
    assert!(read(&gpu, &copy).iter().all(|&p| p == 200));
    let big = picture(&gpu, 32, 1, 1);
    assert!(gpu.share_copy("plugin.a", &big).unwrap() != copy, "another size");
    gpu.drop_shared("plugin.a");
    assert!(gpu.shared.is_empty());
}

/// A panel draws only where the screen changed, and that looks like all of it drawn anew.
#[test]
fn a_change_of_the_screen_is_drawn_like_the_whole() {
    use crate::ui::own::Own;
    let (mut gpu, _, text) = renderers();
    let text = std::rc::Rc::new(std::cell::RefCell::new(text));
    let screen = (200u32, 120u32);
    let noise = |seed: u32| (0..screen.0 * screen.1 * 4).map(|i| ((i ^ seed).wrapping_mul(2_654_435_761) >> 24) as u8).collect::<Vec<u8>>();
    let changes = [(0, 0, 9, 7), (50, 31, 51, 32), (90, 40, 140, 77), (170, 100, 200, 120)].map(|(left, top, right, bottom)| PixelRect { left, top, right, bottom });
    let crops = [[0.0, 0.0, 1.0, 1.0], [0.13, 0.21, 0.83, 0.77]];
    let mut smaller = 0;
    for (size, crop) in [(200, 160), (320, 232), (131, 97)].into_iter().flat_map(|s| crops.map(|c| (s, c))) {
        for (sharpness, smooth) in [(0.0, false), (0.35, false), (1.0, true)] {
            let texture = Picture::new(&gpu.device, DXGI_FORMAT_B8G8R8A8_UNORM, 4, screen, &noise(1)).unwrap().texture;
            let mut own = Own::new(SurfaceId::Panel(0), |_, _, _| {}, text.clone());
            let draw = |gpu: &mut D3d11Renderer, own: &mut Own, key: &str, frame: u64, changed: Option<PixelRect>| {
                let image = CaptureImage::Gpu { texture: texture.clone(), width: screen.0, height: screen.1, changed };
                let bg = Background { image: &image, crop, brightness: 1.0, sharpness, top: 40.0, smooth };
                let mut part = None;
                own.draw(key, gpu.targets.contains_key(key), size, 1.0, Color::TRANSPARENT, Some((frame, bg)), |f, atlas| {
                    part = f.changed;
                    gpu.render_gui(key, f, atlas)
                })
                .unwrap();
                part.map(|p| p.bounds())
            };
            draw(&mut gpu, &mut own, "part", 1, None);
            for (i, c) in changes.into_iter().enumerate() {
                let new = noise(100 + i as u32);
                let area = D3D11_BOX { left: c.left as u32, top: c.top as u32, front: 0, right: c.right as u32, bottom: c.bottom as u32, back: 1 };
                let from = ((area.top * screen.0 + area.left) * 4) as usize;
                unsafe { gpu.context.UpdateSubresource(&texture, 0, Some(&area), new[from..].as_ptr().cast(), screen.0 * 4, 0) };
                let part = draw(&mut gpu, &mut own, "part", 2 + i as u64, Some(c));
                smaller += usize::from(part != Some(PixelRect { top: 40, ..PixelRect::whole(size) }));
                let mut fresh = Own::new(SurfaceId::Panel(0), |_, _, _| {}, text.clone());
                draw(&mut gpu, &mut fresh, "whole", 1, None);
                assert_eq!(difference(&surface(&gpu, "part"), &surface(&gpu, "whole")).0, 0, "{size:?} {crop:?} {sharpness} {smooth} {c:?}");
                gpu.remove("whole");
            }
            // A picture in between was not drawn: what changed then is not known.
            let all = Some(PixelRect { top: 40, ..PixelRect::whole(size) });
            assert_eq!(draw(&mut gpu, &mut own, "part", 9, Some(changes[1])), all);
            gpu.remove("part");
        }
    }
    assert_eq!(smaller, 3 * 2 * 3 * 4);
}
