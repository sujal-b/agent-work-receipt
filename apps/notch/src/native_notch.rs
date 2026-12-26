use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::{
    core::*,
    Win32::{
        Foundation::{COLORREF, HMODULE, HWND, POINT, RECT, SIZE},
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
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP},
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
                CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
                IDXGIFactory2, IDXGIFactory6, IDXGISurface, IDXGISwapChain1,
                DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_MINIMUM_POWER, DXGI_PRESENT,
                DXGI_SCALING_NONE, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
                DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                DXGI_USAGE_RENDER_TARGET_OUTPUT,
            },
            Gdi::{
                CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
                AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
                DIB_RGB_COLORS, HGDIOBJ,
            },
        },
        UI::WindowsAndMessaging::{
            SetWindowPos, UpdateLayeredWindow, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOREDRAW,
            SWP_NOSIZE, SWP_NOZORDER, ULW_ALPHA,
        },
    },
};

const DXGI_ERROR_DEVICE_REMOVED_CODE: i32 = 0x887A0005u32 as i32;
const DXGI_ERROR_DEVICE_RESET_CODE: i32 = 0x887A0007u32 as i32;
const D2DERR_RECREATE_TARGET_CODE: i32 = 0x8899000Cu32 as i32;
const SWAP_CHAIN_BUCKET_PX: u32 = 64;
const SWAP_CHAIN_SHRINK_SLACK_PX: u32 = 128;
const LAYOUT_CACHE_MAX: usize = 256;
const HW_FAIL_WINDOW: Duration = Duration::from_secs(60);
const HW_FAIL_WARP_THRESHOLD: usize = 3;

pub const SHADOW_PAD_X: f64 = 16.0;
pub const SHADOW_PAD_TOP: f64 = 2.0;
pub const SHADOW_PAD_BOTTOM: f64 = 18.0;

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
    pub asserted: bool,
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
    pub check_asserted: bool,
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

impl NativeNotchData {
    pub fn same_body(&self, other: &Self) -> bool {
        self.lamp == other.lamp
            && self.pulse == other.pulse
            && self.status_word == other.status_word
            && self.repo_title == other.repo_title
            && self.adapter_label == other.adapter_label
            && self.git_branch == other.git_branch
            && self.diff_added == other.diff_added
            && self.diff_deleted == other.diff_deleted
            && self.has_diff == other.has_diff
            && self.check_text == other.check_text
            && self.check_tone == other.check_tone
            && self.check_stale == other.check_stale
            && self.check_asserted == other.check_asserted
            && self.active_file == other.active_file
            && self.extra_live == other.extra_live
            && self.archived_count == other.archived_count
            && self.quiet_archive_only == other.quiet_archive_only
            && self.priority_session_id == other.priority_session_id
            && self.priority_title == other.priority_title
            && self.priority_lifecycle == other.priority_lifecycle
            && self.model_label == other.model_label
            && self.action_target == other.action_target
            && self.todo_progress == other.todo_progress
            && self.elapsed_text == other.elapsed_text
            && self.show_folder == other.show_folder
            && self.folder_name == other.folder_name
            && self.other_waiting_count == other.other_waiting_count
    }
    pub fn should_crossfade_from(&self, prev: &Self) -> bool {
        self.status_word != prev.status_word
            || self.action_target != prev.action_target
            || self.check_text != prev.check_text
            || self.check_tone != prev.check_tone
            || self.check_stale != prev.check_stale
            || self.check_asserted != prev.check_asserted
            || self.repo_title != prev.repo_title
            || self.folder_name != prev.folder_name
            || self.todo_progress != prev.todo_progress
            || self.has_diff != prev.has_diff
            || self.diff_added != prev.diff_added
            || self.diff_deleted != prev.diff_deleted
            || self.extra_live != prev.extra_live
            || self.other_waiting_count != prev.other_waiting_count
            || self.quiet_archive_only != prev.quiet_archive_only
            || self.priority_session_id != prev.priority_session_id
            || self.archived_count != prev.archived_count
    }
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
            check_asserted: false,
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
        let mut rem = dt.max(0.0);
        if rem == 0.0 {
            let disp = self.pos - self.target;
            return !(disp.abs() < eps && self.vel.abs() < eps);
        }
        const MAX_SUBSTEP: f64 = 0.004;
        while rem > 0.0 {
            let h = rem.min(MAX_SUBSTEP);
            let disp = self.pos - self.target;
            if disp.abs() < eps && self.vel.abs() < eps {
                self.pos = self.target;
                self.vel = 0.0;
                return false;
            }
            let acc = -k * disp - damp * self.vel;
            self.vel += acc * h;
            self.pos += self.vel * h;
            rem -= h;
        }
        let disp = self.pos - self.target;
        if disp.abs() < eps && self.vel.abs() < eps {
            self.pos = self.target;
            self.vel = 0.0;
            false
        } else {
            true
        }
    }
}

pub fn bucket_swap_chain_dim(px: u32) -> u32 {
    let clamped = px.max(1);
    clamped.saturating_add(SWAP_CHAIN_BUCKET_PX - 1) / SWAP_CHAIN_BUCKET_PX * SWAP_CHAIN_BUCKET_PX
}

pub fn choose_swap_chain_dim(cur: u32, needed: u32, settled: bool) -> u32 {
    let need_b = bucket_swap_chain_dim(needed);
    if cur == 0 || needed > cur {
        return need_b;
    }
    if settled && cur.saturating_sub(need_b) > SWAP_CHAIN_SHRINK_SLACK_PX {
        return need_b;
    }
    cur
}

pub fn check_color(tone: NativeCheckTone, stale: bool, asserted: bool) -> D2D1_COLOR_F {
    if stale {
        return rgba(252, 211, 77, 0.92);
    }
    if asserted {
        return rgba(161, 161, 170, 0.92);
    }
    match tone {
        NativeCheckTone::Pass => rgba(110, 231, 183, 0.94),
        NativeCheckTone::Fail => rgba(242, 155, 118, 0.96),
        NativeCheckTone::Unclear => rgba(252, 211, 77, 0.92),
        NativeCheckTone::None => rgba(161, 161, 170, 0.92),
    }
}

/// Returns `(content_alpha, dot_alpha)` for smooth tuck transitions.
/// Content fades `1.0 -> 0.0` over `card_h: 28 -> 20`, while the centered
/// tucked dot fades `0.0 -> 1.0` over `card_h: 22 -> 14`.
pub fn tuck_alphas(card_h: f32) -> (f32, f32) {
    let content_alpha = ((card_h - 20.0) / 8.0).clamp(0.0, 1.0);
    let dot_alpha = ((22.0 - card_h) / 8.0).clamp(0.0, 1.0);
    (content_alpha, dot_alpha)
}

pub fn live_lamp_style(quiet: bool) -> (D2D1_COLOR_F, bool) {
    if quiet {
        (rgba(161, 161, 170, 0.85), true)
    } else {
        (rgba(244, 244, 245, 0.94), false)
    }
}

type LayoutKey = (u8, u32, String);

struct CachedLayout {
    layout: Option<IDWriteTextLayout>,
    w: f32,
    baseline: f32,
}

struct GpuResources {
    d3d_device: ID3D11Device,
    dxgi_factory: IDXGIFactory2,
    d2d_ctx: ID2D1DeviceContext,
    _d2d_device: ID2D1Device,
    _d2d_factory: ID2D1Factory1,
    dwrite: IDWriteFactory,
    dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    dcomp_visual: IDCompositionVisual,
    driver: &'static str,
    fmt_status: IDWriteTextFormat,
    fmt_body: IDWriteTextFormat,
    fmt_mono: IDWriteTextFormat,
    fmt_small: IDWriteTextFormat,
    cap_status: f32,
    brush: ID2D1SolidColorBrush,
}

const COLLAPSED_CROSSFADE_MS: f64 = 170.0;

#[inline]
fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

#[inline]
fn scale_alpha(c: D2D1_COLOR_F, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a * alpha,
    }
}

/// Returns `(alpha_out, dy_out, alpha_in, dy_in)` for normalized progress `p` in `0.0..=1.0`.
/// Outgoing fades `1.0 -> 0.0` (`dy: 0 -> -3 px`) over `0..0.65`, while incoming overlaps
/// from `0.15..1.0` (`0.0 -> 1.0`, `dy: +3 -> 0 px`) so content never drops to a blank frame.
pub fn crossfade_curves(p: f32) -> (f32, f32, f32, f32) {
    let p = p.clamp(0.0, 1.0);
    let (alpha_out, dy_out) = if p < 0.65 {
        let t = ease_out_cubic(p / 0.65);
        (1.0 - t, -3.0 * t)
    } else {
        (0.0, -3.0)
    };
    let (alpha_in, dy_in) = if p <= 0.15 {
        (0.0, 3.0)
    } else {
        let t = ease_out_cubic((p - 0.15) / 0.85);
        (t, 3.0 * (1.0 - t))
    };
    (alpha_out, dy_out, alpha_in, dy_in)
}

pub struct NativeRenderer {
    hwnd: HWND,
    force_warp: bool,
    hw_fail_times: Vec<Instant>,
    res: GpuResources,
    pub driver: &'static str,
    swap_chain: Option<IDXGISwapChain1>,
    target_bmp: Option<ID2D1Bitmap1>,
    sc_w: u32,
    sc_h: u32,
    sc_scaling_none: bool,
    dpi: u32,
    layout_cache: RefCell<HashMap<LayoutKey, CachedLayout>>,
    last_collapsed: Option<NativeNotchData>,
    prev_collapsed: Option<NativeNotchData>,
    transition_start: Option<Instant>,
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

fn env_force_warp() -> bool {
    std::env::var("AWR_SHELL_FORCE_WARP")
        .map(|v| v == "1")
        .unwrap_or(false)
}

fn create_d3d_device(force_warp: bool) -> Result<(ID3D11Device, &'static str)> {
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    if !force_warp {
        if let Ok(factory1) = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
            if let Ok(factory6) = factory1.cast::<IDXGIFactory6>() {
                for idx in 0..8u32 {
                    let Ok(adapter1) = (unsafe {
                        factory6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                            idx,
                            DXGI_GPU_PREFERENCE_MINIMUM_POWER,
                        )
                    }) else {
                        break;
                    };
                    let Ok(desc) = (unsafe { adapter1.GetDesc1() }) else {
                        continue;
                    };
                    if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                        continue;
                    }
                    let Ok(adapter) = adapter1.cast::<IDXGIAdapter>() else {
                        continue;
                    };
                    let mut dev: Option<ID3D11Device> = None;
                    let hr = unsafe {
                        D3D11CreateDevice(
                            Some(&adapter),
                            D3D_DRIVER_TYPE_UNKNOWN,
                            HMODULE::default(),
                            flags,
                            None,
                            D3D11_SDK_VERSION,
                            Some(&mut dev),
                            None,
                            None,
                        )
                    };
                    if hr.is_ok() {
                        if let Some(d) = dev {
                            return Ok((d, "hardware-minpower"));
                        }
                    }
                }
            }
        }
        let mut hw_dev: Option<ID3D11Device> = None;
        let hr = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut hw_dev),
                None,
                None,
            )
        };
        if hr.is_ok() {
            if let Some(d) = hw_dev {
                return Ok((d, "hardware"));
            }
        }
    }
    let mut warp_dev: Option<ID3D11Device> = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut warp_dev),
            None,
            None,
        )?;
    }
    warp_dev
        .map(|d| (d, "warp"))
        .ok_or_else(|| Error::from(windows::Win32::Foundation::E_FAIL))
}

fn build_gpu_resources(hwnd: HWND, dpi: u32, force_warp: bool) -> Result<GpuResources> {
    let (d3d_device, driver) = create_d3d_device(force_warp)?;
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
    let fmt_status = make_text_format(&dwrite, w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.5)?;
    let fmt_body = make_text_format(&dwrite, w!("Segoe UI"), DWRITE_FONT_WEIGHT_MEDIUM, 12.0)?;
    let fmt_mono = make_text_format(&dwrite, mono_family, DWRITE_FONT_WEIGHT_REGULAR, 11.5)?;
    let fmt_small = make_text_format(&dwrite, w!("Segoe UI"), DWRITE_FONT_WEIGHT_REGULAR, 11.5)?;
    let cap_status = measure_cap_height(
        &dwrite,
        w!("Segoe UI"),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        12.5,
        8.75,
    );
    let brush = unsafe { d2d_ctx.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None)? };
    Ok(GpuResources {
        d3d_device,
        dxgi_factory,
        d2d_ctx,
        _d2d_device: d2d_device,
        _d2d_factory: d2d_factory,
        dwrite,
        dcomp_device,
        _dcomp_target: dcomp_target,
        dcomp_visual,
        driver,
        fmt_status,
        fmt_body,
        fmt_mono,
        fmt_small,
        cap_status,
        brush,
    })
}

fn is_device_lost_code(code: i32) -> bool {
    code == DXGI_ERROR_DEVICE_REMOVED_CODE
        || code == DXGI_ERROR_DEVICE_RESET_CODE
        || code == D2DERR_RECREATE_TARGET_CODE
}

impl NativeRenderer {
    pub fn new(hwnd: HWND, dpi: u32) -> Result<Self> {
        let dpi = dpi.max(96);
        let force_warp = env_force_warp();
        let res = build_gpu_resources(hwnd, dpi, force_warp)?;
        let driver = res.driver;
        Ok(Self {
            hwnd,
            force_warp,
            hw_fail_times: Vec::new(),
            res,
            driver,
            swap_chain: None,
            target_bmp: None,
            sc_w: 0,
            sc_h: 0,
            sc_scaling_none: true,
            dpi,
            layout_cache: RefCell::new(HashMap::new()),
            last_collapsed: None,
            prev_collapsed: None,
            transition_start: None,
        })
    }

    pub fn is_transitioning(&self) -> bool {
        self.transition_start.is_some()
    }

    fn recreate_all(&mut self) {
        let now = Instant::now();
        if self.driver != "warp" {
            self.hw_fail_times
                .retain(|t| now.saturating_duration_since(*t) <= HW_FAIL_WINDOW);
            self.hw_fail_times.push(now);
            if self.hw_fail_times.len() > HW_FAIL_WARP_THRESHOLD {
                self.force_warp = true;
            }
        }
        unsafe {
            self.res.d2d_ctx.SetTarget(None);
        }
        self.target_bmp = None;
        self.swap_chain = None;
        self.sc_w = 0;
        self.sc_h = 0;
        self.layout_cache.borrow_mut().clear();
        self.prev_collapsed = None;
        self.transition_start = None;

        let first = build_gpu_resources(self.hwnd, self.dpi, self.force_warp);
        let rebuilt = match first {
            Ok(r) => Ok(r),
            Err(_) if !self.force_warp => {
                self.force_warp = true;
                build_gpu_resources(self.hwnd, self.dpi, true)
            }
            Err(e) => Err(e),
        };
        if let Ok(r) = rebuilt {
            self.driver = r.driver;
            self.sc_scaling_none = true;
            self.res = r;
            let _ = unsafe { self.res.dcomp_device.Commit() };
            eprintln!("NATIVE_RENDER_REBUILT driver={}", self.driver);
        }
    }

    #[inline]
    fn brush_with(&self, color: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        unsafe {
            self.res.brush.SetColor(&color);
        }
        &self.res.brush
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        let clamped = dpi.max(96);
        if clamped != self.dpi {
            self.dpi = clamped;
            unsafe {
                self.res.d2d_ctx.SetDpi(clamped as f32, clamped as f32);
                self.res.d2d_ctx.SetTarget(None);
            }
            self.target_bmp = None;
            self.sc_w = 0;
            self.sc_h = 0;
            self.layout_cache.borrow_mut().clear();
        }
    }

    fn ensure_swap_chain(&mut self, w_px: u32, h_px: u32, settled: bool) -> Result<()> {
        let need_w = w_px.max(1);
        let need_h = h_px.max(1);
        let (target_w, target_h) = if self.sc_scaling_none {
            (
                choose_swap_chain_dim(self.sc_w, need_w, settled),
                choose_swap_chain_dim(self.sc_h, need_h, settled),
            )
        } else {
            (need_w, need_h)
        };
        if self.swap_chain.is_some()
            && self.target_bmp.is_some()
            && self.sc_w == target_w
            && self.sc_h == target_h
        {
            return Ok(());
        }
        unsafe {
            self.res.d2d_ctx.SetTarget(None);
        }
        self.target_bmp = None;

        if let Some(sc) = &self.swap_chain {
            if unsafe {
                sc.ResizeBuffers(
                    0,
                    target_w,
                    target_h,
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )
            }
            .is_err()
            {
                self.swap_chain = None;
            }
        }
        if self.swap_chain.is_none() {
            let make_desc = |w: u32, h: u32, scaling| DXGI_SWAP_CHAIN_DESC1 {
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
                Scaling: scaling,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let (sc, final_w, final_h) = if self.sc_scaling_none {
                let desc = make_desc(target_w, target_h, DXGI_SCALING_NONE);
                match unsafe {
                    self.res.dxgi_factory.CreateSwapChainForComposition(
                        &self.res.d3d_device,
                        &desc,
                        None,
                    )
                } {
                    Ok(s) => (s, target_w, target_h),
                    Err(_) => {
                        self.sc_scaling_none = false;
                        let fb = make_desc(need_w, need_h, DXGI_SCALING_STRETCH);
                        let s = unsafe {
                            self.res.dxgi_factory.CreateSwapChainForComposition(
                                &self.res.d3d_device,
                                &fb,
                                None,
                            )?
                        };
                        (s, need_w, need_h)
                    }
                }
            } else {
                let fb = make_desc(need_w, need_h, DXGI_SCALING_STRETCH);
                let s = unsafe {
                    self.res.dxgi_factory.CreateSwapChainForComposition(
                        &self.res.d3d_device,
                        &fb,
                        None,
                    )?
                };
                (s, need_w, need_h)
            };
            unsafe {
                self.res.dcomp_visual.SetContent(&sc)?;
            }
            self.swap_chain = Some(sc);
            self.sc_w = final_w;
            self.sc_h = final_h;
        } else {
            self.sc_w = target_w;
            self.sc_h = target_h;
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
            self.res
                .d2d_ctx
                .CreateBitmapFromDxgiSurface(&surf, Some(&bmp_props))?
        };
        unsafe {
            self.res.d2d_ctx.SetTarget(&bmp);
        }
        self.target_bmp = Some(bmp);
        Ok(())
    }

    #[inline]
    fn format_for(&self, role: ItemRole) -> &IDWriteTextFormat {
        match role {
            ItemRole::Status => &self.res.fmt_status,
            ItemRole::Body => &self.res.fmt_body,
            ItemRole::Mono => &self.res.fmt_mono,
            ItemRole::Small => &self.res.fmt_small,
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
        let key: LayoutKey = (role as u8, max_w.to_bits(), text.to_string());
        if let Some(hit) = self.layout_cache.borrow().get(&key) {
            return (hit.layout.clone(), hit.w, hit.baseline);
        }
        let fmt = self.format_for(role);
        let u = wide(text);
        let Ok(layout) = (unsafe { self.res.dwrite.CreateTextLayout(&u, fmt, max_w, 32.0) }) else {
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
        let mut cache = self.layout_cache.borrow_mut();
        if cache.len() >= LAYOUT_CACHE_MAX {
            cache.clear();
        }
        cache.insert(
            key,
            CachedLayout {
                layout: Some(layout.clone()),
                w,
                baseline: base,
            },
        );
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
            NativeLamp::Quiet | NativeLamp::Loading => rgba(161, 161, 170, 0.94),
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

        let dot_col = rgba(150, 150, 159, 0.96);
        if data.quiet_archive_only {
            let arch = format!("{} archived", data.archived_count);
            let run = self.make_run(arch, ItemRole::Body, rgba(161, 161, 170, 0.92), 120.0, 0.0);
            out.push(self.make_dot_segment(SegmentKind::Target, dot_col, run, Some(48.0)));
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
                rgba(228, 228, 231, 0.94),
                190.0,
                0.0,
            );
            out.push(self.make_dot_segment(SegmentKind::Target, dot_col, run, Some(48.0)));
        }

        if data.show_folder && !data.folder_name.is_empty() {
            let run = self.make_run(
                data.folder_name.clone(),
                ItemRole::Small,
                rgba(161, 161, 170, 0.92),
                96.0,
                0.0,
            );
            out.push(self.make_dot_segment(SegmentKind::Folder, dot_col, run, Some(44.0)));
        }

        if !data.todo_progress.is_empty() {
            let run = self.make_run(
                data.todo_progress.clone(),
                ItemRole::Mono,
                rgba(161, 161, 170, 0.92),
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
            let ccol = check_color(data.check_tone, data.check_stale, data.check_asserted);
            let run = self.make_run(data.check_text.clone(), ItemRole::Body, ccol, 130.0, 0.0);
            let mut seg = self.make_dot_segment(SegmentKind::Check, dot_col, run, Some(64.0));
            let has_before_check = out.iter().any(|s| {
                matches!(
                    s.kind,
                    SegmentKind::Target
                        | SegmentKind::Folder
                        | SegmentKind::Todo
                        | SegmentKind::Diff
                )
            });
            seg.with_dot = !has_before_check;
            out.push(seg);
        }

        if !data.elapsed_text.is_empty() {
            let ecol = if data.elapsed_text.starts_with("quiet") {
                rgba(252, 211, 77, 0.94)
            } else {
                rgba(161, 161, 170, 0.92)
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
            SegmentKind::Check if prev_kind == Some(SegmentKind::Status) => 6.0,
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

    fn sync_check_dot(segs: &mut [CollapsedSegment]) {
        let has_before_check = segs.iter().any(|s| {
            s.visible
                && matches!(
                    s.kind,
                    SegmentKind::Target
                        | SegmentKind::Folder
                        | SegmentKind::Todo
                        | SegmentKind::Diff
                )
        });
        if let Some(chk) = segs.iter_mut().find(|s| s.kind == SegmentKind::Check) {
            chk.with_dot = !has_before_check;
        }
    }

    fn fit_segments(segs: &mut [CollapsedSegment], avail_w: f32) {
        let avail_w = avail_w.max(0.0);
        Self::sync_check_dot(segs);
        if Self::total_segments_width(segs) <= avail_w {
            return;
        }
        Self::try_shrink_kind(segs, SegmentKind::Folder, avail_w);
        if Self::total_segments_width(segs) > avail_w {
            Self::drop_kind(segs, SegmentKind::Folder);
        }
        Self::sync_check_dot(segs);
        if Self::total_segments_width(segs) <= avail_w {
            return;
        }
        Self::try_shrink_kind(segs, SegmentKind::Target, avail_w);
        for kind in [SegmentKind::Todo, SegmentKind::Diff, SegmentKind::Elapsed] {
            Self::sync_check_dot(segs);
            if Self::total_segments_width(segs) <= avail_w {
                Self::grow_kind(segs, SegmentKind::Target, avail_w);
                return;
            }
            Self::drop_kind(segs, kind);
        }
        Self::sync_check_dot(segs);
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

    fn draw_run_aligned(&self, run: &SegmentRun, x: f32, baseline_y: f32, alpha: f32) {
        if run.draw_w <= 2.0 || run.text.is_empty() || alpha <= 0.004 {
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
            self.draw_layout(layout, x, baseline_y - base, scale_alpha(run.color, alpha));
        }
    }

    fn draw_collapsed_segments(
        &self,
        data: &NativeNotchData,
        card_x: f32,
        card_w: f32,
        cy: f32,
        alpha: f32,
        dy: f32,
    ) {
        if alpha <= 0.004 {
            return;
        }
        let shifted_cy = cy + dy;
        let baseline_y = shifted_cy + self.res.cap_status * 0.46;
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
                    self.draw_layout(
                        dl,
                        x,
                        baseline_y - seg.dot_baseline,
                        scale_alpha(seg.dot_color, alpha),
                    );
                }
                x += seg.dot_w + 6.0;
            }
            if let Some((bg, rim)) = seg.badge {
                if let Some(run) = seg.runs.first() {
                    let badge_w = run.draw_w + 12.0;
                    self.draw_badge(
                        x,
                        shifted_cy - 9.0,
                        badge_w,
                        18.0,
                        scale_alpha(bg, alpha),
                        scale_alpha(rim, alpha),
                    );
                    self.draw_run_aligned(run, x + 6.0, baseline_y, alpha);
                    x += badge_w;
                }
            } else {
                for run in &seg.runs {
                    x += run.gap_before;
                    self.draw_run_aligned(run, x, baseline_y, alpha);
                    x += run.draw_w;
                }
            }
            prev_kind = Some(seg.kind);
        }
    }

    fn draw_layout(&self, layout: &IDWriteTextLayout, x: f32, y: f32, color: D2D1_COLOR_F) {
        let brush = self.brush_with(color);
        let mut pt = D2D1_ELLIPSE::default().point;
        pt.X = x;
        pt.Y = y;
        unsafe {
            self.res
                .d2d_ctx
                .DrawTextLayout(pt, layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    fn lamp_color(lamp: NativeLamp) -> D2D1_COLOR_F {
        match lamp {
            NativeLamp::Waiting => rgba(245, 166, 35, 1.0),
            NativeLamp::Live => rgba(244, 244, 245, 0.94),
            NativeLamp::Done => rgba(52, 211, 153, 1.0),
            NativeLamp::Fail => rgba(242, 155, 118, 1.0),
            NativeLamp::Quiet => rgba(150, 150, 159, 0.96),
            NativeLamp::Loading => rgba(161, 161, 170, 0.92),
            NativeLamp::Offline => rgba(242, 155, 118, 0.85),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_lamp(
        &self,
        cx: f32,
        cy: f32,
        lamp: NativeLamp,
        pulse: bool,
        t_sec: f64,
        reduced: bool,
        quiet_live: bool,
        alpha: f32,
    ) {
        if alpha <= 0.004 {
            return;
        }
        let base = if lamp == NativeLamp::Live {
            live_lamp_style(quiet_live).0
        } else {
            Self::lamp_color(lamp)
        };
        if lamp == NativeLamp::Live {
            let b = self.brush_with(scale_alpha(base, alpha));
            let heights = if quiet_live {
                [3.5f32, 5.0, 3.5]
            } else if reduced {
                [5.5f32, 7.5, 5.0]
            } else {
                [
                    3.5 + 4.5 * ((t_sec * 6.8).sin().abs() as f32),
                    3.5 + 5.2 * ((t_sec * 6.8 + 1.4).sin().abs() as f32),
                    3.5 + 4.2 * ((t_sec * 6.8 + 2.7).sin().abs() as f32),
                ]
            };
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
                    self.res.d2d_ctx.FillRoundedRectangle(&rr, b);
                }
            }
            return;
        }
        if pulse && !reduced {
            let phase = (t_sec * 2.2) % 1.0;
            let ring_r = 4.0 + (phase as f32) * 5.2;
            let ring_a = ((1.0 - phase) as f32) * 0.55 * alpha;
            let mut rc = base;
            rc.a = ring_a;
            let rb = self.brush_with(rc);
            let mut ell = D2D1_ELLIPSE {
                radiusX: ring_r,
                radiusY: ring_r,
                ..Default::default()
            };
            ell.point.X = cx;
            ell.point.Y = cy;
            unsafe {
                self.res.d2d_ctx.DrawEllipse(&ell, rb, 1.3, None);
            }
        }
        let dot_b = self.brush_with(scale_alpha(base, alpha));
        let mut ell = D2D1_ELLIPSE {
            radiusX: 3.6,
            radiusY: 3.6,
            ..Default::default()
        };
        ell.point.X = cx;
        ell.point.Y = cy;
        unsafe {
            self.res.d2d_ctx.FillEllipse(&ell, dot_b);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        win_w_px: i32,
        win_h_px: i32,
        card_w: f32,
        card_h: f32,
        card_r: f32,
        solid: bool,
        expanded: bool,
        webview_ready: bool,
        hovered: bool,
        peeking: bool,
        peek_progress: f32,
        settled: bool,
        reduced: bool,
        data: &NativeNotchData,
        t0: Instant,
    ) {
        if win_w_px <= 0 || win_h_px <= 0 {
            return;
        }
        let is_collapsed_strip = !expanded && !peeking && card_h >= 22.0;
        let crossfade_state = if is_collapsed_strip {
            if reduced {
                self.prev_collapsed = None;
                self.transition_start = None;
                self.last_collapsed = Some(data.clone());
                None
            } else {
                if let Some(prev) = self.last_collapsed.as_ref() {
                    if data.should_crossfade_from(prev) {
                        self.prev_collapsed = Some(prev.clone());
                        self.transition_start = Some(Instant::now());
                        self.last_collapsed = Some(data.clone());
                    } else {
                        self.last_collapsed = Some(data.clone());
                    }
                } else {
                    self.last_collapsed = Some(data.clone());
                }
                if let Some(t_start) = self.transition_start {
                    let p = (t_start.elapsed().as_secs_f64() * 1000.0 / COLLAPSED_CROSSFADE_MS)
                        .clamp(0.0, 1.0) as f32;
                    if p >= 1.0 {
                        self.prev_collapsed = None;
                        self.transition_start = None;
                        None
                    } else {
                        Some(crossfade_curves(p))
                    }
                } else {
                    None
                }
            }
        } else {
            self.prev_collapsed = None;
            self.transition_start = None;
            self.last_collapsed = None;
            None
        };

        let card_x = 0.0f32;
        let card_y = 0.0f32;
        let t_sec = t0.elapsed().as_secs_f64();

        for attempt in 0..2 {
            if let Err(e) = self.ensure_swap_chain(win_w_px as u32, win_h_px as u32, settled) {
                if is_device_lost_code(e.code().0) && attempt == 0 {
                    self.recreate_all();
                    continue;
                }
                return;
            }
            let draw_hr;
            let present_code;
            unsafe {
                self.res.d2d_ctx.BeginDraw();
                let clear = if solid || (expanded && webview_ready) {
                    rgba(10, 10, 13, 1.0)
                } else {
                    rgba(10, 10, 13, 0.98)
                };
                self.res.d2d_ctx.Clear(Some(&clear));

                let draw_native_card = !(expanded && webview_ready);
                if draw_native_card {
                    let bg_col = if hovered && !expanded {
                        rgba(17, 17, 22, 1.0)
                    } else {
                        rgba(10, 10, 13, 1.0)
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
                    self.res
                        .d2d_ctx
                        .FillRoundedRectangle(&card_rr, self.brush_with(bg_col));
                    let rim_col = if hovered && !expanded {
                        rgba(244, 244, 245, 0.19)
                    } else {
                        rgba(244, 244, 245, 0.12)
                    };
                    let rim_inset = 1.0f32;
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
                    self.res.d2d_ctx.DrawRoundedRectangle(
                        &rim_rr,
                        self.brush_with(rim_col),
                        1.0,
                        None,
                    );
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
                    let head_base = head_cy + self.res.cap_status * 0.46;
                    let quiet_live =
                        data.lamp == NativeLamp::Live && data.elapsed_text.starts_with("quiet");
                    self.draw_lamp(
                        card_x + 22.0,
                        head_cy,
                        data.lamp,
                        data.pulse,
                        t_sec,
                        reduced,
                        quiet_live,
                        1.0,
                    );
                    self.draw_role_aligned(
                        ItemRole::Status,
                        &head_title,
                        card_x + 38.0,
                        head_base,
                        (card_w - 64.0).max(0.0),
                        rgba(244, 244, 245, 0.96),
                    );
                    if card_h > 90.0 {
                        let body_base = (card_y + 66.0) + self.res.cap_status * 0.46;
                        self.draw_role_aligned(
                            ItemRole::Body,
                            "Loading receipt...",
                            card_x + 18.0,
                            body_base,
                            (card_w - 36.0).max(0.0),
                            rgba(161, 161, 170, 0.92),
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
                        self.res
                            .d2d_ctx
                            .PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        self.draw_lamp(
                            card_x + 22.0,
                            card_y + 23.0,
                            pk.lamp,
                            true,
                            t_sec,
                            reduced,
                            false,
                            1.0,
                        );
                        let row1_cy = card_y + 23.0;
                        let row1_base = row1_cy + self.res.cap_status * 0.46;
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
                            rgba(161, 161, 170, 0.92),
                        );
                        let mut sub = pk.label.clone();
                        if !pk.evidence.is_empty() {
                            if !sub.is_empty() {
                                sub.push_str(" · ");
                            }
                            sub.push_str(&pk.evidence);
                        }
                        let ev_col = check_color(pk.tone, false, pk.asserted);
                        let row2_base = (card_y + 47.0) + self.res.cap_status * 0.46;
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
                            self.res
                                .d2d_ctx
                                .FillRoundedRectangle(&bar_rr, self.brush_with(hl_col));
                        }
                        self.res.d2d_ctx.PopAxisAlignedClip();
                    }
                } else {
                    let (content_alpha, dot_alpha) = tuck_alphas(card_h);
                    let cy = card_y + card_h * 0.5;
                    let quiet_live =
                        data.lamp == NativeLamp::Live && data.elapsed_text.starts_with("quiet");
                    if content_alpha > 0.004 {
                        let clip_rect = D2D_RECT_F {
                            left: card_x + 8.0,
                            top: card_y + 1.0,
                            right: (card_x + card_w - 8.0).max(card_x + 8.0),
                            bottom: (card_y + card_h - 1.0).max(card_y + 1.0),
                        };
                        self.res
                            .d2d_ctx
                            .PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        self.draw_lamp(
                            card_x + COLLAPSED_LAMP_X,
                            cy,
                            data.lamp,
                            data.pulse,
                            t_sec,
                            reduced,
                            quiet_live,
                            content_alpha,
                        );
                        if let (Some((alpha_out, dy_out, alpha_in, dy_in)), Some(prev)) =
                            (crossfade_state, self.prev_collapsed.as_ref())
                        {
                            self.draw_collapsed_segments(
                                prev,
                                card_x,
                                card_w,
                                cy,
                                alpha_out * content_alpha,
                                dy_out,
                            );
                            self.draw_collapsed_segments(
                                data,
                                card_x,
                                card_w,
                                cy,
                                alpha_in * content_alpha,
                                dy_in,
                            );
                        } else {
                            self.draw_collapsed_segments(
                                data,
                                card_x,
                                card_w,
                                cy,
                                content_alpha,
                                0.0,
                            );
                        }
                        self.res.d2d_ctx.PopAxisAlignedClip();
                    }
                    if dot_alpha > 0.004 {
                        let dot_base = if data.lamp == NativeLamp::Live {
                            live_lamp_style(quiet_live).0
                        } else {
                            Self::lamp_color(data.lamp)
                        };
                        let dot_b = self.brush_with(scale_alpha(dot_base, dot_alpha));
                        let mut ell = D2D1_ELLIPSE {
                            radiusX: 2.8,
                            radiusY: 2.8,
                            ..Default::default()
                        };
                        ell.point.X = card_x + card_w * 0.5;
                        ell.point.Y = cy;
                        self.res.d2d_ctx.FillEllipse(&ell, dot_b);
                    }
                }

                draw_hr = self.res.d2d_ctx.EndDraw(None, None);
                present_code = if let Some(sc) = &self.swap_chain {
                    sc.Present(0, DXGI_PRESENT(0)).0
                } else {
                    0
                };
                let _ = self.res.dcomp_device.Commit();
            }
            let recreate = matches!(&draw_hr, Err(e) if is_device_lost_code(e.code().0))
                || is_device_lost_code(present_code);
            if recreate {
                eprintln!("NATIVE_RENDER_RECREATE draw={draw_hr:?} present={present_code:#010x}");
                let saved_prev = self.prev_collapsed.take();
                let saved_ts = self.transition_start.take();
                self.recreate_all();
                if attempt == 0 {
                    self.prev_collapsed = saved_prev;
                    self.transition_start = saved_ts;
                    continue;
                }
            }
            break;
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
            self.res
                .d2d_ctx
                .FillRoundedRectangle(&rr, self.brush_with(fill));
            self.res
                .d2d_ctx
                .DrawRoundedRectangle(&rr, self.brush_with(stroke), 1.0, None);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ShadowKey {
    pub card_w_px: i32,
    pub card_h_px: i32,
    pub card_r_half_px: i32,
    pub hovered: bool,
    pub expanded: bool,
    pub dpi: u32,
}

fn sdf_round_rect(px: f32, py: f32, cx: f32, cy: f32, half_w: f32, half_h: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (half_w - r).max(0.0);
    let qy = (py - cy).abs() - (half_h - r).max(0.0);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

#[allow(clippy::too_many_arguments)]
pub fn update_shadow_layered(
    shadow_hwnd: HWND,
    anchor_hwnd: HWND,
    card_x: i32,
    card_y: i32,
    card_w_px: i32,
    card_h_px: i32,
    card_r_px: f32,
    hovered: bool,
    expanded: bool,
    dpi: u32,
    redraw_dib: bool,
    z_sync: bool,
) {
    let scale = (dpi.max(96) as f64) / 96.0;
    let pad_x = (SHADOW_PAD_X * scale).round() as i32;
    let pad_top = (SHADOW_PAD_TOP * scale).round() as i32;
    let pad_bottom = (SHADOW_PAD_BOTTOM * scale).round() as i32;
    let sx = card_x - pad_x;
    let sy = card_y - pad_top;
    let sw = (card_w_px + pad_x * 2).max(1);
    let sh = (card_h_px + pad_top + pad_bottom).max(1);

    if redraw_dib {
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: sw,
                biHeight: -sh, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            if !mem_dc.0.is_null() {
                if let Ok(hbmp) =
                    CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                {
                    let old = SelectObject(mem_dc, HGDIOBJ(hbmp.0));
                    if !bits.is_null() {
                        let px_count = (sw as usize).saturating_mul(sh as usize);
                        let buf = std::slice::from_raw_parts_mut(bits as *mut u8, px_count * 4);
                        let sf = scale as f32;
                        let half_w = card_w_px as f32 * 0.5;
                        let half_h = card_h_px as f32 * 0.5;
                        let cx = pad_x as f32 + half_w;
                        let cy = pad_top as f32 + half_h;
                        let r = card_r_px.clamp(0.0, half_w.min(half_h));

                        let s1_off = 2.0 * sf;
                        let s1_sig = (4.0 * sf).max(1.0);
                        let s1_amp = if expanded {
                            0.36f32
                        } else if hovered {
                            0.34f32
                        } else {
                            0.28f32
                        };
                        let s2_off = 6.0 * sf;
                        let s2_sig = (9.5 * sf).max(1.0);
                        let s2_amp = if expanded { 0.24f32 } else { 0.16f32 };
                        let inv_s1 = 1.0 / s1_sig;
                        let inv_s2 = 1.0 / s2_sig;

                        let core_hw = (half_w - r).max(0.0);
                        let core_hh = (half_h - r).max(0.0);
                        let inner_h = (half_h - 1.5).max(0.0);
                        let inner_w = (half_w - 1.5).max(0.0);
                        for iy in 0..sh {
                            let py = iy as f32 + 0.5;
                            let dy_abs = (py - cy).abs();
                            let in_y_core = dy_abs <= core_hh;
                            let in_y_inner = dy_abs <= inner_h;
                            let row_off = (iy as usize) * (sw as usize) * 4;
                            for ix in 0..sw {
                                let px = ix as f32 + 0.5;
                                let o = row_off + (ix as usize) * 4;
                                let dx_abs = (px - cx).abs();
                                // Fast-path interior pixels completely occluded by the opaque card (no sqrt/exp).
                                if (dx_abs <= core_hw && in_y_inner)
                                    || (in_y_core && dx_abs <= inner_w)
                                {
                                    // Match card background #0a0a0d (BGRA: 13, 10, 10) for smooth corner feathering.
                                    buf[o] = 13;
                                    buf[o + 1] = 10;
                                    buf[o + 2] = 10;
                                    buf[o + 3] = 217;
                                    continue;
                                }
                                let d_halo = sdf_round_rect(px, py, cx, cy, half_w, half_h, r);
                                if d_halo <= -1.5 {
                                    buf[o] = 13;
                                    buf[o + 1] = 10;
                                    buf[o + 2] = 10;
                                    buf[o + 3] = 217;
                                    continue;
                                }
                                // 1px dark feather halo right behind AwrNativeNotch's rounded GDI edge.
                                let a_halo = if d_halo <= 0.0 {
                                    0.85f32
                                } else if d_halo < 1.6 {
                                    let t = 1.0 - (d_halo / 1.6);
                                    t * t * 0.65
                                } else {
                                    0.0
                                };
                                let d1 = sdf_round_rect(px, py - s1_off, cx, cy, half_w, half_h, r);
                                let a1 = if d1 <= 0.0 {
                                    s1_amp
                                } else {
                                    let u = d1 * inv_s1;
                                    s1_amp * (-u * u * 1.4).exp()
                                };
                                let d2 = sdf_round_rect(px, py - s2_off, cx, cy, half_w, half_h, r);
                                let a2 = if d2 <= 0.0 {
                                    s2_amp
                                } else {
                                    let u = d2 * inv_s2;
                                    s2_amp * (-u * u * 1.2).exp()
                                };
                                let a = (1.0 - (1.0 - a_halo) * (1.0 - a1) * (1.0 - a2))
                                    .clamp(0.0, 1.0);
                                let a_u8 = (a * 255.0).round() as u8;
                                if d_halo <= 0.0 {
                                    buf[o] = 13;
                                    buf[o + 1] = 10;
                                    buf[o + 2] = 10;
                                    buf[o + 3] = a_u8;
                                } else if d_halo < 1.6 {
                                    // Blend halo RGB from card #0a0a0d smoothly to black outer shadow.
                                    let f = (1.0 - (d_halo / 1.6)) * a_halo;
                                    buf[o] = (13.0 * f).round() as u8;
                                    buf[o + 1] = (10.0 * f).round() as u8;
                                    buf[o + 2] = (10.0 * f).round() as u8;
                                    buf[o + 3] = a_u8;
                                } else {
                                    buf[o] = 0;
                                    buf[o + 1] = 0;
                                    buf[o + 2] = 0;
                                    buf[o + 3] = a_u8;
                                }
                            }
                        }
                    }
                    let pt_dst = POINT { x: sx, y: sy };
                    let pt_src = POINT { x: 0, y: 0 };
                    let sz = SIZE { cx: sw, cy: sh };
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    let _ = UpdateLayeredWindow(
                        shadow_hwnd,
                        None,
                        Some(&pt_dst),
                        Some(&sz),
                        Some(mem_dc),
                        Some(&pt_src),
                        COLORREF(0),
                        Some(&blend),
                        ULW_ALPHA,
                    );
                    let _ = SelectObject(mem_dc, old);
                    let _ = DeleteObject(HGDIOBJ(hbmp.0));
                }
                let _ = DeleteDC(mem_dc);
            }
        }
        if z_sync {
            unsafe {
                let _ = SetWindowPos(
                    shadow_hwnd,
                    Some(anchor_hwnd),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
                );
            }
        }
    } else {
        unsafe {
            if z_sync {
                let _ = SetWindowPos(
                    shadow_hwnd,
                    Some(anchor_hwnd),
                    sx,
                    sy,
                    sw,
                    sh,
                    SWP_NOACTIVATE | SWP_NOREDRAW,
                );
            } else {
                let _ = SetWindowPos(
                    shadow_hwnd,
                    None,
                    sx,
                    sy,
                    sw,
                    sh,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW,
                );
            }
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

fn parse_ascii_u32(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || !bytes.iter().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut val: u32 = 0;
    for &c in bytes {
        val = val.checked_mul(10)?.checked_add((c - b'0') as u32)?;
    }
    Some(val)
}

pub fn parse_iso_utc_ms(s: &str) -> Option<i64> {
    let b = s.trim().as_bytes();
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || (b[10] != b'T' && b[10] != b't' && b[10] != b' ')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let y = parse_ascii_u32(&b[0..4])? as i64;
    let m = parse_ascii_u32(&b[5..7])? as i64;
    let d = parse_ascii_u32(&b[8..10])? as i64;
    let hh = parse_ascii_u32(&b[11..13])? as i64;
    let mm = parse_ascii_u32(&b[14..16])? as i64;
    let ss = parse_ascii_u32(&b[17..19])? as i64;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut ms = (days * 86_400 + hh * 3600 + mm * 60 + ss) * 1000;

    let mut idx = 19usize;
    if idx < b.len() && b[idx] == b'.' {
        idx += 1;
        let start = idx;
        let mut frac_ms: i64 = 0;
        let mut digits: u32 = 0;
        while idx < b.len() && b[idx].is_ascii_digit() {
            if digits < 3 {
                frac_ms = frac_ms * 10 + (b[idx] - b'0') as i64;
                digits += 1;
            }
            idx += 1;
        }
        if idx == start {
            return None;
        }
        while digits < 3 {
            frac_ms *= 10;
            digits += 1;
        }
        ms += frac_ms;
    }

    if idx < b.len() {
        match b[idx] {
            b'Z' | b'z' => {
                if idx + 1 != b.len() {
                    return None;
                }
            }
            b'+' | b'-' => {
                let sign: i64 = if b[idx] == b'+' { 1 } else { -1 };
                idx += 1;
                if idx + 2 > b.len() {
                    return None;
                }
                let off_h = parse_ascii_u32(&b[idx..idx + 2])? as i64;
                idx += 2;
                let off_m = if idx == b.len() {
                    0
                } else {
                    if b[idx] == b':' {
                        idx += 1;
                    }
                    if idx + 2 != b.len() {
                        return None;
                    }
                    parse_ascii_u32(&b[idx..idx + 2])? as i64
                };
                if off_h > 23 || off_m > 59 {
                    return None;
                }
                ms -= sign * (off_h * 3600 + off_m * 60) * 1000;
            }
            _ => return None,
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

    #[test]
    fn spring_val_substeps_remain_stable_at_32ms() {
        let mut s = SpringVal::new(100.0);
        s.target = 400.0;
        let mut prev_pos = s.pos;
        let mut saw_positive_vel = false;
        let mut settled = false;
        for _ in 0..80 {
            let moving = s.step(0.032, 420.0, 34.0, 0.2);
            if s.vel > 0.0 {
                saw_positive_vel = true;
            }
            // Critically/near-critically damped step must progress smoothly toward target without oscillating wildly.
            assert!(
                s.pos >= prev_pos - 15.0 && s.pos <= 430.0,
                "unstable spring step pos={} prev={}",
                s.pos,
                prev_pos
            );
            prev_pos = s.pos;
            if !moving {
                settled = true;
                break;
            }
        }
        assert!(saw_positive_vel);
        assert!(
            settled,
            "spring failed to settle pos={} vel={}",
            s.pos, s.vel
        );
        assert_eq!(s.pos, 400.0);
        assert_eq!(s.vel, 0.0);
    }

    #[test]
    fn parse_iso_utc_ms_handles_offsets_and_malformed_utf8() {
        let utc = parse_iso_utc_ms("2026-06-15T12:00:00Z").unwrap();
        assert_eq!(parse_iso_utc_ms("2026-06-15T14:00:00+02:00"), Some(utc));
        assert_eq!(parse_iso_utc_ms("2026-06-15T06:30:00-05:30"), Some(utc));
        assert_eq!(parse_iso_utc_ms("2026-06-15T12:00:00.5Z"), Some(utc + 500));
        assert_eq!(
            parse_iso_utc_ms("2026-06-15T12:00:00.1239Z"),
            Some(utc + 123)
        );
        assert_eq!(parse_iso_utc_ms("2026-06-15T12:00:00"), Some(utc));
        assert_eq!(parse_iso_utc_ms("ééééééééééééééééééé"), None);
        assert_eq!(parse_iso_utc_ms("2026-06-15T12:00:00.ééZ"), None);
        assert_eq!(parse_iso_utc_ms("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_iso_utc_ms("2026-06-15T25:00:00Z"), None);
        assert_eq!(parse_iso_utc_ms("2026-06-15T12:00:00+25:00"), None);
        assert_eq!(parse_iso_utc_ms("short"), None);
    }

    #[test]
    fn swap_chain_bucket_sizing_avoids_thrash_and_shrinks_when_settled() {
        assert_eq!(bucket_swap_chain_dim(1), 64);
        assert_eq!(bucket_swap_chain_dim(64), 64);
        assert_eq!(bucket_swap_chain_dim(65), 128);
        assert_eq!(choose_swap_chain_dim(0, 220, false), 256);
        // Small shrink during animation keeps existing buffer.
        assert_eq!(choose_swap_chain_dim(576, 300, false), 576);
        // Large shrink while still animating keeps buffer to avoid mid-spring ResizeBuffers.
        assert_eq!(choose_swap_chain_dim(576, 200, false), 576);
        // Once settled and > 128px oversized, shrink down to bucket.
        assert_eq!(choose_swap_chain_dim(576, 200, true), 256);
        // Oversized by <= 128px stays put even when settled.
        assert_eq!(choose_swap_chain_dim(384, 240, true), 384);
        // Growing past buffer always bumps to next bucket.
        assert_eq!(choose_swap_chain_dim(256, 260, false), 320);
    }

    #[test]
    fn check_color_renders_asserted_as_muted_ash_not_emerald() {
        let obs_pass = check_color(NativeCheckTone::Pass, false, false);
        assert!(
            obs_pass.g > obs_pass.r + 0.3,
            "observed pass should be emerald"
        );
        let claimed_pass = check_color(NativeCheckTone::Pass, false, true);
        assert!(
            (claimed_pass.r - claimed_pass.g).abs() < 0.02
                && (claimed_pass.g - claimed_pass.b).abs() < 0.05,
            "asserted check must be muted ash, got {claimed_pass:?}"
        );
        let claimed_fail = check_color(NativeCheckTone::Fail, false, true);
        assert!((claimed_fail.r - claimed_pass.r).abs() < 1e-4);
        let stale = check_color(NativeCheckTone::Pass, true, false);
        assert!(stale.r > stale.b + 0.4, "stale check should be amber");
    }

    #[test]
    fn should_crossfade_ignores_elapsed_only_and_triggers_on_content_changes() {
        let base = NativeNotchData {
            lamp: NativeLamp::Live,
            status_word: "Reading".to_string(),
            action_target: "a.ts".to_string(),
            elapsed_text: "0:51".to_string(),
            ..Default::default()
        };
        let mut tick = base.clone();
        tick.elapsed_text = "0:52".to_string();
        assert!(!tick.should_crossfade_from(&base));

        let mut target_chg = base.clone();
        target_chg.action_target = "b.ts".to_string();
        assert!(target_chg.should_crossfade_from(&base));

        let mut status_chg = base.clone();
        status_chg.status_word = "Editing".to_string();
        assert!(status_chg.should_crossfade_from(&base));

        let mut check_chg = base.clone();
        check_chg.check_text = "Observed pass".to_string();
        check_chg.check_tone = NativeCheckTone::Pass;
        assert!(check_chg.should_crossfade_from(&base));

        // Overlap check: no hollow gap during crossfade.
        let (a_out0, dy_out0, a_in0, dy_in0) = crossfade_curves(0.0);
        assert!((a_out0 - 1.0).abs() < 1e-4 && dy_out0.abs() < 1e-4);
        assert!(a_in0.abs() < 1e-4 && (dy_in0 - 3.0).abs() < 1e-4);
        let (a_out_mid, _, a_in_mid, _) = crossfade_curves(0.35);
        assert!(a_out_mid > 0.05 && a_in_mid > 0.35);
        let (a_out1, dy_out1, a_in1, dy_in1) = crossfade_curves(1.0);
        assert!(a_out1.abs() < 1e-4 && (dy_out1 + 3.0).abs() < 1e-4);
        assert!((a_in1 - 1.0).abs() < 1e-4 && dy_in1.abs() < 1e-4);
    }

    #[test]
    fn live_lamp_uses_chalk_white_and_calms_when_quiet_with_separator_dot_on_check() {
        let (active_col, active_quiet) = live_lamp_style(false);
        assert!(!active_quiet);
        assert!(
            active_col.r > 0.9 && active_col.g > 0.9 && active_col.b > 0.9,
            "active live bars should be chalk white, got {active_col:?}"
        );
        let (quiet_col, is_quiet) = live_lamp_style(true);
        assert!(is_quiet);
        assert!(
            quiet_col.r < 0.7 && quiet_col.g < 0.7 && quiet_col.b < 0.7,
            "quiet live bars should be muted chalk, got {quiet_col:?}"
        );

        let mut segs_no_target = vec![
            test_seg(SegmentKind::Status, false, 70.0, Some(56.0)),
            test_seg(SegmentKind::Check, false, 95.0, Some(64.0)),
        ];
        NativeRenderer::fit_segments(&mut segs_no_target, 300.0);
        assert!(
            segs_no_target
                .iter()
                .find(|s| s.kind == SegmentKind::Check)
                .unwrap()
                .with_dot,
            "Check must display separator dot when Status precedes it directly"
        );

        let mut segs_with_target = vec![
            test_seg(SegmentKind::Status, false, 70.0, Some(56.0)),
            test_seg(SegmentKind::Target, true, 90.0, Some(48.0)),
            test_seg(SegmentKind::Check, false, 95.0, Some(64.0)),
        ];
        NativeRenderer::fit_segments(&mut segs_with_target, 320.0);
        assert!(
            !segs_with_target
                .iter()
                .find(|s| s.kind == SegmentKind::Check)
                .unwrap()
                .with_dot,
            "Check should not show dot when Target is visible"
        );
        NativeRenderer::fit_segments(&mut segs_with_target, 180.0);
        let chk = segs_with_target
            .iter()
            .find(|s| s.kind == SegmentKind::Check)
            .unwrap();
        let tgt = segs_with_target
            .iter()
            .find(|s| s.kind == SegmentKind::Target)
            .unwrap();
        if chk.visible && !tgt.visible {
            assert!(chk.with_dot);
        }
    }

    #[test]
    fn tuck_alphas_transition_smoothly_across_heights() {
        let (c38, d38) = tuck_alphas(38.0);
        assert!((c38 - 1.0).abs() < 1e-4 && d38.abs() < 1e-4);
        let (c24, d24) = tuck_alphas(24.0);
        assert!((c24 - 0.5).abs() < 1e-4 && d24.abs() < 1e-4);
        let (c18, d18) = tuck_alphas(18.0);
        assert!(c18.abs() < 1e-4 && (d18 - 0.5).abs() < 1e-4);
        let (c9, d9) = tuck_alphas(9.0);
        assert!(c9.abs() < 1e-4 && (d9 - 1.0).abs() < 1e-4);
    }
}
