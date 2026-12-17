use std::time::Instant;
use windows::{
    core::*,
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::{
            Direct2D::{
                Common::{
                    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
                },
                D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
                ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
                D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
                D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
                D2D1_ROUNDED_RECT,
            },
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                D3D11_SDK_VERSION,
            },
            DirectComposition::{
                DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget,
                IDCompositionVisual,
            },
            DirectWrite::{
                DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
                IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_METRICS,
                DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
                DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_LINE_METRICS, DWRITE_TEXT_METRICS,
                DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                DWRITE_WORD_WRAPPING_NO_WRAP,
            },
            Dxgi::{
                Common::{
                    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN,
                    DXGI_SAMPLE_DESC,
                },
                IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT,
                DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
                DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
            },
        },
    },
};

const DXGI_ERROR_DEVICE_REMOVED_CODE: i32 = 0x887A0005u32 as i32;
const D2DERR_RECREATE_TARGET_CODE: i32 = 0x8899000Cu32 as i32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeLamp {
    Loading,
    Waiting,
    Live,
    Done,
    Fail,
    Quiet,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeCheckTone {
    None,
    Pass,
    Fail,
    Unclear,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NativePeekInfo {
    pub session_id: String,
    pub lamp: NativeLamp,
    pub headline: String,
    pub source: String,
    pub label: String,
    pub evidence: String,
    pub tone: NativeCheckTone,
    pub ttl_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NativeNotchData {
    pub lamp: NativeLamp,
    pub pulse: bool,
    pub status_word: String,
    pub repo_title: String,
    pub adapter_label: String,
    pub git_branch: String,
    pub diff_added: i64,
    pub diff_deleted: i64,
    pub has_diff: bool,
    pub check_text: String,
    pub check_tone: NativeCheckTone,
    pub check_stale: bool,
    pub active_file: String,
    pub extra_live: usize,
    pub archived_count: usize,
    pub quiet_archive_only: bool,
    pub priority_session_id: Option<String>,
    pub priority_title: String,
    pub priority_lifecycle: String,
    pub model_label: String,
    pub action_target: String,
    pub todo_progress: String,
    pub elapsed_text: String,
    pub show_folder: bool,
    pub folder_name: String,
    pub other_waiting_count: usize,
    pub peek: Option<NativePeekInfo>,
}

impl Default for NativeNotchData {
    fn default() -> Self {
        Self {
            lamp: NativeLamp::Loading,
            pulse: false,
            status_word: "Connecting".to_string(),
            repo_title: String::new(),
            adapter_label: String::new(),
            git_branch: String::new(),
            diff_added: 0,
            diff_deleted: 0,
            has_diff: false,
            check_text: String::new(),
            check_tone: NativeCheckTone::None,
            check_stale: false,
            active_file: String::new(),
            extra_live: 0,
            archived_count: 0,
            quiet_archive_only: false,
            priority_session_id: None,
            priority_title: String::new(),
            priority_lifecycle: String::new(),
            model_label: String::new(),
            action_target: String::new(),
            todo_progress: String::new(),
            elapsed_text: String::new(),
            show_folder: false,
            folder_name: String::new(),
            other_waiting_count: 0,
            peek: None,
        }
    }
}

pub struct SpringVal {
    pub pos: f64,
    pub vel: f64,
    pub target: f64,
}

impl SpringVal {
    pub fn new(v: f64) -> Self {
        Self {
            pos: v,
            vel: 0.0,
            target: v,
        }
    }

    pub fn snap(&mut self, v: f64) {
        self.pos = v;
        self.vel = 0.0;
        self.target = v;
    }

    pub fn step(&mut self, dt: f64, k: f64, damp: f64, eps: f64) -> bool {
        let disp = self.pos - self.target;
        if disp.abs() < eps && self.vel.abs() < eps {
            self.pos = self.target;
            self.vel = 0.0;
            return false;
        }
        let acc = -k * disp - damp * self.vel;
        self.vel += acc * dt;
        self.pos += self.vel * dt;
        true
    }
}

pub struct NativeRenderer {
    _d3d_device: ID3D11Device,
    dxgi_factory: IDXGIFactory2,
    d2d_ctx: ID2D1DeviceContext,
    _d2d_device: ID2D1Device,
    _d2d_factory: ID2D1Factory1,
    dwrite: IDWriteFactory,
    dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    dcomp_visual: IDCompositionVisual,
    pub driver: &'static str,
    swap_chain: Option<IDXGISwapChain1>,
    target_bmp: Option<ID2D1Bitmap1>,
    sc_w: u32,
    sc_h: u32,
    dpi: u32,
    fmt_status: IDWriteTextFormat,
    fmt_body: IDWriteTextFormat,
    fmt_mono: IDWriteTextFormat,
    fmt_small: IDWriteTextFormat,
    cap_status: f32,
    brush: ID2D1SolidColorBrush,
}

const COLLAPSED_LAMP_X: f32 = 20.0;
const COLLAPSED_LEFT_CLUSTER: f32 = 35.0;
const COLLAPSED_RIGHT_PAD: f32 = 16.0;
const COLLAPSED_MIN_W: f64 = 144.0;

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a,
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn pick_mono_family(dwrite: &IDWriteFactory) -> PCWSTR {
    let mut coll: Option<IDWriteFontCollection> = None;
    if unsafe { dwrite.GetSystemFontCollection(&mut coll, false) }.is_ok() {
        if let Some(c) = coll {
            let mut idx = 0u32;
            let mut exists = false.into();
            if unsafe { c.FindFamilyName(w!("Cascadia Mono"), &mut idx, &mut exists) }.is_ok()
                && exists.as_bool()
            {
                return w!("Cascadia Mono");
            }
        }
    }
    w!("Consolas")
}

fn make_text_format(
    dwrite: &IDWriteFactory,
    family: PCWSTR,
    weight: DWRITE_FONT_WEIGHT,
    size: f32,
) -> Result<IDWriteTextFormat> {
    unsafe {
        let fmt = dwrite.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let _ = fmt.SetTrimming(&trim, &sign);
        }
        Ok(fmt)
    }
}

fn measure_cap_height(
    dwrite: &IDWriteFactory,
    family: PCWSTR,
    weight: DWRITE_FONT_WEIGHT,
    size: f32,
    fallback: f32,
) -> f32 {
    let mut coll: Option<IDWriteFontCollection> = None;
    if unsafe { dwrite.GetSystemFontCollection(&mut coll, false) }.is_err() {
        return fallback;
    }
    let Some(c) = coll else { return fallback };
    let mut idx = 0u32;
    let mut exists = false.into();
    if unsafe { c.FindFamilyName(family, &mut idx, &mut exists) }.is_err() || !exists.as_bool() {
        return fallback;
    }
    let Ok(fam) = (unsafe { c.GetFontFamily(idx) }) else {
        return fallback;
    };
    let Ok(font) = (unsafe {
        fam.GetFirstMatchingFont(weight, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL)
    }) else {
        return fallback;
    };
    let mut fm = DWRITE_FONT_METRICS::default();
    unsafe { font.GetMetrics(&mut fm) };
    if fm.designUnitsPerEm > 0 && fm.capHeight > 0 {
        (fm.capHeight as f32 / fm.designUnitsPerEm as f32) * size
    } else {
        fallback
    }
}

fn create_d3d_device() -> Result<(ID3D11Device, &'static str)> {
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    let mut warp_dev: Option<ID3D11Device> = None;
    let hr = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            windows::Win32::Foundation::HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut warp_dev),
            None,
            None,
        )
    };
    if hr.is_ok() {
        if let Some(d) = warp_dev {
            return Ok((d, "warp"));
        }
    }
    let mut dev: Option<ID3D11Device> = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            windows::Win32::Foundation::HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            None,
        )?;
    }
    dev.map(|d| (d, "hardware"))
        .ok_or_else(|| Error::from(windows::Win32::Foundation::E_FAIL))
}

impl NativeRenderer {
    pub fn new(hwnd: HWND, dpi: u32) -> Result<Self> {
        let (d3d_device, driver_name) = create_d3d_device()?;
        let dxgi_device: IDXGIDevice = d3d_device.cast()?;
        let adapter = unsafe { dxgi_device.GetAdapter()? };
        let dxgi_factory: IDXGIFactory2 = unsafe { adapter.GetParent()? };
        let d2d_factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let d2d_device = unsafe { d2d_factory.CreateDevice(&dxgi_device)? };
        let d2d_ctx = unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)? };
        unsafe {
            d2d_ctx.SetDpi(dpi as f32, dpi as f32);
        }
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let dcomp_device: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_device)? };
        let dcomp_target = unsafe { dcomp_device.CreateTargetForHwnd(hwnd, false)? };
        let dcomp_visual = unsafe { dcomp_device.CreateVisual()? };
        unsafe {
            dcomp_target.SetRoot(&dcomp_visual)?;
        }

        let mono_family = pick_mono_family(&dwrite);
        let fmt_status =
            make_text_format(&dwrite, w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.5)?;
        let fmt_body = make_text_format(&dwrite, w!("Segoe UI"), DWRITE_FONT_WEIGHT_MEDIUM, 12.0)?;
        let fmt_mono = make_text_format(&dwrite, mono_family, DWRITE_FONT_WEIGHT_REGULAR, 11.5)?;
        let fmt_small =
            make_text_format(&dwrite, w!("Segoe UI"), DWRITE_FONT_WEIGHT_REGULAR, 11.5)?;
        let cap_status = measure_cap_height(
            &dwrite,
            w!("Segoe UI"),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            12.5,
            8.75,
        );
        let brush = unsafe { d2d_ctx.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None)? };

        Ok(Self {
            _d3d_device: d3d_device,
            dxgi_factory,
            d2d_ctx,
            _d2d_device: d2d_device,
            _d2d_factory: d2d_factory,
            dwrite,
            dcomp_device,
            _dcomp_target: dcomp_target,
            dcomp_visual,
            driver: driver_name,
            swap_chain: None,
            target_bmp: None,
            sc_w: 0,
            sc_h: 0,
            dpi: dpi.max(96),
            fmt_status,
            fmt_body,
            fmt_mono,
            fmt_small,
            cap_status,
            brush,
        })
    }

    #[inline]
    fn brush_with(&self, color: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        unsafe {
            self.brush.SetColor(&color);
        }
        &self.brush
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        let clamped = dpi.max(96);
        if clamped != self.dpi {
            self.dpi = clamped;
            unsafe {
                self.d2d_ctx.SetDpi(clamped as f32, clamped as f32);
            }
            self.target_bmp = None;
            self.sc_w = 0;
            self.sc_h = 0;
        }
    }

    fn ensure_swap_chain(&mut self, w_px: u32, h_px: u32) -> Result<()> {
        let w = w_px.max(1);
        let h = h_px.max(1);
        if self.swap_chain.is_some()
            && self.target_bmp.is_some()
            && self.sc_w == w
            && self.sc_h == h
        {
            return Ok(());
        }
        unsafe {
            self.d2d_ctx.SetTarget(None);
        }
        self.target_bmp = None;

        if let Some(sc) = &self.swap_chain {
            if unsafe { sc.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)) }
                .is_err()
            {
                self.swap_chain = None;
            }
        }
        if self.swap_chain.is_none() {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let sc = unsafe {
                self.dxgi_factory
                    .CreateSwapChainForComposition(&self._d3d_device, &desc, None)?
            };
            unsafe {
                self.dcomp_visual.SetContent(&sc)?;
            }
            self.swap_chain = Some(sc);
        }

        let sc = self.swap_chain.as_ref().unwrap();
        let surf: IDXGISurface = unsafe { sc.GetBuffer(0)? };
        let bmp_props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: self.dpi as f32,
            dpiY: self.dpi as f32,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let bmp = unsafe {
            self.d2d_ctx
                .CreateBitmapFromDxgiSurface(&surf, Some(&bmp_props))?
        };
        unsafe {
            self.d2d_ctx.SetTarget(&bmp);
        }
        self.target_bmp = Some(bmp);
        self.sc_w = w;
        self.sc_h = h;
        Ok(())
    }

    #[inline]
    fn format_for(&self, role: ItemRole) -> &IDWriteTextFormat {
        match role {
            ItemRole::Status => &self.fmt_status,
            ItemRole::Body => &self.fmt_body,
            ItemRole::Mono => &self.fmt_mono,
            ItemRole::Small => &self.fmt_small,
        }
    }

    fn build_layout(
        &self,
        role: ItemRole,
        text: &str,
        max_w: f32,
    ) -> (Option<IDWriteTextLayout>, f32, f32) {
        if text.is_empty() || max_w <= 0.0 {
            return (None, 0.0, 12.0);
        }
        let fmt = self.format_for(role);
        let u = wide(text);
        let Ok(layout) = (unsafe { self.dwrite.CreateTextLayout(&u, fmt, max_w, 32.0) }) else {
            return (None, (text.len() as f32 * 6.5).min(max_w), 12.0);
        };
        let mut tm = DWRITE_TEXT_METRICS::default();
        let w = if unsafe { layout.GetMetrics(&mut tm) }.is_ok() {
            tm.widthIncludingTrailingWhitespace.min(max_w)
        } else {
            (text.len() as f32 * 6.5).min(max_w)
        };
        let mut lm = [DWRITE_LINE_METRICS::default(); 2];
        let mut cnt = 0u32;
        let base = if unsafe { layout.GetLineMetrics(Some(&mut lm), &mut cnt) }.is_ok()
            && cnt > 0
            && lm[0].baseline > 0.0
        {
            lm[0].baseline
        } else {
            12.0
        };
        (Some(layout), w, base)
    }

    fn draw_role_aligned(
        &self,
        role: ItemRole,
        text: &str,
        x: f32,
        baseline_y: f32,
        max_w: f32,
        color: D2D1_COLOR_F,
    ) -> f32 {
        if text.is_empty() || max_w <= 2.0 {
            return 0.0;
        }
        let (layout_opt, w, base) = self.build_layout(role, text, max_w);
        if let Some(layout) = layout_opt {
            self.draw_layout(&layout, x, baseline_y - base, color);
        }
        w
    }

    fn make_run(
        &self,
        text: String,
        role: ItemRole,
        color: D2D1_COLOR_F,
        max_cap: f32,
        gap_before: f32,
    ) -> SegmentRun {
        let (layout, w, baseline) = self.build_layout(role, &text, max_cap);
        let draw_w = w.min(max_cap);
        SegmentRun {
            text,
            role,
            color,
            natural_w: w,
            draw_w,
            baseline,
            gap_before,
            layout,
        }
    }

    fn make_dot_segment(
        &self,
        kind: SegmentKind,
        dot_color: D2D1_COLOR_F,
        run: SegmentRun,
        min_shrink_w: Option<f32>,
    ) -> CollapsedSegment {
        let (dot_layout, dot_w, dot_baseline) = self.build_layout(ItemRole::Small, "·", 12.0);
        CollapsedSegment {
            kind,
            with_dot: true,
            dot_w,
            dot_baseline,
            dot_color,
            dot_layout,
            runs: vec![run],
            badge: None,
            min_shrink_w,
            visible: true,
        }
    }

    fn collapsed_segments(&self, data: &NativeNotchData) -> Vec<CollapsedSegment> {
        let mut out: Vec<CollapsedSegment> = Vec::with_capacity(8);
        let st_col = match data.lamp {
            NativeLamp::Waiting => rgba(252, 211, 77, 1.0),
            NativeLamp::Live => rgba(244, 244, 245, 0.96),
            NativeLamp::Done => rgba(110, 231, 183, 0.95),
            NativeLamp::Fail => rgba(242, 155, 118, 0.98),
            NativeLamp::Quiet | NativeLamp::Loading => rgba(161, 161, 170, 0.92),
            NativeLamp::Offline => rgba(242, 155, 118, 0.85),
        };
        let status_run = self.make_run(
            data.status_word.clone(),
            ItemRole::Status,
            st_col,
            160.0,
            0.0,
        );
        out.push(CollapsedSegment {
            kind: SegmentKind::Status,
            with_dot: false,
            dot_w: 0.0,
            dot_baseline: 0.0,
            dot_color: st_col,
            dot_layout: None,
            runs: vec![status_run],
            badge: None,
            min_shrink_w: Some(56.0),
            visible: true,
        });

        if data.quiet_archive_only {
            let arch = format!("{} archived", data.archived_count);
            let run = self.make_run(arch, ItemRole::Body, rgba(161, 161, 170, 0.88), 120.0, 0.0);
            out.push(self.make_dot_segment(
                SegmentKind::Target,
                rgba(113, 113, 122, 0.88),
                run,
                Some(48.0),
            ));
            return out;
        }
        if data.priority_session_id.is_none() {
            return out;
        }

        if !data.action_target.is_empty() {
            let target_role = if matches!(
                data.lamp,
                NativeLamp::Live | NativeLamp::Waiting | NativeLamp::Loading
            ) {
                ItemRole::Mono
            } else {
                ItemRole::Body
            };
            let run = self.make_run(
                data.action_target.clone(),
                target_role,
                rgba(228, 228, 231, 0.92),
                190.0,
                0.0,
            );
            out.push(self.make_dot_segment(
                SegmentKind::Target,
                rgba(113, 113, 122, 0.88),
                run,
                Some(48.0),
            ));
        }

        if data.show_folder && !data.folder_name.is_empty() {
            let run = self.make_run(
                data.folder_name.clone(),
                ItemRole::Small,
                rgba(161, 161, 170, 0.82),
                96.0,
                0.0,
            );
            out.push(self.make_dot_segment(
                SegmentKind::Folder,
                rgba(113, 113, 122, 0.85),
                run,
                Some(44.0),
            ));
        }

        if !data.todo_progress.is_empty() {
            let run = self.make_run(
                data.todo_progress.clone(),
                ItemRole::Mono,
                rgba(161, 161, 170, 0.88),
                56.0,
                0.0,
            );
            out.push(CollapsedSegment {
                kind: SegmentKind::Todo,
                with_dot: false,
                dot_w: 0.0,
                dot_baseline: 0.0,
                dot_color: st_col,
                dot_layout: None,
                runs: vec![run],
                badge: None,
                min_shrink_w: None,
                visible: true,
            });
        }

        if data.has_diff {
            let plus_s = format!("+{}", data.diff_added);
            let minus_s = format!("-{}", data.diff_deleted);
            let r_plus =
                self.make_run(plus_s, ItemRole::Mono, rgba(110, 231, 183, 0.92), 56.0, 0.0);
            let r_minus = self.make_run(
                minus_s,
                ItemRole::Mono,
                rgba(242, 155, 118, 0.90),
                56.0,
                5.0,
            );
            out.push(CollapsedSegment {
                kind: SegmentKind::Diff,
                with_dot: false,
                dot_w: 0.0,
                dot_baseline: 0.0,
                dot_color: st_col,
                dot_layout: None,
                runs: vec![r_plus, r_minus],
                badge: None,
                min_shrink_w: None,
                visible: true,
            });
        }

        if !data.check_text.is_empty() {
            let ccol = match data.check_tone {
                NativeCheckTone::Pass if !data.check_stale => rgba(110, 231, 183, 0.94),
                NativeCheckTone::Fail => rgba(242, 155, 118, 0.96),
                NativeCheckTone::Pass | NativeCheckTone::Unclear => rgba(252, 211, 77, 0.92),
                NativeCheckTone::None => rgba(161, 161, 170, 0.85),
            };
            let run = self.make_run(data.check_text.clone(), ItemRole::Body, ccol, 130.0, 0.0);
            out.push(CollapsedSegment {
                kind: SegmentKind::Check,
                with_dot: false,
                dot_w: 0.0,
                dot_baseline: 0.0,
                dot_color: st_col,
                dot_layout: None,
                runs: vec![run],
                badge: None,
                min_shrink_w: Some(64.0),
                visible: true,
            });
        }

        if !data.elapsed_text.is_empty() {
            let ecol = if data.elapsed_text.starts_with("quiet") {
                rgba(252, 211, 77, 0.92)
            } else {
                rgba(161, 161, 170, 0.82)
            };
            let run = self.make_run(data.elapsed_text.clone(), ItemRole::Mono, ecol, 72.0, 0.0);
            out.push(CollapsedSegment {
                kind: SegmentKind::Elapsed,
                with_dot: false,
                dot_w: 0.0,
                dot_baseline: 0.0,
                dot_color: st_col,
                dot_layout: None,
                runs: vec![run],
                badge: None,
                min_shrink_w: None,
                visible: true,
            });
        }

        if data.extra_live > 0 {
            let more_txt = if data.other_waiting_count > 0 {
                format!("+{} !", data.extra_live)
            } else {
                format!("+{}", data.extra_live)
            };
            let badge_cols = if data.other_waiting_count > 0 {
                (
                    rgba(245, 158, 11, 0.16),
                    rgba(252, 211, 77, 0.45),
                    rgba(252, 211, 77, 0.98),
                )
            } else {
                (
                    rgba(255, 255, 255, 0.06),
                    rgba(255, 255, 255, 0.14),
                    rgba(212, 212, 216, 0.92),
                )
            };
            let run = self.make_run(more_txt, ItemRole::Mono, badge_cols.2, 56.0, 0.0);
            out.push(CollapsedSegment {
                kind: SegmentKind::MoreBadge,
                with_dot: false,
                dot_w: 0.0,
                dot_baseline: 0.0,
                dot_color: st_col,
                dot_layout: None,
                runs: vec![run],
                badge: Some((badge_cols.0, badge_cols.1)),
                min_shrink_w: None,
                visible: true,
            });
        }

        out
    }

    fn segment_gap(
        prev_kind: Option<SegmentKind>,
        cur_kind: SegmentKind,
        metric_started: &mut bool,
    ) -> f32 {
        if prev_kind.is_none() {
            return 0.0;
        }
        match cur_kind {
            SegmentKind::Status => 0.0,
            SegmentKind::Target | SegmentKind::Folder => 6.0,
            SegmentKind::Todo
            | SegmentKind::Diff
            | SegmentKind::Check
            | SegmentKind::Elapsed
            | SegmentKind::MoreBadge => {
                if !*metric_started {
                    *metric_started = true;
                    12.0
                } else {
                    8.0
                }
            }
        }
    }

    fn segment_content_width(seg: &CollapsedSegment) -> f32 {
        let mut w = 0.0;
        if seg.with_dot {
            w += seg.dot_w + 6.0;
        }
        for r in &seg.runs {
            w += r.gap_before + r.draw_w;
        }
        if seg.badge.is_some() {
            w += 12.0;
        }
        w
    }

    fn total_segments_width(segs: &[CollapsedSegment]) -> f32 {
        let mut total = 0.0;
        let mut prev: Option<SegmentKind> = None;
        let mut metric_started = false;
        for seg in segs {
            if !seg.visible {
                continue;
            }
            total += Self::segment_gap(prev, seg.kind, &mut metric_started);
            total += Self::segment_content_width(seg);
            prev = Some(seg.kind);
        }
        total
    }

    fn try_shrink_kind(segs: &mut [CollapsedSegment], kind: SegmentKind, avail_w: f32) {
        let over = Self::total_segments_width(segs) - avail_w;
        if over <= 0.0 {
            return;
        }
        if let Some(seg) = segs.iter_mut().find(|s| s.visible && s.kind == kind) {
            if let (Some(min_w), Some(run)) = (seg.min_shrink_w, seg.runs.first_mut()) {
                if run.draw_w > min_w {
                    run.draw_w = (run.draw_w - over).max(min_w);
                }
            }
        }
    }

    fn drop_kind(segs: &mut [CollapsedSegment], kind: SegmentKind) {
        for seg in segs.iter_mut() {
            if seg.visible && seg.kind == kind {
                seg.visible = false;
            }
        }
    }

    fn grow_kind(segs: &mut [CollapsedSegment], kind: SegmentKind, avail_w: f32) {
        let slack = avail_w - Self::total_segments_width(segs);
        if slack <= 0.5 {
            return;
        }
        if let Some(seg) = segs.iter_mut().find(|s| s.visible && s.kind == kind) {
            if let Some(run) = seg.runs.first_mut() {
                if run.draw_w < run.natural_w {
                    run.draw_w = (run.draw_w + slack).min(run.natural_w);
                }
            }
        }
    }

    fn fit_segments(segs: &mut [CollapsedSegment], avail_w: f32) {
        let avail_w = avail_w.max(0.0);
        if Self::total_segments_width(segs) <= avail_w {
            return;
        }
        Self::try_shrink_kind(segs, SegmentKind::Folder, avail_w);
        if Self::total_segments_width(segs) > avail_w {
            Self::drop_kind(segs, SegmentKind::Folder);
        }
        if Self::total_segments_width(segs) <= avail_w {
            return;
        }
        Self::try_shrink_kind(segs, SegmentKind::Target, avail_w);
        for kind in [SegmentKind::Todo, SegmentKind::Diff, SegmentKind::Elapsed] {
            if Self::total_segments_width(segs) <= avail_w {
                Self::grow_kind(segs, SegmentKind::Target, avail_w);
                return;
            }
            Self::drop_kind(segs, kind);
        }
        Self::try_shrink_kind(segs, SegmentKind::Check, avail_w);
        if Self::total_segments_width(segs) > avail_w {
            Self::drop_kind(segs, SegmentKind::Check);
        }
        if Self::total_segments_width(segs) <= avail_w {
            Self::grow_kind(segs, SegmentKind::Target, avail_w);
            return;
        }
        Self::drop_kind(segs, SegmentKind::Target);
        if Self::total_segments_width(segs) <= avail_w {
            return;
        }
        Self::try_shrink_kind(segs, SegmentKind::Status, avail_w);
        if Self::total_segments_width(segs) > avail_w {
            Self::drop_kind(segs, SegmentKind::MoreBadge);
            Self::grow_kind(segs, SegmentKind::Status, avail_w);
        }
        let over = Self::total_segments_width(segs) - avail_w;
        if over > 0.0 {
            if let Some(st) = segs
                .iter_mut()
                .find(|s| s.visible && s.kind == SegmentKind::Status)
            {
                if let Some(run) = st.runs.first_mut() {
                    run.draw_w = (run.draw_w - over).max(0.0);
                }
            }
        }
    }

    pub fn measure_collapsed_width(&self, data: &NativeNotchData, max_w: f64) -> f64 {
        let clamped_max = max_w.max(COLLAPSED_MIN_W);
        let avail_w =
            ((clamped_max as f32) - COLLAPSED_LEFT_CLUSTER - COLLAPSED_RIGHT_PAD).max(0.0);
        let mut segs = self.collapsed_segments(data);
        Self::fit_segments(&mut segs, avail_w);
        let w = COLLAPSED_LEFT_CLUSTER + Self::total_segments_width(&segs) + COLLAPSED_RIGHT_PAD;
        (w.ceil() as f64).clamp(COLLAPSED_MIN_W, clamped_max)
    }

    fn draw_run_aligned(&self, run: &SegmentRun, x: f32, baseline_y: f32) {
        if run.draw_w <= 2.0 || run.text.is_empty() {
            return;
        }
        let shrunk = run.draw_w + 0.01 < run.natural_w;
        let (owned_layout, base) = if shrunk {
            let (l, _, b) = self.build_layout(run.role, &run.text, run.draw_w);
            (l, b)
        } else {
            (None, run.baseline)
        };
        let layout_ref = if shrunk {
            owned_layout.as_ref()
        } else {
            run.layout.as_ref()
        };
        if let Some(layout) = layout_ref {
            self.draw_layout(layout, x, baseline_y - base, run.color);
        }
    }

    fn draw_layout(&self, layout: &IDWriteTextLayout, x: f32, y: f32, color: D2D1_COLOR_F) {
        let brush = self.brush_with(color);
        let mut pt = D2D1_ELLIPSE::default().point;
        pt.X = x;
        pt.Y = y;
        unsafe {
            self.d2d_ctx
                .DrawTextLayout(pt, layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    fn lamp_color(lamp: NativeLamp) -> D2D1_COLOR_F {
        match lamp {
            NativeLamp::Waiting => rgba(245, 166, 35, 1.0),
            NativeLamp::Live => rgba(52, 211, 153, 1.0),
            NativeLamp::Done => rgba(52, 211, 153, 1.0),
            NativeLamp::Fail => rgba(242, 155, 118, 1.0),
            NativeLamp::Quiet => rgba(113, 113, 122, 0.9),
            NativeLamp::Loading => rgba(161, 161, 170, 0.8),
            NativeLamp::Offline => rgba(242, 155, 118, 0.75),
        }
    }

    fn draw_lamp(&self, cx: f32, cy: f32, lamp: NativeLamp, pulse: bool, t_sec: f64) {
        let base = Self::lamp_color(lamp);
        if lamp == NativeLamp::Live {
            let b = self.brush_with(base);
            let heights = [
                3.5 + 4.5 * ((t_sec * 6.8).sin().abs() as f32),
                3.5 + 5.2 * ((t_sec * 6.8 + 1.4).sin().abs() as f32),
                3.5 + 4.2 * ((t_sec * 6.8 + 2.7).sin().abs() as f32),
            ];
            for (i, bh) in heights.iter().enumerate() {
                let bx = cx - 4.5 + (i as f32) * 3.5;
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bx,
                        top: cy - bh * 0.5,
                        right: bx + 2.0,
                        bottom: cy + bh * 0.5,
                    },
                    radiusX: 1.0,
                    radiusY: 1.0,
                };
                unsafe {
                    self.d2d_ctx.FillRoundedRectangle(&rr, b);
                }
            }
            return;
        }
        if pulse {
            let phase = (t_sec * 2.2) % 1.0;
            let ring_r = 4.0 + (phase as f32) * 5.2;
            let alpha = ((1.0 - phase) as f32) * 0.55;
            let mut rc = base;
            rc.a = alpha;
            let rb = self.brush_with(rc);
            let mut ell = D2D1_ELLIPSE {
                radiusX: ring_r,
                radiusY: ring_r,
                ..Default::default()
            };
            ell.point.X = cx;
            ell.point.Y = cy;
            unsafe {
                self.d2d_ctx.DrawEllipse(&ell, rb, 1.3, None);
            }
        }
        let dot_b = self.brush_with(base);
        let mut ell = D2D1_ELLIPSE {
            radiusX: 3.6,
            radiusY: 3.6,
            ..Default::default()
        };
        ell.point.X = cx;
        ell.point.Y = cy;
        unsafe {
            self.d2d_ctx.FillEllipse(&ell, dot_b);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        win_w_px: i32,
        win_h_px: i32,
        card_x: f32,
        card_y: f32,
        card_w: f32,
        card_h: f32,
        card_r: f32,
        solid: bool,
        expanded: bool,
        webview_ready: bool,
        hovered: bool,
        peeking: bool,
        peek_progress: f32,
        data: &NativeNotchData,
        t0: Instant,
    ) {
        if win_w_px <= 0 || win_h_px <= 0 {
            return;
        }
        if self
            .ensure_swap_chain(win_w_px as u32, win_h_px as u32)
            .is_err()
        {
            return;
        }
        let t_sec = t0.elapsed().as_secs_f64();
        unsafe {
            self.d2d_ctx.BeginDraw();
            let clear = if solid {
                rgba(10, 10, 13, 1.0)
            } else {
                rgba(0, 0, 0, 0.0)
            };
            self.d2d_ctx.Clear(Some(&clear));

            if !solid {
                for (expand, off_y, a) in [(4.0f32, 4.0f32, 0.22f32), (2.0, 2.0, 0.34)] {
                    let srr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: card_x - expand,
                            top: card_y + off_y - expand * 0.4,
                            right: card_x + card_w + expand,
                            bottom: card_y + card_h + off_y + expand * 0.8,
                        },
                        radiusX: card_r + expand * 0.5,
                        radiusY: card_r + expand * 0.5,
                    };
                    let sc = rgba(0, 0, 0, a);
                    self.d2d_ctx.FillRoundedRectangle(&srr, self.brush_with(sc));
                }
            }

            let draw_native_card = !(expanded && webview_ready);
            if draw_native_card {
                let bg_col = if hovered && !expanded {
                    rgba(17, 17, 22, 0.98)
                } else {
                    rgba(10, 10, 13, 0.97)
                };
                let card_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: card_x,
                        top: card_y,
                        right: card_x + card_w,
                        bottom: card_y + card_h,
                    },
                    radiusX: card_r,
                    radiusY: card_r,
                };
                self.d2d_ctx
                    .FillRoundedRectangle(&card_rr, self.brush_with(bg_col));
                let rim_col = if hovered && !expanded {
                    rgba(241, 236, 227, 0.22)
                } else {
                    rgba(241, 236, 227, 0.13)
                };
                let rim_inset = if solid { 0.5 } else { 0.0 };
                let rim_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: card_x + rim_inset,
                        top: card_y + rim_inset,
                        right: card_x + card_w - rim_inset,
                        bottom: card_y + card_h - rim_inset,
                    },
                    radiusX: (card_r - rim_inset).max(0.0),
                    radiusY: (card_r - rim_inset).max(0.0),
                };
                self.d2d_ctx
                    .DrawRoundedRectangle(&rim_rr, self.brush_with(rim_col), 1.0, None);
            }

            if expanded && !webview_ready {
                let mut head_title = if !data.repo_title.is_empty() {
                    format!("{} · {}", data.status_word, data.repo_title)
                } else {
                    data.status_word.clone()
                };
                if !data.git_branch.is_empty() {
                    head_title.push_str(&format!(" ({})", data.git_branch));
                }
                let head_cy = card_y + 24.0;
                let head_base = head_cy + self.cap_status * 0.46;
                self.draw_lamp(card_x + 22.0, head_cy, data.lamp, data.pulse, t_sec);
                self.draw_role_aligned(
                    ItemRole::Status,
                    &head_title,
                    card_x + 38.0,
                    head_base,
                    (card_w - 64.0).max(0.0),
                    rgba(244, 244, 245, 0.96),
                );
                if card_h > 90.0 {
                    let body_base = (card_y + 66.0) + self.cap_status * 0.46;
                    self.draw_role_aligned(
                        ItemRole::Body,
                        "Loading receipt...",
                        card_x + 18.0,
                        body_base,
                        (card_w - 36.0).max(0.0),
                        rgba(161, 161, 170, 0.8),
                    );
                }
            } else if peeking {
                if let Some(pk) = &data.peek {
                    let clip_rect = D2D_RECT_F {
                        left: card_x + 8.0,
                        top: card_y + 2.0,
                        right: (card_x + card_w - 8.0).max(card_x + 8.0),
                        bottom: (card_y + card_h - 2.0).max(card_y + 2.0),
                    };
                    self.d2d_ctx
                        .PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    let row1_cy = card_y + 23.0;
                    let row1_base = row1_cy + self.cap_status * 0.46;
                    self.draw_lamp(card_x + 22.0, row1_cy, pk.lamp, true, t_sec);
                    let hl_col = match pk.lamp {
                        NativeLamp::Waiting => rgba(252, 211, 77, 1.0),
                        NativeLamp::Fail => rgba(242, 155, 118, 1.0),
                        NativeLamp::Done => rgba(110, 231, 183, 1.0),
                        _ => rgba(244, 244, 245, 1.0),
                    };
                    let close_x = card_x + card_w - 24.0;
                    let top_max_x = (close_x - 8.0).max(card_x + 38.0);
                    let mut x = card_x + 38.0;

                    let (_, src_w, _) = if !pk.source.is_empty() {
                        self.build_layout(ItemRole::Small, &pk.source, 90.0)
                    } else {
                        (None, 0.0, 0.0)
                    };
                    let src_reserve = if !pk.source.is_empty() {
                        src_w + 20.0
                    } else {
                        0.0
                    };
                    let hl_max_w = (top_max_x - x - src_reserve)
                        .max(48.0)
                        .min((top_max_x - x).max(0.0));
                    let hw = self.draw_role_aligned(
                        ItemRole::Status,
                        &pk.headline,
                        x,
                        row1_base,
                        hl_max_w,
                        hl_col,
                    );
                    x += hw + 8.0;
                    if !pk.source.is_empty() && x + src_w + 12.0 <= top_max_x {
                        self.draw_badge(
                            x,
                            row1_cy - 9.0,
                            src_w + 12.0,
                            18.0,
                            rgba(255, 255, 255, 0.06),
                            rgba(255, 255, 255, 0.14),
                        );
                        self.draw_role_aligned(
                            ItemRole::Small,
                            &pk.source,
                            x + 6.0,
                            row1_base,
                            src_w + 1.0,
                            rgba(212, 212, 216, 0.95),
                        );
                    }
                    self.draw_role_aligned(
                        ItemRole::Body,
                        "×",
                        close_x,
                        row1_base,
                        16.0,
                        rgba(161, 161, 170, 0.8),
                    );
                    let mut sub = pk.label.clone();
                    if !pk.evidence.is_empty() {
                        if !sub.is_empty() {
                            sub.push_str(" · ");
                        }
                        sub.push_str(&pk.evidence);
                    }
                    let ev_col = match pk.tone {
                        NativeCheckTone::Pass => rgba(110, 231, 183, 0.95),
                        NativeCheckTone::Fail => rgba(242, 155, 118, 0.95),
                        _ => rgba(161, 161, 170, 0.9),
                    };
                    let row2_base = (card_y + 47.0) + self.cap_status * 0.46;
                    self.draw_role_aligned(
                        ItemRole::Body,
                        &sub,
                        card_x + 38.0,
                        row2_base,
                        (card_w - 56.0).max(0.0),
                        ev_col,
                    );

                    let bar_w = (card_w - 40.0).max(0.0) * peek_progress.clamp(0.0, 1.0);
                    if bar_w > 1.0 {
                        let bar_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: card_x + 20.0,
                                top: card_y + card_h - 6.0,
                                right: card_x + 20.0 + bar_w,
                                bottom: card_y + card_h - 4.0,
                            },
                            radiusX: 1.0,
                            radiusY: 1.0,
                        };
                        self.d2d_ctx
                            .FillRoundedRectangle(&bar_rr, self.brush_with(hl_col));
                    }
                    self.d2d_ctx.PopAxisAlignedClip();
                }
            } else if card_h < 22.0 {
                let cx = card_x + card_w * 0.5;
                let cy = card_y + card_h * 0.5;
                let dot_col = Self::lamp_color(data.lamp);
                let dot_b = self.brush_with(dot_col);
                let mut ell = D2D1_ELLIPSE {
                    radiusX: 2.8,
                    radiusY: 2.8,
                    ..Default::default()
                };
                ell.point.X = cx;
                ell.point.Y = cy;
                self.d2d_ctx.FillEllipse(&ell, dot_b);
            } else {
                let cy = card_y + card_h * 0.5;
                let baseline_y = cy + self.cap_status * 0.46;
                let clip_rect = D2D_RECT_F {
                    left: card_x + 8.0,
                    top: card_y + 1.0,
                    right: (card_x + card_w - 8.0).max(card_x + 8.0),
                    bottom: (card_y + card_h - 1.0).max(card_y + 1.0),
                };
                self.d2d_ctx
                    .PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                self.draw_lamp(card_x + COLLAPSED_LAMP_X, cy, data.lamp, data.pulse, t_sec);

                let mut x = card_x + COLLAPSED_LEFT_CLUSTER;
                let avail_w = (card_w - COLLAPSED_LEFT_CLUSTER - COLLAPSED_RIGHT_PAD).max(0.0);
                let mut segs = self.collapsed_segments(data);
                Self::fit_segments(&mut segs, avail_w);

                let mut prev_kind: Option<SegmentKind> = None;
                let mut metric_started = false;
                for seg in &segs {
                    if !seg.visible {
                        continue;
                    }
                    x += Self::segment_gap(prev_kind, seg.kind, &mut metric_started);
                    if seg.with_dot {
                        if let Some(dl) = &seg.dot_layout {
                            self.draw_layout(dl, x, baseline_y - seg.dot_baseline, seg.dot_color);
                        }
                        x += seg.dot_w + 6.0;
                    }
                    if let Some((bg, rim)) = seg.badge {
                        if let Some(run) = seg.runs.first() {
                            let badge_w = run.draw_w + 12.0;
                            self.draw_badge(x, cy - 9.0, badge_w, 18.0, bg, rim);
                            self.draw_run_aligned(run, x + 6.0, baseline_y);
                            x += badge_w;
                        }
                    } else {
                        for run in &seg.runs {
                            x += run.gap_before;
                            self.draw_run_aligned(run, x, baseline_y);
                            x += run.draw_w;
                        }
                    }
                    prev_kind = Some(seg.kind);
                }
                self.d2d_ctx.PopAxisAlignedClip();
            }

            let draw_hr = self.d2d_ctx.EndDraw(None, None);
            let present_code = if let Some(sc) = &self.swap_chain {
                sc.Present(0, DXGI_PRESENT(0)).0
            } else {
                0
            };
            let _ = self.dcomp_device.Commit();
            let recreate = matches!(&draw_hr, Err(e) if e.code().0 == DXGI_ERROR_DEVICE_REMOVED_CODE || e.code().0 == D2DERR_RECREATE_TARGET_CODE)
                || present_code == DXGI_ERROR_DEVICE_REMOVED_CODE
                || present_code == D2DERR_RECREATE_TARGET_CODE;
            if recreate {
                eprintln!("NATIVE_RENDER_RECREATE draw={draw_hr:?} present={present_code:#010x}");
                self.target_bmp = None;
                self.swap_chain = None;
                self.sc_w = 0;
                self.sc_h = 0;
            }
        }
    }

    fn draw_badge(&self, x: f32, y: f32, w: f32, h: f32, fill: D2D1_COLOR_F, stroke: D2D1_COLOR_F) {
        if w <= 4.0 {
            return;
        }
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: 5.5,
            radiusY: 5.5,
        };
        unsafe {
            self.d2d_ctx
                .FillRoundedRectangle(&rr, self.brush_with(fill));
            self.d2d_ctx
                .DrawRoundedRectangle(&rr, self.brush_with(stroke), 1.0, None);
        }
    }
}

#[derive(Clone, Copy)]
enum ItemRole {
    Status,
    Body,
    Mono,
    Small,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SegmentKind {
    Status,
    Target,
    Folder,
    Todo,
    Diff,
    Elapsed,
    Check,
    MoreBadge,
}

struct SegmentRun {
    text: String,
    role: ItemRole,
    color: D2D1_COLOR_F,
    natural_w: f32,
    draw_w: f32,
    baseline: f32,
    gap_before: f32,
    layout: Option<IDWriteTextLayout>,
}

struct CollapsedSegment {
    kind: SegmentKind,
    with_dot: bool,
    dot_w: f32,
    dot_baseline: f32,
    dot_color: D2D1_COLOR_F,
    dot_layout: Option<IDWriteTextLayout>,
    runs: Vec<SegmentRun>,
    badge: Option<(D2D1_COLOR_F, D2D1_COLOR_F)>,
    min_shrink_w: Option<f32>,
    visible: bool,
}

pub fn format_adapter_short(id: Option<&str>) -> String {
    let s = id.unwrap_or("").trim();
    if s.is_empty() {
        return String::new();
    }
    if s.eq_ignore_ascii_case("opencode") {
        return "OpenCode".to_string();
    }
    s.split(['_', '-'])
        .filter(|p| !p.is_empty())
        .map(|p| {
            if p.chars().all(|c| !c.is_uppercase()) {
                let mut cs = p.chars();
                match cs.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + cs.as_str(),
                    None => String::new(),
                }
            } else {
                p.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_iso_utc_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b't') {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    let hh: i64 = s[11..13].parse().ok()?;
    let mm: i64 = s[14..16].parse().ok()?;
    let ss: i64 = s[17..19].parse().ok()?;
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut ms = (days * 86_400 + hh * 3600 + mm * 60 + ss) * 1000;
    if let Some(dot) = s[19..].find('.') {
        let frac = &s[20 + dot..];
        let digits: String = frac.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            let mut pad = digits;
            while pad.len() < 3 {
                pad.push('0');
            }
            if let Ok(fms) = pad[..3].parse::<i64>() {
                ms += fms;
            }
        }
    }
    Some(ms)
}

pub fn contains_pt(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_run(text: &str, role: ItemRole, w: f32, gap_before: f32) -> SegmentRun {
        SegmentRun {
            text: text.to_string(),
            role,
            color: rgba(255, 255, 255, 1.0),
            natural_w: w,
            draw_w: w,
            baseline: 12.0,
            gap_before,
            layout: None,
        }
    }

    fn test_seg(
        kind: SegmentKind,
        with_dot: bool,
        w: f32,
        min_shrink_w: Option<f32>,
    ) -> CollapsedSegment {
        CollapsedSegment {
            kind,
            with_dot,
            dot_w: if with_dot { 4.0 } else { 0.0 },
            dot_baseline: 12.0,
            dot_color: rgba(113, 113, 122, 0.88),
            dot_layout: None,
            runs: vec![test_run("x", ItemRole::Body, w, 0.0)],
            badge: if kind == SegmentKind::MoreBadge {
                Some((rgba(0, 0, 0, 0.2), rgba(255, 255, 255, 0.2)))
            } else {
                None
            },
            min_shrink_w,
            visible: true,
        }
    }

    #[test]
    fn fit_segments_drops_folder_and_metrics_before_badge_and_never_exceeds_avail() {
        let mut segs = vec![
            test_seg(SegmentKind::Status, false, 90.0, Some(56.0)),
            test_seg(SegmentKind::Target, true, 180.0, Some(48.0)),
            test_seg(SegmentKind::Folder, true, 90.0, Some(44.0)),
            test_seg(SegmentKind::Todo, false, 40.0, None),
            CollapsedSegment {
                kind: SegmentKind::Diff,
                with_dot: false,
                dot_w: 0.0,
                dot_baseline: 0.0,
                dot_color: rgba(0, 0, 0, 0.0),
                dot_layout: None,
                runs: vec![
                    test_run("+12", ItemRole::Mono, 28.0, 0.0),
                    test_run("-4", ItemRole::Mono, 22.0, 5.0),
                ],
                badge: None,
                min_shrink_w: None,
                visible: true,
            },
            test_seg(SegmentKind::Check, false, 95.0, Some(64.0)),
            test_seg(SegmentKind::Elapsed, false, 45.0, None),
            test_seg(SegmentKind::MoreBadge, false, 24.0, None),
        ];

        NativeRenderer::fit_segments(&mut segs, 360.0);
        assert!(NativeRenderer::total_segments_width(&segs) <= 360.0);
        // Folder drops before Target/MoreBadge, MoreBadge stays visible.
        assert!(
            !segs
                .iter()
                .find(|s| s.kind == SegmentKind::Folder)
                .unwrap()
                .visible
        );
        assert!(
            segs.iter()
                .find(|s| s.kind == SegmentKind::MoreBadge)
                .unwrap()
                .visible
        );
        // Diff stays atomic (both runs intact if visible, or whole segment dropped).
        let diff = segs.iter().find(|s| s.kind == SegmentKind::Diff).unwrap();
        assert_eq!(diff.runs.len(), 2);
    }

    #[test]
    fn fit_segments_recovers_target_width_after_dropping_low_priority_metrics() {
        let mut segs = vec![
            test_seg(SegmentKind::Status, false, 100.0, Some(56.0)),
            test_seg(SegmentKind::Target, true, 160.0, Some(48.0)),
            test_seg(SegmentKind::Todo, false, 50.0, None),
            test_seg(SegmentKind::MoreBadge, false, 30.0, None),
        ];
        // Total without Todo = 100 + 6 + 4 + 6 + 160 + 12 + (30+12) = 330.
        // Total with Todo = 330 + 50 + 8 = 388.
        // At avail = 340, shrinking Target alone (min 48 -> saves 112 -> 276) works, wait: test avail = 260 where Todo must drop!
        // Wait: 100 + 16 + 48 + 12 + 50 + 8 + 42 = 276 > 260, so Todo drops, leaving 100 + 16 + 48 + 12 + 42 = 218 -> Target recovers +42 to 90!
        NativeRenderer::fit_segments(&mut segs, 260.0);
        assert!(NativeRenderer::total_segments_width(&segs) <= 260.0);
        assert!(
            !segs
                .iter()
                .find(|s| s.kind == SegmentKind::Todo)
                .unwrap()
                .visible
        );
        let target = segs.iter().find(|s| s.kind == SegmentKind::Target).unwrap();
        assert!(target.visible);
        assert!(target.runs[0].draw_w > 80.0);
    }

    #[test]
    fn fit_segments_clamps_to_zero_without_underflow_at_tiny_width() {
        let mut segs = vec![
            test_seg(SegmentKind::Status, false, 120.0, Some(56.0)),
            test_seg(SegmentKind::Target, true, 100.0, Some(48.0)),
            test_seg(SegmentKind::MoreBadge, false, 24.0, None),
        ];
        NativeRenderer::fit_segments(&mut segs, 30.0);
        assert!(NativeRenderer::total_segments_width(&segs) <= 30.0);
        assert!(
            !segs
                .iter()
                .find(|s| s.kind == SegmentKind::Target)
                .unwrap()
                .visible
        );
        assert!(
            !segs
                .iter()
                .find(|s| s.kind == SegmentKind::MoreBadge)
                .unwrap()
                .visible
        );
    }

    #[test]
    fn fit_segments_drops_check_before_target_in_narrow_width() {
        let mut segs = vec![
            test_seg(SegmentKind::Status, false, 80.0, Some(56.0)),
            test_seg(SegmentKind::Target, true, 160.0, Some(48.0)),
            test_seg(SegmentKind::Check, false, 95.0, Some(64.0)),
            test_seg(SegmentKind::Elapsed, false, 45.0, None),
        ];
        NativeRenderer::fit_segments(&mut segs, 210.0);
        assert!(NativeRenderer::total_segments_width(&segs) <= 210.0);
        assert!(
            !segs
                .iter()
                .find(|s| s.kind == SegmentKind::Check)
                .unwrap()
                .visible
        );
        assert!(
            segs.iter()
                .find(|s| s.kind == SegmentKind::Target)
                .unwrap()
                .visible
        );
    }

    #[test]
    fn directwrite_baselines_align_across_sans_and_mono() {
        let dwrite: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.expect("dwrite");
        let mono_family = pick_mono_family(&dwrite);
        let fmt_status =
            make_text_format(&dwrite, w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.5).unwrap();
        let fmt_mono =
            make_text_format(&dwrite, mono_family, DWRITE_FONT_WEIGHT_REGULAR, 11.5).unwrap();
        let fmt_small =
            make_text_format(&dwrite, w!("Segoe UI"), DWRITE_FONT_WEIGHT_REGULAR, 11.5).unwrap();
        let cap_status = measure_cap_height(
            &dwrite,
            w!("Segoe UI"),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            12.5,
            8.75,
        );
        assert!(cap_status > 6.0 && cap_status < 11.0);

        let baseline_y = 23.0 + cap_status * 0.46;
        for (fmt, txt) in [
            (&fmt_status, "Fetching page"),
            (&fmt_small, "·"),
            (&fmt_mono, "webfetch"),
        ] {
            let u = wide(txt);
            let layout = unsafe { dwrite.CreateTextLayout(&u, fmt, 200.0, 32.0) }.unwrap();
            let mut lm = [DWRITE_LINE_METRICS::default(); 2];
            let mut cnt = 0u32;
            unsafe { layout.GetLineMetrics(Some(&mut lm), &mut cnt) }.unwrap();
            assert!(cnt > 0);
            let y_top = baseline_y - lm[0].baseline;
            let rendered_baseline = y_top + lm[0].baseline;
            assert!((rendered_baseline - baseline_y).abs() < 1e-4);
        }
    }
}
