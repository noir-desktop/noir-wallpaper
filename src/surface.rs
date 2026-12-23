//! One background layer surface per output, painted through `wl_shm`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool,
    wl_subcompositor, wl_subsurface, wl_surface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::alpha_modifier::v1::client::{
    wp_alpha_modifier_surface_v1, wp_alpha_modifier_v1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

use crate::command::context_menu_event;
use crate::fit::{self, Fit, Rgb};
use crate::geometry::{pixel_size, scale_120};
use crate::shm::{self, BufferState};

pub const NAMESPACE: &str = "noir-shell-wallpaper";
/// `BTN_RIGHT` from linux/input-event-codes.h.
const BTN_RIGHT: u32 = 0x111;
const FADE_STEP: Duration = Duration::from_millis(16);

#[derive(Debug, Clone)]
pub struct Wallpaper {
    /// `None` is a solid color wallpaper.
    pub path: Option<PathBuf>,
    pub fit: Fit,
    pub background: Rgb,
}

/// A buffer shared by every output that needs the same pixel size.
struct Shared {
    buffer: wl_buffer::WlBuffer,
    state: Arc<BufferState>,
}

type BufferCache = Vec<((u32, u32), Shared)>;

/// Buffers made during one repaint pass. The pixels are not kept: each size is
/// decoded and fitted once, uploaded once and attached to every output that needs it.
#[derive(Default)]
struct Caches {
    new: BufferCache,
    old: BufferCache,
    /// Decoded sources, so one file is decoded once per pass whatever the output sizes.
    decoded: Vec<(PathBuf, image::RgbaImage)>,
}

/// Pixel size an output needs, and whether the compositor stretches a 1x1 solid buffer.
#[derive(Clone, Copy)]
struct Target {
    pw: u32,
    ph: u32,
    stretch: bool,
}

#[derive(Clone, Copy)]
enum Side {
    New,
    Old,
}

impl Caches {
    /// Destroy buffers that were made but never attached (a pass that failed half way).
    fn finish(self) {
        for (_, s) in self.new.into_iter().chain(self.old) {
            if s.state.never_used() {
                s.buffer.destroy();
            }
        }
    }
}

struct FadeRequest {
    old: Wallpaper,
    duration: Duration,
}

/// A temporary subsurface above the root that shows the old image and fades out.
struct Fade {
    surface: wl_surface::WlSurface,
    subsurface: wl_subsurface::WlSubsurface,
    alpha: wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
    viewport: Option<wp_viewport::WpViewport>,
    started: Instant,
    duration: Duration,
}

struct Surf {
    surface: wl_surface::WlSurface,
    layer: zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    viewport: Option<wp_viewport::WpViewport>,
    fractional: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    logical: (u32, u32),
    fractional_scale: Option<u32>,
    configured: bool,
    /// Buffer size and logical size of the last paint; a repeat of the same state is skipped.
    painted: Option<(u32, u32, u32, u32)>,
    fade: Option<Fade>,
}

struct Output {
    global_name: u32,
    wl_output: wl_output::WlOutput,
    name: String,
    scale: i32,
    surf: Option<Surf>,
}

pub struct Globals {
    pub compositor: wl_compositor::WlCompositor,
    pub shm: wl_shm::WlShm,
    pub layer_shell: zwlr_layer_shell_v1::ZwlrLayerShellV1,
    pub viewporter: Option<wp_viewporter::WpViewporter>,
    pub fractional_manager: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    pub alpha_modifier: Option<wp_alpha_modifier_v1::WpAlphaModifierV1>,
    pub subcompositor: Option<wl_subcompositor::WlSubcompositor>,
}

pub struct App {
    g: Globals,
    outputs: Vec<Output>,
    current: Option<Wallpaper>,
    hidden: bool,
    last_error: Option<String>,
    pointer: Option<wl_pointer::WlPointer>,
    focus: Option<u32>,
    pointer_pos: (f64, f64),
}

impl App {
    pub fn new(globals: Globals) -> Self {
        Self {
            g: globals,
            outputs: Vec::new(),
            current: None,
            hidden: false,
            last_error: None,
            pointer: None,
            focus: None,
            pointer_pos: (0.0, 0.0),
        }
    }

    pub fn add_output(&mut self, global_name: u32, wl_output: wl_output::WlOutput) {
        self.outputs.push(Output {
            global_name,
            wl_output,
            name: String::new(),
            scale: 1,
            surf: None,
        });
    }

    fn remove_output(&mut self, global_name: u32) {
        if let Some(i) = self
            .outputs
            .iter()
            .position(|o| o.global_name == global_name)
        {
            let mut out = self.outputs.remove(i);
            destroy_surf(out.surf.take());
            if out.wl_output.version() >= 3 {
                out.wl_output.release();
            }
            if self.focus == Some(global_name) {
                self.focus = None;
            }
            log(&format!("output removed: {}", out.name));
        }
    }

    /// Show `wallpaper` on every output. With `fade_ms > 0` and the needed protocols the
    /// change cross-fades; otherwise it is instant. On a decode error the previous
    /// wallpaper stays and the error is returned.
    pub fn set(
        &mut self,
        wallpaper: Wallpaper,
        fade_ms: u64,
        qh: &QueueHandle<App>,
    ) -> Result<(), String> {
        let previous = self.current.replace(wallpaper);
        let can_fade = fade_ms > 0
            && self.g.alpha_modifier.is_some()
            && self.g.subcompositor.is_some()
            && !self.hidden;
        let request = match (&previous, can_fade) {
            (Some(old), true) => Some(FadeRequest {
                old: old.clone(),
                duration: Duration::from_millis(fade_ms),
            }),
            _ => None,
        };
        let saved: Vec<Option<(u32, u32, u32, u32)>> = self
            .outputs
            .iter()
            .map(|o| o.surf.as_ref().and_then(|s| s.painted))
            .collect();
        for out in &mut self.outputs {
            if let Some(s) = out.surf.as_mut() {
                finish_fade(s);
                s.painted = None;
            }
        }
        let mut caches = Caches::default();
        for i in 0..self.outputs.len() {
            if let Err(e) = self.paint(i, qh, &mut caches, request.as_ref()) {
                // Nothing was committed: decoding fails before the first attach.
                self.current = previous;
                for (out, p) in self.outputs.iter_mut().zip(saved) {
                    if let Some(s) = out.surf.as_mut() {
                        s.painted = p;
                    }
                }
                caches.finish();
                return Err(e);
            }
        }
        self.last_error = None;
        caches.finish();
        trim_memory();
        Ok(())
    }

    /// Destroy every surface; the wallpaper disappears (game mode).
    pub fn hide(&mut self) {
        self.hidden = true;
        for out in &mut self.outputs {
            destroy_surf(out.surf.take());
        }
        self.focus = None;
    }

    /// Recreate the surfaces; they repaint the last wallpaper when configured.
    pub fn show(&mut self, qh: &QueueHandle<App>) {
        if !self.hidden {
            return;
        }
        self.hidden = false;
        for i in 0..self.outputs.len() {
            if self.outputs[i].surf.is_none() && !self.outputs[i].name.is_empty() {
                self.create_surface(i, qh);
            }
        }
    }

    /// Time until the next fade step, `None` when nothing is fading.
    pub fn next_deadline(&self) -> Option<Duration> {
        self.outputs
            .iter()
            .any(|o| o.surf.as_ref().is_some_and(|s| s.fade.is_some()))
            .then_some(FADE_STEP)
    }

    /// Advance every running fade.
    pub fn tick(&mut self, now: Instant) {
        for out in &mut self.outputs {
            let Some(s) = out.surf.as_mut() else { continue };
            let Some(f) = s.fade.as_ref() else { continue };
            let elapsed = now.saturating_duration_since(f.started);
            if elapsed >= f.duration {
                finish_fade(s);
            } else {
                let p = elapsed.as_secs_f64() / f.duration.as_secs_f64();
                f.alpha.set_multiplier(((1.0 - p) * u32::MAX as f64) as u32);
                f.surface.commit();
            }
        }
    }

    fn create_surface(&mut self, idx: usize, qh: &QueueHandle<App>) {
        let global_name = self.outputs[idx].global_name;
        let surface = self.g.compositor.create_surface(qh, ());
        let layer = self.g.layer_shell.get_layer_surface(
            &surface,
            Some(&self.outputs[idx].wl_output),
            zwlr_layer_shell_v1::Layer::Background,
            NAMESPACE.to_string(),
            qh,
            global_name,
        );
        layer.set_anchor(
            zwlr_layer_surface_v1::Anchor::Top
                | zwlr_layer_surface_v1::Anchor::Bottom
                | zwlr_layer_surface_v1::Anchor::Left
                | zwlr_layer_surface_v1::Anchor::Right,
        );
        layer.set_exclusive_zone(-1);
        layer.set_size(0, 0);
        layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::None);
        let viewport = self
            .g
            .viewporter
            .as_ref()
            .map(|v| v.get_viewport(&surface, qh, ()));
        let fractional = self
            .g
            .fractional_manager
            .as_ref()
            .map(|m| m.get_fractional_scale(&surface, qh, global_name));
        surface.commit();
        self.outputs[idx].surf = Some(Surf {
            surface,
            layer,
            viewport,
            fractional,
            logical: (0, 0),
            fractional_scale: None,
            configured: false,
            painted: None,
            fade: None,
        });
    }

    fn paint(
        &mut self,
        idx: usize,
        qh: &QueueHandle<App>,
        caches: &mut Caches,
        fade: Option<&FadeRequest>,
    ) -> Result<(), String> {
        if self.hidden {
            return Ok(());
        }
        let Some(wallpaper) = self.current.clone() else {
            return Ok(());
        };
        let out = &self.outputs[idx];
        let Some(surf) = out.surf.as_ref().filter(|s| s.configured) else {
            return Ok(());
        };
        let (lw, lh) = surf.logical;
        if lw == 0 || lh == 0 {
            return Ok(());
        }

        let (pw, ph, buffer_scale) = if surf.viewport.is_some() {
            let (w, h) = pixel_size(lw, lh, scale_120(surf.fractional_scale, out.scale));
            (w, h, 1)
        } else {
            let s = out.scale.max(1);
            (lw * s as u32, lh * s as u32, s)
        };
        let key = (pw, ph, lw, lh);
        if surf.painted == Some(key) {
            return Ok(());
        }

        let target = Target {
            pw,
            ph,
            stretch: surf.viewport.is_some(),
        };
        let buffer = shared_buffer(&self.g.shm, qh, caches, Side::New, &wallpaper, target)?;

        // The old image goes in a temporary subsurface that fades out above the root.
        let mut new_fade = None;
        if let (Some(req), Some(sub), Some(alpha)) =
            (fade, &self.g.subcompositor, &self.g.alpha_modifier)
        {
            // A failure to rebuild the old image only skips the fade.
            if let Ok(old_buf) = shared_buffer(&self.g.shm, qh, caches, Side::Old, &req.old, target)
            {
                let surface = self.g.compositor.create_surface(qh, ());
                let subsurface = sub.get_subsurface(&surface, &surf.surface, qh, ());
                subsurface.set_position(0, 0);
                let alpha_surface = alpha.get_surface(&surface, qh, ());
                alpha_surface.set_multiplier(u32::MAX);
                let viewport = self
                    .g
                    .viewporter
                    .as_ref()
                    .filter(|_| surf.viewport.is_some())
                    .map(|v| v.get_viewport(&surface, qh, ()));
                match &viewport {
                    Some(vp) => vp.set_destination(lw as i32, lh as i32),
                    None => surface.set_buffer_scale(buffer_scale),
                }
                surface.attach(Some(&old_buf), 0, 0);
                surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
                surface.commit();
                new_fade = Some(Fade {
                    surface,
                    subsurface,
                    alpha: alpha_surface,
                    viewport,
                    started: Instant::now(),
                    duration: req.duration,
                });
            }
        }

        if let Some(vp) = &surf.viewport {
            vp.set_destination(lw as i32, lh as i32);
        } else {
            surf.surface.set_buffer_scale(buffer_scale);
        }
        surf.surface.attach(Some(&buffer), 0, 0);
        surf.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        surf.surface.commit();

        if let Some(s) = self.outputs[idx].surf.as_mut() {
            s.painted = Some(key);
            if let Some(f) = new_fade {
                // After the first (synchronized) commit the fade steps commit on their own.
                f.subsurface.set_desync();
                s.fade = Some(f);
            }
        }
        Ok(())
    }

    /// Log a paint error once per distinct message.
    fn report(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => self.last_error = None,
            Err(msg) => {
                if self.last_error.as_deref() != Some(msg.as_str()) {
                    log(&msg);
                    self.last_error = Some(msg);
                }
            }
        }
    }

    fn repaint(&mut self, idx: usize, qh: &QueueHandle<App>) {
        let mut caches = Caches::default();
        let r = self.paint(idx, qh, &mut caches, None);
        caches.finish();
        trim_memory();
        self.report(r);
    }

    fn index_of(&self, global_name: u32) -> Option<usize> {
        self.outputs
            .iter()
            .position(|o| o.global_name == global_name)
    }
}

/// The buffer for `wallpaper` at `pw` x `ph`, made once per distinct size and then
/// shared. A solid color on a compositor with `wp_viewporter` is a 1x1 buffer that
/// the compositor stretches, so it costs 4 bytes whatever the output size. The
/// returned buffer is already counted as attached once.
fn shared_buffer<D>(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<D>,
    caches: &mut Caches,
    side: Side,
    wallpaper: &Wallpaper,
    target: Target,
) -> Result<wl_buffer::WlBuffer, String>
where
    D: Dispatch<wl_shm::WlShm, ()>
        + Dispatch<wl_shm_pool::WlShmPool, ()>
        + Dispatch<wl_buffer::WlBuffer, Arc<BufferState>>
        + 'static,
{
    let (bw, bh) = if wallpaper.path.is_none() && target.stretch {
        (1, 1)
    } else {
        (target.pw, target.ph)
    };
    let cache = match side {
        Side::New => &mut caches.new,
        Side::Old => &mut caches.old,
    };
    let pos = match cache.iter().position(|(size, _)| *size == (bw, bh)) {
        Some(p) => p,
        None => {
            let pixels = match &wallpaper.path {
                None => fit::solid(wallpaper.background, bw, bh),
                Some(path) => {
                    let at = match caches.decoded.iter().position(|(p, _)| p == path) {
                        Some(at) => at,
                        None => {
                            let img = fit::decode(path).map_err(|e| e.to_string())?;
                            caches.decoded.push((path.clone(), img.into_rgba8()));
                            caches.decoded.len() - 1
                        }
                    };
                    fit::fit_rgba(
                        &caches.decoded[at].1,
                        wallpaper.fit,
                        wallpaper.background,
                        bw,
                        bh,
                    )
                }
            };
            let (buffer, state) = shm::create_buffer(shm, qh, &pixels.data, bw, bh)
                .map_err(|e| format!("cannot create buffer: {e}"))?;
            cache.push(((bw, bh), Shared { buffer, state }));
            cache.len() - 1
        }
    };
    let shared = &cache[pos].1;
    shared.state.acquire();
    Ok(shared.buffer.clone())
}

fn finish_fade(s: &mut Surf) {
    if let Some(f) = s.fade.take() {
        f.alpha.destroy();
        if let Some(v) = f.viewport {
            v.destroy();
        }
        f.subsurface.destroy();
        f.surface.destroy();
    }
}

fn destroy_surf(surf: Option<Surf>) {
    if let Some(mut s) = surf {
        finish_fade(&mut s);
        if let Some(f) = s.fractional {
            f.destroy();
        }
        if let Some(v) = s.viewport {
            v.destroy();
        }
        s.layer.destroy();
        s.surface.destroy();
    }
}

/// Pin the mmap threshold so large pixel buffers are always mapped and unmapped.
/// glibc otherwise raises the threshold after the first big free and keeps the
/// memory of later buffers in the heap.
pub fn tune_malloc() {
    // SAFETY: mallopt only sets allocator parameters; no pointers are involved.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
}

/// Hand freed heap pages back to the system after a repaint pass.
fn trim_memory() {
    // SAFETY: malloc_trim takes no pointers and is safe to call at any time.
    unsafe {
        libc::malloc_trim(0);
    }
}

pub fn log(msg: &str) {
    eprintln!("noir-wallpaper: {msg}");
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == "wl_output" => {
                let out =
                    registry.bind::<wl_output::WlOutput, _, _>(name, version.min(4), qh, name);
                state.add_output(name, out);
            }
            wl_registry::Event::GlobalRemove { name } => state.remove_output(name),
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for App {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        global_name: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let Some(idx) = state.index_of(*global_name) else {
            return;
        };
        match event {
            wl_output::Event::Name { name } => state.outputs[idx].name = name,
            wl_output::Event::Scale { factor } => state.outputs[idx].scale = factor,
            wl_output::Event::Done => {
                if state.outputs[idx].surf.is_none() {
                    log(&format!("output added: {}", state.outputs[idx].name));
                    if !state.hidden {
                        state.create_surface(idx, qh);
                    }
                } else {
                    state.repaint(idx, qh);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, u32> for App {
    fn event(
        state: &mut Self,
        layer: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        global_name: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let Some(idx) = state.index_of(*global_name) else {
            return;
        };
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                if let Some(s) = state.outputs[idx].surf.as_mut() {
                    s.logical = (width, height);
                    s.configured = true;
                }
                state.repaint(idx, qh);
            }
            zwlr_layer_surface_v1::Event::Closed => {
                destroy_surf(state.outputs[idx].surf.take());
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, u32> for App {
    fn event(
        state: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        global_name: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wp_fractional_scale_v1::Event::PreferredScale { scale } = event else {
            return;
        };
        let Some(idx) = state.index_of(*global_name) else {
            return;
        };
        if let Some(s) = state.outputs[idx].surf.as_mut() {
            if s.fractional_scale == Some(scale) {
                return;
            }
            s.fractional_scale = Some(scale);
        }
        state.repaint(idx, qh);
    }
}

impl Dispatch<wl_buffer::WlBuffer, Arc<BufferState>> for App {
    fn event(
        _: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        state: &Arc<BufferState>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // The compositor copied the pixels; once every output released the buffer, a
        // still wallpaper needs none on our side.
        if let wl_buffer::Event::Release = event
            && state.release()
        {
            buffer.destroy();
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for App {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            let has = caps.contains(wl_seat::Capability::Pointer);
            if has && state.pointer.is_none() {
                state.pointer = Some(seat.get_pointer(qh, ()));
            } else if !has {
                if let Some(p) = state.pointer.take() {
                    p.release();
                }
                state.focus = None;
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for App {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                state.focus = state
                    .outputs
                    .iter()
                    .find(|o| o.surf.as_ref().is_some_and(|s| s.surface == surface))
                    .map(|o| o.global_name);
                state.pointer_pos = (surface_x, surface_y);
            }
            wl_pointer::Event::Leave { .. } => state.focus = None,
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_pos = (surface_x, surface_y);
            }
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } if button == BTN_RIGHT => {
                if let Some(idx) = state.focus.and_then(|g| state.index_of(g)) {
                    let (x, y) = state.pointer_pos;
                    println!(
                        "{}",
                        context_menu_event(&state.outputs[idx].name, x as i32, y as i32)
                    );
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(App: wl_compositor::WlCompositor);
delegate_noop!(App: ignore wl_shm::WlShm);
delegate_noop!(App: wl_shm_pool::WlShmPool);
delegate_noop!(App: ignore wl_surface::WlSurface);
delegate_noop!(App: zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(App: wp_viewporter::WpViewporter);
delegate_noop!(App: wp_viewport::WpViewport);
delegate_noop!(App: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(App: wp_alpha_modifier_v1::WpAlphaModifierV1);
delegate_noop!(App: wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1);
delegate_noop!(App: wl_subcompositor::WlSubcompositor);
delegate_noop!(App: wl_subsurface::WlSubsurface);
