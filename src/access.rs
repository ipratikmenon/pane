//! Tells screen readers and other helpers what is on the window's frame, which is only painted: tabs,
//! buttons, the address and the side panel. Pages tell about themselves, except in the reading
//! engine, so that one is left out while a screen reader runs (see `App::choose`).

// The constants of Windows have names of their own kind.
#![allow(non_upper_case_globals)]

use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Result, BSTR};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// One thing on the frame.
#[derive(Clone, Debug)]
pub struct Part {
    /// Stays the same while the thing is there.
    pub id: i32,
    pub name: String,
    pub what: What,
    /// Left, top, width and height in pixels of the window.
    pub place: [i32; 4],
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Tab { chosen: bool },
    Button,
    Switch { on: bool },
    Address,
    Text,
}

/// Answers `WM_GETOBJECT`. None when somebody asks for something else.
pub fn answer(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    (lp.0 as i32 == UiaRootObjectId).then(|| {
        let root: IRawElementProviderSimple = Frame { hwnd }.into();
        unsafe { UiaReturnRawElementProvider(hwnd, wp, lp, &root) }
    })
}

/// Whether a screen reader has said that it runs.
pub fn screen_reader() -> bool {
    let mut on = windows::core::BOOL(0);
    let ok = unsafe { SystemParametersInfoW(SPI_GETSCREENREADER, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    ok.is_ok() && on.as_bool()
}

fn parts(hwnd: HWND) -> Result<Vec<Part>> {
    // The browser may be busy with something else. Whoever asks will ask again.
    crate::app::parts(hwnd).ok_or_else(|| E_FAIL.into())
}

/// "There is none", which is not an error here.
fn none<T>() -> Result<T> {
    Err(windows::core::Error::empty())
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
struct Frame {
    hwnd: HWND,
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IInvokeProvider, IToggleProvider, IValueProvider, ISelectionItemProvider)]
struct Thing {
    hwnd: HWND,
    part: Part,
}

fn thing(hwnd: HWND, part: Option<&Part>) -> Result<IRawElementProviderFragment> {
    part.map_or_else(none, |p| Ok(Thing { hwnd, part: p.clone() }.into()))
}

const OURS: ProviderOptions = ProviderOptions(ProviderOptions_ServerSideProvider.0 | ProviderOptions_UseComThreading.0);

impl IRawElementProviderSimple_Impl for Frame_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(OURS)
    }
    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        none()
    }
    // Name, place and kind of the window come from Windows.
    fn GetPropertyValue(&self, _: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(VARIANT::default())
    }
    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}

impl IRawElementProviderFragment_Impl for Frame_Impl {
    fn Navigate(&self, to: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let all = parts(self.hwnd)?;
        match to {
            NavigateDirection_FirstChild => thing(self.hwnd, all.first()),
            NavigateDirection_LastChild => thing(self.hwnd, all.last()),
            _ => none(),
        }
    }
    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }
    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(UiaRect::default())
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }
    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Frame { hwnd: self.hwnd }.into())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Frame_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let mut p = POINT { x: x as i32, y: y as i32 };
        unsafe {
            let _ = ScreenToClient(self.hwnd, &mut p);
        }
        let all = parts(self.hwnd)?;
        thing(self.hwnd, all.iter().find(|t| {
            let [l, u, w, h] = t.place;
            p.x >= l && p.x < l + w && p.y >= u && p.y < u + h
        }))
    }
    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        none()
    }
}

impl IRawElementProviderSimple_Impl for Thing_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(OURS)
    }
    fn GetPatternProvider(&self, id: UIA_PATTERN_ID) -> Result<IUnknown> {
        let can = match self.part.what {
            What::Switch { .. } => id == UIA_TogglePatternId || id == UIA_InvokePatternId,
            What::Tab { .. } => id == UIA_InvokePatternId || id == UIA_SelectionItemPatternId,
            What::Button => id == UIA_InvokePatternId,
            What::Address => id == UIA_InvokePatternId || id == UIA_ValuePatternId,
            What::Text => false,
        };
        if can { self.to_interface::<IRawElementProviderSimple>().cast() } else { none() }
    }
    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let kind = match self.part.what {
            What::Tab { .. } => UIA_TabItemControlTypeId,
            What::Address => UIA_EditControlTypeId,
            What::Text => UIA_TextControlTypeId,
            _ => UIA_ButtonControlTypeId,
        };
        Ok(match id {
            UIA_NamePropertyId if self.part.what == What::Address => VARIANT::from("Address"),
            UIA_NamePropertyId => VARIANT::from(self.part.name.as_str()),
            UIA_ControlTypePropertyId => VARIANT::from(kind.0),
            UIA_IsEnabledPropertyId => VARIANT::from(self.part.enabled),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
            UIA_IsKeyboardFocusablePropertyId | UIA_HasKeyboardFocusPropertyId => VARIANT::from(false),
            UIA_ItemStatusPropertyId if self.part.what == (What::Tab { chosen: true }) => VARIANT::from("selected"),
            _ => VARIANT::default(),
        })
    }
    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRawElementProviderFragment_Impl for Thing_Impl {
    fn Navigate(&self, to: NavigateDirection) -> Result<IRawElementProviderFragment> {
        if to == NavigateDirection_Parent {
            return Ok(Frame { hwnd: self.hwnd }.into());
        }
        let all = parts(self.hwnd)?;
        let Some(i) = all.iter().position(|p| p.id == self.part.id) else { return none() };
        match to {
            NavigateDirection_NextSibling => thing(self.hwnd, all.get(i + 1)),
            NavigateDirection_PreviousSibling => thing(self.hwnd, i.checked_sub(1).and_then(|i| all.get(i))),
            _ => none(),
        }
    }
    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        unsafe {
            let a = SafeArrayCreateVector(VT_I4, 0, 2);
            if a.is_null() {
                return Err(E_FAIL.into());
            }
            for (i, v) in [UiaAppendRuntimeId as i32, self.part.id].iter().enumerate() {
                SafeArrayPutElement(a, &(i as i32), (v as *const i32).cast())?;
            }
            Ok(a)
        }
    }
    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let [l, u, w, h] = self.part.place;
        let mut p = POINT { x: l, y: u };
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut p);
        }
        Ok(UiaRect { left: p.x.into(), top: p.y.into(), width: w.into(), height: h.into() })
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }
    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Frame { hwnd: self.hwnd }.into())
    }
}

impl Thing_Impl {
    /// Like a click with the mouse, where the thing is now.
    fn press(&self) -> Result<()> {
        let all = parts(self.hwnd)?;
        let Some(p) = all.iter().find(|p| p.id == self.part.id && p.enabled) else { return Err(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into()) };
        let [l, u, w, h] = p.place;
        // Near the left edge: a tab has its close button at the right.
        let (x, y) = (l + (w / 2).min(12), u + h / 2);
        let at = LPARAM((y << 16 | x & 0xffff) as isize);
        unsafe {
            // A tab is chosen when the button goes down.
            if let What::Tab { .. } = p.what {
                PostMessageW(Some(self.hwnd), WM_LBUTTONDOWN, WPARAM(0), at)?;
            }
            PostMessageW(Some(self.hwnd), WM_LBUTTONUP, WPARAM(0), at)
        }
    }
}

impl IInvokeProvider_Impl for Thing_Impl {
    fn Invoke(&self) -> Result<()> {
        self.press()
    }
}

impl ISelectionItemProvider_Impl for Thing_Impl {
    fn Select(&self) -> Result<()> {
        self.press()
    }
    fn AddToSelection(&self) -> Result<()> {
        Err(E_FAIL.into())
    }
    fn RemoveFromSelection(&self) -> Result<()> {
        Err(E_FAIL.into())
    }
    fn IsSelected(&self) -> Result<windows::core::BOOL> {
        Ok((self.part.what == (What::Tab { chosen: true })).into())
    }
    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        none()
    }
}

impl IToggleProvider_Impl for Thing_Impl {
    fn Toggle(&self) -> Result<()> {
        self.press()
    }
    fn ToggleState(&self) -> Result<ToggleState> {
        Ok(if self.part.what == (What::Switch { on: true }) { ToggleState_On } else { ToggleState_Off })
    }
}

impl IValueProvider_Impl for Thing_Impl {
    fn SetValue(&self, _: &windows::core::PCWSTR) -> Result<()> {
        Err(E_FAIL.into())
    }
    fn Value(&self) -> Result<BSTR> {
        Ok(BSTR::from(self.part.name.as_str()))
    }
    fn IsReadOnly(&self) -> Result<windows::core::BOOL> {
        Ok(true.into())
    }
}