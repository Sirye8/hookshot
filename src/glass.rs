//! Live glass: a window whose background is what is behind it, blurred by Windows itself.
//!
//! After the `compose` crate of smooth (https://github.com/fursonek/smooth), Copyright (c) 2026 Smooth
//! contributors, MIT License. Rewritten for Hookshot on 2026-12-30. Only loaded with the smooth look.
use windows::{
    Foundation::{IPropertyValue, PropertyValue},
    Graphics::Effects::*,
    System::DispatcherQueueController,
    UI::Composition::{Desktop::DesktopWindowTarget, *},
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::*, Dxgi::IDXGISwapChain1},
        System::WinRT::{Composition::*, Graphics::Direct2D::*, *},
    },
    core::*,
};
use windows_numerics::{Vector2, Vector3};

/// Tells the compositor to make colours stronger: a plain blur washes them out.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Vivid(CompositionEffectSourceParameter, f32);
impl IGraphicsEffect_Impl for Vivid_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::new())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}
impl IGraphicsEffectSource_Impl for Vivid_Impl {}
impl IGraphicsEffectD2D1Interop_Impl for Vivid_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(CLSID_D2D1Saturation)
    }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(1)
    }
    fn GetProperty(&self, _: u32) -> Result<IPropertyValue> {
        PropertyValue::CreateSingle(self.1)?.cast()
    }
    fn GetSource(&self, _: u32) -> Result<IGraphicsEffectSource> {
        self.0.cast()
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

pub struct Glass {
    compositor: Compositor,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    back: SpriteVisual,
    shape: CompositionRoundedRectangleGeometry,
    content: SpriteVisual,
    /// It has another shape than what is drawn.
    pulled: std::cell::Cell<bool>,
}
impl Glass {
    /// `swap` holds what we draw. `live`: how much stronger the colours behind it get, or no blur at all.
    pub fn new(h: HWND, swap: &IDXGISwapChain1, live: Option<f32>) -> Result<Glass> {
        thread_local!(static QUEUE: std::cell::RefCell<Option<DispatcherQueueController>> = const { std::cell::RefCell::new(None) });
        QUEUE.with_borrow_mut(|q| -> Result<()> {
            if q.is_none() {
                let o = DispatcherQueueOptions {
                    dwSize: size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_NONE,
                };
                *q = Some(unsafe { CreateDispatcherQueueController(o) }?);
            }
            Ok(())
        })?;
        let c = Compositor::new()?;
        let target = unsafe { c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(h, false) }?;
        let (root, back, content) = (c.CreateContainerVisual()?, c.CreateSpriteVisual()?, c.CreateSpriteVisual()?);
        let shape = c.CreateRoundedRectangleGeometry()?;
        if let Some(k) = live {
            let from = CompositionEffectSourceParameter::Create(h!("behind"))?;
            let fx: IGraphicsEffect = Vivid(from, k).into();
            let brush = c.CreateEffectFactory(&fx)?.CreateBrush()?;
            brush.SetSourceParameter(h!("behind"), &c.CreateHostBackdropBrush()?)?;
            back.SetBrush(&brush)?;
            back.SetClip(&c.CreateGeometricClipWithGeometry(&shape)?)?;
            root.Children()?.InsertAtTop(&back)?;
        }
        let surface = unsafe { c.cast::<ICompositorInterop>()?.CreateCompositionSurfaceForSwapChain(swap) }?;
        let brush = c.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        content.SetBrush(&brush)?;
        root.Children()?.InsertAtTop(&content)?;
        target.SetRoot(&root)?;
        Ok(Glass { compositor: c, _target: target, root, back, shape, content, pulled: Default::default() })
    }
    /// Everything in pixels. `scale` shrinks it towards its middle.
    pub fn set(&self, (w, h): (u32, u32), rad: f32, scale: f32, opacity: f32) -> Result<()> {
        self.turn((w, h), rad, scale, opacity, 0.0)
    }
    /// Like `set`, also turned by some degrees.
    pub fn turn(&self, (w, h): (u32, u32), rad: f32, scale: f32, opacity: f32, degrees: f32) -> Result<()> {
        let (w, h) = (w as f32, h as f32);
        let size = Vector2 { x: w, y: h };
        if self.pulled.take() {
            self.root.SetClip(None)?;
            self.content.SetScale(Vector3 { x: 1.0, y: 1.0, z: 1.0 })?;
        }
        self.shape.SetSize(size)?;
        let rad = rad.min(w / 2.0).min(h / 2.0);
        self.shape.SetCornerRadius(Vector2 { x: rad, y: rad })?;
        self.back.SetSize(size)?;
        self.content.SetSize(size)?;
        self.root.SetCenterPoint(Vector3 { x: w / 2.0, y: h / 2.0, z: 0.0 })?;
        self.root.SetScale(Vector3 { x: scale, y: scale, z: 1.0 })?;
        self.root.SetRotationAngleInDegrees(degrees)?;
        self.root.SetOpacity(opacity)
    }
    /// What is drawn, `(w, h)` large, is squeezed or stretched to `inner` and seen through `to`,
    /// which has round corners of its own.
    pub fn pull(&self, (w, h): (u32, u32), to: (f32, f32), inner: (f32, f32), rad: f32, opacity: f32) -> Result<()> {
        let size = Vector2 { x: to.0, y: to.1 };
        self.shape.SetSize(size)?;
        self.shape.SetCornerRadius(Vector2 { x: rad, y: rad })?;
        self.back.SetSize(size)?;
        self.root.SetSize(size)?;
        self.content.SetSize(Vector2 { x: w as f32, y: h as f32 })?;
        self.content.SetScale(Vector3 { x: inner.0 / w as f32, y: inner.1 / h as f32, z: 1.0 })?;
        self.root.SetScale(Vector3 { x: 1.0, y: 1.0, z: 1.0 })?;
        if !self.pulled.replace(true) {
            self.root.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&self.shape)?)?;
        }
        self.root.SetOpacity(opacity)
    }
}
impl Drop for Glass {
    fn drop(&mut self) {
        let _ = self.compositor.Close();
    }
}
